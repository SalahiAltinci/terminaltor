//! Pictures in the terminal.
//!
//! A picture fills cells of the grid with a private character. The colors of such a cell
//! say which picture it belongs to and which part of it. That way pictures scroll, wrap and
//! get erased together with the text around them, without the emulator knowing about them.

use std::{
    collections::HashMap,
    io::{Cursor, Read},
    mem,
    ops::DerefMut,
    panic,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use alacritty_terminal::{
    Term,
    event::{EventListener, WindowSize},
    grid::{Dimensions, Grid},
    index::{Column, Line},
    term::{
        TermMode,
        cell::{Cell, Flags},
    },
    vte::ansi::{Color, Handler, Rgb},
};
use base64::{
    Engine,
    alphabet::STANDARD,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use gpui::RenderImage;
use image::{
    ColorType, DynamicImage, Frame, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits,
    RgbImage, RgbaImage,
    imageops::{self, FilterType},
};

use crate::image_protocol::{File, Iterm, Kitty, Length, MAX_LENGTH};

/// The last character for private use. Fonts do not have it.
pub const PLACEHOLDER: char = '\u{10fffd}';

/// Largest width and height of a picture, in pixels.
const MAX_SIDE: u32 = 10_000;
/// The most memory for one picture, and for all pictures of a pane.
const MAX_MEMORY: usize = 256 << 20;
/// Below this, pictures that scrolled away or were erased may stay in memory.
const RELAXED_MEMORY: usize = 32 << 20;
/// Row and column of a part have 12 bits each.
const MAX_CELLS: f32 = 4095.0;
/// The kinds of image files. GPUI turns on decoders for more, which nobody needs here.
const FORMATS: [ImageFormat; 4] = [
    ImageFormat::Gif,
    ImageFormat::Jpeg,
    ImageFormat::Png,
    ImageFormat::WebP,
];

/// What is wrong with a command, for the reply to the program. If that has ended, the shell
/// gets the reply as if the user had typed it. So it is always a fixed text, and nothing from
/// the output can get into it.
type Mistake = &'static str;
const TOO_LARGE: Mistake = "EFBIG:the image is too large";

/// The part of a picture that a cell shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub picture: u32,
    pub column: usize,
    pub row: usize,
}

fn pack(value: u32) -> Color {
    let [_, r, g, b] = value.to_be_bytes();
    Color::Spec(Rgb { r, g, b })
}

fn unpack(color: Color) -> Option<u32> {
    match color {
        Color::Spec(Rgb { r, g, b }) => Some(u32::from_be_bytes([0, r, g, b])),
        _ => None,
    }
}

impl Part {
    pub fn of(cell: &Cell) -> Option<Self> {
        if cell.c != PLACEHOLDER {
            return None;
        }
        let place = unpack(cell.bg)? as usize;
        Some(Self {
            picture: unpack(cell.fg)?,
            column: place & 0xfff,
            row: place >> 12,
        })
    }

    fn cell(self) -> Cell {
        Cell {
            c: PLACEHOLDER,
            fg: pack(self.picture),
            bg: pack((self.row << 12 | self.column) as u32),
            ..Cell::default()
        }
    }
}

/// A picture on the grid.
#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    /// Size in cells. The last ones may be filled only partly.
    pub width: f32,
    pub height: f32,
    /// Id and placement that the program gave it, or zeros.
    owner: (u32, u32),
    /// How many cells it got.
    cells: usize,
    /// On the screen of full-screen programs, which has no history.
    alternate: bool,
}

/// A picture that a program sent to show it later, maybe several times.
struct Source {
    id: u32,
    number: u32,
    image: RgbaImage,
    /// The last form in which it was shown.
    rendered: Option<Rendered>,
}

struct Rendered {
    crop: [u32; 4],
    pixels: (u32, u32),
    image: Arc<RenderImage>,
}

#[derive(Default)]
struct Store {
    sources: Vec<Source>,
    pictures: HashMap<u32, Picture>,
    last: u32,
    /// Memory use at which unused pictures are looked for again.
    tidy_at: usize,
    /// No longer needed, but maybe still in the memory of the graphics card.
    dropped: Vec<Arc<RenderImage>>,
}

/// The pictures of a pane, shared between the reader thread and the view.
#[derive(Clone, Default)]
pub struct Images(Arc<Mutex<Store>>);

impl Images {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, picture: u32) -> Option<Picture> {
        self.store().pictures.get(&picture).cloned()
    }

    /// Images that the graphics card can forget.
    pub fn take_dropped(&self) -> Vec<Arc<RenderImage>> {
        mem::take(&mut self.store().dropped)
    }

    /// Removes everything, for when the pane closes.
    pub fn clear(&self) -> Vec<Arc<RenderImage>> {
        let mut store = self.store();
        store.sources.clear();
        store.remove(|_, _| true);
        mem::take(&mut store.dropped)
    }
}

fn memory(image: &RenderImage) -> usize {
    // Something on top, so that thousands of tiny pictures count too.
    image.as_bytes(0).map_or(0, <[u8]>::len) + 4096
}

impl Store {
    fn memory(&self) -> usize {
        let sources = self.sources.iter().map(|source| source.image.len());
        let pictures = self.pictures.values().map(|it| memory(&it.image));
        sources.chain(pictures).sum()
    }

    fn remove(&mut self, unwanted: impl Fn(u32, &Picture) -> bool) {
        let removed: Vec<_> = self
            .pictures
            .extract_if(|id, picture| unwanted(*id, picture))
            .map(|(_, picture)| picture.image)
            .collect();
        for image in removed {
            let same = |other: &Arc<RenderImage>| other.id == image.id;
            let in_use = self.pictures.values().any(|it| same(&it.image))
                || self
                    .sources
                    .iter()
                    .any(|source| source.rendered.as_ref().is_some_and(|it| same(&it.image)));
            if !in_use && !self.dropped.iter().any(same) {
                self.dropped.push(image);
            }
        }
    }

    fn remove_source(&mut self, id: u32) {
        let removed: Vec<_> = self.sources.extract_if(.., |it| it.id == id).collect();
        for rendered in removed.into_iter().filter_map(|source| source.rendered) {
            self.drop_unless_shown(rendered.image);
        }
    }

    fn drop_unless_shown(&mut self, image: Arc<RenderImage>) {
        if !self.pictures.values().any(|it| it.image.id == image.id) {
            self.dropped.push(image);
        }
    }

    /// Frees pictures that are no longer on the grid, and old ones if that is not enough.
    fn tidy<T>(&mut self, term: &Term<T>) {
        if self.memory() < self.tidy_at.max(RELAXED_MEMORY) {
            return;
        }
        let grid = term.grid();
        let mut used: Vec<u32> = lines(grid, true)
            .flat_map(|line| &grid[line])
            .filter_map(|cell| Part::of(cell).map(|part| part.picture))
            .collect();
        used.sort_unstable();
        used.dedup();
        // The normal screen cannot be seen from here while the alternate one is active.
        let alternate = term.mode().contains(TermMode::ALT_SCREEN);
        self.remove(|id, picture| {
            used.binary_search(&id).is_err() && (picture.alternate || !alternate)
        });
        while self.memory() > MAX_MEMORY {
            if let Some(oldest) = self.sources.first().map(|source| source.id) {
                self.remove_source(oldest);
            } else if let Some(oldest) = self.pictures.keys().min().copied() {
                self.remove(|id, _| id == oldest);
            } else {
                break;
            }
        }
        self.tidy_at = (self.memory() * 2).min(MAX_MEMORY);
    }
}

/// The lines of the screen, from the bottom up, and then those of the history.
fn lines(grid: &Grid<Cell>, history: bool) -> impl Iterator<Item = Line> + use<> {
    let top = if history {
        grid.topmost_line()
    } else {
        Line(0)
    };
    (top.0..=grid.bottommost_line().0).rev().map(Line)
}

/// Where and how large a picture is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    /// In cells.
    width: f32,
    height: f32,
    keeps_cursor: bool,
}

impl Shape {
    fn columns(self) -> usize {
        (self.width - 0.01).ceil().clamp(1.0, MAX_CELLS) as usize
    }

    fn rows(self) -> usize {
        (self.height - 0.01).ceil().clamp(1.0, MAX_CELLS) as usize
    }
}

fn cell_size(size: WindowSize) -> (f32, f32) {
    let side = |pixels: u16| f32::from(pixels.max(1));
    (side(size.cell_width), side(size.cell_height))
}

impl Kitty {
    /// Only brings more data for the command before. Anything else means that the rest of
    /// that one will not come, for example because its program was stopped.
    fn continues(&self) -> bool {
        let rest = Self {
            id: 0,
            quiet: 0,
            more: false,
            action: if self.action == b'T' {
                b't'
            } else {
                self.action
            },
            ..self.clone()
        };
        rest == Self::default()
    }

    /// The part of the image to show: left, top, width and height.
    fn cropped(&self, image: &RgbaImage) -> Option<[u32; 4]> {
        let [left, top, width, height] = self.crop;
        let clip = |start: u32, length: u32, whole: u32| {
            let left = whole.checked_sub(start).filter(|left| *left > 0)?;
            Some(if length == 0 { left } else { length.min(left) })
        };
        Some([
            left,
            top,
            clip(left, width, image.width())?,
            clip(top, height, image.height())?,
        ])
    }

    fn shape(&self, width: u32, height: u32, size: WindowSize) -> Shape {
        let (cell_width, cell_height) = cell_size(size);
        let (width, height) = (width as f32 / cell_width, height as f32 / cell_height);
        let (width, height) = match (self.columns as f32, self.rows as f32) {
            (0.0, 0.0) => (width, height),
            (columns, 0.0) => (columns, height * columns / width),
            (0.0, rows) => (width * rows / height, rows),
            given => given,
        };
        Shape {
            width,
            height,
            keeps_cursor: self.keeps_cursor,
        }
    }
}

impl File {
    fn shape(&self, width: u32, height: u32, size: WindowSize) -> Shape {
        let (cell_width, cell_height) = cell_size(size);
        let (width, height) = (width as f32, height as f32);
        let screen_width = f32::from(size.num_cols) * cell_width;
        let screen_height = f32::from(size.num_lines) * cell_height;
        let pixels = |length: Length, cell: f32, screen: f32| match length {
            Length::Auto => None,
            Length::Cells(count) => Some(count * cell),
            Length::Pixels(count) => Some(count),
            Length::Percent(count) => Some(count / 100.0 * screen),
        };
        let wanted_width = pixels(self.width, cell_width, screen_width);
        let wanted_height = pixels(self.height, cell_height, screen_height);
        let (mut width, mut height) = match (wanted_width, wanted_height) {
            (Some(wide), Some(high)) if !self.keeps_ratio => (wide, high),
            (None, None) => (width, height),
            (wide, high) => {
                let scale = wide
                    .map_or(f32::INFINITY, |wide| wide / width)
                    .min(high.map_or(f32::INFINITY, |high| high / height));
                (width * scale, height * scale)
            }
        };
        if width > screen_width {
            height *= screen_width / width;
            width = screen_width;
        }
        Shape {
            width: width / cell_width,
            height: height / cell_height,
            keeps_cursor: self.keeps_cursor,
        }
    }
}

/// How many pixels are needed to show an image. Larger ones are made smaller up front:
/// that looks better than leaving it to the graphics card, and takes less memory.
fn needed_pixels(width: u32, height: u32, shape: Shape, size: WindowSize) -> (u32, u32) {
    let (cell_width, cell_height) = cell_size(size);
    let shown = |cells: f32, cell: f32| ((cells * cell).round() as u32).max(1);
    (
        width.min(shown(shape.width, cell_width)),
        height.min(shown(shape.height, cell_height)),
    )
}

fn render(image: &RgbaImage, [x, y, width, height]: [u32; 4], pixels: (u32, u32)) -> RenderImage {
    let mut image = imageops::crop_imm(image, x, y, width, height).to_image();
    if pixels != (width, height) {
        // The color of transparent pixels must not bleed into their neighbors.
        let transparent = image.pixels().any(|pixel| pixel[3] != 255);
        if transparent {
            for pixel in image.pixels_mut() {
                let alpha = u16::from(pixel[3]);
                for color in &mut pixel.0[..3] {
                    *color = (u16::from(*color) * alpha / 255) as u8;
                }
            }
        }
        image = imageops::resize(&image, pixels.0, pixels.1, FilterType::Triangle);
        if transparent {
            for pixel in image.pixels_mut() {
                let alpha = u16::from(pixel[3]).max(1);
                for color in &mut pixel.0[..3] {
                    *color = (u16::from(*color) * 255 / alpha).min(255) as u8;
                }
            }
        }
    }
    // GPUI wants blue first.
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    RenderImage::new(vec![Frame::new(image)])
}

/// Accepts data with and without padding at the end.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

fn from_base64(mut data: Vec<u8>) -> Result<Vec<u8>, Mistake> {
    data.retain(|byte| !byte.is_ascii_whitespace());
    BASE64.decode(data).map_err(|_| "EINVAL:not valid base64")
}

fn decode_file(data: &[u8], formats: &[ImageFormat]) -> Result<RgbaImage, Mistake> {
    let format = image::guess_format(data)
        .ok()
        .filter(|format| formats.contains(format))
        .ok_or("EBADPNG:not an image in a supported format")?;
    let decode = || {
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_MEMORY as u64);
        let mut reader = ImageReader::with_format(Cursor::new(data), format);
        reader.limits(limits.clone());
        let mut decoder = reader.into_decoder()?;
        // `from_decoder` does not look at the limits. The image has to fit as it is in the
        // file, and also with the four bytes per pixel that it gets at the end.
        let (width, height) = decoder.dimensions();
        limits.clone().reserve(decoder.total_bytes())?;
        limits.reserve_buffer(width, height, ColorType::Rgba8)?;
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(image.into_rgba8())
    };
    // Output can be anything. A decoder that fails badly must not stop the terminal.
    match panic::catch_unwind(decode) {
        Ok(Ok(image)) => Ok(image),
        Ok(Err(ImageError::Limits(_))) => Err(TOO_LARGE),
        _ => Err("EBADPNG:not a valid image"),
    }
}

fn decode_kitty(command: &Kitty, data: Vec<u8>) -> Result<RgbaImage, Mistake> {
    if command.medium != b'd' {
        return Err("ENOTSUP:only data in the escape sequence is supported");
    }
    let mut data = from_base64(data)?;
    if command.compressed {
        let mut plain = Vec::new();
        flate2::read::ZlibDecoder::new(data.as_slice())
            .take(MAX_MEMORY as u64)
            .read_to_end(&mut plain)
            .map_err(|_| "EINVAL:not valid zlib data")?;
        data = plain;
    }
    let (width, height) = (command.width, command.height);
    if command.format == 100 {
        return decode_file(&data, &[ImageFormat::Png]);
    }
    if !(1..=MAX_SIDE).contains(&width.max(height)) {
        return Err("EINVAL:wrong size");
    }
    if width as usize * height as usize * 4 > MAX_MEMORY {
        return Err(TOO_LARGE);
    }
    let image = match command.format {
        32 => RgbaImage::from_raw(width, height, data),
        24 => RgbImage::from_raw(width, height, data)
            .map(|image| DynamicImage::from(image).into_rgba8()),
        _ => return Err("EINVAL:unknown format"),
    };
    image
        .filter(|image| image.width() > 0 && image.height() > 0)
        .ok_or("ENODATA:not enough data for this size")
}

/// Fills the cells of a picture, starting at the cursor. Returns their number.
fn fill_cells<T: EventListener>(term: &mut Term<T>, picture: u32, shape: Shape) -> usize {
    let start = term.grid().cursor.point;
    let columns = shape.columns().min(term.columns() - start.column.0);
    let mut cells = 0;
    for row in 0..shape.rows() {
        let line = if shape.keeps_cursor {
            start.line + row
        } else {
            if row > 0 {
                term.linefeed();
            }
            term.grid().cursor.point.line
        };
        if line > term.bottommost_line() {
            break;
        }
        let cells_of_line = &mut term.grid_mut()[line];
        // Half of a wide character cannot stay.
        let end = start.column + columns;
        if cells_of_line[start.column]
            .flags
            .contains(Flags::WIDE_CHAR_SPACER)
            && start.column.0 > 0
        {
            cells_of_line[start.column - 1] = Cell::default();
        }
        if cells_of_line[end - 1].flags.contains(Flags::WIDE_CHAR) && end.0 < cells_of_line.len() {
            cells_of_line[end] = Cell::default();
        }
        for column in 0..columns {
            let part = Part {
                picture,
                column,
                row,
            };
            cells_of_line[start.column + column] = part.cell();
        }
        cells += columns;
    }
    if !shape.keeps_cursor {
        let last = term.last_column();
        let cursor = &mut term.grid_mut().cursor;
        let after = start.column + columns;
        cursor.point.column = after.min(last);
        cursor.input_needs_wrap = after > last;
    }
    cells
}

/// Empties the cells of some pictures. `cells` is how many there are at most.
fn erase_cells<T>(
    term: &mut Term<T>,
    history: bool,
    mut cells: usize,
    unwanted: impl Fn(u32) -> bool,
) {
    let grid = term.grid_mut();
    for line in lines(grid, history) {
        if cells == 0 {
            return;
        }
        for column in (0..grid.columns()).map(Column) {
            if Part::of(&grid[line][column]).is_some_and(|part| unwanted(part.picture)) {
                grid[line][column] = Cell::default();
                cells = cells.saturating_sub(1);
            }
        }
    }
}

/// Carries out the commands of programs.
pub struct Painter {
    images: Images,
    /// Commands whose data is not complete yet.
    kitty: Option<(Kitty, Vec<u8>)>,
    file: Option<(File, Vec<u8>)>,
}

impl Painter {
    pub fn new(images: Images) -> Self {
        Self {
            images,
            kitty: None,
            file: None,
        }
    }

    /// Runs a command of the kitty protocol and returns the reply to the program.
    pub fn kitty<L: EventListener, T: DerefMut<Target = Term<L>>>(
        &mut self,
        command: Kitty,
        data: Vec<u8>,
        size: WindowSize,
        lock: impl FnOnce() -> T,
    ) -> Option<String> {
        let (command, data) = match self.kitty.take() {
            Some((mut first, mut before)) if command.continues() => {
                if before.len() + data.len() > MAX_LENGTH {
                    return None;
                }
                before.extend(data);
                first.more = command.more;
                first.quiet = first.quiet.max(command.quiet);
                (first, before)
            }
            _ => (command, data),
        };
        if command.more {
            self.kitty = Some((command, data));
            return None;
        }

        let (mut id, number, quiet) = (command.id, command.number, command.quiet);
        let result = self.run(command, data, size, lock, &mut id);
        if id == 0 && number == 0 || quiet > 1 || quiet == 1 && result.is_ok() {
            return None;
        }
        let number = if number > 0 {
            format!(",I={number}")
        } else {
            String::new()
        };
        let message = match result {
            Ok(true) => "OK",
            Ok(false) => return None,
            Err(mistake) => mistake,
        };
        Some(format!("\x1b_Gi={id}{number};{message}\x1b\\"))
    }

    /// `Ok(false)` for commands without a reply. `id` is set if the terminal chose one.
    fn run<L: EventListener, T: DerefMut<Target = Term<L>>>(
        &mut self,
        command: Kitty,
        data: Vec<u8>,
        size: WindowSize,
        lock: impl FnOnce() -> T,
        id: &mut u32,
    ) -> Result<bool, Mistake> {
        let action = command.action;
        match action {
            b'q' => {
                decode_kitty(&command, data)?;
                return Ok(true);
            }
            b'd' => {
                self.delete(&command, &mut lock());
                return Ok(false);
            }
            b't' | b'T' | b'p' => {}
            _ => return Err("ENOTSUP:animations are not supported"),
        }

        let new = match action {
            b'p' => None,
            _ => Some(decode_kitty(&command, data)?),
        };
        let mut term = lock();
        let mut store = self.images.store();
        let mut source = match new {
            Some(image) => {
                if *id == 0 && command.number != 0 {
                    // The program wants to know an id that nobody else uses.
                    let highest = store.sources.iter().map(|source| source.id).max();
                    *id = highest.unwrap_or(0).max(1 << 30) + 1;
                }
                if *id != 0 {
                    // A new image with the same id replaces the old one everywhere.
                    let old = |picture: &Picture| picture.owner.0 == *id;
                    erase(&mut term, &mut store, true, old);
                    store.remove_source(*id);
                }
                Source {
                    id: *id,
                    number: command.number,
                    image,
                    rendered: None,
                }
            }
            None => {
                let at = store
                    .sources
                    .iter()
                    .rposition(|source| match command.id {
                        0 => command.number != 0 && source.number == command.number,
                        id => source.id == id,
                    })
                    .ok_or("ENOENT:no image with this id")?;
                let source = store.sources.remove(at);
                *id = source.id;
                source
            }
        };
        if action != b't'
            && let Some(crop) = command.cropped(&source.image)
        {
            let shape = command.shape(crop[2], crop[3], size);
            let pixels = needed_pixels(crop[2], crop[3], shape, size);
            let image = match &source.rendered {
                Some(last) if (last.crop, last.pixels) == (crop, pixels) => last.image.clone(),
                _ => {
                    let image = Arc::new(render(&source.image, crop, pixels));
                    let new = Rendered {
                        crop,
                        pixels,
                        image: image.clone(),
                    };
                    if let Some(old) = source.rendered.replace(new) {
                        store.drop_unless_shown(old.image);
                    }
                    image
                }
            };
            let owner = (source.id, command.placement);
            if owner.0 != 0 && owner.1 != 0 {
                erase(&mut term, &mut store, true, |it| it.owner == owner);
            }
            show(&mut term, &mut store, image, shape, owner);
        }
        if source.id != 0 {
            store.sources.push(source);
        }
        store.tidy(&term);
        Ok(true)
    }

    fn delete<L: EventListener>(&mut self, command: &Kitty, term: &mut Term<L>) {
        let mut store = self.images.store();
        // Capital letters also delete the image data.
        let free = command.delete.is_ascii_uppercase();
        match command.delete.to_ascii_lowercase() {
            0 | b'a' => {
                erase(term, &mut store, false, |_| true);
                if free {
                    let shown: Vec<u32> = store.pictures.values().map(|it| it.owner.0).collect();
                    let sources = store.sources.iter().map(|source| source.id);
                    let unused: Vec<u32> = sources.filter(|id| !shown.contains(id)).collect();
                    unused.into_iter().for_each(|id| store.remove_source(id));
                }
            }
            b'i' => {
                let (id, placement) = (command.id, command.placement);
                erase(term, &mut store, true, |it| {
                    it.owner.0 == id && (placement == 0 || it.owner.1 == placement)
                });
                if free && !store.pictures.values().any(|it| it.owner.0 == id) {
                    store.remove_source(id);
                }
            }
            b'c' => {
                let point = term.grid().cursor.point;
                if let Some(part) = Part::of(&term.grid()[point]) {
                    let cells = store.pictures.get(&part.picture).map_or(0, |it| it.cells);
                    erase_cells(term, true, cells, |id| id == part.picture);
                    store.remove(|id, _| id == part.picture);
                }
            }
            _ => {}
        }
    }

    pub fn iterm<L: EventListener, T: DerefMut<Target = Term<L>>>(
        &mut self,
        command: Iterm,
        size: WindowSize,
        lock: impl FnOnce() -> T,
    ) {
        let (file, data) = match command {
            Iterm::File(file, data) => (file, data),
            Iterm::Begin(file) => {
                self.file = Some((file, Vec::new()));
                return;
            }
            Iterm::Part(part) => {
                if let Some((_, data)) = &mut self.file {
                    if data.len() + part.len() > MAX_LENGTH {
                        self.file = None;
                    } else {
                        data.extend(part);
                    }
                }
                return;
            }
            Iterm::End => match self.file.take() {
                Some(complete) => complete,
                None => return,
            },
        };
        if !file.inline {
            return;
        }
        // This protocol has no way to report a mistake.
        let Ok(image) = from_base64(data).and_then(|data| decode_file(&data, &FORMATS)) else {
            return;
        };
        let (width, height) = image.dimensions();
        let shape = file.shape(width, height, size);
        let pixels = needed_pixels(width, height, shape, size);
        let image = Arc::new(render(&image, [0, 0, width, height], pixels));
        let mut term = lock();
        let mut store = self.images.store();
        show(&mut term, &mut store, image, shape, (0, 0));
        store.tidy(&term);
    }
}

fn show<L: EventListener>(
    term: &mut Term<L>,
    store: &mut Store,
    image: Arc<RenderImage>,
    shape: Shape,
    owner: (u32, u32),
) {
    // Three bytes, and zero is not used.
    store.last = store.last % 0xff_ffff + 1;
    let cells = fill_cells(term, store.last, shape);
    let picture = Picture {
        image,
        width: shape.width,
        height: shape.height,
        owner,
        cells,
        alternate: term.mode().contains(TermMode::ALT_SCREEN),
    };
    store.pictures.insert(store.last, picture);
}

/// Takes pictures off the grid.
fn erase<L: EventListener>(
    term: &mut Term<L>,
    store: &mut Store,
    history: bool,
    unwanted: impl Fn(&Picture) -> bool,
) {
    let found: Vec<(u32, usize)> = store
        .pictures
        .iter()
        .filter(|(_, picture)| unwanted(picture))
        .map(|(id, picture)| (*id, picture.cells))
        .collect();
    let cells = found.iter().map(|(_, cells)| cells).sum();
    let unwanted = |id: u32| found.iter().any(|(it, _)| *it == id);
    erase_cells(term, history, cells, unwanted);
    if history {
        store.remove(|id, _| unwanted(id));
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        sync::FairMutex,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };
    use gpui::DevicePixels;

    use super::*;
    use crate::image_protocol::{self, Scanner};

    const SIZE: WindowSize = WindowSize {
        num_lines: 6,
        num_cols: 20,
        cell_width: 10,
        cell_height: 20,
    };

    /// A terminal of 20 by 6 cells, with 10 by 20 pixels each.
    struct Screen {
        term: FairMutex<Term<VoidListener>>,
        parser: Processor,
        scanner: Scanner,
        painter: Painter,
    }

    impl Screen {
        fn new() -> Self {
            let size = TermSize::new(20, 6);
            Self {
                term: FairMutex::new(Term::new(Config::default(), &size, VoidListener)),
                parser: Processor::new(),
                scanner: Scanner::default(),
                painter: Painter::new(Images::default()),
            }
        }

        /// Returns the replies.
        fn show(&mut self, output: &str) -> String {
            let mut output = output.as_bytes();
            let mut replies = String::new();
            while let Some(part) = self.scanner.next(&mut output) {
                let lock = || self.term.lock();
                match part {
                    image_protocol::Part::Text(text) => {
                        self.parser.advance(&mut *self.term.lock(), &text);
                    }
                    image_protocol::Part::Kitty(command, data) => {
                        replies.extend(self.painter.kitty(command, data, SIZE, lock));
                    }
                    image_protocol::Part::Iterm(command) => {
                        self.painter.iterm(command, SIZE, lock);
                    }
                    image_protocol::Part::Attributes => {}
                }
            }
            replies
        }

        /// The history and the screen, with `#` for cells of pictures.
        fn text(&self) -> String {
            let term = self.term.lock();
            let grid = term.grid();
            let mut lines: Vec<String> = lines(grid, true)
                .map(|line| {
                    let cells = grid[line].into_iter();
                    let text: String = cells
                        .map(|cell| Part::of(cell).map_or(cell.c, |_| '#'))
                        .collect();
                    text.trim_end().to_string()
                })
                .collect();
            lines.reverse();
            lines.join("\n").trim_end().to_string()
        }

        fn cursor(&self) -> (i32, usize) {
            let point = self.term.lock().grid().cursor.point;
            (point.line.0, point.column.0)
        }

        fn pictures(&self) -> Vec<Picture> {
            let store = self.painter.images.store();
            let mut pictures: Vec<_> = store.pictures.iter().collect();
            pictures.sort_by_key(|(id, _)| **id);
            pictures.into_iter().map(|(_, it)| it.clone()).collect()
        }
    }

    fn base64(data: &[u8]) -> String {
        BASE64.encode(data)
    }

    fn file(width: u32, height: u32, format: ImageFormat) -> String {
        let mut data = Cursor::new(Vec::new());
        RgbImage::from_pixel(width, height, image::Rgb([200, 100, 50]))
            .write_to(&mut data, format)
            .unwrap();
        base64(data.get_ref())
    }

    fn png(width: u32, height: u32) -> String {
        file(width, height, ImageFormat::Png)
    }

    /// A black PNG file. It has data for one bit per pixel, so that a huge one is quick to
    /// make. With other `colors`, which are the depth and the type, the end is missing.
    fn huge_png(width: u32, height: u32, colors: [u8; 2]) -> String {
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |name: &[u8], data: &[u8]| {
            let content = [name, data].concat();
            let mut sum = flate2::Crc::new();
            sum.update(&content);
            file.extend((data.len() as u32).to_be_bytes());
            file.extend(content);
            file.extend(sum.sum().to_be_bytes());
        };
        let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
        chunk(b"IHDR", &[&size, colors.as_slice(), &[0; 3]].concat());
        // Every row starts with the number of its filter.
        let rows = vec![0; (1 + width.div_ceil(8) as usize) * height as usize];
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        std::io::Write::write_all(&mut packed, &rows).unwrap();
        chunk(b"IDAT", &packed.finish().unwrap());
        chunk(b"IEND", &[]);
        base64(&file)
    }

    #[test]
    fn kitty_picture_takes_cells_and_moves_the_cursor() {
        let mut screen = Screen::new();
        let png = png(25, 40);
        let reply = screen.show(&format!("ab\x1b_Ga=T,f=100,i=5;{png}\x1b\\cd"));
        assert_eq!(reply, "\x1b_Gi=5;OK\x1b\\");
        assert_eq!(screen.text(), "ab###\n  ###cd");
        let picture = &screen.pictures()[0];
        assert_eq!((picture.width, picture.height), (2.5, 2.0));
        // Blue comes first.
        assert_eq!(picture.image.as_bytes(0).unwrap()[..4], [50, 100, 200, 255]);
    }

    #[test]
    fn pictures_scroll_and_are_erased_like_text() {
        let mut screen = Screen::new();
        let png = png(20, 40);
        screen.show(&format!(
            "1\r\n2\r\n3\r\n4\r\n5\r\n\x1b_Ga=T,f=100;{png}\x1b\\"
        ));
        assert_eq!(screen.text(), "1\n2\n3\n4\n5\n##\n##");
        screen.show("\r\nx\r\ny");
        assert_eq!(screen.text(), "1\n2\n3\n4\n5\n##\n##\nx\ny");
        screen.show("\x1b[4;1Ha\x1b[H\x1b[2K");
        assert_eq!(screen.text(), "1\n2\n3\n\n5\n##\na#\nx\ny");
    }

    #[test]
    fn colors_of_the_text_around_stay() {
        let mut screen = Screen::new();
        let png = png(10, 20);
        screen.show(&format!("\x1b[31m\x1b7\x1b_Ga=T,f=100;{png}\x1b\\x\x1b8y"));
        assert_eq!(screen.text(), "yx");
        let term = screen.term.lock();
        let line = &term.grid()[Line(0)];
        assert_eq!(line[Column(0)].fg, line[Column(1)].fg);
        assert_ne!(line[Column(0)].fg, Cell::default().fg);
    }

    #[test]
    fn picture_at_the_right_edge_is_cut_and_the_next_character_wraps() {
        let mut screen = Screen::new();
        let png = png(50, 20);
        screen.show(&format!("\x1b[1;18H\x1b_Ga=T,f=100;{png}\x1b\\x"));
        assert_eq!(screen.text(), format!("{}###\nx", " ".repeat(17)));
    }

    #[test]
    fn keeping_the_cursor_does_not_scroll() {
        let mut screen = Screen::new();
        let png = png(20, 60);
        screen.show(&format!("\x1b[5;1H\x1b_Ga=T,f=100,C=1;{png}\x1b\\"));
        assert_eq!(screen.text(), "\n\n\n\n##\n##");
        assert_eq!(screen.cursor(), (4, 0));
    }

    #[test]
    fn data_in_pieces_and_raw_pixels() {
        let mut screen = Screen::new();
        let pixels = base64(&[255; 2 * 2 * 3]);
        let (first, second) = pixels.split_at(8);
        let reply = screen.show(&format!(
            "\x1b_Ga=T,f=24,s=2,v=2,i=1,c=4,r=2,m=1;{first}\x1b\\\x1b_Gm=0;{second}\x1b\\"
        ));
        assert_eq!(reply, "\x1b_Gi=1;OK\x1b\\");
        assert_eq!(screen.text(), "####\n####");

        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        std::io::Write::write_all(&mut packed, &[9; 4]).unwrap();
        let packed = base64(&packed.finish().unwrap());
        let reply = screen.show(&format!("\x1b_Ga=q,i=2,s=1,v=1,o=z;{packed}\x1b\\"));
        assert_eq!(reply, "\x1b_Gi=2;OK\x1b\\");
    }

    #[test]
    fn a_stopped_transfer_does_not_break_the_next_picture() {
        let mut screen = Screen::new();
        screen.show("\x1b_Ga=T,f=100,m=1;QUJD\x1b\\");
        let reply = screen.show("\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");
        assert_eq!(reply, "\x1b_Gi=31;OK\x1b\\");
    }

    #[test]
    fn mistakes_are_reported_unless_the_program_is_not_interested() {
        let mut screen = Screen::new();
        for (command, error) in [
            ("a=T,f=100,i=1;QUJD", "EBADPNG"),
            ("a=T,f=100,i=1;!", "EINVAL"),
            ("a=T,f=32,s=9,v=9,i=1;QUJD", "ENODATA"),
            ("a=T,f=32,s=99999,v=1,i=1;QUJD", "EINVAL"),
            ("a=T,f=100,t=f,i=1;QUJD", "ENOTSUP"),
            ("a=p,i=1", "ENOENT"),
        ] {
            let reply = screen.show(&format!("\x1b_G{command}\x1b\\"));
            assert!(reply.starts_with(&format!("\x1b_Gi=1;{error}:")), "{reply}");
            let (settings, data) = command.split_once(';').unwrap_or((command, ""));
            let quiet = format!("\x1b_G{settings},q=2;{data}\x1b\\");
            assert_eq!(screen.show(&quiet), "");
        }
        assert_eq!(screen.text(), "");
    }

    #[test]
    fn replies_never_repeat_the_output() {
        let mut screen = Screen::new();
        let png = BASE64.decode(png(2, 2)).unwrap();
        // The name of a chunk, once in a file that is fine otherwise.
        let mut strange_chunk = png.clone();
        strange_chunk[37..41].copy_from_slice(b"$(a)");
        let mut strange_start = png[..12].to_vec();
        strange_start.extend_from_slice(b"$(a)$(a)$(a)$(a)$(a)$(a)");
        for file in [
            b"P7\n$(a) 1\n".to_vec(),
            b"P6 $(a) $(a) $(a)\n".to_vec(),
            strange_chunk,
            strange_start,
            png[..png.len() / 2].to_vec(),
        ] {
            let reply = screen.show(&format!("\x1b_Ga=q,f=100,i=1;{}\x1b\\", base64(&file)));
            let known = [
                "EBADPNG:not an image in a supported format",
                "EBADPNG:not a valid image",
            ];
            assert!(
                known
                    .map(|it| format!("\x1b_Gi=1;{it}\x1b\\"))
                    .contains(&reply),
                "{reply:?}"
            );
        }
        let reply = screen.show("\x1b_Ga=$(a),f=$(a),t=$(a),i=$(a),I=7;$(a)\x1b\\");
        assert_eq!(
            reply,
            "\x1b_Gi=0,I=7;ENOTSUP:animations are not supported\x1b\\"
        );
    }

    #[test]
    fn only_common_formats_are_decoded() {
        let shows = |file: &str| {
            let mut screen = Screen::new();
            screen.show(&format!("\x1b]1337;File=inline=1:{file}\x07"));
            !screen.pictures().is_empty()
        };
        for format in FORMATS {
            assert!(shows(&file(8, 8, format)), "{format:?}");
        }
        let farbfeld = [b"farbfeld".as_slice(), &[0, 0, 0, 1, 0, 0, 0, 1], &[9; 8]].concat();
        for other in [b"P6 1 1 255\nabc", farbfeld.as_slice()] {
            assert!(!shows(&base64(other)));
        }

        // The protocol of kitty has a number for PNG and none for the others.
        let mut screen = Screen::new();
        for (format, answer) in FORMATS.map(|it| (it, it == ImageFormat::Png)) {
            let file = file(8, 8, format);
            let reply = screen.show(&format!("\x1b_Ga=q,f=100,i=1;{file}\x1b\\"));
            assert_eq!(reply.contains(";OK"), answer, "{format:?}: {reply:?}");
        }
    }

    #[test]
    fn images_that_need_too_much_memory_are_refused() {
        let mut screen = Screen::new();
        let black_and_white = [1, 0];
        // Both sizes count: four bytes per pixel at the end, and eight in the second file.
        for file in [
            huge_png(10_000, 10_000, black_and_white),
            huge_png(8_000, 6_000, [16, 6]),
        ] {
            let reply = screen.show(&format!("\x1b_Ga=q,f=100,i=1;{file}\x1b\\"));
            assert!(reply.contains(";EFBIG:"), "{reply:?}");
        }
        let reply = screen.show("\x1b_Ga=q,f=24,s=10000,v=8000,i=1;\x1b\\");
        assert!(reply.contains(";EFBIG:"), "{reply:?}");
        // A photo with 48 megapixels.
        let file = huge_png(8064, 6048, black_and_white);
        let reply = screen.show(&format!("\x1b_Ga=q,f=100,i=1;{file}\x1b\\"));
        assert_eq!(reply, "\x1b_Gi=1;OK\x1b\\");
    }

    #[test]
    fn a_sent_image_can_be_shown_and_deleted_later() {
        let mut screen = Screen::new();
        let png = png(40, 20);
        let reply = screen.show(&format!("\x1b_Gf=100,I=9;{png}\x1b\\"));
        let id = (1 << 30) + 1;
        assert_eq!(reply, format!("\x1b_Gi={id},I=9;OK\x1b\\"));
        assert_eq!(screen.text(), "");

        // Two placements, and then the first one moves.
        screen.show(&format!(
            "\x1b_Ga=p,i={id},p=1\x1b\\ \x1b_Ga=p,I=9,p=2,w=20\x1b\\"
        ));
        assert_eq!(screen.text(), "#### ##");
        let pictures = screen.pictures();
        assert_ne!(pictures[0].image.id, pictures[1].image.id);
        screen.show(&format!("\r\n\x1b_Ga=p,i={id},p=1\x1b\\"));
        assert_eq!(screen.text(), "     ##\n####");
        screen.show(&format!("\x1b_Ga=d,d=i,i={id},p=2\x1b\\"));
        assert_eq!(screen.text(), "\n####");

        screen.show(&format!("\x1b_Ga=d,d=I,i={id}\x1b\\"));
        assert_eq!(screen.text(), "");
        assert!(screen.pictures().is_empty());
        let reply = screen.show(&format!("\x1b_Ga=p,i={id}\x1b\\"));
        assert!(reply.contains("ENOENT"));
        // All forms in which it was shown can leave the graphics card.
        assert_eq!(screen.painter.images.take_dropped().len(), 3);
    }

    #[test]
    fn iterm_sizes() {
        let size = |settings: &str, width, height| {
            let mut screen = Screen::new();
            let png = png(width, height);
            screen.show(&format!("\x1b]1337;File=inline=1;{settings}:{png}\x07"));
            let picture = &screen.pictures()[0];
            (picture.width, picture.height)
        };
        assert_eq!(size("", 50, 40), (5.0, 2.0));
        assert_eq!(size("width=10", 50, 40), (10.0, 4.0));
        assert_eq!(size("height=60px", 50, 40), (7.5, 3.0));
        assert_eq!(size("width=50%;height=1", 50, 40), (2.5, 1.0));
        assert_eq!(
            size("width=4;height=1;preserveAspectRatio=0", 50, 40),
            (4.0, 1.0)
        );
        // Too wide for the terminal.
        assert_eq!(size("", 400, 100), (20.0, 2.5));
    }

    #[test]
    fn large_images_are_made_smaller() {
        let mut screen = Screen::new();
        let png = png(1000, 1000);
        screen.show(&format!("\x1b]1337;File=inline=1;width=4:{png}\x07"));
        let size = screen.pictures()[0].image.size(0);
        assert_eq!(
            (size.width, size.height),
            (DevicePixels(40), DevicePixels(40))
        );
    }

    #[test]
    fn downloads_and_broken_files_show_nothing() {
        let mut screen = Screen::new();
        let png = png(10, 20);
        screen.show(&format!("\x1b]1337;File=name=eA==:{png}\x07"));
        screen.show("\x1b]1337;File=inline=1:QUJD\x07");
        assert_eq!(screen.text(), "");
    }

    #[test]
    fn unused_pictures_are_forgotten() {
        let mut screen = Screen::new();
        let mut pixels = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
        std::io::Write::write_all(&mut pixels, &vec![7; 4_000_000]).unwrap();
        let pixels = base64(&pixels.finish().unwrap());
        for _ in 0..10 {
            // Shown in few cells, but kept in full size for later.
            screen.show(&format!(
                "\x1b[H\x1b_Ga=T,o=z,s=1000,v=1000,c=2;{pixels}\x1b\\"
            ));
        }
        assert!(screen.painter.images.store().sources.is_empty());

        for id in 1..100 {
            screen.show(&format!("\x1b_Go=z,s=1000,v=1000,i={id};{pixels}\x1b\\"));
        }
        assert!(screen.painter.images.store().memory() <= MAX_MEMORY);

        let mut screen = Screen::new();
        for _ in 0..10_000 {
            screen.show("\x1b[H\x1b_Ga=T,s=1,v=1;AAAAAA==\x1b\\");
        }
        assert!(screen.pictures().len() < 9_000);
        assert_eq!(screen.text(), "#");
    }

    #[test]
    fn transparent_edges_keep_their_color() {
        let mut image = RgbaImage::new(4, 1);
        image.put_pixel(0, 0, image::Rgba([0, 0, 200, 255]));
        image.put_pixel(1, 0, image::Rgba([255, 255, 255, 0]));
        let small = render(&image, [0, 0, 2, 1], (1, 1));
        let pixel = small.as_bytes(0).unwrap();
        assert!(
            pixel[0] > 195 && pixel[1] == 0 && pixel[2] == 0,
            "{pixel:?}"
        );
    }
}

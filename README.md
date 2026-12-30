# Terminaltor

A terminal for macOS that drops down from the top of the screen when you press a shortcut, and goes away when you press it again. It has tabs, split panes and shortcuts you can change.

![Three panes and two tabs](assets/screenshot.png)

- Opens on the screen with the mouse pointer, also above full-screen apps, and gives the keyboard back to the app you came from.
- Tabs and splits start in the folder you are in. Double-click a tab to give it a name.
- A settings screen for the shortcuts: click one and press the new keys. Everything else is in one settings file, and changes apply when you save it.
- Option keeps typing characters such as `@`, `#` and `{`, so it works with non-US keyboards. Dead keys and input methods work too.
- Asks before it closes a pane where a program is still running.
- Marks a tab when a bell rings in it, for example when a long task is done.

Written in Rust with [GPUI](https://gpui.rs), the interface library of the Zed editor, and Alacritty's terminal emulation.

## Install

You need a Mac with macOS 13 or later, [Rust](https://rustup.rs) and Apple's Command Line Tools (`xcode-select --install`).

```sh
git clone https://github.com/SalahiAltinci/terminaltor
cd terminaltor
./scripts/bundle.sh --install
open /Applications/Terminaltor.app
```

Terminaltor has no Dock icon. To start it with your Mac, add it in System Settings > General > Login Items.

## The shortcut and the F12 key

**Ctrl+F12** opens and closes the terminal. On Mac keyboards F12 is the volume key, so press **fn+Ctrl+F12**, or turn on *Use F1, F2, etc. keys as standard function keys* in System Settings > Keyboard > Keyboard Shortcuts > Function Keys.

For another shortcut, press Cmd+, in Terminaltor, click the first shortcut and press the keys you want.

## Shortcuts in the window

| Keys | Action |
|---|---|
| Cmd+T, Cmd+W | New tab, close pane or tab |
| Ctrl+Tab, Ctrl+Shift+Tab, Cmd+1 to 9 | Switch tabs |
| Cmd+Shift+R, or double-click the tab | Rename the tab. An empty name brings the automatic one back |
| Cmd+D, Cmd+Shift+D | Split right, split down |
| Cmd+Option+arrows | Go to another pane |
| Cmd+Ctrl+arrows | Resize the pane, or drag the line between panes |
| Cmd+Shift+Enter | Show only this pane, and back |
| Cmd+Enter | Full height, and back |
| Cmd+K | Clear |
| Cmd+= and Cmd+-, Cmd+0 | Text size |
| Cmd+click | Open a link |
| Cmd+, | Settings |
| Cmd+Q | Quit |

Cmd+, shows all of them and lets you change them. They are saved in `~/.config/terminaltor/config.toml`, which also sets the window size, font, colors and shell. [The default file](assets/default_config.toml) explains each setting.

![The settings screen](assets/settings.png)

## Not there yet

Search in the scrollback, font and colors on the settings screen, images in the terminal, and signed downloads.

## Development

```sh
cargo test
cargo clippy --all-targets
cargo run --example screenshot -- target/screenshots   # drives the interface off screen and saves pictures
```

| File | Content |
|---|---|
| `workspace.rs` | Tabs, panes, tab bar, slide animation |
| `view.rs` | One pane: painting, keyboard, mouse |
| `grid.rs` | From terminal cells to rectangles and text |
| `terminal.rs` | The shell and its pseudo terminal |
| `input.rs` | Keys, paste and mouse events as terminal bytes |
| `settings_screen.rs`, `name_field.rs` | Changing shortcuts, naming tabs |
| `panel.rs`, `hotkey.rs` | The native window and the system-wide shortcut |
| `panes.rs`, `keymap.rs`, `config.rs`, `theme.rs` | Split layout, shortcuts, settings, colors |

## License

[MIT](LICENSE)

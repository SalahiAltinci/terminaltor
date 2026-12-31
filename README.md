<p align="center">
  <img src="assets/logo.png" width="160" alt="Terminaltor logo">
</p>

<h1 align="center">Terminaltor</h1>

<p align="center">
  A terminal for macOS that drops down from the top of the screen when you press a shortcut,<br>
  and goes away when you press it again.
</p>

> [!NOTE]
> If you like Terminaltor, please give it a star. Homebrew only takes apps into its official catalog once enough people know them, and it looks at the stars to tell.

![Three panes, one of them with a picture, and three named tabs](assets/screenshot.png)

- Opens on the screen with the mouse pointer, also above full-screen apps, and gives the keyboard back to the app you came from.
- Needs no permissions in System Settings > Privacy & Security, not even for its system-wide shortcut. macOS only asks if a program that you run in it wants something, for example to open your Documents folder.
- Tabs and split panes, which start in the folder you are in. Double-click a tab to give it a name.
- After a restart, your tabs come back with their names, splits and folders. The programs that ran in them do not, except for AI agents if you want that.
- [Continues your conversations](#conversations-with-ai-agents) with Claude Code, Codex, Gemini CLI and OpenCode after a restart. Off by default.
- A settings screen for shortcuts, color themes, fonts and the window. To change a shortcut, click it and press the new keys.
- Search in everything a pane has shown, with Cmd+F.
- Pictures in the terminal, for programs that use the graphics protocol of kitty or the inline images of iTerm2.
- Option keeps typing characters such as `@`, `#` and `{`, so it works with non-US keyboards. Dead keys and input methods work too.
- Asks before it closes a pane where a program is still running.
- Marks a tab when a bell rings in it, for example when a long task is done.

<table>
  <tr>
    <td width="50%"><img src="assets/search.png" alt="Search results in a pane"><br>Search with Cmd+F</td>
    <td width="50%"><img src="assets/appearance.png" alt="Color themes, fonts and colors"><br>Themes, fonts and colors</td>
  </tr>
  <tr>
    <td><img src="assets/shortcuts.png" alt="The list of shortcuts"><br>Every shortcut can be changed</td>
    <td><img src="assets/window.png" alt="Settings of the window"><br>How the window behaves, its size and opacity</td>
  </tr>
</table>

Written in Rust with [GPUI](https://gpui.rs), the interface library of the Zed editor, and Alacritty's terminal emulation.

## Install

You need a Mac with macOS 13 or later and [Homebrew](https://brew.sh).

```sh
brew install SalahiAltinci/tap/terminaltor
terminaltor
```

The second command starts it. To see Terminaltor in the Applications folder as well, add a link once. It keeps working after `brew upgrade`.

```sh
ln -s "$(brew --prefix)/opt/terminaltor/Terminaltor.app" /Applications/
```

On Macs with Apple Silicon and macOS 26 or later, the app comes ready to use. On others, Homebrew builds it first, which takes a few minutes.

### From source

This needs [Rust](https://rustup.rs) and Apple's Command Line Tools (`xcode-select --install`).

```sh
git clone https://github.com/SalahiAltinci/terminaltor
cd terminaltor
./scripts/bundle.sh --install
open /Applications/Terminaltor.app
```

### After installing

Terminaltor has no Dock icon. To start it with your Mac, add it in System Settings > General > Login Items.

## The shortcut and the F12 key

**Ctrl+F12** opens and closes the terminal. On Mac keyboards F12 is the volume key, so press **fn+Ctrl+F12**, or turn on *Use F1, F2, etc. keys as standard function keys* in System Settings > Keyboard > Keyboard Shortcuts > Function Keys. The button in the menu bar does the same with a click.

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
| Cmd+F | Search. Enter goes to the match above, Shift+Enter to the one below |
| Cmd+G, Cmd+Shift+G | Next match below, next match above |
| Cmd+K | Clear |
| Cmd+= and Cmd+-, Cmd+0 | Text size |
| Cmd+Left, Cmd+Right | Start and end of the line, also in Vim and Neovim |
| Cmd+click | Open a link |
| Cmd+, | Settings |
| Cmd+Q | Quit |

## Settings

Cmd+, opens the settings, with one page each for the shortcuts, the appearance and the window. If the terminal should stay open while you click in other apps, turn off *Close when it loses the focus* on the Window page. The terminal appears at once. If you like an animation, turn on *Slide in and out* there.

The Appearance page lists the fonts on your Mac whose characters all have the same width. The default is *SF Mono Terminal*, the font of Apple's Terminal, which has the Powerline symbols that many shell prompts use. Older versions of macOS only have *SF Mono*, without these symbols. If your Mac has neither, it is *Menlo*. The theme *macOS Terminal* has the colors of Apple's Terminal in macOS 27.

Programs in the pane you are typing in can copy to the clipboard, for example Vim on a server. Those in other panes and tabs cannot, and no program can read the clipboard. To not let any program copy, turn off *Let programs copy to the clipboard* on the Window page.

A program can give its text a link, and the text can say something else than the address. So the real address appears at the edge of the pane while the mouse is over such a link, and Cmd+click only opens an address that was shown.

Everything is saved in `~/.config/terminaltor/config.toml`, together with a few settings that are only there, such as the shell. [The default file](assets/default_config.toml) explains each of them. Changes apply when you save the file. The tabs are in `~/.local/state/terminaltor/session.toml`. To always start with one new tab, turn off *Open the tabs from last time when it starts* on the Window page.

### Conversations with AI agents

If an AI agent is open when Terminaltor quits, its tab shows the command to continue the conversation the next time. To have Terminaltor do that for you, turn on *Continue conversations with AI agents in these tabs* on the Window page. Only the tab you see starts its agent right away. The others say, for example, *Claude Code (paused)*, and start when you open them. This is on purpose: a single agent can take several hundred MB of memory, and you may not need all of them.

- Claude Code opens the same conversation again. Codex, Gemini CLI and OpenCode open the last one in that folder.
- Options such as `--model` are not kept.
- The shell has to be zsh, fish, or bash 5.1 or later.

## Not there yet

- A download that is signed by Apple. Until then, use Homebrew or build it yourself.
- Animated pictures, pictures in the sixel format, and pictures that a program passes as a file name.

## Development

```sh
cargo test
cargo clippy --all-targets
cargo run --example screenshot -- target/screenshots   # drives the interface off screen and checks it
cargo run --example screenshot -- readme               # takes the pictures above again
```

| File | Content |
|---|---|
| `workspace.rs` | Tabs, panes, tab bar, slide animation |
| `view.rs` | One pane: painting, keyboard, mouse |
| `grid.rs` | From terminal cells to rectangles and text |
| `terminal.rs`, `reader.rs` | The shell, its pseudo terminal and the thread that reads from it |
| `images.rs`, `image_protocol.rs` | Pictures: finding them in the output, keeping them and placing them on the grid |
| `links.rs` | Links in the output, and how their addresses are shown |
| `osc_limit.rs` | Leaves out titles, links and copies that are too long |
| `attributes.rs` | Tells a program which text attributes are set, so Neovim draws wavy underlines |
| `search.rs` | Search in the scrollback |
| `session.rs` | The tabs, saved for the next start |
| `agents.rs`, `process.rs` | Conversations with AI agents, and what macOS tells about a process |
| `input.rs` | Keys, paste and mouse events as terminal bytes |
| `settings_screen.rs`, `text_field.rs` | The settings screen, and the field for names, colors and searching |
| `panel.rs`, `hotkey.rs` | The native window and the system-wide shortcut |
| `panes.rs`, `keymap.rs`, `config.rs`, `theme.rs`, `fonts.rs` | Split layout, shortcuts, settings, colors, fonts |

After a change to `Cargo.lock`, run `scripts/licenses.py` to update the notices in the app.

## License

Terminaltor is under the [MIT license](LICENSE). The libraries in it have licenses of their own, which are in [assets/Licenses.txt](assets/Licenses.txt) and inside the app. One of them, `option-ext`, is under the Mozilla Public License 2.0. Its source code is on [crates.io](https://crates.io/crates/option-ext).

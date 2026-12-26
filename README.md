# affe - a full-fledged editor 🐵

[![Tests](https://github.com/Leistungsabfall/affe/actions/workflows/tests.yml/badge.svg?branch=main)](https://github.com/Leistungsabfall/affe/actions/workflows/tests.yml)
[![Release](https://img.shields.io/github/v/release/Leistungsabfall/affe?logo=task&logoColor=959DA5&label=Current%20Release&color=blue&labelColor=343B42&style=flat)](https://github.com/Leistungsabfall/affe/releases/latest)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust-orange?logo=rust&logoColor=959DA5&labelColor=343B42&style=flat)](https://www.rust-lang.org)
[![Website](https://img.shields.io/badge/Website-https://affe.sh-lightgreen?logo=htmx&logoColor=959DA5&labelColor=343B42&style=flat)](https://affe.sh)

```text
                 __,__
        .--.  .-"     "-.  .--.
       / .. \/  .-. .-.  \/ .. \
      | |  '|  /   Y   \  |'  | |
      | \   \  \ 0 | 0 /  /   / |
       \ '- ,\.-"`` ``"-./, -' /
        `'-' /_   ^ ^   _\ '-'`
        .--'|  \._   _./  |'--.
      /`    \   \ `~` /   /    `\
     /       '._ '---' _.'       \     The more features an application
    /           '~---~'   |       \    provides, the harder will people
   /        _.             \       \   actually start using it.
  /   .'-./`/        .'~'-.|\       \
 /   /    `\:       /      `\'.      \        - An unknown monkey (2019)
/   |       ;      |         '.`;    /
\   \       ;      \           \/   /
 '.  \      ;       \       \   `  /
   '._'.     \       '.      |   ;/_
     /__>     '.       \_ _ _/   ,  '--.
   .'   '.   .-~~~~~-. /     |--'`~~-.  \
  // / .---'/  .-~~-._/ / / /---..__.'  /
 ((_(_/    /  /      (_(_(_(---.__    .'
           | |     _              `~~`
           | |     \'.
            \ '....' |
             '.,___.'
```

`affe` is a simple text editor enhanced with some fancy features.
Its goal is to be a user-friendly terminal-based editor.

**Screenshot:**
![Screenshot](res/screenshot.png)

## Contents

* [List of Features](#list-of-features)
* [Quickstart](#quickstart)
* [Keyboard shortcuts](#keyboard-shortcuts)
* [FAQ](#faq)
* [Known Limitations](#known-limitations)
* [Bonus](#bonus)

## List of Features

* 📝 Text editor (wow!)
* 🎨 Syntax highlighting (fancy)
* ⚙️ Fuzzy Auto-Completion (this is aweso `Ctrl+Space`)
* 🔧 Inline git diff, git blame & git minimap (pretty useful)
* 🔤 Text selection (using mouse or `Shift+Arrow Keys`)
* ⌨️ Easy to remember keyboard shortcuts (`Esc` to exit, `Ctrl+C` to copy, `Ctrl+A` to select all, `Ctrl+S` to save)
* 🖱️ Mouse support (scrolling, clicking, text selection, dragging the scrollbar)
* 🔎 Find-and-replace functionality

## Quickstart

`affe` is a single prebuilt binary for Linux (x86_64 and aarch64) and macOS (Apple Silicon and Intel). Install the latest release
with the one-liner from [affe.sh](https://affe.sh):

```sh
curl -fsSL https://affe.sh/install | sh
```

The installer puts the binary and its license files (`LICENSE`, `third-party-licenses.txt`) into `~/.affe` and adds that directory to the `PATH` of your shells.
If `affe` is already installed, `affe --update` updates it to the latest release.

**Prerequisites:**

* **OS:** Linux or macOS
* **Packages:**
  * `git` (for git integration features)
  * `xclip` (X11) or `wl-clipboard` (Wayland) (optional, for non-headless Linux systems to use the system clipboard)

The installer needs `curl` and `tar`.

**Run from source** (needs a [Rust toolchain](https://rustup.rs); the exact version is pinned in `rust-toolchain.toml` and installed by `rustup` automatically):

```sh
git clone https://github.com/Leistungsabfall/affe.git
cd affe
cargo build --release -p affe
```

(`./build.sh` does the same and copies the binary to `./affe`.)

To run all tests of the workspace (`--no-fail-fast` keeps going when a test binary fails, so every test runs and all failures are listed at the end):

```sh
cargo test --workspace --no-fail-fast
```

(or `./test.sh`, which runs this command)

Then, to start `affe`, run:

```sh
target/release/affe <file>
```

Command line options:

| Option          | Function                                                         |
|-----------------|------------------------------------------------------------------|
| `--print`       | Print the syntax highlighted file to the terminal and exit       |
| `--update`      | Update to the latest release                                     |
| `-v, --version` | Display the version and exit                                     |
| `--headless`    | Skip the check for the clipboard tools (Linux)                   |
| `-h, --help`    | Display the help and exit                                        |

To make `affe` available as a command when running from source, copy `target/release/affe` to a directory in your `PATH`
(the installer uses `~/.affe` and adds it to your shell profile files, e.g. `~/.profile` or `~/.zprofile`:
`export PATH="$PATH:$HOME/.affe"`). After a restart of your terminal you can start `affe` by simply running `affe`.

To use `affe` with `sudo`, create a symlink:

```sh
sudo ln -sf $HOME/.affe/affe /usr/local/bin/affe
```

To set `affe` as your default editor, run:

```sh
git config --global core.editor affe
```

and add the following line to your shell profile file (e.g. `~/.profile` or `~/.zprofile`):

```sh
export EDITOR="affe"
```

## Keyboard shortcuts

All keyboard shortcuts are designed with the intent to be intuitive.
So you may already know most of them from Notepad++ or your favorite IDE.

### Basic

| Key Combination | Function                                               |
|-----------------|--------------------------------------------------------|
| `Esc`           | Exit                                                   |
| `Ctrl+S`        | Save                                                   |
| `Ctrl+Z`        | Undo                                                   |
| `Ctrl+Y`        | Redo                                                   |
| `Ctrl+C`        | Copy (if nothing is selected the whole line is copied) |
| `Ctrl+V`        | Paste                                                  |
| `Ctrl+X`        | Cut  (if nothing is selected the whole line is cut)    |
| `Ctrl+A`        | Select all                                             |
| `Ctrl+F`        | Open Find toolbar                                      |
| `Ctrl+R`        | Open Replace toolbar                                   |

### Advanced

| Key Combination    | Function                            |
|--------------------|-------------------------------------|
| `Ctrl+Space`       | Open Auto-Completion                |
| `Ctrl+K`, `Ctrl+/` | Comment/Uncomment                   |
| `Tab/Shift+Tab`    | Indent/Un-indent selected lines     |
| `Ctrl+Left/Right`  | Jump to previous/next word          |
| `Ctrl+Up/Down`     | Move line(s) up/down                |
| `Shift+Arrow Key`  | Select text                         |
| `Home/End`         | Jump to start/end of line           |
| `Ctrl+Home/End`    | Jump to start/end of file           |
| `PageUp/PageDown`  | Scroll one page up/down             |
| `Ctrl+W`           | Select word under cursor            |
| `Ctrl+N`           | Jump to beginning of next line      |
| `Ctrl+T`           | Toggle upper/lower case             |
| `Ctrl+G`           | Reset file to version stored in git |
| `Ctrl+B`           | Toggle inline git blame view        |
| `F7`               | Open menu                           |
| `F12`              | Show readme document                |

## FAQ

* What does `affe` mean?
  * `affe` is an acronym for **A** **F**ull- **F**ledged **E**ditor.
     Also, `affe` means "monkey" in German. Monkeys are cool.

* How to pronounce `affe`?
  * IPA: `[ˈafə]` (`af` like in "Muffin", `fe` like in "feather")

* Why not use `vim`/`nano`/...?
  * Their keyboard shortcuts are hard to remember: [How do I exit Vim?](https://stackoverflow.com/questions/11828270/how-do-i-exit-vim)
    and many of those editors lack proper syntax highlighting.
    And no, I don't want to install plugins for those basic features.

* Why not use a graphical editor?
  * Using a graphical editor is unnecessary overhead for quickly editing system config files.
    Also, it sucks to use a graphical editor on a remote server.
    A terminal-based editor is much more responsive while saving bandwidth and power on the client system.

* Why yet another text editor?
  * `affe` aims to be very user-friendly while still being a terminal-based text editor.
    It is possible to control `affe` completely with the mouse, so you can start right away.
    And keyboard shortcuts are designed to be intuitive.

* Which programming languages are supported for syntax highlighting?
  * `affe` uses the syntax definitions of [bat](https://github.com/sharkdp/bat) (through [syntect](https://github.com/trishume/syntect) and the [two-face](https://github.com/CosmicHorrorDev/two-face) crate).
    That is about **200** languages and file formats (more than **600** file extensions), including many files without an extension such as `Dockerfile` or `Makefile`.
    The language is chosen by file name, extension and the first line of the file (shebang), not by guessing from the content.

* What are those blue lines right next to the scrollbar?
  * This is the git minimap. It indicates modified lines throughout the whole file. Pretty neat, huh?

* Why is `affe` not found when using `sudo affe`?
  * `sudo` does not inherit the user's `PATH` environment variable.
  Create a symlink: `sudo ln -s $(which affe) /usr/local/bin/affe`.

* Why are `Ctrl+Arrow Down` and `Ctrl+Arrow Up` not working?
  * This is a known issue on macOS. The `Ctrl+Arrow Down` and `Ctrl+Arrow Up` keybindings are reserved by the system for switching between spaces.
    You can change this in the system preferences: `System Preferences > Keyboard > Shortcuts > Mission Control`:
    Select the `Mission Control` and `Program Windows` options and uncheck them or change the keybindings to something else (e.g. `Ctrl+Shift+Arrow Down` and `Ctrl+Shift+Arrow Up`).

* Why is the `Ctrl+Space` auto-completion not working?
  * This is a known issue on macOS. The `Ctrl+Space` keybinding is reserved by the system for switching input sources.
    You can change this in the system preferences: `System Preferences > Keyboard > Shortcuts > Input Sources`:
    Select the `Select the previous input source` option and uncheck it or change the keybinding to something else (e.g. `Ctrl+Shift+Space`).

* The default blinking block cursor (`█`) feels wrong in an editor. Can it be changed to a line cursor (`|`)?
  * Yes, for most terminals this can be changed in the preferences.
    Look for a `Cursor Shape` option and change it accordingly.

* Why are all lines in my file marked as modified by git?
  * I bet your file uses `CRLF` line endings (Windows) instead of `LF` (everyone else). This confuses `affe`.

* Why are modified lines in my file not highlighted by git?
  * Is your file tracked by `git`? If yes, then your file probably uses an unsupported encoding.
    Check the output of this command: `file <yourfile>`.

* Why do I see weird `?` characters all over the place?
  * Enable `UTF-8` support by running the following command in the terminal: `export LC_ALL=C.UTF-8`

## Bonus

Congratulations! You have reached the end of this readme.

Here are two Easter eggs for you:

* Run `affe chess.py` to play a game of chess against the [sunfish](https://github.com/thomasahle/sunfish) engine.
* Run `affe <file>.paint` to open a simple painting application. (Paint files of the old Python version are imported if possible.)

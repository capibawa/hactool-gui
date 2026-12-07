# hactool-gui

A small desktop frontend for [hactool](https://github.com/SciresM/hactool), built with Rust and [gpui](https://www.gpui.rs/).

hactool is compiled into the app, so there's a single executable and nothing else to install.

![Screenshot](docs/screenshot.png)

## Download

Get the latest build for Windows, macOS or Linux from [Releases](https://github.com/capibawa/hactool-gui/releases).

Keys are not included. You need to dump your own from your Switch.

## Usage

1. Drop a file on the window, click the file area to browse, or paste a path with Ctrl+V.
2. Set your keyset. `~/.switch/prod.keys` is used if it exists.
3. Click **Info** or **Extract**.

The file type is detected from the extension. You can override it, along with a few hactool flags, under **Options**.

Some NCAs need a title key. If a ticket (`.tik`) sits next to the NCA, its key is filled in for you. You can also browse to a ticket or paste the key.

| Shortcut | Action |
| --- | --- |
| Ctrl+O | Open a file |
| Ctrl+V | Paste a file path |
| Ctrl+I | Info |
| Ctrl+E | Extract |
| Esc | Stop |
| Ctrl+L | Clear the log |

Use Cmd instead of Ctrl on macOS.

## Building

```sh
git clone --recursive https://github.com/capibawa/hactool-gui
cd hactool-gui
cargo build --release
```

If you cloned without `--recursive`, run `git submodule update --init` first.

You'll need a C compiler: MSVC on Windows, Xcode command line tools on macOS, gcc or clang on Linux. On Linux, gpui also needs a few system packages; see the list in [the CI workflow](.github/workflows/build.yml).

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

hactool is by SciresM and is licensed under ISC. It's included as a submodule in `vendor/hactool`, along with Mbed TLS (Apache-2.0). See [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).

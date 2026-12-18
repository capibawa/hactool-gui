# hactool-gui

A small desktop frontend for [hactool](https://github.com/SciresM/hactool), built with Rust and [gpui](https://www.gpui.rs/).

hactool is compiled into the app, so there's a single executable and nothing else to install. It follows your system's light or dark mode.

![Screenshot](docs/screenshot.png)

## Download

Get the latest build for Windows, macOS or Linux from [Releases](https://github.com/capibawa/hactool-gui/releases).

Keys are not included. You need to dump your own from your Switch.

The builds aren't signed, so your OS may warn you the first time:

- **Windows:** on the SmartScreen prompt, click **More info**, then **Run anyway**.
- **macOS:** run `xattr -d com.apple.quarantine hactool-gui` in the extracted folder.
- **Linux:** you need a GPU driver with Vulkan support.

## Usage

1. Drop a file on the window, click the file area to browse, or paste a path with Ctrl+V. You can also pass a file as the first argument, which lets you use the app with **Open with** on Windows and Linux.
2. Set your keyset. `~/.switch/prod.keys` is used if it exists. Your choice is remembered.
3. Click **Inspect** or **Extract**.

After **Inspect**, the summary shows the metadata, sections, and file sizes hactool reported. Click **Log** to see hactool's complete output. Formats without summary fields open directly in the log. Click a summary value to copy it, or a log line to select it for **Copy line**.

Extract writes to `<name>_out` next to the input file. You can change the output folder before extracting. If it already contains files, choose **Extract to `<name>_out_2`** for a numbered folder or **Extract here anyway** to reuse it. After a stopped or failed extraction, **Open partial output** lets you inspect what was written.

The file type is detected from the extension, the file name (`package1`, `package2`, `BOOT0`) or the file's header. You can override it, along with a few hactool flags, under **Options**.

Some NCAs need a title key. If a ticket (`.tik`) sits next to the NCA, its key is filled in for you. You can also browse to a ticket or paste the key.

| Shortcut | Action |
| --- | --- |
| Ctrl+O | Open a file |
| Ctrl+V | Paste a file path |
| Ctrl+I | Inspect |
| Ctrl+E or Ctrl+Enter | Extract |
| Esc | Stop (press twice during an extraction); in a text field, leave it |
| Ctrl+F | Filter the file list |
| Ctrl+L | Clear the results |
| Ctrl+C | Copy the selected log line |
| Page Up / Page Down, Home / End | Scroll the results |
| Tab / Shift+Tab | Next / previous field |

Use Cmd instead of Ctrl on macOS.

## Building

```sh
git clone --recursive https://github.com/capibawa/hactool-gui
cd hactool-gui
cargo build --release
```

If you cloned without `--recursive`, run `git submodule update --init` first.

The release archives use `cargo build --profile dist` instead, which links a smaller binary but takes a few minutes longer.

You'll need a C compiler: MSVC on Windows, Xcode command line tools on macOS, gcc or clang on Linux. On Linux, gpui also needs a few system packages; see the list in [the CI workflow](.github/workflows/build.yml).

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

hactool is by SciresM and is licensed under ISC. It's included as a submodule in `vendor/hactool`, along with Mbed TLS (Apache-2.0). See [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES).

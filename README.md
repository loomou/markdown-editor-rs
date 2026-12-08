# Markdown Editor RS

English | [简体中文](README.zh-CN.md)

A native desktop Markdown editor built with Rust and GPUI: you edit the rendered document directly, and the Markdown source appears when you enter an editing state.

> [!NOTE]
> This is an experimental project. It has only been verified on Windows so far; macOS and Linux have adaptations and CI builds but have not been verified on real machines. Do not rely on it for important files.

## Features

- **Native app** — built with Rust and GPUI, no browser or Electron runtime
- **WYSIWYG editing** — edit the rendered document directly; the Markdown source appears when you enter an editing state
- **Reading mode** — a session-level toggle that makes the document read-only, hides the caret, and hands the arrow keys over to scrolling
- **Designed for long documents** — incremental, viewport-driven layout: only the visible region is measured and composed precisely

Standard Markdown content — tables, footnotes, task lists, GitHub-style alerts, YAML front matter, syntax-highlighted code (14 languages), Mermaid diagrams, LaTeX math, and images — is supported in the same document.

## Performance

Measured on Windows 11 with a Ryzen 7 4800U, 16 GB RAM, and a 60 Hz display.
These results use generated mixed Markdown documents and commit `203488a`,
built with `--release --features bench-support`. Timings are
**p50 / p95 (median / 95th percentile)**.

| Document size | Startup (ms) | Character input response (ms) | Scroll frame interval (ms) |
| --- | --- | --- | --- |
| 2.09 MiB | 368 / 396 | 13.1 / 20.5 | 16.70 / 18.18 |
| 10.52 MiB | 513 / 529 | 18.6 / 20.8 | 16.68 / 18.29 |
| 21.00 MiB | 899 / 930 | 17.9 / 20.9 | 16.69 / 18.20 |

Startup uses a fresh process with the OS file cache left intact. Character input
response runs from operation dispatch until both dispatch and the target frame's
`present` call complete, including frame waits. Each document has 12 measured
starts, 75 character inputs, and three measured scroll runs.

Startup peak private memory was approximately **134 / 350 / 607 MiB** for these
three document sizes (p95 across three separate memory runs each).

## Get the app

### From source (recommended)

Requires Rust 1.98 or newer:

```sh
cargo build --release --locked
```

The binary is produced at `target/release/markdown-editor-rs`
(`markdown-editor-rs.exe` on Windows).

### From a release

Prebuilt binaries are published on the [releases page](https://github.com/loomou/markdown-editor-rs/releases) for Windows x64, macOS (Apple Silicon and Intel), and Linux x64.

- **Windows** — unzip and run `markdown-editor-rs.exe`; it is statically linked and needs no
  extra runtime
- **macOS** — unzip and move `Markdown Editor RS.app` to `Applications`; the bundle is
  unsigned, so open it via right-click → Open on first launch
- **Linux** — extract the tarball; windowing and font libraries (wayland, xkbcommon, x11, fontconfig, …) must be present on the system

## Platform status

| Platform | Status |
| --- | --- |
| Windows | Verified on real machines |
| macOS | Adaptations and CI builds only, not verified |
| Linux | Adaptations and CI builds only, not verified |

## Current limitations

- Saving preserves source forms where possible but normalizes line endings and some structures; byte-for-byte preservation is not guaranteed
- Autosave is off by default; unsaved edits have a separate recovery draft that does not replace deliberate saves
- Remote images are off by default; when enabled, public-address, size, and request limits still apply
- HTML source can be retained, but the editor is not a browser and does not execute page scripts
- Diagrams and math use the pinned rendering libraries; full Mermaid or LaTeX syntax coverage is not assumed

## License

MIT

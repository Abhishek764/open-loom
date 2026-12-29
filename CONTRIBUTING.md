# Contributing to Open Loom

Bug reports, ideas and code are all welcome. For anything larger than a small fix, please open an
issue first so we can agree on the approach before you spend time on it.

## Set up

You need Windows 10 version 2004 or later and stable [Rust](https://rustup.rs). Either Windows
toolchain works: MSVC (needs the Visual Studio C++ build tools) or `x86_64-pc-windows-gnu`.

```sh
git clone https://github.com/Abhishek764/open-loom
cd open-loom
cargo run --release -p open-loom
```

The first build takes several minutes.

## Where things are

| Path | What it does |
|---|---|
| `app` | The window: start screen, recording bar, camera bubble, editor, export, and the MCP server (`mcp.rs`, `assist.rs`) |
| `crates/core` | Projects and the motion engine (zoom, cursor). No Windows code |
| `crates/capture` | Records the screen, sound and camera on one clock |
| `crates/media` | Reads and writes video through Media Foundation, mixes sound |
| `crates/compositor` | Draws finished frames on the GPU, for both preview and export |
| `crates/music` | Composes background music |
| `crates/matte` | Finds the person in webcam pictures |

The plan is in [docs/ROADMAP.md](docs/ROADMAP.md).

## Before you open a pull request

Run the same checks as CI, from Git Bash:

```sh
sh scripts/check.sh
```

Some tests need a desktop, speakers or a camera and are skipped by default:

```sh
cargo test --workspace -- --include-ignored
```

These check the whole app:

| Command | Checks |
|---|---|
| `open-loom --selftest-export` | Export speed and output |
| `open-loom --selftest-record [--camera] [--120]` | Records 3 seconds, checks the frame rate, deletes the recording |
| `open-loom --record 3 [--camera]` | Records 3 seconds through the real screens and keeps the project |
| `open-loom --open-sample --play` | How smoothly the preview plays |

Please also:

- Add a test that fails without your change, where that is possible.
- Keep code, assets and text your own, or under a licence that allows use here. Do not copy from other products.
- New dependencies need a licence listed in `about.toml`.

Contributions are made under the [MIT License](LICENSE).

## Releasing

1. Set the version in `Cargo.toml` and add a section to `CHANGELOG.md`.
2. Push a matching tag, such as `v0.2.0`. The release workflow builds a draft release.
3. Install the draft's `Setup.exe`, try a recording, then publish the draft.

# Open Loom

Open-source screen recorder for Windows. Record your screen, camera and voice, then
polish the video with automatic zoom, smooth cursor motion, backgrounds and captions.

> Status: early development. See [docs/ROADMAP.md](docs/ROADMAP.md).

## Features (planned for 1.0)

- High frame-rate capture (up to 120 fps) using Windows.Graphics.Capture and hardware encoding
- Camera bubble, microphone and system audio on separate tracks
- Teleprompter that you can see but the recording cannot
- Drawing on screen while recording
- Editor: auto-zoom on clicks, cursor smoothing, camera layouts, backgrounds, captions, blur, speed
- Export to MP4, WebM and GIF up to 4K60

## Build

Requires Rust (stable) on Windows 10 2004 or later.

```sh
cargo run -p open-loom --release
cargo test --workspace
```

## License

MIT. See [LICENSE](LICENSE).

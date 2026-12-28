# Open Loom

Open-source screen recorder for Windows. Record your screen, camera and voice, then
polish the video with automatic zoom, smooth cursor motion, backgrounds and captions.

> Status: early development. See [docs/ROADMAP.md](docs/ROADMAP.md).

## Features

- Screen, area or window recording at up to 120 fps through Windows.Graphics.Capture and the hardware encoder
- Webcam as its own track, or on its own: a round live bubble while recording, hidden from the screen video
- Replace what is behind you after recording: blur, colours, your own picture, or cut yourself out.
  It runs on your PC; no picture leaves it
- Microphone and system sound on separate tracks
- Editor drawn on the GPU: auto-zoom on clicks, cursor smoothing, motion blur, click effects, backgrounds
- Export to MP4 up to 4K and 120 fps, or GIF

A video can only show what the screen showed: a 60 Hz display gives 60 different pictures per second.
At 120 fps the zoom, pan and cursor still move on every frame.

Planned: teleprompter, drawing while recording, captions, cuts, speed changes, blur, WebM.

## Build

Requires Rust (stable) on Windows 10 2004 or later.

```sh
cargo run -p open-loom --release
cargo test --workspace
```

## License

MIT. See [LICENSE](LICENSE). The person detection model is Google's MediaPipe Selfie Segmentation,
under the Apache License 2.0; see [crates/matte/model](crates/matte/model/README.md).

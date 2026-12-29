# Open Loom: working memory

Where the work stands and what comes next. Update this file whenever work stops.

Last updated: 2026-12-29.

## Ground rules

- App name: Open Loom. Licence: MIT. Repo: `Abhishek764/open-loom` (public).
- Commit after every change, and only once `sh scripts/check.sh` passes (fmt, clippy `-D warnings`, tests).
- Test-first at the agreed seams: motion engine, project store, capture self-test, export output.
- No constants, assets or text taken from other products.

## Local setup notes

- Without an MSVC linker, use the `stable-x86_64-pc-windows-gnu` toolchain. CI uses MSVC.
- Tests that need a desktop, speakers or a camera are `#[ignore]`d. Run them locally with `-- --ignored`.
- Checks: `sh scripts/check.sh`. App checks: `--selftest-export [--open <project>]`, `--open <project> --play` (preview smoothness), `--selftest-record [--camera] [--120] [--keep]`.
- Projects live in `%LOCALAPPDATA%\Open Loom\Projects` (Controlled Folder Access blocks unsigned apps from Videos). Override with `OPENLOOM_PROJECTS`.

- `--selftest-record` needs something moving on screen: an idle screen ends the file early and the frame count then looks too low.

## Done

- Workspace: `app`, `crates/core`, `crates/capture`, `crates/media`, `crates/compositor`, `crates/matte`, `crates/music`.
- `crates/compositor`: one wgpu shader draws the preview and the export. `app/src/pictures.rs` decodes ahead on its own thread.
- `crates/matte`: MediaPipe selfie segmentation through `tract` (CPU) finds the person for camera backgrounds.
- `crates/media` writes MP4 straight through a Media Foundation sink writer, which waits when the encoder is behind.
- Motion engine (springs by response time and damping), project store, auto zooms.
- Screen recording through Windows.Graphics.Capture to hardware H.264 MP4 at 30/60/120 fps, with pause (segments) and area crop.
- Microphone and system sound (WASAPI loopback) recorded on the same clock as the screen.
- Editor decodes MP4 clips through Media Foundation.
- Export: MP4 through the hardware encoder with mixed AAC sound, and GIF. No ffmpeg.
- Webcam: `openloom_media::camera` reads cameras; `openloom_capture::camera::CameraFeed` keeps a live preview and records `camera.mp4` on the shared clock.
- Camera: picker, live bubble (`app/src/bubble.rs`), camera-only recording, layouts, shapes, mirror, backgrounds, dragging in the preview.
- Motion track at 120 steps per second with interpolation; motion blur; export up to 120 fps.
- Sound in the preview (`openloom_capture::playback`), volume and mute per track.
- Icon drawn from `assets/icon.svg`; `assets/icon-small.svg` is the cut for 40 px and below.
- Icon, Windows resources, Velopack installer, CI and release workflows.
- Look: `app/src/glass.wgsl` draws the woven backdrop and the glass panels; colours are in `app/src/theme.rs` (ink, bone, coral, amber). No purple.
- MCP server: `--mcp` runs `app/src/mcp.rs` (protocol) with the tools in `app/src/assist.rs`.
- `Project::cuts` are skipped by the export and the preview; `Project::music` runs on the finished video's clock and ducks under speech (`Soundtrack` in `crates/media/src/mix.rs`).
- Releases: a tag makes a draft with installer, portable zip and licence notices; see `CONTRIBUTING.md`.

## Next

1. **Teleprompter:** a floating window hidden from capture, with script, scroll speed, font size, mirroring and hotkeys.
2. **Recording extras:** drawing on screen while recording, restarting a take, a tray icon, real global hotkeys.
3. **Live camera background:** show the chosen background in the bubble while recording, not only in the editor.
4. **Studio editor:** timeline cuts, speed, layouts that change over time, text, blur, captions (Whisper), undo.
5. **Library, sharing and polish**, then the next release tag.

The roadmap is in `docs/ROADMAP.md`.

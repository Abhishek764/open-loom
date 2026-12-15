# Open Loom: working memory

Where the work stands and what comes next. Update this file whenever work stops.

Last updated: 2026-12-15.

## Ground rules

- App name: Open Loom. Licence: MIT. Repo: `Abhishek764/open-loom` (private).
- Commit after every change, and only once `sh scripts/check.sh` passes (fmt, clippy `-D warnings`, tests).
- Test-first at the agreed seams: motion engine, project store, capture self-test, export output.
- No FocuSee-derived constants, assets or text.

## Local setup notes

- This PC has no MSVC linker: the repo folder uses the `stable-x86_64-pc-windows-gnu` override. CI uses MSVC.
- Tests that need a desktop, speakers or a camera are `#[ignore]`d. Run them locally with `-- --ignored`.
- Projects live in `%LOCALAPPDATA%\Open Loom\Projects` (Controlled Folder Access blocks unsigned apps from Videos). Override with `OPENLOOM_PROJECTS`.
- Old test files in `C:\Users\abhis\Videos\Open Loom` must be deleted by hand.

## Done

- Workspace: `app`, `crates/core`, `crates/capture`, `crates/media`.
- Motion engine (springs by response time and damping), project store, auto zooms.
- Screen recording through Windows.Graphics.Capture to hardware H.264 MP4 at 30/60/120 fps, with pause (segments) and area crop.
- Microphone and system sound (WASAPI loopback) recorded on the same clock as the screen.
- Editor decodes MP4 clips through Media Foundation.
- Export: MP4 through the hardware encoder with mixed AAC sound, and GIF. No ffmpeg.
- Webcam: `openloom_media::camera` reads cameras; `openloom_capture::camera::CameraFeed` keeps a live preview and records `camera.mp4` on the shared clock.
- Icon, Windows resources, Velopack auto-update, CI and release workflows.
- Release `v0.1.0-alpha.1` was published by the release workflow.

## Next

1. **Camera in the project:** a `camera: Option<VideoClip>` track plus layout settings (corner, size, shape, shadow, mirror).
2. **Camera on the home screen:** a camera picker, and recording the camera alongside the screen in `Recorder`.
3. **Camera bubble:** a live bubble window while recording, hidden from capture (`WDA_EXCLUDEFROMCAPTURE`), that can be dragged and resized.
4. **Camera in render and export:** draw the camera over the screen in the preview and in the exported file.
5. **Teleprompter:** a floating window hidden from capture, with script, scroll speed, font size, mirroring and hotkeys.
6. **Recording extras:** drawing on screen while recording, restarting a take, a tray icon, real global hotkeys.
7. **Editor sound:** audio playback in the preview, and gain and mute controls for each track.
8. **Creative UI redesign** built around the new identity (violet `#7B6BFF`, teal `#00C9AE`, coral `#FF4D5E`).
9. **Studio editor:** wgpu compositor, timeline cuts, speed, layouts, text, blur, captions (Whisper), undo.
10. **Library, sharing and polish**, then the next release tag.

The full plan is in `d:\rev\PLAN.md`. The public roadmap is in `docs/ROADMAP.md`.

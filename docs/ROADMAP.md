# Roadmap

Open Loom is one app with two ways to work, both on the same recording engine:

- **Quick:** one click records screen, camera bubble and microphone. Stop, then get a file or link.
- **Studio:** record each source on its own track, then edit: auto-zoom, smooth cursor, backgrounds,
  camera layouts, captions, and export up to 4K60.

Windows comes first. The OS layer sits behind traits so a macOS port can follow.

## Architecture

```
UI (egui)  ── recorder bar · camera bubble · teleprompter · draw overlay · editor
   │
Recording engine
   screen  (Windows.Graphics.Capture → hardware H.264/HEVC) ─┐
   camera  (Media Foundation)                                ├─► one file per track
   mic + system audio (WASAPI)                               │   + events.jsonl
   mouse/keyboard (low-level hooks)                          ┘   on one clock
   │
Compositor  ── background → screen (zoom/pan) → cursor + click effects → camera
               → text / blur / annotations → captions (same code for preview and export)
   │
Export (hardware encode: MP4, WebM, GIF) ─► file  │  upload ─► share server (optional)
```

## Phases

| Phase | Delivers | Done when |
|---|---|---|
| 0 Foundation | Workspace, CI, installer pipeline | CI builds a `Setup.exe` that installs and uninstalls cleanly |
| 1 Capture engine | Windows.Graphics.Capture, hardware encoding, 24–120 fps, any monitor, native resolution, streamed to disk | 10 min of 1440p60 averages ≥ 59.5 fps, < 1 % dropped, flat memory |
| 2 Camera + audio | Camera track and bubble, mic and system audio, level meters, A/V sync | Audio/video offset < 40 ms after 30 min |
| 3 Recording UX | Teleprompter hidden from capture, on-screen drawing, restart take, tray, global hotkeys | Teleprompter and recorder bar are never in the recorded file |
| 4 Studio editor | GPU compositor, multi-track timeline, cuts, speed, camera layouts, text, blur, 3D zoom, captions (local Whisper), undo | 5 min 4K60 exports at ≥ 2× realtime |
| 5 Library + sharing | Search, self-hosted share server (links, comments, transcript) | Link ready within 5 s of stopping |
| 6 Polish | Brand kits, templates, AI titles/chapters, music, macOS | — |

## Releases

| Version | After phase | Channel |
|---|---|---|
| 0.1 alpha, 0.2 | 1, 2 and the GPU part of 4 | GitHub Releases |
| 0.5 beta | 3 | Signed installer with auto-update, winget |
| 1.0 | 5 | winget, Microsoft Store, website |

Installer and updates use [Velopack](https://velopack.io). Builds are signed in CI. FFmpeg, when bundled,
is an LGPL build; hardware encoders are used instead of GPL x264.

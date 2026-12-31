# Changelog

Versions follow [Semantic Versioning](https://semver.org). Before 1.0, minor versions may change
how projects are saved.

## Unreleased

### Security

- Open Loom now refuses to open a recording that names files outside its own folder. Such a recording, made by
  someone else, could overwrite another file when it was exported, or make Windows connect to another computer.
- The name of an exported video can no longer lead to another folder. Characters that Windows does not allow become `-`.

## 0.3.0

### Added

- An MCP server (`open-loom.exe --mcp`), so an AI assistant can edit and export recordings.
- Background music composed on your PC, in four moods. It gets quieter while you speak.
- Idle time can be cut from the finished video. The timeline shows the cuts, and "Undo cuts" removes them.

### Changed

- New look: glass panels over a woven backdrop, with coral for recording and amber for zooms.
- A new icon.
- The Ocean, Dusk and Mint backgrounds have new colours, and Clay replaces Violet. Older recordings that use them change too.

### Known limits

- The live bubble shows your real room. The new background appears in the editor and the export.
- The installer is not code signed, so Windows SmartScreen shows a warning.

## 0.2.0

### Added

- Record your webcam as its own track, with a round live bubble that stays out of the screen video, or record only the webcam.
- Change what is behind you after recording: blur it, use a colour or your own picture, or cut yourself out.
- Camera layouts, shapes, size, shadow and mirroring. Drag the camera in the preview to move it.
- Export at up to 120 fps, with cursor and zoom moving on every frame.
- Motion blur on zooms and pans.
- Sound in the preview, with volume and mute for each track.
- A new icon.

### Changed

- The preview and the export are drawn on the GPU by the same shader.
- Video is decoded about three times faster.

### Fixed

- Long recordings no longer fill up memory when the encoder falls behind.
- Two recordings started in the same second no longer share a folder.
- The app no longer sometimes crashes while closing on Intel graphics.
- The recording options no longer run off the window with long microphone names.

### Known limits

- The live bubble shows your real room. The new background appears in the editor and the export.
- The installer is not code signed, so Windows SmartScreen shows a warning.

## 0.1.0-alpha.1

First test release: screen, area and window recording with microphone and system sound, automatic
zoom, cursor smoothing, backgrounds, and export to MP4 and GIF.

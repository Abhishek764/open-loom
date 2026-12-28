<p align="center"><img src="assets/icon-256.png" width="96" alt=""></p>
<h1 align="center">Open Loom</h1>
<p align="center">Free, open-source screen recorder for Windows. Record your screen, camera and voice,<br>
then polish the video with automatic zoom, smooth cursor motion and new backgrounds.</p>
<p align="center">
<a href="https://github.com/Abhishek764/open-loom/releases/latest"><b>Download for Windows</b></a> ·
<a href="CHANGELOG.md">What's new</a> ·
<a href="docs/ROADMAP.md">Roadmap</a> ·
<a href="CONTRIBUTING.md">Contribute</a>
</p>

![The editor with a person cut out in front of the recording](docs/images/camera.png)

## What it does

- **Records** the full screen, an area, a window or only your camera, at up to 120 fps.
- **Keeps you in the picture:** a round camera bubble that you can see and the screen video cannot.
- **Changes your background** after recording: blur, colours, your own picture, or no background at all.
- **Zooms by itself** to where you click, and smooths the cursor.
- **Styles the video** with backgrounds, shadows, click effects and motion blur.
- **Exports** MP4 up to 4K and 120 fps, or GIF.
- **Stays private:** no account, no watermark, no telemetry. The app makes no network connections, and finding the person in your camera picture happens on your PC.

![The start screen](docs/images/home.png)

## Install

You need Windows 10 version 2004 or later, 64-bit.

1. Download `OpenLoom-win-Setup.exe` from the [latest release](https://github.com/Abhishek764/open-loom/releases/latest) and run it. `OpenLoom-win-Portable.zip` works without installing.
2. The app is not code signed yet, so Windows may show "Windows protected your PC". If you downloaded it from the link above, choose **More info**, then **Run anyway**.

## Use

1. Choose what to record. Turn on the camera and microphone if you want them.
2. Press **REC**. Ctrl+Alt+P pauses, Ctrl+Alt+S finishes.
3. Adjust the look in the editor and press **Export**.

Double-click the camera bubble to change its size; drag it to move it. Its place carries over to the video.

## Good to know

- Open Loom is young. Try a short recording before an important one, and please [report problems](https://github.com/Abhishek764/open-loom/issues).
- A video can only show what the screen showed: a 60 Hz display gives 60 different pictures per second. At 120 fps the zoom and cursor still move on every frame.
- The live bubble shows your real room. The new background appears in the editor and the export.
- Recordings are kept in `%LOCALAPPDATA%\Open Loom\Projects`.

Still to come: teleprompter, drawing while recording, captions, cuts and speed changes. See the [roadmap](docs/ROADMAP.md).

## Build it yourself

With stable [Rust](https://rustup.rs):

```sh
cargo run --release -p open-loom
```

[CONTRIBUTING.md](CONTRIBUTING.md) explains the code and the checks.

## License

[MIT](LICENSE). The person detection model is Google's MediaPipe Selfie Segmentation, under the
Apache License 2.0; see [crates/matte/model](crates/matte/model/README.md). Installers include the
licences of all libraries used. The person in the picture above is astronaut Eileen Collins (NASA, public domain).

Open Loom is an independent project. It is not connected to Loom or Atlassian.

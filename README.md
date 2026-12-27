<div align="center">

<img src="docs/screenshots/icon.png" width="96" alt="PerfectPix icon">

# PerfectPix

**Screenshots, screen recordings and quick edits for Windows, in one small file.**
In the spirit of ShareX, without uploads, accounts or online services.

[![Latest release](https://img.shields.io/github/v/release/LunoviaVR/PerfectPix?label=download&color=ffcf3f)](https://github.com/LunoviaVR/PerfectPix/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/LunoviaVR/PerfectPix/total?color=ffcf3f)](https://github.com/LunoviaVR/PerfectPix/releases)
[![Tests](https://img.shields.io/github/actions/workflow/status/LunoviaVR/PerfectPix/tests.yml?branch=main&label=tests)](https://github.com/LunoviaVR/PerfectPix/actions/workflows/tests.yml)
![Windows 10 and 11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-informational)
[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)

[Download](https://github.com/LunoviaVR/PerfectPix/releases/latest) · [Features](#features) · [Hotkeys](#hotkeys) · [Privacy](#privacy) · [Build from source](#build-from-source) · [Changelog](CHANGELOG.md)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/capture-light.png">
  <img src="docs/screenshots/capture-dark.png" width="860" alt="The main window of PerfectPix, with a button for every kind of capture">
</picture>

</div>

## What it is

PerfectPix waits in the notification area until you press a hotkey. Then it takes the picture, copies it, saves it and gets out of the way.

It is written in Rust with no crates and no frameworks. The interface, the renderer, the image formats and the QR codes are all in this repository, and the rest comes from Windows itself. The whole program is a single file of less than 2 MB.

## Download

1. Get **PerfectPix.exe** from the [latest release](https://github.com/LunoviaVR/PerfectPix/releases/latest).
2. Put it in a folder where it can stay, such as `C:\Users\You\Apps`, and start it. There is nothing to install.

The program is not signed with a paid certificate, so Windows may say that it protected your PC. If it does, choose **More info**, then **Run anyway**.

PerfectPix is made and tested on Windows 11. It should also work on Windows 10 version 2004 or later.

## Features

### Select anything

Drag over an area, or click a window. The magnifier shows single pixels and their color. Hold Shift for a square, or Space to move the selection.

<div align="center">
<img src="docs/screenshots/region.gif" width="860" alt="Dragging over a chart to capture it, followed by a notification that it was saved and copied">
</div>

You can also capture the active window, one monitor, all monitors, or the last region again, with a delay if you need time to open a menu.

### Mark it up

Arrows, boxes, lines, pens, text, numbered steps, blur, pixelation and cropping, with undo for everything. The tools float over the picture.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/editor-light.png">
  <img src="docs/screenshots/editor-dark.png" width="860" alt="The editor with an arrow, a box, a highlight, numbered steps and pixelated addresses">
</picture>
</div>

### Make it presentable

Adjust brightness, contrast, saturation and sharpness, resize, turn or mirror. Then add space around the picture, rounded corners, a shadow and a background.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/effects-light.png">
  <img src="docs/screenshots/effects-dark.png" width="860" alt="A picture of code with rounded corners and a shadow on a colored background">
</picture>
</div>

### Find it again

The history keeps your last 2,000 captures and recordings, ready to copy, pin, edit or show in their folder.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/history-light.png">
  <img src="docs/screenshots/history-dark.png" width="860" alt="The history with previews of nine captures">
</picture>
</div>

### And the rest

| | |
| --- | --- |
| **Screen recording** | Any area, to MP4 (H.264) or GIF |
| **Scrolling capture** | Scrolls to the end of a page or list and joins the pieces into one picture |
| **Copy text** | Reads text from the screen or from an old capture, with the recognizer built into Windows |
| **QR codes** | Reads one from the screen, or makes one from text |
| **Ruler** | Point at a gap to see its size, or drag to measure a distance and its angle |
| **Color picker** | Copies the color of any pixel |
| **Pins** | Keeps a capture on top of other windows, to zoom, move or fade |

<table>
<tr>
<td width="50%"><img src="docs/screenshots/ruler.png" alt="Measuring a bar in a chart with the ruler"></td>
<td width="50%">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/qr-light.png">
  <img src="docs/screenshots/qr-dark.png" alt="Making a QR code from a web address">
</picture>
</td>
</tr>
<tr>
<td width="50%">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hotkeys-light.png">
  <img src="docs/screenshots/hotkeys-dark.png" alt="Changing the hotkeys in Settings">
</picture>
</td>
<td width="50%">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/settings-light.png">
  <img src="docs/screenshots/settings-dark.png" alt="The switch for automatic updates in Settings">
</picture>
</td>
</tr>
</table>

### Glass, everywhere

Windows, notifications and menus are frosted glass with squircle corners. The look follows your Windows theme, or your choice of dark or light. With transparency or animation effects turned off in Windows, PerfectPix does without them too.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/panels-light.png">
  <img src="docs/screenshots/panels-dark.png" width="860" alt="Notifications for a capture, a QR code and a color, and the bar shown while recording">
</picture>
</div>

<sub>The pictures on this page are drawn by PerfectPix's own renderer and show made-up content.</sub>

## Hotkeys

| Keys | Action |
| --- | --- |
| <kbd>Ctrl</kbd> + <kbd>Print Screen</kbd> | Select a region, or click a window |
| <kbd>Alt</kbd> + <kbd>Print Screen</kbd> | Active window |
| <kbd>Print Screen</kbd> | All monitors |
| <kbd>Shift</kbd> + <kbd>Print Screen</kbd> | Start or stop recording |

Change these, or add hotkeys for everything else, under **Settings > Hotkeys**. Print Screen, Insert, Pause, Scroll Lock and the F keys work on their own; other keys need Ctrl, Alt or Win with them. If another program already uses a hotkey, PerfectPix says so there.

<details>
<summary>Keys while selecting, editing and pinning</summary>

- **Selecting:** Shift makes a square, Space moves the selection, the arrow keys move the pointer by a pixel, and Esc or a right click cancels.
- **Editor:** each tool has a letter, shown in its tooltip, and F opens the effects. Ctrl + wheel zooms, and dragging with the middle button pans. Ctrl + Z, Y, C and S undo, redo, copy and save. Shift keeps lines straight and boxes square.
- **Pinned pictures:** drag to move, use the wheel to zoom, Ctrl + wheel to fade, and double-click to close.

</details>

<details>
<summary>Command line</summary>

```text
PerfectPix.exe --capture region | window | monitor | all | last | color
PerfectPix.exe --capture record | scroll | text | code | ruler
PerfectPix.exe --background      start without a window
PerfectPix.exe --quit            stop the running copy
PerfectPix.exe --data <folder>   use another settings folder (each folder runs its own copy)
```

</details>

## Updates

PerfectPix looks at the [releases of this repository](https://github.com/LunoviaVR/PerfectPix/releases) a minute after it starts and every four hours after that. When there is a new version, it downloads it, checks that it runs, and puts it in place of the old one. The new version then takes over while you look at it: the window and your pins stay where they are. It waits until no picture is being edited or recorded.

To turn this off or to look right away, open **Settings > Updates**.

## Privacy

- Your captures, history and settings stay on your computer. There is no account and no tracking.
- The only connection PerfectPix makes by itself is to GitHub, for updates. The request says which version you have and nothing else about you. As with any website, GitHub sees your IP address.
- Captures go to the folder you choose. Settings, history and previews are in `%APPDATA%\PerfectPix`.
- Text recognition runs on your computer.

## Known limits

- Recordings have no sound.
- HDR monitors are supported, but this has not been tried on a real one yet.
- Text recognition covers the languages installed in Windows, and can miss small punctuation.
- PerfectPix opens PNG, JPEG and BMP files, but not progressive JPEG or interlaced PNG.
- Screen readers cannot read the interface yet.

## Build from source

You need [Rust](https://rustup.rs) with the MSVC toolchain. Nothing else is downloaded.

```powershell
git clone https://github.com/LunoviaVR/PerfectPix.git
cd PerfectPix
cargo build --release
```

The program is then at `target\release\perfectpix.exe`. For a tour of the code and the tests, see [docs/development.md](docs/development.md).

Found a bug? [Open an issue](https://github.com/LunoviaVR/PerfectPix/issues). Pull requests are welcome too, as long as they add no dependencies and `cargo test` passes.

## License

PerfectPix is source-available under the [MIT + NO CLAUDE License, version 1.0](LICENSE) (MITNC-1.0). In short: everyone may use, change, share and sell it under terms like those of the MIT license, except Anthropic, which gets no rights to it. Copies must keep the license text. The [LICENSE](LICENSE) file is what counts.

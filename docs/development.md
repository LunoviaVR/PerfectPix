# Development

PerfectPix has no dependencies: `[dependencies]` in `Cargo.toml` is empty and stays that way. Whatever it needs is either in this repository or part of Windows.

## Map

| Path | Contents |
| --- | --- |
| `src/win32.rs` | The Windows functions and types in use, declared by hand, with sizes checked at compile time |
| `src/window.rs`, `capture.rs`, `text.rs`, `sys.rs` | Windows, screen capture, text, clipboard and file dialogs |
| `src/gfx/` | Bitmaps, anti-aliased shapes, squircles, glass and icons |
| `src/codec/` | Deflate, PNG, JPEG, BMP and GIF |
| `src/qr/` | Making and reading QR codes |
| `src/com.rs`, `mp4.rs`, `ocr.rs`, `hdr.rs` | Calls into the parts of Windows that encode video, read text and hand out frames from the graphics card |
| `src/stitch.rs` | Joining the pieces of a scrolling capture |
| `src/update.rs` | Finding, checking and installing new versions |
| `src/ui/` | Widgets, themes and text editing |
| `src/app/` | The app: controller, main window, selection overlay, editor, recording, pins and popups |
| `src/attack.rs`, `src/app/attack.rs` | Tests that feed random and hostile input to everything |
| `src/app/readme.rs` | Draws the pictures in the README |
| `build.rs`, `.cargo/config.toml` | The icon, the Windows resources and the protections built into the program |

Views never act directly. They queue a `Command` (see `src/app/mod.rs`), and the hidden controller window runs it.

## Tests

```powershell
cargo test
cargo clippy --all-targets
```

Some checks take longer or write files, so they only run by name:

| Command | What it does |
| --- | --- |
| `cargo test draw_all -- --ignored` | Draws every screen to `target\screens`, to look over a visual change |
| `cargo test draw_for_readme -- --ignored` | Draws the pictures in `docs\screenshots` again |
| `cargo test --release frame_times -- --ignored --nocapture` | Measures how long the busiest windows take to redraw |
| `cargo test --release windows_are_smooth -- --ignored --nocapture` | Moves a fast mouse over real, invisible windows and counts the pictures that reach the screen |
| `cargo test a_real_program -- --ignored` | Installs the program that `PERFECTPIX_PROGRAM` names as an update, from a server on this computer |

To run the attacks for longer, with new random input each time, set the seconds for each one first:

```powershell
$env:PERFECTPIX_ATTACK = 60; cargo test --release attack -- --nocapture
```

A failure names its round. Set `PERFECTPIX_ROUND` to that number to repeat it. The attacks also fail when a round takes too long; on a slow machine, setting `PERFECTPIX_PATIENCE` to 4 allows four times as long.

An ordinary test also checks that text keeps a contrast of at least 4.5:1 on every surface, whatever is behind it.

## Limits that keep it quick

- Pictures of more than 300 million pixels are not opened, and the editor does not enlarge one past 100 million.
- The editor remembers up to 200 steps to undo, fewer for very large pictures.
- The history lists the last 2,000 captures. Older files stay where they are.
- At most six screenshots are saved at the same time. The next one waits for up to two seconds, and after that PerfectPix says that it is still saving.
- Only ordinary web addresses in a QR code can be opened from the notification. Other text, and addresses made to look like a different site, are only copied.

If something goes wrong inside the program, the details go to `crash.txt` in the settings folder. PerfectPix then drops what it was doing and keeps running. A window that keeps failing is closed.

## Updates

`https://github.com/LunoviaVR/PerfectPix/releases/latest` redirects to the newest release, whose address ends in its version. If that is higher than the running version, PerfectPix downloads `PerfectPix.exe` from the same release. Nothing else has to be published or kept up to date.

- Only `https` addresses on `github.com` and `githubusercontent.com` are followed.
- The download must arrive whole, be a 64-bit Windows program, and start with `--verify <version>`, to which it answers whether it is that version.
- Windows lets a running program be renamed but not replaced. The old file becomes `PerfectPix.replaced.exe`, the new one takes its name, and the next start removes the old one. If any step fails, the old program stays.
- The new program starts with `--take-over`, out of sight. It receives the open windows from the old one, draws them, and appears in their place before the old one ends. If it fails or takes too long, the old one carries on. `src/app/handover.rs` describes what the two say to each other. Every later version has to understand it, because the old version is the one that starts it.
- Version 0.4.0 starts the new program with `--updated` instead, which waits until the old one has ended.

## Releasing

1. Change the version in `Cargo.toml`, run `cargo build` so that `Cargo.lock` follows, and add a section to `CHANGELOG.md`.
2. Commit, then tag the commit with the same version and push both:

   ```powershell
   git tag v1.2.3
   git push origin main v1.2.3
   ```

The release workflow runs the tests, builds the program and publishes it with that section of the changelog.

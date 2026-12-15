# quickcap

A small, portable screenshot and screen recording tool for **Windows 11 24H2
(build 26100) or newer, x64 clients**. Run `quickcap.exe`; it stays in the tray.
No installer, administrator rights, GPU, background service, codec download,
FFmpeg, or separately installed runtime is required.

[Download the latest signed Windows x64 release](https://github.com/allquixotic/quickcap/releases/latest).
Run `quickcap.exe` directly or extract it from `quickcap.zip` first. Both
downloads provide the same signed executable. Release assets also include
SHA-256 checksums and a GitHub provenance bundle.

The UI uses Slint's software renderer. Capture uses GDI. Encoding uses Windows'
software Media Foundation H.264 and AAC encoders with hardware transforms disabled.
All application code is Rust; unsafe code is confined to documented Win32/COM
boundaries. Windows N editions need the Windows Media Feature Pack; Windows
Server and ARM64 are outside the support target.

## Recording

Click the tray icon, choose settings, then click **Desktop**, **Region** or
**Window**. For a region, drag a box. For a window, click inside the target
application. Press Escape to dismiss either picker.

Choose **Off** under Countdown to start immediately, or choose 3, 5 or 10
seconds. The countdown begins after selection. Press any recording shortcut
to cancel selection or countdown. During recording, any recording shortcut
stops and saves the video.
You can also use **Cancel** or **Stop and save** in the tray controls.
The tray icon turns red while recording. Open the controls to check elapsed
time. **Open captures** takes you to the output folder.

| Setting | Choices | Default |
| --- | --- | --- |
| Size limit | 1280×720 or 1920×1080 | 1080p |
| Frame rate | 10, 15, 20 or 30 fps | 15 fps |
| Quality | Compact, Balanced or Detail | Balanced |
| Countdown | Off, 3, 5 or 10 seconds | 3 seconds |
| Audio input | Off, default input or a named device | Default input |
| System audio | Include sound from the default playback device | Off |
| Show cursor | Include the pointer in the video | On |

Settings save automatically. A recording uses the settings in effect when
it starts. Close the controls to keep quickcap running in the tray.

## Controls

| Default hotkey | Action |
| --- | --- |
| Ctrl+Alt+Shift+1 | Entire virtual desktop → clipboard |
| Ctrl+Alt+Shift+2 | Entire virtual desktop → JPEG file |
| Ctrl+Alt+Shift+3 | Drag a region → clipboard |
| Ctrl+Alt+Shift+4 | Drag a region → JPEG file |
| Ctrl+Alt+Shift+5 | Record entire virtual desktop |
| Ctrl+Alt+Shift+6 | Drag a region, then record it |
| Ctrl+Alt+Shift+7 | Click a window to record it |

The numeric shortcuts use the number row.

Hover over the tray icon to see the current hotkeys in a Slint popup without
taking keyboard focus. Move into the popup to use its buttons; it closes after
the pointer leaves both the icon and popup. Clicking the popup keeps it open.
Hover previews are suppressed during selection, countdown and saving.
Left-click the icon to open or restore a normal window. It stays open when
you switch apps and closes back to the tray with **X**. **Show config.json**
opens its folder with the file selected. Edit the file, then click **Reload
settings** to apply the changes.

Right-click the icon for **Exit**, **About**, and **Help**. Help opens the same
window as left-click; About shows the version, license, and project address.
Closing either Slint window keeps the process running. Exit from the tray or
control window to stop it; an active recording is finalized before exit.

These defaults avoid Windows Snipping Tool and SnagIt's default shortcuts, but
another application can still reserve them. A registration conflict is reported.
Only one quickcap process can run per Windows session.

Files go into **Documents\quickcap**, using the Windows Documents known folder
(including redirected/OneDrive Documents), with timestamped, collision-safe
names. MP4 files retain `.partial.mp4` until encoding has successfully finalized.
A crash or power loss can leave an incomplete file; it is retained, not reported
as a saved recording. The clipboard gets a standard Windows bitmap.
JPEG is the only image file format quickcap writes.

**Documents\quickcap\quickcap_log.txt** contains timestamped warnings, errors,
panic details, and major events such as startup, shutdown, and saved captures.
It appends across launches. Audio endpoint failures, audio interruptions, and
frames skipped under load are logged; routine hover, countdown ticks, and
individual frames are not. Dependencies log warnings and errors only. If the
log cannot be opened, startup reports the problem; a later write failure is
reported once per session. The log includes local file paths, so review it before
sharing it.

## Output and audio

Video uses progressive H.264 High, 8-bit 4:2:0 in an MP4 file. Quality-based
variable bitrate lets still images use very little space. Choose **Compact**
for smaller files or **Detail** for sharper fine features. File size depends
on motion and image complexity. Lower the frame rate or size limit if the
computer skips frames. Playback retains elapsed time.

Quickcap fits the source inside the size limit without stretching or enlarging
it. All monitors share that limit in Desktop mode. Window mode follows the
chosen window when it moves and fits resizes inside the original frame. Closing,
hiding or minimizing the window ends the recording and saves the frames captured
so far. Some apps render blank or incomplete window images. Use Region with the
app visible in that case. Separate popups and menus can fall outside a window
capture. Protected content, secure desktops and disconnected sessions may be
unavailable. Screenshots use a 1080p limit and JPEG quality 75.

Choose **Refresh** after connecting an input device. A named input stays selected
by its Windows device ID, even if the default changes. **System audio** is
independent of the input. Enable both for a mix, or turn both off for a smaller
video-only MP4. Windows microphone privacy settings must allow desktop apps.

Audio uses 48 kHz AAC-LC. Quickcap detects the Windows shared-mode format when
recording starts. Mono sources use 96 kbps. A stereo source enables 128 kbps
stereo, with mono audio centered in the mix. Sources with more than two channels
are folded into stereo. Unavailable sources contribute silence and produce a
warning. Reconnect or change devices and start a new recording to switch.

Remote Desktop can show your redirected microphone as **Remote Audio**.
Quickcap automatically buffers bursts from that device. A high count of
invalid device timestamps in the log can occur even with clear audio.
If a recording sounds choppy, play the saved MP4 outside the remote session
and check the log for gaps, late frames and dropped packets.

## Configuration

On first launch quickcap creates
`%USERPROFILE%\.config\quickcap\config.json`.

```json
{
  "hotkeys": {
    "desktop_clipboard": "Ctrl+Alt+Shift+1",
    "desktop_file": "Ctrl+Alt+Shift+2",
    "region_clipboard": "Ctrl+Alt+Shift+3",
    "region_file": "Ctrl+Alt+Shift+4",
    "desktop_video": "Ctrl+Alt+Shift+5",
    "region_video": "Ctrl+Alt+Shift+6",
    "window_video": "Ctrl+Alt+Shift+7"
  },
  "recording": {
    "fps": 15,
    "max_height": 1080,
    "quality": "balanced",
    "countdown": 3,
    "cursor": true,
    "input": "default",
    "system_audio": false
  }
}
```

Set `countdown` to `0` for no delay. Quality values are `compact`, `balanced`
and `detail`. Audio input accepts `"default"`, `"off"`, or `{"device": "endpoint ID"}`.
Use the device list to store the correct ID.

After editing the file, choose **Reload settings** before changing controls.
Keys may be A–Z, 0–9 or F1–F24. Modifiers are Ctrl, Alt, Shift, and Win. At least Ctrl, Alt, or Win is required.
Duplicates and unknown fields are errors. Invalid files are never silently
replaced with defaults. A failed registration restores the prior active bindings.
Existing six-key files keep their bindings. Missing settings use defaults.
If the window shortcut is missing and the default is already assigned in the
file, quickcap picks a free number-row combination and shows it in the controls.

## Build and verify

Install current stable Rust with the MSVC toolchain and Visual Studio C++ build
tools / Windows SDK on a development machine, then:

```text
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release --target x86_64-pc-windows-msvc
```

The executable is `target\x86_64-pc-windows-msvc\release\quickcap.exe`.
The repository statically links the C runtime. Build dependencies are not runtime
dependencies. `rust-toolchain.toml` follows stable; `Cargo.lock` pins crate versions.

On macOS/Linux, core unit tests run with `cargo test --lib`. With `cargo-xwin`
installed, cross-build with `cargo xwin build --release --target
x86_64-pc-windows-msvc`. Only Windows x64 is a supported application target.

Two diagnostic modes bypass the tray and write `result.txt` plus uniquely named
media into the supplied directory:

```text
quickcap.exe --smoke-test C:\Temp\quickcap-smoke
quickcap.exe --capture-test C:\Temp\quickcap-live
```

The smoke test generates three seconds of synthetic video and a 440 Hz tone.
The live test captures the actual desktop and default input for four
seconds. Run it inside a normal signed-in desktop session. These modes return
nonzero on errors and never open modal error dialogs. FFprobe/FFmpeg can be used
as independent development checks; they are not used by quickcap itself.

`cargo build --release --example desktop_verify --target x86_64-pc-windows-msvc`
builds the manual desktop interaction test. Run `desktop_verify.exe
C:\path\quickcap.exe C:\Temp\quickcap-interaction` in an otherwise idle desktop
session; it sends real keyboard/mouse input, creates captures, tests all seven
hotkeys, and exits the instance it launched. Do not run other capture tests at
the same time. See [verification notes](docs/verification.md) for tested behavior
and remaining validation limits.

The `tray_verify` example tests hover focus/dismissal, left-click help, the config
button's Explorer selection, and the Exit/About/Help menu. Run `tray_verify.exe
C:\path\quickcap.exe C:\Temp\quickcap-tray` in the same way; it also saves JPEG
previews of Help and About. Run interaction tests one at a time.

See [release setup](docs/releasing.md) for Azure signing and
[architecture](docs/architecture.md) for threading, resource ownership, and limits.

## License

GPL-3.0-only; see [LICENSE](LICENSE). Slint is used under its GPL-3.0 option.
Windows components remain part of Windows and are not redistributed. Dependency
licenses are recorded in package metadata and `Cargo.lock`.

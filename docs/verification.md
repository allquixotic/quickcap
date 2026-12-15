# Verification

## 0.3.0

Tested the released 0.2.1 executable and a local x64 release build of 0.3.0
on Windows 11 build 26100.10251 over RDP. FreeRDP redirected a continuous
500 Hz tone delivered in 70 ms bursts to the Remote Audio microphone
(44.1 kHz stereo). Both tray recordings used a 1280×720 desktop at 15 fps,
lasted 16.8 seconds and decoded fully with FFmpeg.

For each file, the test decoded the AAC track to mono signed 16-bit PCM at
48 kHz and measured 1,600 consecutive 10 ms windows from 0.5 to 16.5 seconds.
A window counted as quiet if its RMS was below 300. This excludes startup
and shutdown from the comparison.

| Version | Quiet windows | Invalid device timestamps | Queue drops | WASAPI discontinuities |
| --- | ---: | ---: | ---: | ---: |
| 0.2.1 | 652 | 1,734 | 0 | 11 |
| 0.3.0 | 0 | 1,725 | 0 | 33 |

The 0.3.0 signal measured 500 positive zero crossings per second and
window RMS ranged from 4,932 to 4,959. WASAPI supplied a 22,050-frame
buffer. Quickcap reported no gaps, late frames or excess frames trimmed.
This test exercises a redirected microphone on a local Windows VM. The
Azure Virtual Desktop service and Windows App client were outside this test.

Regression tests cover bursts up to 500 ms, repeated and invalid timestamps,
counter resets, genuine gaps, excess startup data, fractional resampling,
clock drift and mixing through the final AAC block.

## 0.2.1

On Windows 11 build 26100.10251, a mouse release without a subsequent
selection notification reproduced the preview dismissal in v0.2.0.
The updated controls remained visible at normal window level after another
window took focus. Clicking again restored minimized controls. A release
followed by a selection notification left the controls open.
The native tray test also passed hover dismissal, switching to Explorer,
Help, About and Exit.

Compared unsigned x64 release builds using stable Rust 1.100.1 and the same
cross-linker. Full link-time optimization and the capture changes reduced
the executable from 10,294,784 to 9,558,016 bytes (7.2%). Optimizing the
application itself for size saved a further 293 KB but slowed full-frame
conversion, so it retains optimization level 3.

The recording test used a 1920×1080 window with changing text, a progress
bar and pauses. Both builds used the default 15 fps, Balanced quality and
one audio channel on the same 14-vCPU VM. Over three 20-second intervals
per build, median process CPU time fell from 8.23 to 5.30 seconds. Neither
build skipped a video poll. These measurements cover a window matching the
output size. Scaling, machine load and the target application affect results.

For a window matching the output dimensions, PrintWindow now draws directly
into the recording canvas. This avoids a full-frame StretchBlt on every
poll, including still frames. Resized windows still use a separate surface.
All capture modes compare the image two rows at a time because each pair
shares one NV12 chroma row. Small edits only require converting the affected
pairs. The capture thread does that work without dispatching two passes to
a thread pool. The encoder still receives a sample for every successful poll.

The pixel tests compare cached and fresh NV12 output with the original
32-bit equations for black, white, random, repeated and sparsely edited
frames. A separate 1080p conversion test showed lower total CPU use with
the new single-threaded conversion. When every pixel changed, average
elapsed conversion time rose from about 2.0 to 2.8 ms on this VM.

All 26 Windows tests passed. A live recording kept its 900×500 canvas as
the target shrank, grew past the canvas size and returned to its original
dimensions. Edge played all 57 frames of that clip and all 303 frames of
a separate 1080p clip with GPU acceleration disabled. A 700×338 region
recording also decoded fully with FFmpeg.

## 0.2.0

Tested on Windows 11 build 26100.10251 with the x64 MSVC target. Checks for
this release include the following.

- Portable tests cover six-key upgrades, settings persistence and validation,
  external config edits, fixed-canvas resizing, AAC block timing and stereo
  resampling, mixing and interleaving.
- Native tests reopen finalized video-only, mono and stereo files with the
  Windows Media Foundation source reader. They check the codecs, channel
  count, 48 kHz sampling frequency and every expected video timestamp,
  including repeated frames in a static 1080p clip.
- The interactive checks used a test window with changing text and a moving
  progress bar. They exercised selection, countdown cancellation, instant
  start, window movement and resize, automatic saving on close, desktop
  capture and cross-shortcut stop. The window recording kept its original
  900×500 canvas after the source shrank to 670×420.
- Independent FFprobe and FFmpeg checks covered progressive H.264 High
  4:2:0, video-only 1920×1080, a selected input mixed with playback into
  stereo AAC-LC and a complete decode. An independent two-tone test identified
  440 Hz in the left channel and 880 Hz in the right after loopback capture,
  mixing with a selected input and decoding.
- In a 60-second 1920×1080 test with changing text, a moving bar, still periods
  and a stereo input, the default settings produced 8,825,809 bytes. The
  process used 27.5 CPU seconds in 60 seconds on a 14-vCPU VM. The two stream
  durations differed by less than 1 ms. File size and CPU use vary with content.
- This VM reported invalid default input timestamps. The arrival-time fallback
  handled 6,012 packets with no queue drops. WASAPI reported one discontinuity.
  Regression tests cover a minute of invalid timestamps and genuine gaps.
- The [release workflow](https://github.com/allquixotic/quickcap/actions/runs/49392418474)
  passed all 24 Windows tests, Azure signing and the signed executable smoke
  test. The published executable matched its checksum and GitHub attestation.
  Windows verified Sean McNamara's signature and the Microsoft timestamp.
- The [v0.2.0 ZIP](https://github.com/allquixotic/quickcap/releases/download/v0.2.0/quickcap.zip)
  packages that existing download. The packaging step passed locally in
  PowerShell on Windows and macOS. Extracting the published archive produced
  one file identical to the signed executable.

Device-specific routing, extended clock drift, protected surfaces and all
possible display layouts remain outside these checks.

## 0.1.0

Validated on 2026-10-20 using stable Rust 1.99.1, targeting
`x86_64-pc-windows-msvc`. The Windows client was Windows 11 24H2, build 26100.9711,
on the `games` VM. Runtime tests ran through `asuser` as
`AzureAD\SeanMcNamara`; `whoami /groups` confirmed **Medium Mandatory Level**
(`S-1-16-8192`), not an elevated process.

Completed checks:

- 12 portable unit tests on macOS; 16 tests on Windows including native software
  H.264 + MP3 encoding, MP4 finalization, and file logging.
- Rust formatting and Windows `cargo clippy --all-targets -- -D warnings`.
- GitHub workflow syntax with `actionlint`.
- Synthetic MP4 independently probed as H.264 Constrained Baseline, 640×360,
  10 fps, and MP3 mono at 48 kHz. Synthetic and final live recordings both decoded
  through FFmpeg without errors, including monotonic audio timestamps.
- Live desktop capture at 1920×1080, JPEG output and native WASAPI acquisition of
  both default endpoints without reported errors. Frame drops varied from zero
  to 21 in four-second VM runs; saved timestamps retain elapsed time. This
  validates acquisition, not a separate microphone speech
  quality or long-duration drift measurement.
- `examples/desktop_verify.rs` sent real keyboard/mouse input in the desktop
  session: all six hotkeys, desktop and region clipboard/JPEG, cancellation during
  countdown, desktop and region MP4, stopping with the other video hotkey,
  cancellation and restart of selection, opening and closing Slint controls to
  the tray, graceful exit.
- Repeated the full desktop interaction test after switching the defaults to
  Ctrl+Alt+Shift+1–6. A fresh config contained the number-row bindings, and all
  six shortcuts and cross-hotkey stop/save passed.
- `examples/tray_verify.rs` exercised native mouse hover over the actual tray
  icon, opening Windows' hidden-icon panel when necessary. Hover preserved
  foreground focus, remained visible at the popup's bottom edge, and dismissed
  after the pointer left. Left-click help stayed open.
- The config button opened File Explorer; Shell COM confirmed that the exact
  `config.json` file was selected. Mouse clicks exercised all three native menu
  items: Help, About, and Exit. Opening the menu hid Slint windows so they could
  not cover it. Closing Help/About retained the tray process.
- Help and About JPEG previews were visually checked on dark-mode Windows.
  Both use a consistent light palette with readable buttons. All 13 Windows
  tests and the full capture interaction test passed again after the UI changes.
- Logging tests verified preservation of earlier sessions, 320 concurrent
  complete messages, severity filtering, single-line error formatting, reporting
  a failed writer only once, and worker panic logging in an isolated subprocess.
  The full desktop and tray interaction tests passed with logging enabled;
  the desktop test checked capture/lifecycle events, bounded log volume, append
  behavior on a second launch, and an actual fatal invalid-argument error.
  Native WASAPI discontinuity warnings were present in the resulting log.
- Observed tray readiness: approximately 43–155 ms in these VM runs; not a guaranteed
  startup bound across machines.
- PE imports contain only Windows DLLs. No D3D/Vulkan/OpenGL import, FFmpeg, codec
  DLL, or dynamically linked MSVC runtime. The build embeds an `asInvoker`
  manifest and statically links the C runtime.
- [First hosted Windows CI](https://github.com/allquixotic/quickcap/actions/runs/39462224748)
  passed formatting, Clippy, all 16 native tests, release compilation, and the
  executable's synthetic media test. The tag workflow repeated those checks.
- [Signed v0.1.0 release](https://github.com/allquixotic/quickcap/releases/tag/v0.1.0)
  was built and published by [GitHub Actions](https://github.com/allquixotic/quickcap/actions/runs/39464360232).
  Azure OIDC authentication, signing, expected publisher/timestamp verification,
  signed-executable smoke test, and provenance generation all passed.
- Independently downloaded the published executable, checked its SHA-256 against
  `SHA256SUMS`, and verified GitHub attestation with the exact release workflow,
  tag ref, and hosted-runner requirement. Windows 11 reported a valid signature
  from Sean McNamara with a Microsoft timestamp. The full desktop interaction
  test passed on that signed executable, including all six hotkeys, recording,
  clipboard, shutdown, and persistent logging. PE imports still require only
  Windows system DLLs.

Published executable: 8,682,760 bytes. SHA-256:
`7108526d697793feb049786d3f950793d01abfc469030cd7178493cbb2f41369`.

The test binaries and generated captures are local verification artifacts, not
repository inputs or runtime dependencies. Production only needs `quickcap.exe`.

Not verified here: prolonged recordings with clock drift or hotplug, protected
desktops, mixed-DPI negative-origin hardware, and Windows N after Media Feature
Pack installation. Geometry edge cases are unit tested; the VM has a conventional
single virtual desktop. The release workflow requires successful signing and
verification before publishing.

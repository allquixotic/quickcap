# SPEC

## §G GOAL
Small portable Windows x64 tray tool: JPEG screenshots, desktop, region and window MP4 recordings (H.264 + optional AAC-LC).

## §C CONSTRAINTS
- Rust stable; safe Rust except audited Win32/COM boundaries. Slint software renderer.
- CPU-only capture/encoding/UI; no GPU, admin, drivers, downloads, installer, external codec executable.
- Single EXE, static CRT. Windows 11 24H2 x64 client with built-in Media Foundation; Server out of scope.
- Utilitarian UI; initialize capture/audio/encoders on demand. Worker threads, bounded queues.
- Video defaults 15 fps, balanced quality-based VBR, 1920×1080 limit, no upscale. JPEG quality 75.
- Audio off, default input or specific WASAPI capture endpoint. Optional default playback loopback, off by default. AAC-LC, 48 kHz, 96 kbps mono or 128 kbps stereo.
- Public source GPL-3.0-only; release pipeline Azure signing, no unsigned release fallback.

## §I INTERFACES
- I.hotkeys: Ctrl+Alt+Shift+1/2 = desktop clipboard/file, 3/4 = region clipboard/file, 5/6/7 = desktop/region/window video. Desktop covers entire virtual desktop.
- I.config: `%USERPROFILE%/.config/quickcap/config.json`, validated JSON, editable hotkeys, recording preferences, tray reload.
- I.files: Windows Documents known folder `/quickcap`; timestamped collision-safe `.jpg`/`.mp4`; `.partial.mp4` until successful finalization.
- I.log: append UTF-8 text to Documents known folder `/quickcap/quickcap_log.txt`; local timestamps, severity, PID; warnings/errors and major lifecycle events only.
- I.tray: resident icon, red recording indicator; hover/left click show Slint hotkey controls. Right menu: Exit, About, Help; Help = left click. Explorer restart recovery.
- I.ui: Slint recording controls, hotkeys, config reveal, status and elapsed time. Native drag region or click window, Escape cancels. Countdown off/3/5/10 s. Any video key cancels countdown or stops and saves.
- I.test: `--smoke-test <directory>` records synthetic H.264 + AAC clip and JPEG without desktop. `--capture-test <directory>` exercises GDI and default input.
- I.release: public `allquixotic/quickcap`, Windows-only GitHub Actions build/test, signed `quickcap.exe` and `quickcap.zip`, checksums and provenance on version tag, documented Azure OIDC configuration.

## §V INVARIANTS
V1: Valid dimensions, aspect retained within even-pixel rounding, no upscale, ≤1920×1080; negative-origin regions supported.
V2: Distinct bindings, reject malformed or duplicate keys. Preserve six-key configs and external edits.
V3: One selection/countdown/recording at once. Any video key stops. Shutdown joins workers and finalizes.
V4: Never overwrite captures. Keep incomplete .partial.mp4. Final MP4 contains H.264 and optional AAC-LC only.
V5: Shared monotonic clock, bounded input queue, unavailable input warns without switching devices. Disable both sources to skip WASAPI and audio stream.
V6: GUI and hotkeys remain responsive; bounded capture pipeline drops stale frames without speeding up playback.
V7: No application elevation or GPU API; standard-user native smoke and desktop capture tests succeed.
V8: Release built with stable Rust, static CRT, software-only Slint; signing verified before publication.
V9: Selection cancellation waits for worker handoff before accepting another action; clipboard publication uses non-null window owner.
V10: AAC receives fixed 1024-sample blocks, final padding ≤1023 samples. Monotonic decoded timestamps.
V11: Tray hover never steals focus or interrupts selection/countdown; preview remains clickable. Left click/Help show current active bindings; config opens Explorer with config.json selected; closing help/About leaves tray running.
V12: Controls and About use a consistent light palette; enabled buttons remain readable with Windows dark mode. Shell paths use native separators.
V13: Log preserves earlier sessions and serializes concurrent writes; captures application/dependency warnings/errors, fatal errors/panics, lifecycle and capture results. No per-frame/hover/countdown chatter. Audio loss aggregated; log write failures surfaced once.
V14: Release tag matches package version and points into main; Windows-only pipeline verifies expected publisher and timestamp, tests signed EXE, hashes signed bytes, and publishes provenance. Signing failure never publishes unsigned fallback.
V15: Window follows selected handle, never substitutes screen pixels, fits resizes to fixed canvas. Save on close.
V16: Persist validated recording settings. Skip redundant conversions and retain real elapsed time. First video timestamp zero.
V17: Detect active source channels before opening MP4. Preserve stereo, center mono when mixing. Clock counts sample frames.
V18: Reject out-of-buffer or invalid device timestamps. Keep audio contiguous across polling jitter and re-anchor after gaps.
V19: Keep one video sample per successful poll, including unchanged frames. Reuse converted pixels.
V20: ZIP contains only the signed quickcap.exe at its root. Extract and verify SHA-256 before publication.
V21: Tray left release or keyboard activation opens or restores normal controls. Focus loss and preview timeout cannot hide them.
V22: Keep performance and EXE size changes only after like-for-like measurement. Preserve NV12 bytes and timing.
V23: Preserve continuous audio across Remote Audio bursts with invalid or repeated timestamps. Validate device position jumps against elapsed time and correct sustained drift without overlapping packets.

## §T TASKS
id|status|task|cites
---|---|---|---
T1|x|Config, geometry, timeline/state core + named unit tests|V1,V2,V3,V5
T2|x|GDI capture, clipboard/JPEG, WASAPI mix, software MP4 + smoke test|V1,V4,V5,V6,V7,I.test
T3|x|Tray/hotkeys, region selection, Slint controls, countdown + shutdown|V2,V3,V6,V7,V9,I.ui,I.tray
T4|x|CI/signing/docs; Windows build, media decode + desktop validation|V4,V7,V8,I.release
T5|x|Use Ctrl+Alt+Shift+1–6 defaults; update docs and verify bindings|V2,I.hotkeys,I.config
T6|x|Tray hover/click hotkey popup, Explorer config reveal, Exit/About/Help menu|V2,V3,V6,V7,V11,V12,I.tray,I.ui,I.config
T7|x|Concise persistent diagnostic log; native append/filter/concurrency/failure and desktop verification|V5,V6,V7,V13,I.log,I.files
T8|x|Publish public repository; configure Windows CI, Azure OIDC and initial signed release|V4,V7,V8,V14,I.release
T9|x|Configurable software recording, input selection, window capture and recording controls|V1,V2,V3,V4,V5,V6,V7,V9,V10,V11,V12,V15,V16,V17,I.config,I.ui,I.hotkeys,I.test
T10|x|Recover from incorrect device timestamps|V5,V10,V17,V18
T11|x|Preserve video frame cadence over still periods|V6,V16,V19
T12|x|Package and verify the signed executable as a ZIP alongside the standalone download|V14,V20,I.release
T13|x|Promote hover preview to normal controls on click, restore minimized window|V11,V21,I.tray
T14|x|Measure and reduce recording CPU cost and Windows release size|V1,V6,V8,V16,V19,V22,I.test
T15|x|Buffer WASAPI bursts, track device positions and preserve audio continuity over Remote Desktop|V5,V10,V13,V17,V18,V23

## §B BUGS
id|date|cause|fix
---|---|---|---
B1|2026-10-20|Win32 binding signatures and packed audio fields required exact pointer/alignment handling|V7; Windows cross-check
B2|2026-10-20|Null clipboard owner blocks publication; cancelled selection could join replacement worker|V9; native integration coverage
B3|2026-10-20|Hand-built MP3 media type omitted required codec extra data|Use advertised encoder type; native smoke test
B4|2026-10-20|Variable PCM chunk sizes made Windows MP3 encoder emit overlapping timestamps|V10; fixed MPEG frame submissions and independent full decode
B5|2026-10-20|Mixed-separator config path rejected by Shell parser; dark widget palette on hardcoded light window made buttons unreadable|V12; native path components and explicit light palette; Explorer selection test and visual review
B6|2026-10-20|Hover test teleported cursor and could match Explorer's quickcap window; hidden icon bounds pointed to overflow chevron|V11; real SendInput movement, child-process window lookup, open overflow and re-query icon bounds
B7|2026-12-14|Requesting MOOV before MDAT on URL sink caused access denied during Finalize|V4, use default layout and reopen native silent and AAC files
B8|2026-12-14|H.264 frame reordering delayed first displayed sample by initial still duration|V16, disable B frames and verify first presentation time
B9|2026-12-14|Out-of-range microphone timestamps filled the future packet queue and starved the mixer|V18, validate against buffer and recover from arrival time
B10|2026-12-14|Variable sample durations led to dropped frames during playback|V19, keep steady cadence and verify sample times
B11|2026-12-14|Tray ignored mouse release without shell selection, kept activated controls topmost|V21, handle release and test focus loss and restore
B12|2026-12-15|Per-packet arrival estimates placed redirected microphone packets on top of each other|V23, drain bursts in order and keep a continuous sample cursor

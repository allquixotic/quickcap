# Architecture

`config`, `geometry`, `pixels`, `state`, and `timeline` are portable, safe Rust.
`windows/` owns all native integration. There is no custom C/C++, bundled media
framework, or network code.

| Thread | Work |
| --- | --- |
| Main | Slint/winit software UI, state transitions, async event dispatch |
| Native shell | Tray messages, hotkey registration, Explorer restart handling |
| Temporary Explorer worker | STA COM path parsing and config-file selection in Explorer |
| Temporary selector | Frozen desktop overlay; physical coordinates and mouse selection |
| Recording | Media Foundation sink writer, interleaving samples, MP4 finalization |
| Capture | GDI downscale, cursor composition, incremental BGRA to NV12 conversion |
| Audio workers | One per enabled source, plus a temporary worker to list active inputs |

Idle startup does not initialize Media Foundation, WASAPI or
capture buffers. Slint selects `winit` / `software` explicitly, and no other
renderer is compiled. The native hidden window remains independent of the UI,
which can stay closed while hotkeys operate. Thread messages use bounded channels
for frame/audio data, and Slint's event-loop proxy for control events; no async
network runtime is needed.

A small `log` sink appends to `Documents/quickcap/quickcap_log.txt` before UI or
configuration startup. It serializes complete lines across threads, writes
directly to the file without a user-space buffer, and records local time,
severity, and process ID. Application info is limited to major lifecycle and
capture events; dependency info/debug is filtered out. Audio packet loss and
video skips are summarized per recording. The panic hook writes before the
release build aborts. No extra logging thread or runtime is required.

The tray uses version-4 notifications for mouse and keyboard activation. Hover
shows the Slint controls above other windows without activation. A left click,
keyboard activation or Help restores a normal window and cancels preview
dismissal. A timer checks the icon and full window bounds only while a
hover preview is visible, allowing the pointer to move into it before dismissal.
About is created on first use. Both windows use the same explicit light palette.

Capture uses a reusable top-down GDI DIB. Unscaled desktop and region frames
use BitBlt. StretchBlt with HALFTONE handles downscaling. The picker resolves
a clicked point after destroying the overlay. Window mode checks the handle,
owning process and thread at each poll. PrintWindow renders directly into
the canvas when the dimensions match. Otherwise it uses a separate DIB at
the current window size. The result fits inside a fixed canvas with black
padding as needed. Capture stops if the window disappears, is minimized or
becomes unavailable. PrintWindow is synchronous and depends on the target app
responding and drawing its content.

The capture thread compares pairs of rows in the composited DIB with the
previous image. Each pair shares one row of chroma samples. Only changed
pairs need conversion to limited-range BT.601 NV12. The encoder receives an
independent snapshot on change. A single queued update and one pending
frame bound the pipeline. If encoding falls behind, the next poll uses the
current elapsed time. Unchanged images reuse the last NV12 buffer at the
configured frame rate. The encoder uses quality-based variable bitrate, H.264 High and
software transforms. Time and duration come from differences between absolute
frame timestamps. Still periods and skipped polls preserve elapsed time.

Each enabled WASAPI worker opens its own endpoint, reports the shared-mode
channel count, then waits for the common start time. The writer opens with
one AAC-LC stream if any source is enabled. A stereo or multichannel endpoint
selects stereo. Mono samples feed both channels when mixed with stereo.
With both sources off, no endpoint starts and no audio stream is created.

Each worker requests a 500 ms WASAPI buffer and checks its actual size.
It drains available packets in capture order, copying each before releasing
the device buffer. Future QPC timestamps, timestamps older than the buffer
and flagged timing errors fall back to the arrival time of the batch minus
the remaining audio duration. This gives each packet its own time estimate
even when Remote Audio delivers many packets together.

Each source keeps a continuous output cursor. The worker compares the native
device position with the expected next frame and preserves a forward jump
when the common clock confirms it. Discontinuities and long interruptions can
also advance the cursor. Startup audio before the recording epoch and excess
overlapping data are trimmed. The 48 kHz resampler carries fractional frame
positions across packets. If the timing error stays above 20 ms in one
direction for a second, it adjusts the rate by about 0.25% until the error
returns within tolerance.

The mixer waits 600 ms before committing audio, leaving room for a full
buffer and scheduling delays. This does not shift the MP4 timestamps.
Each source has a bounded channel and a single pending packet. On stop, the
worker drains available data and the mixer writes through the video end time.
Late frames are clipped and the mix saturates to signed 16-bit PCM.
Positions count sample frames regardless of channel count. Each AAC submission contains 1024
frames per channel, with up to 1023 frames of padding on the last submission.
Missing devices contribute silence. The sink writer finalizes before rename.
A crash can leave an incomplete `.partial.mp4`.

Unsafe blocks document Win32/COM calls and bounded copies from native allocations.
COM initialization is scoped to the worker. GDI objects are restored before
deletion. Clipboard memory transfers only after successful `SetClipboardData`.
Shutdown releases WASAPI buffers, stops clients and joins capture workers.

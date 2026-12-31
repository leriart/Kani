# kani-media

Pure-Rust multimedia/frame layer for Kani. `kani-media` implements the
`kani_shell::media` contracts (`MediaBackend`, `VideoFrameSource`, `MediaFrame`,
`MediaInfo`, `PlaybackState`, `MediaError`, `MediaCommand`) **without Qt, wgpu
or FFmpeg libraries**:

| Module | Responsibility |
| --- | --- |
| `ffmpeg` | `FfmpegCliBackend`: `ffprobe` metadata probing and on-demand RGBA8 frame extraction through a worker thread running `ffmpeg` (bounded one-frame rawvideo pipe). Supports video files and static images; kills children on cancel/drop; arguments are passed as `Vec` (no shell). |
| `image` | `AnimatedImageBackend`: in-process decoding of static PNG/JPEG/WebP/BMP and animated GIF/APNG/WebP with the `image` crate (`gif` is used by its GIF decoder). Loops by frame delay, supports duration-less static images for wallpapers, and never needs external tools. |
| `hub` | `MediaHub`: reference-counted source slots keyed by source string, slot reuse with generation-safe handles, consumer attach/release, frame validation/conversion metadata, optional bounded LRU frame cache, `VideoFrameSource` implementation for the primary source, aggregate stats and last-error reporting. |
| `transport` (private) | Shared transport state machine matching `TestMediaBackend` semantics: load/play/pause/stop/seek clamp, looping/EOS, position tick, volume/mute state, monotonic sequence counter. |

## Architecture

```text
QML MediaPlayer / VideoOutput / VideoFrameRelay
        │  control calls + frame pulls
        ▼
MediaHub (refcounted slots, cache, stats, primary VideoFrameSource)
        │  Box<dyn MediaSource = MediaBackend + VideoFrameSource + Send>
        ├── FfmpegCliBackend ──► worker thread ──► ffprobe / ffmpeg child
        │                         (one-frame slot, kill on cancel/drop)
        ├── AnimatedImageBackend (decoded RGBA8 frames in memory)
        └── TestMediaBackend (kani-shell deterministic backend)
        │
        ▼
kani-render uploads MediaFrame { width, height, pixels RGBA8, pts_ms, sequence }
```

* Decoding is never performed by the renderer. `FfmpegCliBackend` uses a
  persistent worker thread with a condition-variable result slot; synchronous
  `frame_at()` waits on it, while `request_frame_async()` + `try_take_frame()`
  allow a render loop to poll without blocking (the latest request replaces
  older pending work).
* `AnimatedImageBackend` decodes frames eagerly at load and keeps them in
  memory, so its `frame_at()` is a bounded deterministic copy. Use it for
  wallpapers, GIFs, APNGs and animated WebP; use `FfmpegCliBackend` for video.
* `MediaHub::acquire()` (or `acquire_with` for an explicit `BackendKind`)
  returns a `SourceId`. Calling it again for the same source increments the
  consumer refcount and returns the same handle. `release()` decrements it and,
  on the last consumer, drops the backend, clears its cache entries and puts
  the slot index on a free list for reuse (stale handles are rejected by a
  generation counter).
* `MediaHub::stats()` reports opens/attaches/releases/slot reuses, decoded
  frames, dropped frames (cache evictions), bytes produced, cache hits/misses/
  evictions/entries/bytes and error count. The last error is available through
  `last_error()` / `clear_last_error()`.
* `frame_at()` validates every frame (`width > 0`, `height > 0`, exact
  `width * height * 4` bytes) and returns metadata via `frame_format()`.
  `convert_to_rgba8()` accepts `RawPixelFormat::{Rgba8, Rgb8, Bgra8}` at the
  boundary and normalises to the tightly packed RGBA8 contract.

### Minimal usage

```rust
use kani_media::{BackendKind, MediaHub, MediaCommand};

let mut hub = MediaHub::new();
let id = hub.acquire("test://video.1000")?;
hub.apply_command(id, MediaCommand::Play)?;
hub.tick(id, 250)?;
let frame = hub.frame_at(id, 250)?;
assert_eq!(frame.pixels.len(), (frame.width * frame.height * 4) as usize);
hub.release(id);
# Ok::<(), kani_media::MediaError>(())
```

## FFmpeg CLI contract and fallback

* **Probe**: `ffprobe -v error -show_format -show_streams -of flat <input>`.
  The flat parser extracts duration (rounded ms), first non-attached video
  stream dimensions, `has_video`/`has_audio`, and container/stream title.
  Audio-only sources load with `has_video == false`; `frame_at` returns
  `MediaError::Unsupported("source has no video stream")`.
* **Decode**: `ffmpeg -hide_banner -loglevel error -nostdin [-ss <sec>]
  -noautorotate -i <input> -frames:v 1 -an -sn -dn -f rawvideo -pix_fmt rgba
  pipe:1`. Output must be exactly `width * height * 4` bytes (hard limit
  512 MiB). Sources without a positive probed duration are treated as static
  images: seek is omitted and the same frame is returned at every position.
  Video sources seek with input `-ss` and clamp to `[0, duration - 1]`.
* **Safety**: every argument is a separate `std::process::Command` arg; local
  paths starting with `-` are prefixed with `./`. The worker owns the child
  process; `cancel_decode()`, `seek()`, `stop()`, load replacement and `Drop`
  kill and reap the active child and join the worker thread. `cancel_decode()`
  discards any pending result; a later request works normally.
* **Fallback**: `MediaHub::acquire` with `BackendKind::Auto` routes `test://`
  sources to `TestMediaBackend`, files whose magic bytes sniff as PNG/GIF/
  JPEG/WebP/BMP to `AnimatedImageBackend`, and everything else to
  `FfmpegCliBackend`. If FFmpeg is unavailable, image sources still work; other
  sources return a clear `MediaError::Backend`. `BackendKind::{Image, Ffmpeg,
  Test}` forces a specific backend.
* `ffmpeg_tools_available()` / `tools_available(ffmpeg, ffprobe)` can be used
  to choose a fallback before loading; `FfmpegCliBackend::with_tools` allows
  explicit executable paths.

## Limitations

* Audio is not decoded or output: `-an` is passed, and volume/muted are
  transport state for a future audio backend. `has_audio` is reported from
  probe.
* FFmpeg rotation metadata is ignored (`-noautorotate`); dimensions are the
  coded stream dimensions.
* Video seeking returns the frame decoded at the requested timestamp via
  input `-ss`; `pts_ms` is the requested/clamped presentation timestamp. A/V
  sync, hardware DMA-BUF decode, frame pacing and streaming decode queues are
  out of scope for this layer.
* Static/animated images are decoded fully into memory; animated images are
  capped at 512 MiB and 100,000 frames. GIF/APNG frames with zero delay use a
  documented 100 ms fallback (matching common browser/Qt behaviour).
* `AnimatedImageBackend` accepts local files or in-memory bytes
  (`load_bytes`), not remote URLs. `MediaHub::apply_command(MediaCommand::Load)`
  is rejected because loading must go through `acquire` to update the source
  registry.
* `FfmpegCliBackend` treats duration-less media as static; for animated GIF/
  APNG/WebP prefer `AnimatedImageBackend` (also selected automatically by the
  hub for local image files).

## Testing

`cargo test -p kani-media` runs headless with no display, audio, compositor or
network:

* state-machine, cache, refcount, slot-reuse, conversion and error tests;
* generated PNG/JPEG/WebP/BMP/GIF fixtures (no FFmpeg needed);
* FFmpeg CLI integration tests generate a short `testsrc` MP4 and a PNG in a
  private directory under `TMPDIR`/`std::env::temp_dir()`, verify probe/
  decode/seek/loop/async/cancel/drop semantics and remove the fixtures; they
  print a skip message and return cleanly if `ffmpeg`/`ffprobe` are missing.

// SPDX-License-Identifier: AGPL-3.0-only
//! FFmpeg CLI integration tests.
//!
//! The tests generate all fixtures in a private directory under the process
//! temp directory and remove it afterwards. They never touch user
//! configuration/session paths and skip cleanly when ffmpeg/ffprobe are not
//! installed.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use kani_media::{
    FfmpegCliBackend, MediaBackend, MediaError, PlaybackState, VideoFrameSource,
    ffmpeg_tools_available, parse_ffprobe_flat,
};
use kani_shell::media::MediaFrame;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "kani-media-test-{tag}-{}-{id}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn skip_without_ffmpeg(test: &str) -> bool {
    if ffmpeg_tools_available() {
        false
    } else {
        eprintln!("skipping {test}: ffmpeg/ffprobe not available");
        true
    }
}

fn make_test_video(path: &PathBuf) -> bool {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=64x48:rate=10:duration=0.6",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
            "-metadata",
            "title=Kani Test Clip",
            "-y",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output();
    match status {
        Ok(output) if output.status.success() => true,
        Ok(output) => {
            eprintln!(
                "skipping: ffmpeg fixture generation failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            false
        }
        Err(err) => {
            eprintln!("skipping: ffmpeg fixture generation could not run: {err}");
            false
        }
    }
}

fn poll_frame(backend: &mut FfmpegCliBackend) -> MediaFrame {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(result) = backend.try_take_frame() {
            return result.expect("async frame decode failed");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for ffmpeg frame");
}

#[test]
fn ffprobe_flat_parser_handles_common_shapes() {
    // Pure parser smoke test so it runs even without ffmpeg installed.
    let text = r#"streams.stream.0.codec_type="video"
streams.stream.0.width=1280
streams.stream.0.height=720
streams.stream.0.duration="2.500000"
streams.stream.1.codec_type="audio"
format.duration="2.500000"
format.tags.title="Clip"
format.format_name="matroska,webm"
"#;
    let info = parse_ffprobe_flat("x.mkv", text).unwrap();
    assert_eq!(info.duration_ms, Some(2500));
    assert_eq!((info.width, info.height), (1280, 720));
    assert!(info.has_video && info.has_audio);
    assert_eq!(info.title.as_deref(), Some("Clip"));
}

#[test]
fn loads_probes_seeks_and_decodes_video_frames() {
    if skip_without_ffmpeg("loads_probes_seeks_and_decodes_video_frames") {
        return;
    }
    let dir = TempDir::new("video");
    let video = dir.path("clip.mp4");
    if !make_test_video(&video) {
        return;
    }
    let source = video.to_string_lossy().to_string();

    let mut backend = FfmpegCliBackend::new();
    assert_eq!(backend.frame_at(0), Err(MediaError::NotLoaded));
    assert_eq!(backend.play(), Err(MediaError::NotLoaded));

    let info = backend.load(&source).unwrap();
    assert_eq!(info.source, source);
    assert_eq!((info.width, info.height), (64, 48));
    assert!(info.has_video);
    assert!(!info.has_audio);
    assert_eq!(info.title.as_deref(), Some("Kani Test Clip"));
    let duration = info.duration_ms.expect("duration probed");
    assert!((500..=700).contains(&duration), "duration was {duration}");
    assert_eq!(backend.video_info(), (64, 48));

    // Transport state machine.
    assert_eq!(backend.snapshot().state, PlaybackState::Paused);
    backend.play().unwrap();
    backend.tick(200);
    assert_eq!(backend.snapshot().position_ms, 200);
    backend.set_looping(true);
    backend.set_volume(0.5);
    backend.set_muted(true);
    let snap = backend.snapshot();
    assert_eq!(snap.volume, 0.5);
    assert!(snap.muted);
    assert!(snap.looping);

    // Frames are tightly packed RGBA8 and deterministic per position.
    let frame0 = backend.frame_at(0).unwrap();
    assert_eq!(frame0.width, 64);
    assert_eq!(frame0.height, 48);
    assert_eq!(frame0.len_bytes(), 64 * 48 * 4);
    assert_eq!(frame0.pts_ms, 0);
    assert_eq!(frame0.rgba(0, 0).unwrap()[3], 255);
    let frame0_again = backend.frame_at(0).unwrap();
    assert_eq!(frame0.pixels, frame0_again.pixels);
    assert_ne!(frame0.sequence, frame0_again.sequence);

    let frame_late = backend.frame_at(300).unwrap();
    assert_eq!(frame_late.pts_ms, 300);
    assert_eq!(frame_late.len_bytes(), 64 * 48 * 4);
    assert_ne!(frame0.pixels, frame_late.pixels);

    // Seek clamps to duration, cancels pending work and is reflected in state.
    backend.seek(10_000).unwrap();
    assert_eq!(backend.snapshot().position_ms, Some(duration).unwrap());
    backend.seek(100).unwrap();
    assert_eq!(backend.snapshot().position_ms, 100);
    assert!(backend.frame_at(100).is_ok());

    // End of stream then loop wrapping.
    backend.set_looping(false);
    backend.seek(duration.saturating_sub(50)).unwrap();
    backend.play().unwrap();
    backend.tick(100);
    assert_eq!(backend.snapshot().state, PlaybackState::Ended);
    assert_eq!(backend.snapshot().position_ms, duration);
    backend.set_looping(true);
    backend.play().unwrap();
    backend.tick(duration + 50);
    assert_eq!(backend.snapshot().state, PlaybackState::Playing);
    assert_eq!(backend.snapshot().position_ms, 50);

    assert_eq!(backend.stop(), Ok(()));
    assert_eq!(backend.snapshot().state, PlaybackState::Stopped);
    assert_eq!(backend.snapshot().position_ms, 0);
}

#[test]
fn async_decode_cancel_and_drop_are_safe() {
    if skip_without_ffmpeg("async_decode_cancel_and_drop_are_safe") {
        return;
    }
    let dir = TempDir::new("async");
    let video = dir.path("clip.mp4");
    if !make_test_video(&video) {
        return;
    }
    let source = video.to_string_lossy().to_string();

    let mut backend = FfmpegCliBackend::new();
    backend.load(&source).unwrap();

    // Start a request, cancel it immediately and issue a fresh one.
    backend.request_frame_async(0).unwrap();
    backend.cancel_decode();
    assert!(backend.try_take_frame().is_none());
    let frame = backend.frame_at(200).unwrap();
    assert_eq!(frame.pts_ms, 200);
    assert_eq!(frame.len_bytes(), 64 * 48 * 4);

    // Non-blocking poll path.
    backend.request_frame_async(0).unwrap();
    let polled = poll_frame(&mut backend);
    assert_eq!(polled.pts_ms, 0);
    assert!(backend.try_take_frame().is_none());

    // Request a frame and drop the backend immediately; the worker/child
    // must be killed and joined without hanging the test.
    let mut doomed = FfmpegCliBackend::new();
    doomed.load(&source).unwrap();
    doomed.request_frame_async(400).unwrap();
    drop(doomed);
}

#[test]
fn ffmpeg_backend_handles_static_png_images() {
    if skip_without_ffmpeg("ffmpeg_backend_handles_static_png_images") {
        return;
    }
    let dir = TempDir::new("static");
    let png = dir.path("still.png");
    let image = image::RgbaImage::from_pixel(8, 6, image::Rgba([12, 34, 56, 255]));
    image.save(&png).unwrap();
    let source = png.to_string_lossy().to_string();

    let mut backend = FfmpegCliBackend::new();
    let info = backend.load(&source).unwrap();
    assert_eq!((info.width, info.height), (8, 6));
    assert_eq!(info.duration_ms, None);
    assert!(info.has_video);

    let a = backend.frame_at(0).unwrap();
    let b = backend.frame_at(500).unwrap();
    assert_eq!(a.len_bytes(), 8 * 6 * 4);
    assert_eq!(a.pixels, b.pixels);
    assert_eq!(a.pts_ms, 0);
    assert_eq!(b.pts_ms, 0);
    assert_eq!(a.rgba(0, 0), Some([12, 34, 56, 255]));
}

#[test]
fn invalid_source_returns_error_and_preserves_previous_state() {
    if skip_without_ffmpeg("invalid_source_returns_error_and_preserves_previous_state") {
        return;
    }
    let dir = TempDir::new("errors");
    let missing = dir.path("missing.mp4");
    let mut backend = FfmpegCliBackend::new();
    assert!(matches!(backend.load(""), Err(MediaError::Backend(_))));
    assert!(matches!(
        backend.load(missing.to_string_lossy().as_ref()),
        Err(MediaError::Backend(_))
    ));
    assert_eq!(backend.snapshot().source, None);
    assert_eq!(backend.frame_at(0), Err(MediaError::NotLoaded));
}

#[test]
fn sequential_decode_reuses_one_ffmpeg_process_and_releases_fds() {
    if skip_without_ffmpeg("sequential_decode_reuses_one_ffmpeg_process_and_releases_fds") {
        return;
    }
    let dir = TempDir::new("persistent");
    let video = dir.path("clip.mp4");
    if !make_test_video(&video) {
        return;
    }
    let source = video.to_string_lossy().to_string();
    let fd_count = || {
        std::fs::read_dir("/proc/self/fd")
            .ok()
            .map(|entries| entries.count())
    };
    let before = fd_count();
    let mut previous_pixels: Option<Vec<u8>> = None;
    for _ in 0..4 {
        let mut backend = FfmpegCliBackend::new();
        backend.load(&source).unwrap();
        let first = backend.frame_at(0).unwrap();
        let mut last = first.pixels.clone();
        for position in [100u64, 200, 300, 400] {
            let frame = backend.frame_at(position).unwrap();
            assert_eq!(frame.pts_ms, position);
            assert_eq!(frame.len_bytes(), 64 * 48 * 4);
            assert_ne!(frame.pixels, last, "frame at {position} should advance");
            last = frame.pixels;
        }
        assert_eq!(
            backend.decode_process_spawns(),
            1,
            "sequential frames should reuse one persistent ffmpeg process"
        );
        if let Some(previous) = &previous_pixels {
            assert_eq!(&last, previous, "decoded output must stay deterministic");
        }
        previous_pixels = Some(last);
        drop(backend);
    }
    if let (Some(before), Some(after)) = (before, fd_count()) {
        assert!(
            after <= before + 2,
            "persistent decoder churn leaked fds: {before} -> {after}"
        );
    }
}

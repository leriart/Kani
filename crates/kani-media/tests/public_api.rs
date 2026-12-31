// SPDX-License-Identifier: AGPL-3.0-only
//! Public API integration tests that use only generated in-memory/local
//! images and the deterministic test backend (no FFmpeg required).

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_media::{
    BackendKind, CacheConfig, MediaCommand, MediaError, MediaHub, PlaybackState,
    RawPixelFormat, VideoFrameSource, convert_to_rgba8, frame_format, validate_frame,
};
use kani_shell::media::MediaFrame;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kani-media-public-{tag}-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn make_gif() -> Vec<u8> {
    let palette = vec![255, 0, 0, 0, 255, 0];
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, 2, 2, &palette).unwrap();
        encoder.set_repeat(gif::Repeat::Infinite).unwrap();
        for (index, delay) in [(0u8, 10u16), (1u8, 20u16)] {
            let mut frame = gif::Frame::default();
            frame.width = 2;
            frame.height = 2;
            frame.buffer = Cow::Owned(vec![index; 4]);
            frame.delay = delay;
            encoder.write_frame(&frame).unwrap();
        }
    }
    out
}

#[test]
fn hub_auto_routes_images_and_serves_multiple_consumers() {
    let dir = TempDir::new("gif");
    let gif_path = dir.path.join("anim.gif");
    std::fs::write(&gif_path, make_gif()).unwrap();
    let source = gif_path.to_string_lossy().to_string();

    let mut hub = MediaHub::with_cache(CacheConfig::default());
    hub.set_backend_kind(BackendKind::Auto);
    let a = hub.acquire(&source).unwrap();
    let b = hub.acquire(&source).unwrap();
    assert_eq!(a, b);
    assert_eq!(hub.consumer_count(a), Some(2));
    assert_eq!(hub.info(a).unwrap().duration_ms, Some(300));

    let first = hub.frame_at(a, 0).unwrap();
    assert_eq!(first.rgba(0, 0), Some([255, 0, 0, 255]));
    let second = hub.frame_at(b, 150).unwrap();
    assert_eq!(second.rgba(0, 0), Some([0, 255, 0, 255]));

    let stats = hub.stats();
    assert_eq!(stats.decoded_frames, 2);
    assert_eq!(stats.bytes_produced, (first.len_bytes() + second.len_bytes()) as u64);
    assert_eq!(stats.cache_entries, 2);

    // Hub-level VideoFrameSource uses the most recently acquired primary.
    assert_eq!(hub.video_info(), (2, 2));
    let frame = VideoFrameSource::frame_at(&mut hub, 0).unwrap();
    assert_eq!(frame.pixels, first.pixels);
    assert_eq!(hub.stats().cache_hits, 1);

    assert!(!hub.release(a));
    assert!(hub.release(b));
    assert_eq!(hub.source_count(), 0);
}

#[test]
fn hub_auto_uses_test_backend_for_test_uris() {
    let mut hub = MediaHub::new();
    let id = hub.acquire("test://video.500").unwrap();
    hub.play(id).unwrap();
    hub.tick(id, 120).unwrap();
    let snap = hub.snapshot(id).unwrap();
    assert_eq!(snap.state, PlaybackState::Playing);
    assert_eq!(snap.position_ms, 120);
    let frame = hub.frame_at(id, 80).unwrap();
    assert_eq!(frame.pts_ms, 80);
    assert_eq!(validate_frame(&frame).unwrap(), frame_format(&frame));
    assert!(hub.release(id));
}

#[test]
fn explicit_forced_backend_errors_are_recorded() {
    let mut hub = MediaHub::new();
    let err = hub
        .acquire_with("/definitely/missing/image.png", BackendKind::Image)
        .unwrap_err();
    assert!(matches!(err, MediaError::Backend(_)));
    assert_eq!(hub.stats().errors, 1);
    assert_eq!(hub.last_error(), Some(&err));

    let id = hub.acquire_with("test://clip", BackendKind::Test).unwrap();
    let result = hub.apply_command(id, MediaCommand::Load("other".into()));
    assert!(matches!(result, Err(MediaError::Unsupported(_))));
    assert_eq!(hub.stats().errors, 2);
    assert!(hub.release(id));
}

#[test]
fn raw_conversion_and_validation_are_public() {
    let frame = convert_to_rgba8(
        2,
        1,
        RawPixelFormat::Rgb8,
        &[10, 20, 30, 40, 50, 60],
        100,
        9,
    )
    .unwrap();
    assert_eq!(frame.pixels, vec![10, 20, 30, 255, 40, 50, 60, 255]);
    assert_eq!(frame.pts_ms, 100);
    assert_eq!(frame.sequence, 9);
    let format = validate_frame(&frame).unwrap();
    assert_eq!(format.width, 2);
    assert_eq!(format.stride_bytes, 8);

    let invalid = MediaFrame {
        width: 2,
        height: 2,
        pixels: vec![0; 4],
        pts_ms: 0,
        sequence: 0,
    };
    assert!(matches!(validate_frame(&invalid), Err(MediaError::Backend(_))));
}

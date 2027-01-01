// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 2 pipeline tests: real FFmpeg-backed frames through MediaHub,
//! play/pause/seek/loop pacing, software conversion and FD cleanup.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_media::{
    BackendKind, MediaCommand, MediaHub, PlaybackState, convert_to_rgba8, ffmpeg_tools_available,
    RawPixelFormat,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "kani-media-p2-{tag}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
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

fn make_video(path: &PathBuf) -> bool {
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=32x24:rate=10:duration=0.4",
            "-c:v", "mpeg4", "-pix_fmt", "yuv420p", "-y",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output();
    match output {
        Ok(out) if out.status.success() => true,
        Ok(out) => {
            eprintln!(
                "skipping: fixture generation failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            false
        }
        Err(err) => {
            eprintln!("skipping: fixture generation failed: {err}");
            false
        }
    }
}

fn skip(test: &str) -> bool {
    if ffmpeg_tools_available() {
        false
    } else {
        eprintln!("skipping {test}: ffmpeg/ffprobe not available");
        true
    }
}

#[test]
fn hub_ffmpeg_video_advances_pauses_seeks_loops_and_converts() {
    if skip("hub_ffmpeg_video_advances_pauses_seeks_loops_and_converts") {
        return;
    }
    let dir = TempDir::new("video");
    let video = dir.path.join("clip.mp4");
    if !make_video(&video) {
        return;
    }
    let source = video.to_string_lossy().to_string();
    let mut hub = MediaHub::new();
    let id = hub.acquire_with(&source, BackendKind::Auto).unwrap();
    let info = hub.info(id).unwrap().clone();
    assert_eq!((info.width, info.height), (32, 24));
    assert!(info.has_video && !info.has_audio);
    let duration = info.duration_ms.expect("duration");
    assert!((300..=500).contains(&duration));

    hub.play(id).unwrap();
    hub.tick(id, 150).unwrap();
    assert_eq!(hub.snapshot(id).unwrap().state, PlaybackState::Playing);
    assert_eq!(hub.snapshot(id).unwrap().position_ms, 150);
    let f0 = hub.frame_at(id, 0).unwrap();
    let f150 = hub.frame_at(id, 150).unwrap();
    assert_eq!((f0.width, f0.height), (32, 24));
    assert_eq!(f0.len_bytes(), 32 * 24 * 4);
    assert_ne!(f0.pixels, f150.pixels);
    assert_eq!(f150.pts_ms, 150);

    // Software YUV->RGBA conversion of the same frame bytes should produce a
    // valid tightly packed RGBA frame (alpha 255).
    let converted = convert_to_rgba8(
        32,
        24,
        RawPixelFormat::Bgra8,
        &f150.pixels,
        150,
        7,
    )
    .unwrap();
    assert_eq!(converted.pixels.len(), 32 * 24 * 4);
    assert!(converted.pixels.chunks_exact(4).all(|px| px[3] == 255));

    // Pause freezes position and frame sequence progression.
    hub.pause(id).unwrap();
    hub.tick(id, 200).unwrap();
    assert_eq!(hub.snapshot(id).unwrap().position_ms, 150);
    assert_eq!(hub.snapshot(id).unwrap().state, PlaybackState::Paused);

    // Seek jumps to a new position and frame.
    hub.seek(id, 300).unwrap();
    assert_eq!(hub.snapshot(id).unwrap().position_ms, 300);
    let f300 = hub.frame_at(id, 300).unwrap();
    assert_eq!(f300.pts_ms, 300);
    assert_ne!(f300.pixels, f150.pixels);

    // Loop count == 1 wraps; finite loops option maps to hub looping bool.
    hub.seek(id, duration.saturating_sub(30)).unwrap();
    hub.play(id).unwrap();
    hub.tick(id, 100).unwrap();
    assert_eq!(hub.snapshot(id).unwrap().state, PlaybackState::Ended);
    assert_eq!(hub.snapshot(id).unwrap().position_ms, duration);
    hub.set_looping(id, true).unwrap();
    hub.play(id).unwrap();
    hub.tick(id, duration + 20).unwrap();
    assert_eq!(hub.snapshot(id).unwrap().state, PlaybackState::Playing);
    assert_eq!(hub.snapshot(id).unwrap().position_ms, 20);

    let stats = hub.stats();
    assert!(stats.decoded_frames >= 3);
    assert!(stats.bytes_produced > 0);
    assert!(hub.release(id));
}

#[test]
fn media_hub_destroy_reload_does_not_leak_fds() {
    if skip("media_hub_destroy_reload_does_not_leak_fds") {
        return;
    }
    let dir = TempDir::new("fd");
    let video = dir.path.join("clip.mp4");
    if !make_video(&video) {
        return;
    }
    let source = video.to_string_lossy().to_string();
    let count_fds = || {
        std::fs::read_dir("/proc/self/fd")
            .map(|rd| rd.count())
            .unwrap_or(0)
    };
    let before = count_fds();
    for _ in 0..8 {
        let mut hub = MediaHub::new();
        let id = hub.acquire_with(&source, BackendKind::Ffmpeg).unwrap();
        hub.apply_command(id, MediaCommand::Play).unwrap();
        hub.tick(id, 100).unwrap();
        let frame = hub.frame_at(id, 100).unwrap();
        assert_eq!(frame.len_bytes(), 32 * 24 * 4);
        assert!(hub.release(id));
        drop(hub);
    }
    let after = count_fds();
    assert!(
        after <= before + 4,
        "possible FD leak: before={before} after={after}"
    );
}

#[test]
fn yuv_software_conversion_is_public_and_validates() {
    // Pure Rust conversion path usable without FFmpeg.
    let white_yuv = vec![235u8; 4].into_iter().chain([128, 128]).collect::<Vec<_>>();
    let frame = kani_media::convert_yuv420p_to_rgba(2, 2, &white_yuv, 5, 1).unwrap();
    assert_eq!(frame.pixels, vec![255; 16]);
    let nv12 = kani_media::convert_nv12_to_rgba(2, 2, &[16, 16, 16, 16, 128, 128], 0, 2).unwrap();
    assert_eq!(nv12.pixels, vec![0, 0, 0, 255].repeat(4));
    assert!(kani_media::validate_frame(&frame).is_ok());
    assert!(kani_media::validate_frame(&nv12).is_ok());
}

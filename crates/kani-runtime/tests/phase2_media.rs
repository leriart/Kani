// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 2 headless media runtime tests: real MediaPlayer/VideoOutput/
//! VideoFrameRelay/AnimatedImage behavior with FFmpeg-generated tiny fixtures.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "kani-runtime-p2-{tag}-{}-{}",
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

fn ffmpeg_available() -> bool {
    let ok = Command::new("ffmpeg")
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let probe = Command::new("ffprobe")
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok && probe
}

fn skip(test: &str) -> bool {
    if ffmpeg_available() {
        false
    } else {
        eprintln!("skipping {test}: ffmpeg/ffprobe not available");
        true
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
            eprintln!("skipping: fixture video generation failed: {}", String::from_utf8_lossy(&out.stderr));
            false
        }
        Err(err) => {
            eprintln!("skipping: fixture video generation failed: {err}");
            false
        }
    }
}

fn make_gif(path: &PathBuf) -> bool {
    let output = Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=24x16:rate=10:duration=0.3",
            "-vf", "split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse",
            "-loop", "0", "-y",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output();
    match output {
        Ok(out) if out.status.success() => true,
        Ok(out) => {
            eprintln!("skipping: fixture gif generation failed: {}", String::from_utf8_lossy(&out.stderr));
            false
        }
        Err(err) => {
            eprintln!("skipping: fixture gif generation failed: {err}");
            false
        }
    }
}

fn find_type(runtime: &Runtime, name: &str) -> Vec<ObjectId> {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .filter(|id| runtime.engine().type_name(*id) == Some(name))
        .collect()
}

fn num(runtime: &Runtime, id: ObjectId, prop: &str) -> f64 {
    runtime
        .engine()
        .get_property(id, prop)
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(f64::NAN)
}

fn bval(runtime: &Runtime, id: ObjectId, prop: &str) -> bool {
    runtime
        .engine()
        .get_property(id, prop)
        .map(|v| v.is_truthy())
        .unwrap_or(false)
}

fn sval(runtime: &Runtime, id: ObjectId, prop: &str) -> String {
    runtime
        .engine()
        .get_property(id, prop)
        .map(|v| v.to_js_string())
        .unwrap_or_default()
}

fn frame_slot(runtime: &Runtime, id: ObjectId) -> u64 {
    num(runtime, id, "__kaniFrameSlot").round() as u64
}

fn invoke(runtime: &mut Runtime, id: ObjectId, method: &str, args: &[QmlValue]) {
    runtime
        .engine_mut()
        .invoke(id, method, args.to_vec())
        .unwrap_or_else(|e| panic!("invoke {method} failed: {e:?}"));
    runtime.engine_mut().flush();
}

#[test]
fn media_player_play_pause_seek_loop_signals_and_output_frame() {
    if skip("media_player_play_pause_seek_loop_signals_and_output_frame") {
        return;
    }
    let dir = TempDir::new("player");
    let video = dir.path.join("clip.mp4");
    if !make_video(&video) {
        return;
    }
    let src = video.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            width: 120; height: 80
            property int positionSignals: 0
            MediaPlayer {{
                id: player
                source: "{src}"
                videoOutput: out
                loops: 2
                onPositionChanged: positionSignals++
            }}
            VideoOutput {{ id: out; x: 0; y: 0; width: 64; height: 48 }}
            VideoFrameRelay {{ id: relay; x: 64; y: 0; width: 64; height: 48; source: player; maxFps: 60 }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_str(&qml).expect("media qml loads");
    runtime.engine_mut().flush();
    let player = find_type(&runtime, "MediaPlayer")[0];
    let out = find_type(&runtime, "VideoOutput")[0];
    let relay = find_type(&runtime, "VideoFrameRelay")[0];

    assert_eq!(num(&runtime, player, "mediaStatus"), 2.0, "loaded");
    assert_eq!(num(&runtime, player, "playbackState"), 0.0);
    assert!(bval(&runtime, player, "hasVideo"));
    let duration = num(&runtime, player, "duration");
    assert!((300.0..=500.0).contains(&duration), "duration={duration}");
    assert_eq!(num(&runtime, player, "position"), 0.0);

    let player_slot = frame_slot(&runtime, player);
    let out_slot = frame_slot(&runtime, out);
    let relay_slot = frame_slot(&runtime, relay);
    let f0 = kani_runtime::state::live_frame(player_slot).expect("initial frame");
    assert_eq!((f0.width, f0.height), (32, 24));
    assert_eq!(f0.rgba.len(), 32 * 24 * 4);
    let out_f0 = kani_runtime::state::live_frame(out_slot).expect("output frame");
    assert_eq!(out_f0.rgba, f0.rgba);
    assert!(bval(&runtime, relay, "ready"), "relay ready");

    // play + real deterministic tick advance
    invoke(&mut runtime, player, "play", &[]);
    assert_eq!(num(&runtime, player, "playbackState"), 1.0);
    assert!(bval(&runtime, player, "playing"));
    runtime.tick(100.0);
    let pos1 = num(&runtime, player, "position");
    assert!((90.0..=110.0).contains(&pos1), "pos1={pos1}");
    let f1 = kani_runtime::state::live_frame(player_slot).unwrap();
    assert_ne!(f0.rgba, f1.rgba, "frame advanced after tick");
    let out_f1 = kani_runtime::state::live_frame(out_slot).unwrap();
    assert_eq!(out_f1.rgba, f1.rgba, "videoOutput receives player frame");
    assert_eq!(kani_runtime::state::live_frame(relay_slot).unwrap().rgba, f1.rgba);
    runtime.engine_mut().flush();
    let root = runtime.root().expect("root");
    assert!(
        num(&runtime, root, "positionSignals") >= 1.0,
        "positionChanged signal dispatched"
    );

    // pause: no further position/frame advance
    invoke(&mut runtime, player, "pause", &[]);
    assert_eq!(num(&runtime, player, "playbackState"), 2.0);
    assert!(bval(&runtime, player, "paused"));
    runtime.tick(200.0);
    assert_eq!(num(&runtime, player, "position"), pos1);

    // seek absolute and relative
    invoke(&mut runtime, player, "setPosition", &[QmlValue::Number(250.0)]);
    assert_eq!(num(&runtime, player, "position"), 250.0);
    let f_seek = kani_runtime::state::live_frame(player_slot).unwrap();
    assert_ne!(f_seek.rgba, f1.rgba);
    invoke(&mut runtime, player, "seek", &[QmlValue::Number(-50.0)]);
    assert_eq!(num(&runtime, player, "position"), 200.0);

    // playbackRate scales tick advance
    runtime.engine_mut().set_property(player, "playbackRate", QmlValue::Number(2.0)).unwrap();
    invoke(&mut runtime, player, "play", &[]);
    runtime.tick(50.0);
    let pos_rate = num(&runtime, player, "position");
    assert!((290.0..=310.0).contains(&pos_rate), "rate pos={pos_rate}");

    // loops: 2 -> wrap once, then end
    invoke(&mut runtime, player, "setPosition", &[QmlValue::Number(350.0)]);
    runtime.tick(100.0); // 350 + 200 (rate 2) => 550 -> wrap to 150, loopCount 1
    assert_eq!(num(&runtime, player, "loopCount"), 1.0);
    assert_eq!(num(&runtime, player, "playbackState"), 1.0);
    let pos_wrap = num(&runtime, player, "position");
    assert!(pos_wrap < duration, "wrapped pos={pos_wrap}");
    // Consume the second pass to EndOfMedia.
    runtime.tick(1000.0);
    assert_eq!(num(&runtime, player, "mediaStatus"), 6.0);
    assert_eq!(num(&runtime, player, "playbackState"), 0.0);
    assert!(!bval(&runtime, player, "playing"));

    // stop resets position
    invoke(&mut runtime, player, "stop", &[]);
    assert_eq!(num(&runtime, player, "position"), 0.0);
    assert_eq!(num(&runtime, player, "mediaStatus"), 2.0);

    // QML `playing` property drives play/pause as well.
    runtime.engine_mut().set_property(player, "playing", QmlValue::Bool(true)).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, player, "playbackState"), 1.0);
    runtime.engine_mut().set_property(player, "playing", QmlValue::Bool(false)).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, player, "playbackState"), 2.0);
}

#[test]
fn media_player_source_change_reset_and_errors() {
    if skip("media_player_source_change_reset_and_errors") {
        return;
    }
    let dir = TempDir::new("reset");
    let video = dir.path.join("clip.mp4");
    if !make_video(&video) {
        return;
    }
    let src = video.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            property int errorEvents: 0
            MediaPlayer {{
                id: player; source: "{src}"; loops: 1
                onErrorOccurred: errorEvents++
            }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let player = find_type(&runtime, "MediaPlayer")[0];
    invoke(&mut runtime, player, "play", &[]);
    runtime.tick(150.0);
    assert!(num(&runtime, player, "position") >= 140.0);

    // Changing source resets position/state/error and reloads metadata.
    runtime.engine_mut().set_property(player, "source", QmlValue::String("test://video.800".into())).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, player, "position"), 0.0);
    assert_eq!(num(&runtime, player, "playbackState"), 0.0);
    assert_eq!(num(&runtime, player, "duration"), 800.0);
    assert_eq!(num(&runtime, player, "mediaStatus"), 2.0);
    assert_eq!(num(&runtime, player, "error"), 0.0);
    invoke(&mut runtime, player, "play", &[]);
    runtime.tick(120.0);
    assert_eq!(num(&runtime, player, "position"), 120.0);
    let slot = frame_slot(&runtime, player);
    assert!(kani_runtime::state::live_frame(slot).is_some());

    // Invalid source reports error and InvalidMedia.
    runtime.engine_mut().set_property(player, "source", QmlValue::String("/definitely/missing/clip.mp4".into())).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, player, "mediaStatus"), 7.0);
    assert_ne!(num(&runtime, player, "error"), 0.0);
    assert!(!sval(&runtime, player, "errorString").is_empty());
    assert_eq!(num(&runtime, player, "position"), 0.0);
    runtime.engine_mut().flush();
    let root = runtime.root().unwrap();
    assert!(num(&runtime, root, "errorEvents") >= 1.0, "errorOccurred signal dispatched");

    // Empty source resets to NoMedia.
    runtime.engine_mut().set_property(player, "source", QmlValue::String("".into())).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, player, "mediaStatus"), 0.0);
    assert_eq!(num(&runtime, player, "error"), 0.0);
}

#[test]
fn animated_image_uses_gif_frames_and_tick_pacing() {
    if skip("animated_image_uses_gif_frames_and_tick_pacing") {
        return;
    }
    let dir = TempDir::new("gif");
    let gif = dir.path.join("anim.gif");
    if !make_gif(&gif) {
        return;
    }
    let src = gif.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            AnimatedImage {{ id: anim; source: "{src}"; width: 24; height: 16; loops: -1 }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let anim = find_type(&runtime, "AnimatedImage")[0];
    let count = num(&runtime, anim, "frameCount");
    assert!(count >= 2.0, "frameCount={count}");
    assert_eq!(num(&runtime, anim, "currentFrame"), 0.0);
    assert_eq!(num(&runtime, anim, "status"), 1.0);
    let slot = frame_slot(&runtime, anim);
    let first = kani_runtime::state::live_frame(slot).expect("initial animated frame");

    runtime.tick(110.0);
    let frame2 = num(&runtime, anim, "currentFrame");
    assert!(frame2 >= 1.0, "currentFrame={frame2}");
    let second = kani_runtime::state::live_frame(slot).unwrap();
    assert_ne!(first.rgba, second.rgba, "animated frame advanced");

    // Pausing stops frame changes.
    runtime.engine_mut().set_property(anim, "paused", QmlValue::Bool(true)).unwrap();
    let frozen = num(&runtime, anim, "currentFrame");
    runtime.tick(300.0);
    assert_eq!(num(&runtime, anim, "currentFrame"), frozen);
    runtime.engine_mut().set_property(anim, "paused", QmlValue::Bool(false)).unwrap();

    // Infinite looping wraps back through frame 0.
    let mut saw_wrap = false;
    for _ in 0..12 {
        runtime.tick(100.0);
        if num(&runtime, anim, "currentFrame") == 0.0 {
            saw_wrap = true;
            break;
        }
    }
    assert!(saw_wrap, "animated image should loop back to frame 0");
}

#[test]
fn video_item_wallpaper_style_delivers_frames() {
    if skip("video_item_wallpaper_style_delivers_frames") {
        return;
    }
    let dir = TempDir::new("videoitem");
    let video = dir.path.join("wall.mp4");
    if !make_video(&video) {
        return;
    }
    let src = video.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            width: 100; height: 60
            Video {{
                id: bg; x: 0; y: 0; width: 100; height: 60
                source: "{src}"; autoPlay: true; loops: -1
            }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let video = find_type(&runtime, "Video")[0];
    assert_eq!(num(&runtime, video, "playbackState"), 1.0, "autoPlay");
    assert_eq!(num(&runtime, video, "mediaStatus"), 2.0);
    let slot = frame_slot(&runtime, video);
    let f0 = kani_runtime::state::live_frame(slot).expect("initial video frame");
    runtime.tick(150.0);
    let f1 = kani_runtime::state::live_frame(slot).unwrap();
    assert_ne!(f0.rgba, f1.rgba);
    assert!(num(&runtime, video, "position") >= 140.0);
}

#[test]
fn media_destroy_reload_does_not_leak_fds() {
    if skip("media_destroy_reload_does_not_leak_fds") {
        return;
    }
    let dir = TempDir::new("fd");
    let video = dir.path.join("clip.mp4");
    if !make_video(&video) {
        return;
    }
    let src = video.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            MediaPlayer {{ id: player; source: "{src}"; autoPlay: true; videoOutput: out }}
            VideoOutput {{ id: out; width: 32; height: 24 }}
        }}
        "#
    );
    let count_fds = || {
        std::fs::read_dir("/proc/self/fd")
            .map(|rd| rd.count())
            .unwrap_or(0)
    };
    let before = count_fds();
    for _ in 0..6 {
        let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
        runtime.load_str(&qml).unwrap();
        runtime.engine_mut().flush();
        runtime.tick(120.0);
        let player = find_type(&runtime, "MediaPlayer")[0];
        let slot = frame_slot(&runtime, player);
        assert!(kani_runtime::state::live_frame(slot).is_some());
        runtime.unload_root();
        assert!(kani_runtime::state::live_frame(slot).is_none(), "slot cleared on destroy");
        drop(runtime);
    }
    let after = count_fds();
    assert!(
        after <= before + 4,
        "possible FD leak: before={before} after={after}"
    );
}

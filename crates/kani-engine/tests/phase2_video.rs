// SPDX-License-Identifier: AGPL-3.0-only
//! Phase 2 end-to-end QML media -> scene -> renderer tests.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_engine::{NodeKind, ShellRuntime};
use kani_runtime::{RuntimeConfig, Screen};
use kani_session::ScreenInfo;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "kani-engine-p2-{tag}-{}-{}",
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
    ["ffmpeg", "ffprobe"].iter().all(|tool| {
        Command::new(tool)
            .arg("-version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    })
}

fn skip(test: &str) -> bool {
    if ffmpeg_available() {
        false
    } else {
        eprintln!("skipping {test}: ffmpeg/ffprobe not available");
        true
    }
}

fn run_ffmpeg(args: &[&str], out: &PathBuf) -> bool {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error"])
        .args(args)
        .arg(out)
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

fn make_video(path: &PathBuf) -> bool {
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=32x24:rate=10:duration=0.4",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ],
        path,
    )
}

fn make_gif(path: &PathBuf) -> bool {
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=24x16:rate=10:duration=0.3",
            "-vf",
            "split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse",
            "-loop",
            "0",
            "-y",
        ],
        path,
    )
}

fn video_nodes(scene: &kani_engine::Scene) -> Vec<(String, Option<(u32, u32, Vec<u8>, u64)>)> {
    // Pixels are Arc-shared now; materialize Vec only for test comparison.
    scene
        .resolve()
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Video {
                key,
                frame,
                sequence,
                ..
            } => Some((
                key.clone(),
                frame
                    .as_ref()
                    .map(|f| (f.width, f.height, f.rgba.to_vec(), *sequence)),
            )),
            _ => None,
        })
        .collect()
}

fn make_runtime() -> ShellRuntime {
    ShellRuntime::with_screens(
        RuntimeConfig::isolated(),
        &[ScreenInfo::new("DP-1", 320, 240, 1.0).primary()],
    )
}

#[test]
fn qml_media_pipeline_reaches_scene_video_nodes_and_renderer() {
    if skip("qml_media_pipeline_reaches_scene_video_nodes_and_renderer") {
        return;
    }
    let dir = TempDir::new("scene");
    let video = dir.path.join("clip.mp4");
    let gif = dir.path.join("anim.gif");
    if !make_video(&video) || !make_gif(&gif) {
        return;
    }
    let video_src = video.to_string_lossy();
    let gif_src = gif.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            width: 200; height: 100
            MediaPlayer {{ id: player; source: "{video_src}"; videoOutput: out; loops: -1 }}
            VideoOutput {{ id: out; x: 0; y: 0; width: 64; height: 48 }}
            VideoFrameRelay {{ id: relay; x: 64; y: 0; width: 64; height: 48; source: player }}
            AnimatedImage {{ id: anim; x: 0; y: 48; width: 48; height: 32; source: "{gif_src}"; loops: -1 }}
            Video {{ x: 128; y: 0; width: 64; height: 48; source: "{video_src}"; autoPlay: true; loops: -1 }}
        }}
        "#
    );
    let mut runtime = make_runtime();
    let root = runtime.load_str(&qml).expect("media shell loads");
    assert!(
        runtime
            .diagnostics()
            .iter()
            .all(|d| d.severity != qml_runtime::Severity::Error),
        "diagnostics: {:?}",
        runtime.diagnostics()
    );
    // Play the MediaPlayer via its QML method.
    let player = runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| runtime.engine().type_name(*id) == Some("MediaPlayer"))
        .unwrap();
    runtime
        .engine_mut()
        .invoke(player, "play", Vec::new())
        .expect("play");
    runtime.tick(120.0);
    runtime.tick(120.0);

    let (scene, diagnostics) = runtime.object_scene(root);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let videos = video_nodes(&scene);
    let output = videos
        .iter()
        .find(|(key, _)| key.contains("video-output:"))
        .expect("VideoOutput node");
    let relay = videos
        .iter()
        .find(|(key, _)| key.contains("video-relay:"))
        .expect("relay node");
    let (rw, rh, _, _) = relay.1.clone().expect("relay frame");
    assert_eq!((rw, rh), (32, 24));
    let (w, h, rgba, _seq) = output.1.clone().expect("VideoOutput frame");
    assert_eq!((w, h), (32, 24));
    assert_eq!(rgba.len(), 32 * 24 * 4);
    let animated = videos
        .iter()
        .find(|(key, _)| key.ends_with("anim.gif"))
        .expect("AnimatedImage node");
    let (aw, ah, _, _) = animated.1.clone().expect("AnimatedImage frame");
    assert_eq!((aw, ah), (24, 16));
    let video_item = videos
        .iter()
        .filter(|(key, _)| key.ends_with("clip.mp4"))
        .find(|(_, frame)| frame.is_some())
        .expect("Video item frame");
    assert!(video_item.1.is_some());

    // Advance QML time: scene frames change (new sequences / pixels).
    runtime.tick(150.0);
    let (scene2, _) = runtime.object_scene(root);
    let videos2 = video_nodes(&scene2);
    let output2 = videos2
        .iter()
        .find(|(key, _)| key.contains("video-output:"))
        .expect("VideoOutput node after tick");
    let (_, _, _, seq2) = output2.1.clone().expect("VideoOutput frame after tick");
    let (_, _, _, seq1) = output.1.clone().unwrap();
    assert!(
        seq2 > seq1,
        "video frame sequence must advance: {seq1} -> {seq2}"
    );
    let animated2 = videos2
        .iter()
        .find(|(key, _)| key.ends_with("anim.gif"))
        .expect("AnimatedImage node after tick");
    let (_, _, anim_px2, anim_seq2) = animated2.1.clone().unwrap();
    let (_, _, anim_px1, anim_seq1) = animated.1.clone().unwrap();
    assert!(
        anim_seq2 > anim_seq1 || anim_px2 != anim_px1,
        "AnimatedImage frame must advance"
    );

    // Render the scene through the headless wgpu renderer when available.
    match kani_engine::Renderer::new_headless(200, 100) {
        Ok(mut renderer) => {
            let pixels = renderer
                .render_to_rgba(&scene2)
                .expect("render media scene");
            assert_eq!(pixels.len(), 200 * 100 * 4);
            assert!(renderer.stats().video_frames_uploaded >= 1);
            assert!(renderer.video_texture_count() >= 1);
        }
        Err(err) => eprintln!("skipping GPU render assertion: no wgpu adapter ({err})"),
    }
}

#[test]
fn wallpaper_panel_with_video_output_delivers_frames_in_window_scene() {
    if skip("wallpaper_panel_with_video_output_delivers_frames_in_window_scene") {
        return;
    }
    let dir = TempDir::new("wallpaper");
    let video = dir.path.join("wall.mp4");
    if !make_video(&video) {
        return;
    }
    let video_src = video.to_string_lossy();
    let qml = format!(
        r##"
        import QtQuick
        import QtMultimedia
        import Quickshell
        import Quickshell.Wayland
        ShellRoot {{
            PanelWindow {{
                id: wallpaper
                screen: Quickshell.screens[0]
                color: "transparent"
                exclusiveZone: -2
                implicitWidth: 320
                implicitHeight: 240
                anchors {{ top: true; bottom: true; left: true; right: true }}
                WlrLayershell.layer: WlrLayer.Background
                WlrLayershell.namespace: "wallpaper"
                MediaPlayer {{
                    id: player
                    source: "{video_src}"
                    autoPlay: true
                    loops: -1
                    videoOutput: out
                }}
                VideoOutput {{ id: out; x: 0; y: 0; width: 320; height: 240 }}
            }}
        }}
        "##
    );
    let mut runtime = make_runtime();
    runtime.load_str(&qml).expect("wallpaper shell loads");
    runtime.flush();
    runtime.tick(150.0);
    let manifest = runtime.manifest();
    let wallpaper = manifest
        .windows
        .iter()
        .find(|w| w.role == "wallpaper")
        .expect("wallpaper window");
    let (scene, diagnostics) = runtime.window_scene(wallpaper.object, Some(320.0), Some(240.0));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let videos = video_nodes(&scene);
    assert!(
        videos.iter().any(|(_, frame)| frame
            .as_ref()
            .is_some_and(|(w, h, px, _)| *w == 32 && *h == 24 && px.len() == 32 * 24 * 4)),
        "wallpaper scene should contain decoded VideoOutput frame: {videos:?}"
    );
    let _ = Screen::default();
}

fn open_fd_count() -> Option<usize> {
    std::fs::read_dir("/proc/self/fd")
        .ok()
        .map(|entries| entries.count())
}

#[test]
fn video_frame_updates_mark_runtime_frame_dirty() {
    if skip("video_frame_updates_mark_runtime_frame_dirty") {
        return;
    }
    let dir = TempDir::new("dirty");
    let video = dir.path.join("clip.mp4");
    if !make_video(&video) {
        return;
    }
    let video_src = video.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            width: 160; height: 80
            MediaPlayer {{ id: player; source: "{video_src}"; autoPlay: true; loops: -1; videoOutput: out }}
            VideoOutput {{ id: out; x: 0; y: 0; width: 64; height: 48 }}
            Video {{ x: 64; y: 0; width: 64; height: 48; source: "{video_src}"; autoPlay: true; loops: -1 }}
        }}
        "#
    );
    let mut runtime = make_runtime();
    runtime.load_str(&qml).expect("media shell loads");
    runtime.flush();
    // Drain the initial load dirty state.
    let _ = runtime.take_frame_dirty();
    runtime.tick(150.0);
    runtime.flush();
    assert!(
        runtime.take_frame_dirty(),
        "a decoded video frame update must mark the shell frame dirty"
    );
    // An unchanged static scene should eventually settle clean.
    let mut runtime = make_runtime();
    runtime
        .load_str("import QtQuick\nRectangle { width: 32; height: 32; color: \"#112233\" }\n")
        .expect("static loads");
    runtime.flush();
    let _ = runtime.take_frame_dirty();
    runtime.flush();
    assert!(
        !runtime.take_frame_dirty(),
        "static flush must not stay dirty"
    );
}

#[test]
fn repeated_video_framebuffer_create_destroy_does_not_leak_fds() {
    if skip("repeated_video_framebuffer_create_destroy_does_not_leak_fds") {
        return;
    }
    let dir = TempDir::new("fdleak");
    let video = dir.path.join("clip.mp4");
    if !make_video(&video) {
        return;
    }
    let video_src = video.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            width: 128; height: 64
            MediaPlayer {{ id: player; source: "{video_src}"; autoPlay: true; loops: -1; videoOutput: out }}
            VideoOutput {{ id: out; x: 0; y: 0; width: 64; height: 48 }}
            VideoFrameRelay {{ id: relay; x: 64; y: 0; width: 64; height: 48; source: player }}
        }}
        "#
    );
    let make_generation = || {
        let mut runtime = make_runtime();
        runtime.load_str(&qml).expect("media shell loads");
        runtime.tick(120.0);
        runtime.flush();
        drop(runtime);
    };
    // Warm up lazily-initialized process resources (fonts/thread pools/etc.).
    make_generation();
    let before = open_fd_count();
    for _ in 0..6 {
        make_generation();
    }
    if let (Some(before), Some(after)) = (before, open_fd_count()) {
        assert!(
            after <= before + 4,
            "repeated video framebuffer create/destroy leaked fds: {before} -> {after}"
        );
    }
}

#[test]
fn live_video_frame_slot_update_marks_shell_dirty_without_ffmpeg() {
    use kani_runtime::state::{
        LiveVideoFrame, alloc_live_frame_slot, clear_live_frame_slot, store_live_frame,
    };
    use qml_runtime::QmlValue;
    use std::sync::Arc;

    let mut runtime = make_runtime();
    runtime
        .load_str("import QtQuick\nItem { width: 16; height: 16 }\n")
        .expect("static shell loads");
    runtime.flush();
    let _ = runtime.take_frame_dirty();

    let root = runtime.engine().root().expect("root");
    let slot = alloc_live_frame_slot();
    runtime
        .engine_mut()
        .set_property(root, "__kaniFrameSlot", QmlValue::Number(slot as f64))
        .expect("slot property");
    runtime.flush();
    let _ = runtime.take_frame_dirty();

    // Publishing a frame into the runtime slot does not touch any QML
    // property; the shell's video revision tracking must still mark dirty.
    store_live_frame(
        slot,
        Arc::new(LiveVideoFrame {
            width: 1,
            height: 1,
            rgba: Arc::from(vec![255, 0, 0, 255].into_boxed_slice()),
            sequence: 99,
        }),
    );
    runtime.flush();
    assert!(
        runtime.take_frame_dirty(),
        "live video frame slot update must mark shell dirty"
    );
    clear_live_frame_slot(slot);
}

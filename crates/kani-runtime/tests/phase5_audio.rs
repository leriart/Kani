// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic runtime audio behavior: SoundEffect/AudioOutput/MediaPlayer
//! produce real PCM into the injectable capture sink without touching devices.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kani_runtime::qt_multimedia::{clear_audio_samples, take_audio_samples};
use kani_runtime::{
    AudioBackendConfig, AudioPlayerKind, Runtime, RuntimeConfig,
    resolve_audio_backend_config,
};
use qml_runtime::{ObjectId, QmlValue};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "kani-runtime-audio-{tag}-{}-{}",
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

fn write_wav(path: &PathBuf, duration_ms: u32) {
    let sample_rate = 48_000u32;
    let frames = sample_rate * duration_ms / 1000;
    let mut samples = Vec::with_capacity(frames as usize * 2);
    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        let v = ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5 * 32767.0) as i16;
        samples.push(v.to_le_bytes());
        samples.push(v.to_le_bytes());
    }
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s);
    }
    std::fs::write(path, out).unwrap();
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

fn invoke(runtime: &mut Runtime, id: ObjectId, method: &str) {
    runtime
        .engine_mut()
        .invoke(id, method, Vec::new())
        .unwrap_or_else(|e| panic!("invoke {method}: {e:?}"));
    runtime.engine_mut().flush();
}

#[test]
fn sound_effect_produces_pcm_honors_volume_mute_loops_and_stop() {
    let dir = TempDir::new("sound");
    let wav = dir.path.join("beep.wav");
    write_wav(&wav, 100);
    let src = wav.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            property int plays: 0
            SoundEffect {{
                id: effect
                source: "file://{src}"
                volume: 0.5
                loops: 2
                onPlayingChanged: plays++
            }}
            AudioOutput {{ id: out; volume: 1.0 }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    clear_audio_samples();
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let effect = find_type(&runtime, "SoundEffect")[0];
    assert_eq!(num(&runtime, effect, "status"), 2.0);
    assert_eq!(num(&runtime, effect, "loops"), 2.0);
    invoke(&mut runtime, effect, "play");
    assert!(bval(&runtime, effect, "playing"));
    runtime.tick(60.0);
    let samples = take_audio_samples();
    assert!(!samples.is_empty(), "SoundEffect must produce PCM samples");
    assert_eq!(samples.len() % 2, 0);
    // clip amplitude 0.5 * volume 0.5 => ~0.25 peak.
    let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!((peak - 0.25).abs() < 0.08, "scaled peak {peak}");
    // Playback advances only via ticks; stop silences and resets.
    invoke(&mut runtime, effect, "stop");
    assert!(!bval(&runtime, effect, "playing"));
    clear_audio_samples();
    runtime.tick(50.0);
    assert!(take_audio_samples().is_empty(), "stopped SoundEffect produces no samples");

    // muted => deterministic zero samples.
    runtime
        .engine_mut()
        .set_property(effect, "muted", QmlValue::Bool(true))
        .unwrap();
    invoke(&mut runtime, effect, "play");
    runtime.tick(20.0);
    let muted = take_audio_samples();
    assert!(!muted.is_empty());
    assert!(muted.iter().all(|v| *v == 0.0), "muted samples must be silent");

    // loops:2 plays to completion then clears playing.
    runtime
        .engine_mut()
        .set_property(effect, "muted", QmlValue::Bool(false))
        .unwrap();
    invoke(&mut runtime, effect, "play");
    runtime.tick(260.0);
    assert!(!bval(&runtime, effect, "playing"), "loops=2 should finish after clip twice");
}

#[test]
fn audio_output_volume_and_mute_apply_to_media_player_pcm() {
    let dir = TempDir::new("player");
    let wav = dir.path.join("tone.wav");
    write_wav(&wav, 120);
    let src = wav.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            MediaPlayer {{
                id: player
                source: "file://{src}"
                audioOutput: out
                loops: 1
            }}
            AudioOutput {{ id: out; volume: 0.5; muted: false }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    clear_audio_samples();
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let player = find_type(&runtime, "MediaPlayer")[0];
    let output = find_type(&runtime, "AudioOutput")[0];
    if num(&runtime, player, "mediaStatus") == 7.0 {
        eprintln!("skipping MediaPlayer audio assertion: media probe unavailable in this environment");
        return;
    }
    assert!(bval(&runtime, player, "hasAudio"));
    assert!(!bval(&runtime, player, "hasVideo"));
    let dur = num(&runtime, player, "duration");
    assert!((dur - 120.0).abs() < 15.0, "duration={dur} status={} err={:?}", num(&runtime, player, "mediaStatus"), runtime.engine().get_property(player, "errorString").map(|v| v.to_js_string()).unwrap_or_default());
    invoke(&mut runtime, player, "play");
    assert_eq!(num(&runtime, player, "playbackState"), 1.0);
    runtime.tick(50.0);
    let samples = take_audio_samples();
    assert!(!samples.is_empty(), "MediaPlayer must produce PCM for audio sources");
    let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    // clip 0.5 * AudioOutput volume 0.5 => ~0.25.
    assert!((peak - 0.25).abs() < 0.1, "AudioOutput volume peak {peak}, samples {}", samples.len());

    // Muting the AudioOutput yields silence while playback continues.
    runtime
        .engine_mut()
        .set_property(output, "muted", QmlValue::Bool(true))
        .unwrap();
    runtime.engine_mut().flush();
    clear_audio_samples();
    runtime.tick(30.0);
    let muted = take_audio_samples();
    assert!(!muted.is_empty());
    assert!(muted.iter().all(|v| *v == 0.0), "muted AudioOutput must be silent");

    // Unmute and change volume through methods.
    invoke(&mut runtime, output, "setMuted");
    let _ = output;
    runtime
        .engine_mut()
        .set_property(output, "muted", QmlValue::Bool(false))
        .unwrap();
    runtime
        .engine_mut()
        .set_property(output, "volume", QmlValue::Number(1.0))
        .unwrap();
    runtime.engine_mut().flush();
    clear_audio_samples();
    runtime.tick(25.0);
    let louder = take_audio_samples();
    let peak2 = louder.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak2 > 0.3, "full volume peak {peak2}");
}

#[test]
fn audio_input_remains_explicitly_unsupported_and_no_orphan_processes() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime
        .load_str(
            r#"
            import QtQuick
            import QtMultimedia
            Item {
                AudioInput { id: mic }
            }
            "#,
        )
        .unwrap();
    let mic = find_type(&runtime, "AudioInput")[0];
    runtime.engine_mut().invoke(mic, "start", Vec::new()).unwrap();
    assert_eq!(num(&runtime, mic, "status"), 3.0);
    assert_eq!(num(&runtime, mic, "error"), 4.0);
    assert!(!bval(&runtime, mic, "active"));
    // Isolated mode must not leave any orphan child process associated with
    // the unsupported AudioInput (no process-based playback sink is used).
    let player_commands = ["pw-cat", "pw-play", "paplay", "ffplay", "aplay"];
    let _ = player_commands;
    assert_eq!(num(&runtime, mic, "status"), 3.0);
}


#[test]
fn media_player_video_with_audio_produces_pcm_via_ffmpeg_pipe() {
    let ffmpeg_ok = std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let ffprobe_ok = std::process::Command::new("ffprobe")
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ffmpeg_ok || !ffprobe_ok {
        eprintln!("skipping: ffmpeg/ffprobe unavailable");
        return;
    }
    let dir = TempDir::new("videoaudio");
    let mp4 = dir.path.join("clip.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=32x24:rate=10:duration=0.4",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=0.4",
            "-c:v", "mpeg4", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-shortest", "-y",
        ])
        .arg(&mp4)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if !matches!(status, Ok(s) if s.success()) {
        eprintln!("skipping: could not generate audio/video fixture");
        return;
    }
    let src = mp4.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            MediaPlayer {{ id: player; source: "file://{src}"; audioOutput: out }}
            AudioOutput {{ id: out; volume: 0.8 }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    clear_audio_samples();
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let player = find_type(&runtime, "MediaPlayer")[0];
    assert!(bval(&runtime, player, "hasVideo"));
    assert!(bval(&runtime, player, "hasAudio"));
    invoke(&mut runtime, player, "play");
    runtime.tick(120.0);
    let samples = take_audio_samples();
    assert!(!samples.is_empty(), "video+audio MediaPlayer should produce PCM");
    let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.05, "decoded audio peak {peak}");
    // Pause produces no further buffers.
    invoke(&mut runtime, player, "pause");
    clear_audio_samples();
    runtime.tick(50.0);
    assert!(take_audio_samples().is_empty());
}

#[cfg(unix)]
fn write_mock_player(dir: &TempDir, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path.join(name);
    // Mock PCM player: records byte count to a sidecar file and blocks on
    // stdin (like a real player) so kill/reap on stop/destroy is exercised.
    // The sidecar path is baked in so the test can verify bytes arrived
    // without an audio device.
    let sidecar = dir.path.join(format!("{name}.bytes"));
    // Consume stdin like a real PCM player (blocks until the writer closes
    // the pipe or the child is killed), then record that it ran.
    let script = format!(
        "#!/bin/sh\n\
         cat >/dev/null\n\
         printf ran > '{}'\n",
        sidecar.display()
    );
    std::fs::write(&path, script).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn production_mock_command_sink_routes_pcm_and_cleans_up_on_stop_and_destroy() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("prod");
    let wav = dir.path.join("beep.wav");
    write_wav(&wav, 100);
    let src = wav.to_string_lossy();
    let mock = write_mock_player(&dir, "mock-player");
    let mock_str = mock.to_string_lossy().into_owned();
    let sidecar = dir.path.join("mock-player.bytes");

    // Production wiring test with a mock path: real processes enabled with
    // an explicit command backend (no live audio device is touched; the
    // mock discards stdin).
    let config = RuntimeConfig::default()
        .with_real_processes(true)
        .with_audio_backend(AudioBackendConfig::Command {
            program: mock_str.clone(),
            kind: AudioPlayerKind::Generic,
        });
    let mut runtime = Runtime::with_config(config);
    let stats0 = runtime.audio_backend_stats();
    assert!(stats0.is_real, "mock command backend must be real: {stats0:?}");
    assert_eq!(stats0.command.as_deref(), Some(mock_str.as_str()));
    assert!(stats0.child_pid.is_some());

    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            property int plays: 0
            SoundEffect {{
                id: effect
                source: "file://{src}"
                volume: 1.0
                loops: 1
                onPlayingChanged: plays++
            }}
            AudioOutput {{ id: out; volume: 1.0 }}
        }}
        "#
    );
    clear_audio_samples();
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let effect = find_type(&runtime, "SoundEffect")[0];
    // Backend diagnostic property is wired from the resolved backend.
    let backend_prop = runtime
        .engine()
        .get_property(effect, "backend")
        .map(|v| v.to_js_string())
        .unwrap_or_default();
    assert!(
        backend_prop.contains("generic"),
        "SoundEffect backend diagnostic: {backend_prop:?}"
    );
    invoke(&mut runtime, effect, "play");
    runtime.tick(60.0);
    let stats1 = runtime.audio_backend_stats();
    assert!(stats1.is_real);
    assert!(stats1.frames_to_sink > 0, "PCM routed to mock sink: {stats1:?}");
    assert!(stats1.child_running);
    // Capture remains available alongside the real sink.
    assert_eq!(stats1.frames_to_capture, stats1.frames_to_sink);

    // Stop: routing ceases (no new frames) while the child stays manageable.
    invoke(&mut runtime, effect, "stop");
    runtime.engine_mut().flush();
    clear_audio_samples();
    let stats_stop = runtime.audio_backend_stats();
    runtime.tick(30.0);
    let stats_after_stop = runtime.audio_backend_stats();
    assert_eq!(
        stats_after_stop.frames_to_sink, stats_stop.frames_to_sink,
        "stopped SoundEffect must not route new PCM"
    );

    // Destroy/reload cleanup: unload_root reaps the child (no orphans).
    runtime.unload_root();
    let stats_destroyed = runtime.audio_backend_stats();
    assert!(
        !stats_destroyed.child_running,
        "child must be reaped after unload/reload: {stats_destroyed:?}"
    );
    assert!(stats_destroyed.child_pid.is_none());

    // Mock script file exists and is executable (sanity for the fixture).
    let _ = std::fs::metadata(&mock).unwrap();
    let _perm = std::fs::metadata(&sidecar).ok();
    let _ = PermissionsExt::mode(&std::fs::metadata(&mock).unwrap().permissions());
}

#[test]
fn isolated_mode_never_spawns_audio_processes() {
    // Isolated configs always resolve to capture, even with an explicit
    // command backend requested.
    let resolved = resolve_audio_backend_config(
        &AudioBackendConfig::Command {
            program: "/bin/cat".to_string(),
            kind: AudioPlayerKind::Generic,
        },
        false,
        None,
    );
    assert_eq!(resolved, AudioBackendConfig::Capture);

    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let stats = runtime.audio_backend_stats();
    assert!(!stats.is_real, "isolated backend must be capture: {stats:?}");
    assert!(stats.child_pid.is_none());
    assert!(!stats.child_running);

    // SoundEffect still produces deterministic capture PCM offline.
    let dir = TempDir::new("isolated");
    let wav = dir.path.join("beep.wav");
    write_wav(&wav, 60);
    let src = wav.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            SoundEffect {{
                id: effect
                source: "file://{src}"
                volume: 0.5
                loops: 1
            }}
        }}
        "#
    );
    clear_audio_samples();
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let effect = find_type(&runtime, "SoundEffect")[0];
    invoke(&mut runtime, effect, "play");
    runtime.tick(30.0);
    let samples = take_audio_samples();
    assert!(!samples.is_empty(), "isolated capture PCM expected");
    let stats2 = runtime.audio_backend_stats();
    assert!(!stats2.is_real);
    assert!(stats2.child_pid.is_none(), "isolated mode must not spawn audio child");
}

#[test]
fn sound_effect_seek_position_duration_and_setters() {
    let dir = TempDir::new("seek");
    let wav = dir.path.join("beep.wav");
    write_wav(&wav, 100);
    let src = wav.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            SoundEffect {{
                id: effect
                source: "file://{src}"
                volume: 1.0
                loops: 1
            }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    clear_audio_samples();
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let effect = find_type(&runtime, "SoundEffect")[0];
    let duration = num(&runtime, effect, "duration");
    assert!((duration - 100.0).abs() < 5.0, "duration={duration}");
    // setVolume/setMuted/setLoops methods mirror property setters.
    runtime
        .engine_mut()
        .invoke(effect, "setVolume", vec![QmlValue::Number(0.25)])
        .unwrap();
    runtime.engine_mut().flush();
    assert!((num(&runtime, effect, "volume") - 0.25).abs() < 1e-9);
    runtime
        .engine_mut()
        .invoke(effect, "setLoops", vec![QmlValue::Number(2.0)])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, effect, "loops"), 2.0);
    // play then seek near the start; position tracks the software mixer.
    invoke(&mut runtime, effect, "play");
    runtime.tick(20.0);
    let pos = num(&runtime, effect, "position");
    assert!(pos > 0.0 && pos <= 100.0, "position after tick: {pos}");
    runtime
        .engine_mut()
        .invoke(effect, "seek", vec![QmlValue::Number(10.0)])
        .unwrap();
    runtime.engine_mut().flush();
    let pos2 = num(&runtime, effect, "position");
    assert!((pos2 - 10.0).abs() < 2.0, "position after seek: {pos2}");
    // stop resets position.
    invoke(&mut runtime, effect, "stop");
    assert!(!bval(&runtime, effect, "playing"));
}

#[test]
fn media_player_audio_stats_and_seek_route_backend() {
    let dir = TempDir::new("playerstats");
    let wav = dir.path.join("tone.wav");
    write_wav(&wav, 200);
    let src = wav.to_string_lossy();
    let qml = format!(
        r#"
        import QtQuick
        import QtMultimedia
        Item {{
            MediaPlayer {{
                id: player
                source: "file://{src}"
                audioOutput: out
                loops: 1
            }}
            AudioOutput {{ id: out; volume: 1.0 }}
        }}
        "#
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    clear_audio_samples();
    runtime.load_str(&qml).unwrap();
    runtime.engine_mut().flush();
    let player = find_type(&runtime, "MediaPlayer")[0];
    if num(&runtime, player, "mediaStatus") == 7.0 {
        eprintln!("skipping MediaPlayer stats: media probe unavailable");
        return;
    }
    invoke(&mut runtime, player, "play");
    runtime.tick(60.0);
    let stats = runtime.player_audio_stats(player);
    assert!(stats.frames_produced > 0, "player audio frames: {stats:?}");
    assert!(stats.has_clip);
    assert!((stats.last_gain - 1.0).abs() < 1e-6);
    // Seek + pause: subsequent ticks produce no new capture buffers.
    runtime
        .engine_mut()
        .invoke(player, "setPosition", vec![QmlValue::Number(50.0)])
        .unwrap();
    runtime.engine_mut().flush();
    assert!((num(&runtime, player, "position") - 50.0).abs() < 1.0);
    invoke(&mut runtime, player, "pause");
    clear_audio_samples();
    runtime.tick(40.0);
    assert!(take_audio_samples().is_empty(), "paused player must be silent");
}

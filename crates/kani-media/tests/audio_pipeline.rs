// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic software audio tests (no audio device or live process).

use kani_media::{
    AudioBackendKind, AudioFormat, AudioMixer, AudioSink, CommandAudioSink, MemoryAudioSink,
    NullAudioSink, PcmClip, PlayerCommandKind, SoftwareAudioPlayer, decode_audio_source,
    decode_audio_with_ffmpeg, decode_raw_pcm, decode_wav_bytes, decode_wav_file,
    ffmpeg_tools_available, resolve_audio_backend_with, synthesize_tone,
};

fn wav_16bit_stereo(sample_rate: u32, samples: &[i16]) -> Vec<u8> {
    let channels = 2u16;
    let bits = 16u16;
    let block_align = channels * bits / 8;
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * block_align as u32).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[test]
fn wav_decode_wav_file_and_raw_pcm() {
    // 8 frames stereo at 48kHz: left +16384 (0.5), right -16384 (-0.5)
    let mut interleaved = Vec::new();
    for _ in 0..8 {
        interleaved.push(16384i16);
        interleaved.push(-16384i16);
    }
    let bytes = wav_16bit_stereo(48_000, &interleaved);
    let clip = decode_wav_bytes(&bytes).unwrap();
    assert_eq!(clip.format, AudioFormat::new(48_000, 2));
    assert_eq!(clip.frames(), 8);
    assert!((clip.samples[0] - 0.5).abs() < 1e-3);
    assert!((clip.samples[1] + 0.5).abs() < 1e-3);

    let dir = std::env::temp_dir().join(format!("kani-media-audio-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tone.wav");
    std::fs::write(&path, &bytes).unwrap();
    let from_file = decode_wav_file(&path.to_string_lossy()).unwrap();
    assert_eq!(from_file, clip);
    let raw = decode_raw_pcm(vec![0.1, -0.1, 0.25, -0.25], AudioFormat::new(1000, 2));
    assert_eq!(raw.frames(), 2);
    let _ = std::fs::remove_dir_all(&dir);

    // Malformed data errors clearly instead of panicking.
    assert!(decode_wav_bytes(b"notawav").is_err());
    assert!(decode_wav_bytes(b"RIFF\x00\x00\x00\x00WAVE").is_err());
}

#[test]
fn tone_stereo_preview_and_test_uri() {
    let fmt = AudioFormat::new(48_000, 2);
    let tone = synthesize_tone(fmt, 440.0, 20, 0.5);
    assert_eq!(tone.frames(), 960);
    assert_eq!(tone.duration_ms(), 20);
    let decoded = decode_audio_source("test://tone220:audio40", fmt).unwrap();
    assert!(decoded.frames() >= 1900);
    assert!(!decoded.is_empty());
    let peak = tone.samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!((peak - 0.5).abs() < 0.03, "peak {peak}");
}

#[test]
fn software_player_mix_volume_mute_loops_position_and_sink_samples() {
    let fmt = AudioFormat::new(48_000, 2);
    // 10ms clip = 480 frames at 0.5 amplitude.
    let clip = synthesize_tone(fmt, 100.0, 10, 0.5);
    let sink = Box::new(MemoryAudioSink::new());
    let mut player = SoftwareAudioPlayer::new(fmt, sink);
    player.load_clip(clip.clone());
    player.set_loops(1); // one additional loop => two passes total
    player.set_volume(0.5);
    player.play();
    assert!(player.is_playing());
    assert_eq!(player.duration_ms(), 10);
    // Render 15ms (720 frames): first 480 frames at 0.25 amp, next 240 from loop.
    let out = player.render_ms(15);
    assert_eq!(out.len(), 720 * 2);
    assert_eq!(player.mixer.sink.is_real(), false);
    let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!((peak - 0.25).abs() < 0.05, "scaled peak {peak}");
    assert!(player.is_playing(), "still playing second loop");
    // Render rest of second loop and finish.
    let _ = player.render_ms(10);
    assert!(!player.is_playing(), "loop count exhausted");
    assert_eq!(player.position_ms(), 10);

    // Mute produces silence, stop resets position.
    player.set_loops(0);
    player.play();
    player.set_muted(true);
    let muted = player.render_ms(5);
    assert!(!muted.is_empty());
    assert!(muted.iter().all(|v| *v == 0.0));
    player.set_muted(false);
    player.stop();
    assert!(!player.is_playing());
    assert_eq!(player.position_ms(), 0);

    // AudioMixer mixes two voices and clamps.
    let sink = Box::new(MemoryAudioSink::new());
    let mut mixer = AudioMixer::new(fmt, sink);
    let v1 = mixer.add_voice(PcmClip::new(fmt, vec![0.7; 4 * 2]));
    let v2 = mixer.add_voice(PcmClip::new(fmt, vec![0.7; 4 * 2]));
    for v in [v1, v2] {
        let voice = mixer.voice_mut(v).unwrap();
        voice.playing = true;
    }
    let mixed = mixer.render(4);
    assert_eq!(mixed.len(), 8);
    assert!(mixed.iter().all(|v| (*v - 1.0).abs() < 1e-5), "clamped mix {mixed:?}");
    assert_eq!(mixer.total_frames_rendered(), 4);
    assert!(!mixer.any_playing());
}

#[test]
fn injectable_sink_trait_and_real_sink_availability_probe() {
    #[derive(Debug)]
    struct CountingSink(usize);
    impl AudioSink for CountingSink {
        fn write(&mut self, _format: AudioFormat, samples: &[f32]) {
            self.0 += samples.len();
        }
    }
    let mut mixer = AudioMixer::new(AudioFormat::default(), Box::new(CountingSink(0)));
    let idx = mixer.add_voice(PcmClip::new(AudioFormat::default(), vec![0.25; 8]));
    mixer.voice_mut(idx).unwrap().playing = true;
    mixer.render(4);
    assert_eq!(mixer.voice(idx).unwrap().position_frames, 4);
    let mut null = NullAudioSink;
    null.write(AudioFormat::default(), &[0.0; 4]);
    assert!(!null.is_real());
    // Probing availability must not spawn any process.
    let _ = kani_media::available_player_command();
}

#[test]
fn ffmpeg_pcm_pipe_decode_when_available() {
    if !ffmpeg_tools_available() {
        eprintln!("skipping: ffmpeg/ffprobe not available");
        return;
    }
    let fmt = AudioFormat::new(48_000, 2);
    let dir = std::env::temp_dir().join(format!("kani-media-ffaudio-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wav_path = dir.join("tone.wav");
    let mut samples = Vec::new();
    for i in 0..(48_000 / 5) {
        let t = i as f32 / 48_000.0;
        let v = ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.4 * 32767.0) as i16;
        samples.push(v);
        samples.push(v);
    }
    std::fs::write(&wav_path, wav_16bit_stereo(48_000, &samples)).unwrap();
    // Decode via FFmpeg pipe (file has .bin extension to force the pipe path).
    let bin_path = dir.join("tone.bin");
    std::fs::write(&bin_path, std::fs::read(&wav_path).unwrap()).unwrap();
    let clip = decode_audio_with_ffmpeg(&bin_path.to_string_lossy(), fmt).unwrap();
    assert!(clip.frames() > 8000, "decoded frames {}", clip.frames());
    let peak = clip.samples.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.2 && peak <= 0.6, "peak {peak}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(&wav_path);
}

#[test]
fn backend_resolution_capture_fallback_and_explicit_command() {
    // Isolated/tests: never real.
    assert_eq!(
        resolve_audio_backend_with(false, Some("pw-play"), Some("/bin/cat"), None),
        AudioBackendKind::Capture
    );
    // Explicit capture override wins over PATH detection.
    assert_eq!(
        resolve_audio_backend_with(true, Some("capture"), None, Some("/usr/bin")),
        AudioBackendKind::Capture
    );
    // Unknown backend label deterministically falls back to capture.
    assert_eq!(
        resolve_audio_backend_with(true, Some("nonsense-backend"), None, Some("/usr/bin")),
        AudioBackendKind::Capture
    );
    // Explicit sink path: kind inferred from file name.
    assert_eq!(
        resolve_audio_backend_with(true, None, Some("/tmp/mock/pw-play"), None),
        AudioBackendKind::Command {
            kind: PlayerCommandKind::PwPlay,
            program: "/tmp/mock/pw-play".to_string(),
        }
    );
    assert_eq!(
        resolve_audio_backend_with(true, None, Some("/tmp/mock/my-player"), None),
        AudioBackendKind::Command {
            kind: PlayerCommandKind::Generic,
            program: "/tmp/mock/my-player".to_string(),
        }
    );
    // Player label with a mock PATH directory.
    let dir = std::env::temp_dir().join(format!("kani-media-backend-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("paplay"), b"#!/bin/sh\ncat >/dev/null\n").unwrap();
    let path = dir.to_string_lossy().into_owned();
    assert_eq!(
        resolve_audio_backend_with(true, Some("paplay"), None, Some(&path)),
        AudioBackendKind::Command {
            kind: PlayerCommandKind::PaPlay,
            program: "paplay".to_string(),
        }
    );
    // Label whose program is absent from the mock PATH falls back.
    assert_eq!(
        resolve_audio_backend_with(true, Some("pw-play"), None, Some(&path)),
        AudioBackendKind::Capture
    );
    // auto detection picks the mock paplay (skipping absent pw-*).
    assert_eq!(
        resolve_audio_backend_with(true, Some("auto"), None, Some(&path)),
        AudioBackendKind::Command {
            kind: PlayerCommandKind::PaPlay,
            program: "paplay".to_string(),
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn command_sink_mock_child_cleanup_and_stats() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("kani-media-cmdsink-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mock = dir.join("mock-player");
    std::fs::write(&mock, "#!/bin/sh\ncat >/dev/null\n").unwrap();
    let mut perms = std::fs::metadata(&mock).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&mock, perms).unwrap();
    let fmt = AudioFormat::new(48_000, 2);
    let mut sink = CommandAudioSink::with_command(
        fmt,
        PlayerCommandKind::Generic,
        &mock.to_string_lossy(),
    )
    .expect("mock command sink spawns");
    assert!(sink.is_real());
    assert!(sink.child_pid() > 0);
    sink.write(fmt, &[0.25, -0.25, 0.5, -0.5]);
    let stats = sink.stats();
    assert_eq!(stats.written_frames, 2);
    assert!(!stats.failed);
    assert_eq!(stats.label, format!("generic:{}", mock.display()));
    // Explicit shutdown kills/reaps; drop after shutdown is a no-op.
    sink.shutdown();
    assert!(!sink.child_running());
    drop(sink);
    // Missing program yields no sink (deterministic fallback upstream).
    assert!(
        CommandAudioSink::with_command(
            fmt,
            PlayerCommandKind::Generic,
            "/nonexistent/kani-mock-player",
        )
        .is_none()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn software_player_seek_and_stats() {
    let fmt = AudioFormat::new(48_000, 2);
    let clip = synthesize_tone(fmt, 440.0, 100, 0.5);
    let mut player = SoftwareAudioPlayer::new(fmt, Box::new(MemoryAudioSink::new()));
    player.load_clip(clip);
    player.play();
    let _ = player.render_ms(20);
    assert!(player.position_ms() > 0);
    player.seek_ms(10);
    assert!((player.position_ms() as i64 - 10).abs() <= 1);
    player.seek_fraction(0.5);
    assert!((player.position_ms() as i64 - 50).abs() <= 1);
    player.set_volume(0.5);
    assert_eq!(player.volume(), 0.5);
    player.set_muted(true);
    assert!(player.muted());
    player.set_loops(2);
    assert_eq!(player.loops(), 2);
    let stats = player.sink_stats();
    assert!(!stats.is_real);
    assert_eq!(stats.label, "memory");
    player.clear_and_shutdown();
    assert_eq!(player.duration_ms(), 0);
}

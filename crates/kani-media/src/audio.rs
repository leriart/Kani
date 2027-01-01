// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust software audio pipeline: PCM decoding (WAV/raw/FFmpeg pipe),
//! mixing with volume/mute/loop/position state, and deterministic injectable
//! sinks plus an optional real command-line playback sink.
//!
//! The default sink is [`NullAudioSink`] (no device access). Tests inject a
//! [`MemoryAudioSink`] to inspect the exact PCM buffers produced. Real
//! playback is only attempted when a caller explicitly constructs
//! [`CommandAudioSink::new`] (the runtime gates this on
//! `RuntimeConfig::allow_real_processes`), and the child process/FDs are
//! always killed/waited on drop.

use std::fmt;
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};

/// PCM sample format description (interleaved f32 samples).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

impl AudioFormat {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            channels: channels.max(1),
        }
    }

    pub fn frame_count_from_ms(&self, ms: u64) -> usize {
        ((ms as u128 * self.sample_rate as u128) / 1000) as usize
    }
}

/// Decoded or synthesized interleaved f32 PCM clip in `0..=1` (or signed).
#[derive(Clone, Debug, PartialEq)]
pub struct PcmClip {
    pub format: AudioFormat,
    pub samples: Vec<f32>,
}

impl PcmClip {
    pub fn new(format: AudioFormat, samples: Vec<f32>) -> Self {
        let channels = format.channels.max(1) as usize;
        let usable = samples.len() - samples.len() % channels;
        Self {
            format,
            samples: samples[..usable].to_vec(),
        }
    }

    pub fn empty(format: AudioFormat) -> Self {
        Self {
            format,
            samples: Vec::new(),
        }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / self.format.channels.max(1) as usize
    }

    pub fn duration_ms(&self) -> u64 {
        let frames = self.frames() as u128;
        let rate = self.format.sample_rate.max(1) as u128;
        ((frames * 1000) / rate) as u64
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

/// Deterministic synthetic sine tone (useful for `test://` sources/tests).
pub fn synthesize_tone(format: AudioFormat, frequency_hz: f32, duration_ms: u64, amplitude: f32) -> PcmClip {
    let frames = format.frame_count_from_ms(duration_ms);
    let channels = format.channels.max(1) as usize;
    let rate = format.sample_rate.max(1) as f32;
    let mut samples = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        let t = frame as f32 / rate;
        let v = (2.0 * std::f32::consts::PI * frequency_hz * t).sin() * amplitude;
        for _ in 0..channels {
            samples.push(v);
        }
    }
    PcmClip { format, samples }
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*bytes.get(offset)?, *bytes.get(offset + 1)?]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
        *bytes.get(offset + 2)?,
        *bytes.get(offset + 3)?,
    ]))
}

/// Decodes a RIFF/WAVE byte buffer (PCM 8/16/24/32-bit integer and 32-bit
/// float) into interleaved f32 samples.
pub fn decode_wav_bytes(bytes: &[u8]) -> Result<PcmClip, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut offset = 12usize;
    let mut format_tag = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut data: Option<&[u8]> = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = read_u32(bytes, offset + 4).unwrap_or(0) as usize;
        let body_start = offset + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        if id == b"fmt " && body.len() >= 16 {
            format_tag = read_u16(body, 0).unwrap_or(0);
            channels = read_u16(body, 2).unwrap_or(0);
            sample_rate = read_u32(body, 4).unwrap_or(0);
            bits = read_u16(body, 14).unwrap_or(0);
            if format_tag == 0xFFFE && body.len() >= 26 {
                format_tag = read_u16(body, 24).unwrap_or(format_tag);
            }
        } else if id == b"data" {
            data = Some(body);
        }
        offset = body_start.saturating_add(size).saturating_add(size & 1);
    }
    if channels == 0 || sample_rate == 0 {
        return Err("WAV missing fmt chunk".into());
    }
    let data = data.ok_or_else(|| "WAV missing data chunk".to_string())?;
    let mut samples = Vec::new();
    match (format_tag, bits) {
        (1, 8) => {
            for &b in data {
                samples.push((b as f32 - 128.0) / 128.0);
            }
        }
        (1, 16) => {
            for chunk in data.chunks_exact(2) {
                let v = i16::from_le_bytes([chunk[0], chunk[1]]);
                samples.push(v as f32 / 32768.0);
            }
        }
        (1, 24) => {
            for chunk in data.chunks_exact(3) {
                let v = i32::from_le_bytes([0, chunk[0], chunk[1], chunk[2]]) >> 8;
                samples.push(v as f32 / 8_388_608.0);
            }
        }
        (1, 32) => {
            for chunk in data.chunks_exact(4) {
                let v = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                samples.push(v as f32 / 2_147_483_648.0);
            }
        }
        (3, 32) => {
            for chunk in data.chunks_exact(4) {
                samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
        }
        (tag, bits) => {
            return Err(format!(
                "unsupported WAV encoding tag={tag} bits={bits}"
            ));
        }
    }
    Ok(PcmClip::new(AudioFormat::new(sample_rate, channels), samples))
}

/// Decodes a local WAV file without spawning a process.
pub fn decode_wav_file(path: &str) -> Result<PcmClip, String> {
    let path = path.strip_prefix("file://").unwrap_or(path);
    let bytes = std::fs::read(path).map_err(|err| format!("read {path}: {err}"))?;
    decode_wav_bytes(&bytes)
}

/// Interprets raw interleaved f32 samples as a clip.
pub fn decode_raw_pcm(samples: Vec<f32>, format: AudioFormat) -> PcmClip {
    PcmClip::new(format, samples)
}

/// Maximum decoded audio size (64 MiB of f32 samples).
const MAX_AUDIO_BYTES: usize = 64 * 1024 * 1024;

/// Decodes an arbitrary media file to f32 PCM through the FFmpeg CLI pipe.
/// Returns an error when `ffmpeg` is not available or the source has no audio.
pub fn decode_audio_with_ffmpeg(source: &str, format: AudioFormat) -> Result<PcmClip, String> {
    let input = source.strip_prefix("file://").unwrap_or(source);
    if input.trim().is_empty() {
        return Err("empty audio source".into());
    }
    let input = if input.starts_with('-') {
        format!("./{input}")
    } else {
        input.to_string()
    };
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i", &input, "-vn", "-sn", "-dn"])
        .args(["-f", "f32le", "-ac", &format.channels.to_string()])
        .args(["-ar", &format.sample_rate.to_string(), "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("failed to spawn ffmpeg: {err}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg stdout unavailable".to_string())?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if bytes.len() + n > MAX_AUDIO_BYTES {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("decoded audio exceeds size limit".into());
                }
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("failed to read ffmpeg audio pipe: {err}"));
            }
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("failed to wait for ffmpeg: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg audio decode failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    Ok(PcmClip::new(format, samples))
}

/// Loads audio from a local source: `test://tone...` synthetic tones, WAV
/// files decoded in-process, and other formats through the optional FFmpeg
/// pipe.
pub fn decode_audio_source(source: &str, format: AudioFormat) -> Result<PcmClip, String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("empty audio source".into());
    }
    if let Some(rest) = trimmed.strip_prefix("test://") {
        let mut freq = 440.0f32;
        let mut duration_ms = 250u64;
        for part in rest.split(['.', ':', '-']) {
            if let Some(v) = part.strip_prefix("tone") {
                if let Ok(f) = v.parse::<f32>() {
                    freq = f;
                }
            }
            if let Some(v) = part.strip_prefix("audio") {
                if let Ok(ms) = v.parse::<u64>() {
                    duration_ms = ms;
                }
            }
            if let Ok(ms) = part.parse::<u64>() {
                if part.len() >= 3 || duration_ms == 250 {
                    duration_ms = ms;
                }
            }
        }
        return Ok(synthesize_tone(format, freq, duration_ms, 0.5));
    }
    let path = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".wav") || lower.ends_with(".wave") {
        return decode_wav_file(path);
    }
    decode_audio_with_ffmpeg(path, format)
}

/// Audio output sink abstraction. Implementations receive interleaved f32
/// samples in `AudioFormat`; `write` must never block forever and must be
/// safe in tests (the deterministic memory sink simply appends).
pub trait AudioSink: fmt::Debug {
    fn write(&mut self, format: AudioFormat, samples: &[f32]);
    fn flush(&mut self) {}
    /// True for real device/process backed sinks.
    fn is_real(&self) -> bool {
        false
    }
}

/// Deterministic in-memory sink for tests (records produced PCM frames).
#[derive(Default)]
pub struct MemoryAudioSink {
    format: Option<AudioFormat>,
    samples: Vec<f32>,
    writes: u64,
    write_frames: u64,
}

impl fmt::Debug for MemoryAudioSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryAudioSink")
            .field("format", &self.format)
            .field("samples", &self.samples.len())
            .field("writes", &self.writes)
            .field("frames_written", &self.write_frames)
            .finish()
    }
}

impl MemoryAudioSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn format(&self) -> Option<AudioFormat> {
        self.format
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn take_samples(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.samples)
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    pub fn write_count(&self) -> u64 {
        self.writes
    }

    pub fn frames_written(&self) -> u64 {
        self.write_frames
    }

    pub fn peak_amplitude(&self) -> f32 {
        self.samples
            .iter()
            .fold(0.0f32, |acc, v| acc.max(v.abs()))
    }

    pub fn rms(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let sum: f64 = self.samples.iter().map(|v| (*v as f64) * (*v as f64)).sum();
        (sum / self.samples.len() as f64).sqrt() as f32
    }
}

impl AudioSink for MemoryAudioSink {
    fn write(&mut self, format: AudioFormat, samples: &[f32]) {
        self.format = Some(format);
        self.writes += 1;
        self.write_frames += (samples.len() / format.channels.max(1) as usize) as u64;
        self.samples.extend_from_slice(samples);
    }
}

/// Sink that discards audio (default headless behavior).
#[derive(Debug, Default, Clone, Copy)]
pub struct NullAudioSink;

impl AudioSink for NullAudioSink {
    fn write(&mut self, _format: AudioFormat, _samples: &[f32]) {}
}

/// Supported external player command for optional real audio output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerCommandKind {
    PwCat,
    PwPlay,
    PaPlay,
    Ffplay,
    APlay,
}

/// Returns the first available command-line PCM player on `PATH`.
pub fn available_player_command() -> Option<(PlayerCommandKind, String)> {
    for (kind, name) in [
        (PlayerCommandKind::PwCat, "pw-cat"),
        (PlayerCommandKind::PwPlay, "pw-play"),
        (PlayerCommandKind::PaPlay, "paplay"),
        (PlayerCommandKind::Ffplay, "ffplay"),
        (PlayerCommandKind::APlay, "aplay"),
    ] {
        if command_available(name) {
            return Some((kind, name.to_string()));
        }
    }
    None
}

fn command_available(name: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let candidate = dir.join(name);
        candidate.is_file()
    })
}

/// Optional real playback sink writing raw f32le PCM to an external player
/// process. The child is killed and reaped on drop; a broken pipe degrades to
/// silent discarding rather than panicking or leaking a process.
pub struct CommandAudioSink {
    child: Child,
    stdin: Option<ChildStdin>,
    format: AudioFormat,
    backend: PlayerCommandKind,
    command: String,
    written_frames: u64,
    failed: bool,
}

impl fmt::Debug for CommandAudioSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandAudioSink")
            .field("command", &self.command)
            .field("backend", &self.backend)
            .field("format", &self.format)
            .field("written_frames", &self.written_frames)
            .field("failed", &self.failed)
            .finish()
    }
}

impl CommandAudioSink {
    /// Spawns an available PCM player. Returns `None` if no player is found.
    pub fn new(format: AudioFormat) -> Option<Self> {
        let (kind, name) = available_player_command()?;
        Self::with_command(format, kind, &name)
    }

    pub fn with_command(
        format: AudioFormat,
        kind: PlayerCommandKind,
        program: &str,
    ) -> Option<Self> {
        let mut command = Command::new(program);
        match kind {
            PlayerCommandKind::PwCat => {
                command.args([
                    "--playback",
                    "--format",
                    "f32",
                    "--rate",
                    &format.sample_rate.to_string(),
                    "--channels",
                    &format.channels.to_string(),
                    "-",
                ]);
            }
            PlayerCommandKind::PwPlay => {
                command.args([
                    "--format",
                    "f32",
                    "--rate",
                    &format.sample_rate.to_string(),
                    "--channels",
                    &format.channels.to_string(),
                    "-",
                ]);
            }
            PlayerCommandKind::PaPlay => {
                command.args([
                    "--raw",
                    "--format=float32le",
                    &format!("--rate={}", format.sample_rate),
                    &format!("--channels={}", format.channels),
                ]);
            }
            PlayerCommandKind::Ffplay => {
                command.args([
                    "-v",
                    "error",
                    "-nodisp",
                    "-autoexit",
                    "-f",
                    "f32le",
                    "-ar",
                    &format.sample_rate.to_string(),
                    "-ac",
                    &format.channels.to_string(),
                    "-i",
                    "pipe:0",
                ]);
            }
            PlayerCommandKind::APlay => {
                command.args([
                    "-q",
                    "-t",
                    "raw",
                    "-f",
                    "FLOAT_LE",
                    "-r",
                    &format.sample_rate.to_string(),
                    "-c",
                    &format.channels.to_string(),
                    "-",
                ]);
            }
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = command.spawn().ok()?;
        let stdin = child.stdin.take();
        Some(Self {
            child,
            stdin,
            format,
            backend: kind,
            command: program.to_string(),
            written_frames: 0,
            failed: false,
        })
    }

    pub fn backend(&self) -> &PlayerCommandKind {
        &self.backend
    }

    pub fn command_name(&self) -> &str {
        &self.command
    }

    pub fn written_frames(&self) -> u64 {
        self.written_frames
    }

    pub fn has_failed(&self) -> bool {
        self.failed
    }

    fn shutdown(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl AudioSink for CommandAudioSink {
    fn write(&mut self, format: AudioFormat, samples: &[f32]) {
        if self.failed || self.format.channels != format.channels {
            return;
        }
        let Some(stdin) = self.stdin.as_mut() else {
            self.failed = true;
            return;
        };
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        match stdin.write_all(&bytes).and_then(|_| stdin.flush()) {
            Ok(()) => {
                self.written_frames +=
                    (samples.len() / format.channels.max(1) as usize) as u64;
            }
            Err(_) => {
                self.failed = true;
                self.shutdown();
            }
        }
    }

    fn flush(&mut self) {
        if let Some(stdin) = self.stdin.as_mut() {
            if stdin.flush().is_err() {
                self.failed = true;
            }
        }
    }

    fn is_real(&self) -> bool {
        true
    }
}

impl Drop for CommandAudioSink {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// One mixed audio voice with independent position, gain, mute and loop count.
#[derive(Clone, Debug)]
pub struct AudioVoice {
    pub clip: PcmClip,
    pub position_frames: usize,
    /// -1 = infinite, 0 = play once, n = additional loops.
    pub loops: i64,
    pub loops_completed: i64,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}

impl AudioVoice {
    pub fn new(clip: PcmClip) -> Self {
        Self {
            clip,
            position_frames: 0,
            loops: 0,
            loops_completed: 0,
            volume: 1.0,
            muted: false,
            playing: false,
        }
    }

    pub fn set_loops(&mut self, loops: i64) {
        self.loops = loops;
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
    }

    pub fn duration_ms(&self) -> u64 {
        self.clip.duration_ms()
    }

    pub fn position_ms(&self) -> u64 {
        let frames = self.position_frames as u128;
        let rate = self.clip.format.sample_rate.max(1) as u128;
        ((frames * 1000) / rate) as u64
    }

    pub fn seek_ms(&mut self, ms: u64) {
        let frames = self.clip.format.frame_count_from_ms(ms);
        let total = self.clip.frames();
        self.position_frames = if total == 0 { 0 } else { frames.min(total.saturating_sub(1)) };
    }

    pub fn finished(&self) -> bool {
        !self.playing && self.position_frames >= self.clip.frames() && self.clip.frames() > 0
    }

    /// Mixes `frames` frames into `out` (interleaved f32), advancing position
    /// and handling loop counts. Returns true if the voice is still playing.
    pub fn mix_into(&mut self, out: &mut [f32], channels: usize, frames: usize) -> bool {
        if !self.playing || self.clip.is_empty() {
            return self.playing;
        }
        let clip_channels = self.clip.format.channels.max(1) as usize;
        let total_frames = self.clip.frames();
        let gain = if self.muted { 0.0 } else { self.volume.clamp(0.0, 1.0) };
        let mut still_playing = true;
        for frame in 0..frames {
            if !self.playing {
                still_playing = false;
                break;
            }
            if total_frames == 0 {
                self.playing = false;
                still_playing = false;
                break;
            }
            if self.position_frames >= total_frames {
                if self.loops < 0 || self.loops_completed < self.loops {
                    if self.loops >= 0 {
                        self.loops_completed += 1;
                    }
                    self.position_frames = 0;
                } else {
                    self.playing = false;
                    still_playing = false;
                    break;
                }
            }
            let src_frame = self.position_frames.min(total_frames - 1);
            for ch in 0..channels.min(clip_channels) {
                let src = self.clip.samples[src_frame * clip_channels + ch];
                out[frame * channels + ch] += src * gain;
            }
            self.position_frames += 1;
            if self.position_frames >= total_frames
                && !(self.loops < 0 || self.loops_completed < self.loops)
            {
                self.playing = false;
                still_playing = false;
                break;
            }
        }
        still_playing
    }
}

/// Multi-voice software mixer writing mixed f32 PCM to an injectable sink.
pub struct AudioMixer {
    pub format: AudioFormat,
    pub sink: Box<dyn AudioSink>,
    voices: Vec<AudioVoice>,
    total_frames_rendered: u64,
}

impl fmt::Debug for AudioMixer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioMixer")
            .field("format", &self.format)
            .field("voices", &self.voices.len())
            .field("total_frames_rendered", &self.total_frames_rendered)
            .finish()
    }
}

impl AudioMixer {
    pub fn new(format: AudioFormat, sink: Box<dyn AudioSink>) -> Self {
        Self {
            format,
            sink,
            voices: Vec::new(),
            total_frames_rendered: 0,
        }
    }

    pub fn with_null_sink(format: AudioFormat) -> Self {
        Self::new(format, Box::new(NullAudioSink))
    }

    pub fn add_voice(&mut self, clip: PcmClip) -> usize {
        self.voices.push(AudioVoice::new(clip));
        self.voices.len() - 1
    }

    pub fn voice(&self, index: usize) -> Option<&AudioVoice> {
        self.voices.get(index)
    }

    pub fn voice_mut(&mut self, index: usize) -> Option<&mut AudioVoice> {
        self.voices.get_mut(index)
    }

    pub fn voice_count(&self) -> usize {
        self.voices.len()
    }

    pub fn clear(&mut self) {
        self.voices.clear();
    }

    pub fn total_frames_rendered(&self) -> u64 {
        self.total_frames_rendered
    }

    pub fn any_playing(&self) -> bool {
        self.voices.iter().any(|v| v.playing)
    }

    /// Renders `frames` mixed frames (interleaved f32), clamps to `-1..=1`,
    /// writes them to the sink and advances all voices.
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        let channels = self.format.channels.max(1) as usize;
        let mut out = vec![0.0f32; frames * channels];
        for voice in &mut self.voices {
            if voice.playing {
                voice.mix_into(&mut out, channels, frames);
            }
        }
        for sample in &mut out {
            if sample.is_finite() {
                *sample = sample.clamp(-1.0, 1.0);
            } else {
                *sample = 0.0;
            }
        }
        self.sink.write(self.format, &out);
        self.total_frames_rendered += frames as u64;
        out
    }

    /// Renders the number of frames corresponding to `delta_ms`.
    pub fn render_ms(&mut self, delta_ms: u64) -> Vec<f32> {
        let frames = self.format.frame_count_from_ms(delta_ms);
        self.render(frames)
    }

    /// Stop/pause all voices without clearing loaded clips.
    pub fn set_all_playing(&mut self, playing: bool) {
        for voice in &mut self.voices {
            voice.playing = playing;
        }
    }
}

/// Software single-clip audio player used by SoundEffect/MediaPlayer style
/// controllers. Always produces deterministic PCM to an injectable sink.
#[derive(Debug)]
pub struct SoftwareAudioPlayer {
    pub mixer: AudioMixer,
    clip: Option<PcmClip>,
    loops: i64,
    volume: f32,
    muted: bool,
}

impl SoftwareAudioPlayer {
    pub fn new(format: AudioFormat, sink: Box<dyn AudioSink>) -> Self {
        Self {
            mixer: AudioMixer::new(format, sink),
            clip: None,
            loops: 0,
            volume: 1.0,
            muted: false,
        }
    }

    pub fn load_clip(&mut self, clip: PcmClip) {
        self.clip = Some(clip);
        self.mixer.clear();
    }

    pub fn load_source(&mut self, source: &str) -> Result<(), String> {
        let clip = decode_audio_source(source, self.mixer.format)?;
        self.load_clip(clip);
        Ok(())
    }

    pub fn play(&mut self) {
        let Some(clip) = self.clip.clone() else {
            return;
        };
        if self.mixer.voice_count() == 0 {
            let index = self.mixer.add_voice(clip);
            if let Some(voice) = self.mixer.voice_mut(index) {
                voice.loops = self.loops;
                voice.playing = true;
                voice.volume = self.volume;
                voice.muted = self.muted;
            }
        } else if let Some(voice) = self.mixer.voice_mut(0) {
            if voice.position_frames >= voice.clip.frames() {
                voice.position_frames = 0;
                voice.loops_completed = 0;
            }
            voice.loops = self.loops;
            voice.playing = true;
            voice.volume = self.volume;
            voice.muted = self.muted;
        }
    }

    pub fn stop(&mut self) {
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.playing = false;
            voice.position_frames = 0;
            voice.loops_completed = 0;
        }
    }

    pub fn pause(&mut self) {
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.playing = false;
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.set_volume(self.volume);
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.muted = muted;
        }
    }

    pub fn set_loops(&mut self, loops: i64) {
        self.loops = loops;
        if let Some(voice) = self.mixer.voice_mut(0) {
            voice.set_loops(loops);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.mixer.any_playing()
    }

    pub fn position_ms(&self) -> u64 {
        self.mixer.voice(0).map(|v| v.position_ms()).unwrap_or(0)
    }

    pub fn duration_ms(&self) -> u64 {
        self.clip.as_ref().map(|c| c.duration_ms()).unwrap_or(0)
    }

    pub fn render_ms(&mut self, delta_ms: u64) -> Vec<f32> {
        self.mixer.render_ms(delta_ms)
    }
}

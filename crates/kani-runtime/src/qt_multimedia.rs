// SPDX-License-Identifier: AGPL-3.0-only
//! Additional QtMultimedia adapters beyond the core media playback pipeline:
//! `AudioOutput`, `SoundEffect`, `MediaMetaData` and an explicitly unsupported
//! `AudioInput` that reports deterministic errors instead of silently acting.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use qml_runtime::{Engine, ObjectId, QmlValue, MethodMeta, SignalMeta};
use qml_syntax::PropertyKind;

use crate::state::{AudioBackendConfig, AudioPlayerKind};
use crate::types::{add_prop, install_enum, mutate_type};

fn ensure_prop(meta: &mut qml_runtime::TypeMetadata, name: &str, kind: PropertyKind, default: QmlValue, readonly: bool) {
    if let Some(prop) = meta.properties.iter_mut().find(|p| p.name == name) {
        prop.kind = kind;
        prop.default = default;
        prop.readonly = readonly;
    } else {
        add_prop(meta, name, kind, default, readonly);
    }
}

fn ensure_signal(meta: &mut qml_runtime::TypeMetadata, name: &str, params: &[&str]) {
    if !meta.signals.iter().any(|s| s.name == name) {
        meta.signals.push(SignalMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
        });
    }
}

fn ensure_method(meta: &mut qml_runtime::TypeMetadata, name: &str, params: &[&str]) {
    if !meta.methods.iter().any(|m| m.name == name) {
        meta.methods.push(MethodMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
            description: String::new(),
        });
    }
}

fn get_bool(engine: &Engine, object: ObjectId, name: &str, default: bool) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| match v {
            QmlValue::Bool(b) => b,
            QmlValue::Number(n) => n != 0.0,
            QmlValue::String(s) => !s.is_empty() && s != "false" && s != "0",
            _ => default,
        })
        .unwrap_or(default)
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) {
    let current = engine.get_property(object, name).ok();
    if current.as_ref() != Some(&value) {
        let _ = engine.set_property(object, name, value);
    }
}

fn emit(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    let _ = engine.emit_signal_now(object, signal, args);
}


// ===========================================================================
// Deterministic headless software audio pipeline (PCM decode/mix/capture).
// No audio device is opened by default; optional real process playback is
// only used when RuntimeConfig::allow_real_processes is enabled and the
// resolved backend is a command (see `AudioBackendConfig`).
//
// Production wiring: SoundEffect and MediaPlayer PCM is always produced by
// the software mixer (so QML state and the deterministic capture stay exact),
// and additionally routed to a real PCM player child process when the
// runtime is not isolated. `AudioOutput` contributes volume/mute gain to
// linked MediaPlayers. Children are killed/reaped on stop, destroy and
// reload, so no orphan processes are left behind. Isolated/test runtimes
// resolve to the capture backend and never spawn an audio process.
// ===========================================================================

/// Sample rate used by the runtime software mixer.
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
/// Channel count used by the runtime software mixer.
pub const AUDIO_CHANNELS: u16 = 2;

/// Observable snapshot of the runtime audio backend (label, real-device
/// flag, frames routed to the real sink and to capture, child state).
#[derive(Clone, Debug, PartialEq)]
pub struct AudioBackendStats {
    pub label: String,
    pub is_real: bool,
    pub command: Option<String>,
    pub kind: Option<String>,
    pub frames_to_sink: u64,
    pub frames_to_capture: u64,
    pub child_pid: Option<u32>,
    pub child_running: bool,
    pub failed: bool,
    pub diagnostic: String,
}

impl Default for AudioBackendStats {
    fn default() -> Self {
        Self {
            label: "capture".to_string(),
            is_real: false,
            command: None,
            kind: None,
            frames_to_sink: 0,
            frames_to_capture: 0,
            child_pid: None,
            child_running: false,
            failed: false,
            diagnostic: "capture/null sink (deterministic, no device)".to_string(),
        }
    }
}

/// Real PCM player child process (raw f32le on stdin). Killed/reaped on
/// drop so stop/destroy/reload never leave orphans.
#[derive(Debug)]
struct CommandSink {
    child: Child,
    stdin: Option<ChildStdin>,
    kind: AudioPlayerKind,
    program: String,
    written_frames: u64,
    failed: bool,
}

impl CommandSink {
    fn spawn(kind: AudioPlayerKind, program: &str) -> Option<Self> {
        let mut command = Command::new(program);
        match kind {
            AudioPlayerKind::PwCat => {
                command.args([
                    "--playback",
                    "--format",
                    "f32",
                    "--rate",
                    &AUDIO_SAMPLE_RATE.to_string(),
                    "--channels",
                    &AUDIO_CHANNELS.to_string(),
                    "-",
                ]);
            }
            AudioPlayerKind::PwPlay => {
                command.args([
                    "--format",
                    "f32",
                    "--rate",
                    &AUDIO_SAMPLE_RATE.to_string(),
                    "--channels",
                    &AUDIO_CHANNELS.to_string(),
                    "-",
                ]);
            }
            AudioPlayerKind::PaPlay => {
                command.args([
                    "--raw",
                    "--format=float32le",
                    &format!("--rate={AUDIO_SAMPLE_RATE}"),
                    &format!("--channels={AUDIO_CHANNELS}"),
                ]);
            }
            AudioPlayerKind::Ffplay => {
                command.args([
                    "-v",
                    "error",
                    "-nodisp",
                    "-autoexit",
                    "-f",
                    "f32le",
                    "-ar",
                    &AUDIO_SAMPLE_RATE.to_string(),
                    "-ac",
                    &AUDIO_CHANNELS.to_string(),
                    "-i",
                    "pipe:0",
                ]);
            }
            AudioPlayerKind::APlay => {
                command.args([
                    "-q",
                    "-t",
                    "raw",
                    "-f",
                    "FLOAT_LE",
                    "-r",
                    &AUDIO_SAMPLE_RATE.to_string(),
                    "-c",
                    &AUDIO_CHANNELS.to_string(),
                    "-",
                ]);
            }
            AudioPlayerKind::Generic => {}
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
            kind,
            program: program.to_string(),
            written_frames: 0,
            failed: false,
        })
    }

    fn write(&mut self, samples: &[f32]) {
        if self.failed {
            return;
        }
        let Some(stdin) = self.stdin.as_mut() else {
            self.failed = true;
            return;
        };
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for sample in samples {
            bytes.extend_from_slice(&sample.clamp(-1.0, 1.0).to_le_bytes());
        }
        match stdin.write_all(&bytes).and_then(|_| stdin.flush()) {
            Ok(()) => {
                self.written_frames +=
                    (samples.len() / AUDIO_CHANNELS.max(1) as usize) as u64;
            }
            Err(_) => {
                self.failed = true;
                self.shutdown();
            }
        }
    }

    fn shutdown(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn poll_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for CommandSink {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Per-thread audio backend state installed from the runtime config.
#[derive(Debug)]
struct AudioBackendState {
    resolved: AudioBackendConfig,
    sink: Option<CommandSink>,
    frames_to_capture: u64,
    diagnostic: String,
}

impl Default for AudioBackendState {
    fn default() -> Self {
        Self {
            resolved: AudioBackendConfig::Capture,
            sink: None,
            frames_to_capture: 0,
            diagnostic: "capture/null sink (deterministic, no device)".to_string(),
        }
    }
}

impl AudioBackendState {
    fn install(&mut self, resolved: AudioBackendConfig) {
        self.shutdown_sink();
        self.resolved = resolved.clone();
        match &resolved {
            AudioBackendConfig::Capture => {
                self.diagnostic =
                    "capture/null sink (deterministic, no device)".to_string();
            }
            AudioBackendConfig::Command { program, kind } => {
                match CommandSink::spawn(*kind, program) {
                    Some(sink) => {
                        self.diagnostic = format!(
                            "real PCM playback via {} ({})",
                            kind.label(),
                            program
                        );
                        self.sink = Some(sink);
                    }
                    None => {
                        self.diagnostic = format!(
                            "audio command '{program}' unavailable; capture fallback"
                        );
                        self.resolved = AudioBackendConfig::Capture;
                    }
                }
            }
            AudioBackendConfig::Auto => {
                self.resolved = AudioBackendConfig::Capture;
                self.diagnostic =
                    "capture/null sink (deterministic, no device)".to_string();
            }
        }
    }

    fn shutdown_sink(&mut self) {
        if let Some(mut sink) = self.sink.take() {
            sink.shutdown();
        }
    }

    fn write(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        self.frames_to_capture +=
            (samples.len() / AUDIO_CHANNELS.max(1) as usize) as u64;
        if let Some(sink) = self.sink.as_mut() {
            sink.write(samples);
        }
    }

    fn stats(&mut self) -> AudioBackendStats {
        let (label, is_real, command, kind, frames_to_sink, child_pid, child_running, failed) =
            match (&self.resolved, &mut self.sink) {
                (
                    AudioBackendConfig::Command { program, kind },
                    Some(sink),
                ) => {
                    let running = sink.poll_running();
                    (
                        format!("{}:{program}", kind.label()),
                        true,
                        Some(program.clone()),
                        Some(kind.label().to_string()),
                        sink.written_frames,
                        Some(sink.child.id()),
                        running,
                        sink.failed,
                    )
                }
                (AudioBackendConfig::Command { program, kind }, None) => (
                    format!("{}:{program}", kind.label()),
                    true,
                    Some(program.clone()),
                    Some(kind.label().to_string()),
                    0,
                    None,
                    false,
                    true,
                ),
                _ => (
                    "capture".to_string(),
                    false,
                    None,
                    None,
                    0,
                    None,
                    false,
                    false,
                ),
            };
        AudioBackendStats {
            label,
            is_real,
            command,
            kind,
            frames_to_sink,
            frames_to_capture: self.frames_to_capture,
            child_pid,
            child_running,
            failed,
            diagnostic: self.diagnostic.clone(),
        }
    }
}

thread_local! {
    static AUDIO_CAPTURE: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    static AUDIO_LAST_CLOCK: Cell<f64> = const { Cell::new(f64::NAN) };
    static SOUND_STATES: RefCell<HashMap<ObjectId, Rc<RefCell<SoundState>>>> =
        RefCell::new(HashMap::new());
    static PLAYER_AUDIO: RefCell<HashMap<ObjectId, PlayerAudioState>> =
        RefCell::new(HashMap::new());
    static AUDIO_BACKEND: RefCell<AudioBackendState> =
        const { RefCell::new(AudioBackendState {
            resolved: AudioBackendConfig::Capture,
            sink: None,
            frames_to_capture: 0,
            diagnostic: String::new(),
        }) };
    static AUDIO_OUTPUT_STATES: RefCell<HashMap<ObjectId, Rc<RefCell<AudioOutputState>>>> =
        RefCell::new(HashMap::new());
}

/// Installs the resolved audio backend for this thread (called by the
/// runtime constructor from `RuntimeConfig`). Any previous real child is
/// killed/reaped first (reload-safe).
pub(crate) fn install_audio_backend(resolved: AudioBackendConfig) {
    AUDIO_BACKEND.with(|backend| {
        backend.borrow_mut().install(resolved);
    });
}

/// Kills/reaps the real audio child (if any) and drops all per-object audio
/// state. Called on runtime reload/unload so no orphan processes remain.
pub(crate) fn shutdown_audio_backend() {
    AUDIO_BACKEND.with(|backend| {
        backend.borrow_mut().shutdown_sink();
    });
    SOUND_STATES.with(|map| map.borrow_mut().clear());
    PLAYER_AUDIO.with(|map| map.borrow_mut().clear());
    AUDIO_OUTPUT_STATES.with(|map| map.borrow_mut().clear());
}

/// Observable backend state/statistics query for tests and diagnostics.
pub fn audio_backend_stats() -> AudioBackendStats {
    AUDIO_BACKEND.with(|backend| backend.borrow_mut().stats())
}

/// Resolved backend label (`capture` or `<kind>:<program>`).
pub fn audio_backend_label() -> String {
    audio_backend_stats().label
}

#[derive(Clone, Debug)]
struct SimpleClip {
    sample_rate: u32,
    channels: u16,
    samples: Vec<f32>,
}

impl SimpleClip {
    #[allow(dead_code)]
    fn duration_ms(&self) -> u64 {
        let frames = self.frames() as u128;
        let rate = self.sample_rate.max(1) as u128;
        ((frames * 1000) / rate) as u64
    }

    fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
}

/// Drains and returns all PCM samples produced since the last call (interleaved
/// f32 at [`AUDIO_SAMPLE_RATE`] / [`AUDIO_CHANNELS`]).
pub fn take_audio_samples() -> Vec<f32> {
    AUDIO_CAPTURE.with(|buf| std::mem::take(&mut *buf.borrow_mut()))
}

/// Current number of buffered PCM samples waiting to be drained.
pub fn pending_audio_samples() -> usize {
    AUDIO_CAPTURE.with(|buf| buf.borrow().len())
}

/// Clears buffered PCM samples.
pub fn clear_audio_samples() {
    AUDIO_CAPTURE.with(|buf| buf.borrow_mut().clear());
}

fn push_audio_samples(samples: &[f32]) {
    if samples.is_empty() {
        return;
    }
    AUDIO_CAPTURE.with(|buf| {
        let mut buf = buf.borrow_mut();
        // Bound the deterministic capture buffer so long-running shells do not
        // grow without bound when no consumer drains it.
        if buf.len() + samples.len() > 4_000_000 {
            let drop_count = buf.len() + samples.len() - 4_000_000;
            let drop_count = drop_count.min(buf.len());
            buf.drain(..drop_count);
        }
        buf.extend_from_slice(samples);
    });
    // Route the same mixed PCM to the real backend when one is installed.
    // In capture mode (audio_backend_stats().is_real == false) the backend
    // write only updates capture frame counters and never touches a device.
    AUDIO_BACKEND.with(|backend| {
        backend.borrow_mut().write(samples);
    });
}

/// Mirror of an `AudioOutput` object's volume/mute for backend statistics
/// and linked `MediaPlayer` gain resolution.
#[derive(Debug, Default)]
struct AudioOutputState {
    volume: f32,
    muted: bool,
    frames_routed: u64,
}

impl AudioOutputState {
    fn new() -> Self {
        Self {
            volume: 1.0,
            muted: false,
            frames_routed: 0,
        }
    }
}

fn runtime_clock_delta(engine: &Engine, delta: u64) -> u64 {
    if delta > 0 {
        return delta;
    }
    let clock = engine.clock_ms();
    AUDIO_LAST_CLOCK.with(|last| {
        let prev = last.get();
        last.set(clock);
        if prev.is_nan() || clock < prev {
            0
        } else {
            (clock - prev).round().max(0.0) as u64
        }
    })
}

fn decode_runtime_audio(source: &str) -> Result<SimpleClip, String> {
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
        }
        let frames = (duration_ms as u128 * AUDIO_SAMPLE_RATE as u128 / 1000) as usize;
        let mut samples = Vec::with_capacity(frames * AUDIO_CHANNELS as usize);
        for frame in 0..frames {
            let t = frame as f32 / AUDIO_SAMPLE_RATE as f32;
            let v = (2.0 * std::f32::consts::PI * freq * t).sin() * 0.5;
            for _ in 0..AUDIO_CHANNELS {
                samples.push(v);
            }
        }
        return Ok(SimpleClip {
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS,
            samples,
        });
    }
    let path = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".wav") || lower.ends_with(".wave") {
        let bytes = std::fs::read(path).map_err(|err| format!("read {path}: {err}"))?;
        return decode_runtime_wav(&bytes);
    }
    // Optional FFmpeg pipe decode for non-WAV media with audio.
    let input = if path.starts_with('-') { format!("./{path}") } else { path.to_string() };
    let output = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i", &input, "-vn", "-sn", "-dn"])
        .args(["-f", "f32le", "-ac", &AUDIO_CHANNELS.to_string()])
        .args(["-ar", &AUDIO_SAMPLE_RATE.to_string(), "pipe:1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|err| format!("ffmpeg audio spawn: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg audio decode failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let samples: Vec<f32> = output
        .stdout
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    if samples.is_empty() {
        return Err("no audio samples decoded".into());
    }
    Ok(SimpleClip {
        sample_rate: AUDIO_SAMPLE_RATE,
        channels: AUDIO_CHANNELS,
        samples,
    })
}

fn decode_runtime_wav(bytes: &[u8]) -> Result<SimpleClip, String> {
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
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let start = offset + 8;
        let end = start.saturating_add(size).min(bytes.len());
        let body = &bytes[start..end];
        if id == b"fmt " && body.len() >= 16 {
            format_tag = u16::from_le_bytes([body[0], body[1]]);
            channels = u16::from_le_bytes([body[2], body[3]]);
            sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits = u16::from_le_bytes([body[14], body[15]]);
            if format_tag == 0xFFFE && body.len() >= 26 {
                format_tag = u16::from_le_bytes([body[24], body[25]]);
            }
        } else if id == b"data" {
            data = Some(body);
        }
        offset = start.saturating_add(size).saturating_add(size & 1);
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
        (tag, bits) => return Err(format!("unsupported WAV tag={tag} bits={bits}")),
    }
    if channels != AUDIO_CHANNELS || sample_rate != AUDIO_SAMPLE_RATE {
        let src_ch = channels.max(1) as usize;
        let src_frames = samples.len() / src_ch;
        let out_frames = ((src_frames as u128 * AUDIO_SAMPLE_RATE as u128
            / sample_rate.max(1) as u128) as usize).max(1);
        let mut resampled = Vec::with_capacity(out_frames * AUDIO_CHANNELS as usize);
        for i in 0..out_frames {
            let src = (i as u128 * src_frames as u128 / out_frames as u128) as usize;
            let src = src.min(src_frames.saturating_sub(1));
            for ch in 0..AUDIO_CHANNELS as usize {
                let s = samples
                    .get(src * src_ch + ch.min(src_ch - 1))
                    .copied()
                    .unwrap_or(0.0);
                resampled.push(s);
            }
        }
        return Ok(SimpleClip {
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: AUDIO_CHANNELS,
            samples: resampled,
        });
    }
    Ok(SimpleClip {
        sample_rate,
        channels,
        samples,
    })
}

#[derive(Debug)]
struct SoundState {
    source: String,
    playing: bool,
    loops: i64,
    volume: f32,
    muted: bool,
    status: i64,
    clip: Option<SimpleClip>,
    loaded_source: String,
    loaded_attempted: bool,
    position_frames: usize,
    loops_completed: i64,
    /// PCM samples produced by this object so far.
    produced_samples: u64,
}

impl SoundState {
    fn new() -> Self {
        Self {
            source: String::new(),
            playing: false,
            loops: 1,
            volume: 1.0,
            muted: false,
            status: 0,
            clip: None,
            loaded_source: String::new(),
            loaded_attempted: false,
            position_frames: 0,
            loops_completed: 0,
            produced_samples: 0,
        }
    }

    fn ensure_loaded(&mut self) {
        if self.loaded_source == self.source && self.loaded_attempted {
            return;
        }
        self.loaded_source = self.source.clone();
        self.loaded_attempted = true;
        self.position_frames = 0;
        self.loops_completed = 0;
        if self.source.trim().is_empty() {
            self.clip = None;
            return;
        }
        // Missing/invalid files keep status Ready for QML compatibility but
        // produce no PCM rather than erroring the shell.
        self.clip = decode_runtime_audio(&self.source).ok();
    }

    fn restart(&mut self) {
        self.ensure_loaded();
        self.position_frames = 0;
        self.loops_completed = 0;
        self.produced_samples = 0;
    }

    fn duration_ms(&self) -> u64 {
        self.clip
            .as_ref()
            .map(|clip| clip.duration_ms())
            .unwrap_or(0)
    }

    fn position_ms(&self) -> u64 {
        let rate = AUDIO_SAMPLE_RATE.max(1) as u128;
        ((self.position_frames as u128 * 1000) / rate) as u64
    }

    fn seek_ms(&mut self, ms: u64) {
        self.ensure_loaded();
        let Some(clip) = &self.clip else {
            self.position_frames = 0;
            return;
        };
        let total = clip.frames();
        if total == 0 {
            self.position_frames = 0;
            return;
        }
        let frames = ((ms as u128 * AUDIO_SAMPLE_RATE as u128) / 1000) as usize;
        self.position_frames = frames.min(total.saturating_sub(1));
        self.loops_completed = 0;
    }

    fn render_frames(&mut self, frames: usize, out: &mut Vec<f32>) {
        if !self.playing {
            return;
        }
        let Some(clip) = &self.clip else {
            return;
        };
        if clip.samples.is_empty() {
            return;
        }
        let total = clip.frames();
        let gain = if self.muted { 0.0 } else { self.volume.clamp(0.0, 1.0) };
        let ch = AUDIO_CHANNELS as usize;
        let before = out.len();
        for _ in 0..frames {
            if !self.playing || total == 0 {
                break;
            }
            if self.position_frames >= total {
                // QML SoundEffect loops: 1 = play once, n = play n times,
                // -1 (Infinite) = forever.
                if self.loops < 0 || self.loops_completed + 1 < self.loops.max(1) {
                    self.loops_completed += 1;
                    self.position_frames = 0;
                } else {
                    self.playing = false;
                    break;
                }
            }
            let frame = self.position_frames.min(total - 1);
            for c in 0..ch {
                let s = clip
                    .samples
                    .get(frame * ch + c.min(clip.channels.max(1) as usize - 1))
                    .copied()
                    .unwrap_or(0.0);
                out.push(s * gain);
            }
            self.position_frames += 1;
        }
        self.produced_samples = self.produced_samples.saturating_add((out.len() - before) as u64);
    }
}

#[derive(Debug)]
struct PlayerAudioState {
    source: String,
    clip: Option<SimpleClip>,
    attempted: bool,
    produced_frames: u64,
    last_gain: f32,
}

pub(crate) fn forget_player_audio(object: ObjectId) {
    PLAYER_AUDIO.with(|map| {
        map.borrow_mut().remove(&object);
    });
}

/// Per-MediaPlayer audio statistics (frames routed to the backend and the
/// last applied gain) for tests/diagnostics.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerAudioStats {
    pub frames_produced: u64,
    pub last_gain: f32,
    pub has_clip: bool,
}

/// Statistics query for one MediaPlayer object (0 when unknown).
pub fn player_audio_stats(object: ObjectId) -> PlayerAudioStats {
    PLAYER_AUDIO.with(|map| {
        map.borrow()
            .get(&object)
            .map(|state| PlayerAudioStats {
                frames_produced: state.produced_frames,
                last_gain: state.last_gain,
                has_clip: state.clip.is_some(),
            })
            .unwrap_or(PlayerAudioStats {
                frames_produced: 0,
                last_gain: 0.0,
                has_clip: false,
            })
    })
}

/// Called by the media flush hook after a MediaPlayer tick to advance/decode
/// its audio stream and mix PCM for the elapsed interval.
pub(crate) fn tick_player_audio(
    engine: &mut Engine,
    object: ObjectId,
    source: &str,
    position_ms: u64,
    delta_ms: u64,
    playing: bool,
    has_audio: bool,
    volume: f32,
    muted: bool,
    audio_output: Option<ObjectId>,
) {
    // Resolve AudioOutput volume/muted properties (read-only link).
    let mut out_vol = 1.0f32;
    let mut out_muted = false;
    if let Some(output) = audio_output {
        if let Ok(v) = engine.get_property(output, "volume") {
            out_vol = v.as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        }
        if let Ok(m) = engine.get_property(output, "muted") {
            out_muted = m.is_truthy();
        }
    }
    let gain = if muted || out_muted {
        0.0
    } else {
        (volume.clamp(0.0, 1.0) * out_vol).max(0.0)
    };
    PLAYER_AUDIO.with(|map| {
        let mut map = map.borrow_mut();
        if !has_audio || source.trim().is_empty() {
            map.remove(&object);
            return;
        }
        let entry = map.entry(object).or_insert_with(|| PlayerAudioState {
            source: source.to_string(),
            clip: None,
            attempted: false,
            produced_frames: 0,
            last_gain: 0.0,
        });
        if entry.source != source {
            entry.source = source.to_string();
            entry.clip = None;
            entry.attempted = false;
            entry.produced_frames = 0;
        }
        entry.last_gain = gain;
        if !entry.attempted {
            entry.attempted = true;
            entry.clip = decode_runtime_audio(source).ok();
        }
        let Some(clip) = &entry.clip else {
            return;
        };
        if !playing || clip.frames() == 0 || clip.samples.is_empty() {
            return;
        }
        let frames = (delta_ms as u128 * AUDIO_SAMPLE_RATE as u128 / 1000) as usize;
        if frames == 0 {
            return;
        }
        let ch = AUDIO_CHANNELS as usize;
        let total = clip.frames();
        let start_frame = (position_ms as u128 * clip.sample_rate as u128 / 1000) as usize;
        let mut out = Vec::with_capacity(frames * ch);
        for i in 0..frames {
            let src = (start_frame + i) % total;
            for c in 0..ch {
                let s = clip
                    .samples
                    .get(src * ch + c.min(clip.channels.max(1) as usize - 1))
                    .copied()
                    .unwrap_or(0.0);
                out.push(s * gain);
            }
        }
        entry.produced_frames = entry.produced_frames.saturating_add(frames as u64);
        // Attribute routed frames to the linked AudioOutput for stats.
        if let Some(output) = audio_output {
            AUDIO_OUTPUT_STATES.with(|states| {
                if let Some(state) = states.borrow_mut().get_mut(&output) {
                    let mut state = state.borrow_mut();
                    state.frames_routed =
                        state.frames_routed.saturating_add(frames as u64);
                }
            });
        }
        push_audio_samples(&out);
    });
}

fn flush_audio_objects(engine: &mut Engine, delta: u64) {
    let dt = runtime_clock_delta(engine, delta);
    // Iterate the registered SoundEffect states directly instead of scanning
    // every engine object: with thousands of QML objects this scan (plus the
    // per-object property reads it triggered) ran on every flush.
    let states: Vec<(ObjectId, Rc<RefCell<SoundState>>)> = SOUND_STATES
        .with(|map| map.borrow().iter().map(|(id, state)| (*id, state.clone())).collect());
    let mut updates: Vec<(ObjectId, bool)> = Vec::new();
    let mut position_updates: Vec<(ObjectId, u64)> = Vec::new();
    for (id, state) in states {
        if engine.object(id).is_none() {
            continue;
        }
        {
            let mut st = state.borrow_mut();
            // Nothing to produce while paused and no load is pending.
            if dt == 0 && !st.playing && st.loaded_attempted && st.loaded_source == st.source {
                continue;
            }
            st.ensure_loaded();
            let was = st.playing;
            let mut out = Vec::new();
            if dt > 0 && st.playing {
                let frames = (dt as u128 * AUDIO_SAMPLE_RATE as u128 / 1000) as usize;
                st.render_frames(frames, &mut out);
            }
            push_audio_samples(&out);
            let now = st.playing;
            if was && !now {
                updates.push((id, false));
            }
            if now || was {
                position_updates.push((id, st.position_ms()));
            }
        }
    }
    for (id, playing) in updates {
        set_if_changed(engine, id, "playing", QmlValue::Bool(playing));
    }
    for (id, position) in position_updates {
        set_if_changed(engine, id, "position", QmlValue::Number(position as f64));
    }
}

fn sync_shader_source_texture_sizes(engine: &mut Engine) {
    let ids = engine.object_ids();
    for id in ids {
        if engine.type_name(id) != Some("ShaderEffectSource") {
            continue;
        }
        let mut w = match engine.get_property(id, "width") {
            Ok(QmlValue::Number(n)) if n > 0.0 => n,
            _ => match engine.get_property(id, "implicitWidth") {
                Ok(QmlValue::Number(n)) if n > 0.0 => n,
                _ => 0.0,
            },
        };
        let mut h = match engine.get_property(id, "height") {
            Ok(QmlValue::Number(n)) if n > 0.0 => n,
            _ => match engine.get_property(id, "implicitHeight") {
                Ok(QmlValue::Number(n)) if n > 0.0 => n,
                _ => 0.0,
            },
        };
        if let Ok(QmlValue::Object(src)) = engine.get_property(id, "sourceItem") {
            if w <= 0.0 {
                if let Ok(QmlValue::Number(n)) = engine.get_property(src, "width") {
                    w = n;
                }
            }
            if h <= 0.0 {
                if let Ok(QmlValue::Number(n)) = engine.get_property(src, "height") {
                    h = n;
                }
            }
        }
        let w = (w.max(1.0).round()) as i64;
        let h = (h.max(1.0).round()) as i64;
        let current = engine.get_property(id, "textureSize").ok();
        let prev_auto = (
            engine
                .get_property(id, "__kaniAutoTexW")
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            engine
                .get_property(id, "__kaniAutoTexH")
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
        );
        let should_update = match &current {
            Some(QmlValue::Map(map)) => {
                let cw = map.get("width").and_then(QmlValue::as_f64).unwrap_or(-1.0);
                let ch = map.get("height").and_then(QmlValue::as_f64).unwrap_or(-1.0);
                (cw == prev_auto.0 && ch == prev_auto.1) || map.is_empty()
            }
            Some(QmlValue::Array(items)) => {
                items.len() < 2
                    || (items[0].as_f64().unwrap_or(-1.0) == prev_auto.0
                        && items[1].as_f64().unwrap_or(-1.0) == prev_auto.1)
            }
            Some(QmlValue::Undefined) | Some(QmlValue::Null) | None => true,
            _ => false,
        };
        if should_update {
            let mut map = BTreeMap::new();
            map.insert("width".into(), QmlValue::Number(w as f64));
            map.insert("height".into(), QmlValue::Number(h as f64));
            let _ = engine.set_property(id, "textureSize", QmlValue::Map(map));
            let _ = engine.set_property(id, "__kaniAutoTexW", QmlValue::Number(w as f64));
            let _ = engine.set_property(id, "__kaniAutoTexH", QmlValue::Number(h as f64));
        }
    }
}

pub fn install_multimedia_types(engine: &mut Engine) {
    // Extend MediaPlayer / Video / VideoOutput metadata.
    mutate_type(engine, "MediaPlayer", |meta| {
        for (prop, kind, value) in [
            ("seekable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("bufferProgress", PropertyKind::Real, QmlValue::Number(0.0)),
            ("mediaMetaData", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("videoTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("audioTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("subtitleTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("activeVideoTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
            ("activeAudioTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
            ("defaultVideoOutput", PropertyKind::Var, QmlValue::Undefined),
            ("playlist", PropertyKind::Var, QmlValue::Undefined),
            ("available", PropertyKind::Bool, QmlValue::Bool(true)),
            ("hasVideo", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hasAudio", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("seekableChanged", vec![]),
            ("bufferProgressChanged", vec![]),
            ("metaDataChanged", vec![]),
            ("tracksChanged", vec![]),
            ("activeTracksChanged", vec![]),
            ("audioOutputChanged", vec![]),
            ("playbackRateChanged", vec![]),
            ("loopsChanged", vec![]),
            ("autoPlayChanged", vec![]),
            ("hasVideoChanged", vec![]),
            ("hasAudioChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("setPlaybackRate", vec!["rate"]),
            ("setAudioOutput", vec!["output"]),
            ("setVideoOutput", vec!["output"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    mutate_type(engine, "Video", |meta| {
        for (prop, kind, value) in [
            ("seekable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("bufferProgress", PropertyKind::Real, QmlValue::Number(0.0)),
            ("audioOutput", PropertyKind::Var, QmlValue::Undefined),
            ("videoOutput", PropertyKind::Var, QmlValue::Undefined),
            ("defaultVideoOutput", PropertyKind::Var, QmlValue::Undefined),
            ("mediaMetaData", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("videoTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("audioTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("subtitleTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("activeVideoTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
            ("activeAudioTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for signal in [
            "seekableChanged",
            "bufferProgressChanged",
            "metaDataChanged",
            "tracksChanged",
            "activeTracksChanged",
            "audioOutputChanged",
        ] {
            ensure_signal(meta, signal, &[]);
        }
        for (method, params) in [
            ("setPlaybackRate", vec!["rate"]),
            ("setAudioOutput", vec!["output"]),
            ("setVideoOutput", vec!["output"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    mutate_type(engine, "VideoOutput", |meta| {
        for (prop, kind, value) in [
            ("mirror", PropertyKind::Bool, QmlValue::Bool(false)),
            ("autoOrientation", PropertyKind::Bool, QmlValue::Bool(false)),
            ("flushMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
    });

    // AudioOutput.
    mutate_type(engine, "AudioOutput", |meta| {
        for (prop, kind, value) in [
            ("volume", PropertyKind::Real, QmlValue::Number(1.0)),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("device", PropertyKind::Var, QmlValue::Undefined),
            ("deviceId", PropertyKind::String, QmlValue::String(String::new())),
            ("isDefault", PropertyKind::Bool, QmlValue::Bool(true)),
            ("hasAudio", PropertyKind::Bool, QmlValue::Bool(true)),
            ("backend", PropertyKind::String, QmlValue::String("capture".into())),
            ("backendFrames", PropertyKind::Real, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("volumeChanged", vec![]),
            ("mutedChanged", vec![]),
            ("deviceChanged", vec![]),
            ("deviceIdChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [("setVolume", vec!["volume"]), ("setMuted", vec!["muted"]), ("setDevice", vec!["device"])] {
            ensure_method(meta, method, &params);
        }
    });
    install_enum(engine, "AudioOutput", &[
        ("NoRole", 0.0), ("Accessibility", 1.0), ("Sonification", 2.0),
        ("Music", 3.0), ("Notification", 4.0), ("Alert", 5.0),
    ]);

    // SoundEffect.
    mutate_type(engine, "SoundEffect", |meta| {
        for (prop, kind, value, readonly) in [
            ("source", PropertyKind::String, QmlValue::String(String::new()), false),
            ("loops", PropertyKind::Int, QmlValue::Number(1.0), false),
            ("volume", PropertyKind::Real, QmlValue::Number(1.0), false),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("status", PropertyKind::Int, QmlValue::Number(0.0), true),
            ("playing", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("category", PropertyKind::String, QmlValue::String(String::new()), false),
            ("autoPlay", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("position", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("duration", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("backend", PropertyKind::String, QmlValue::String("capture".into()), true),
        ] {
            ensure_prop(meta, prop, kind, value, readonly);
        }
        for (signal, params) in [
            ("statusChanged", vec![]),
            ("playingChanged", vec![]),
            ("sourceChanged", vec![]),
            ("loopsChanged", vec![]),
            ("volumeChanged", vec![]),
            ("mutedChanged", vec![]),
            ("positionChanged", vec![]),
            ("aboutToPlay", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for method in ["play", "stop", "pause"] {
            ensure_method(meta, method, &[]);
        }
        ensure_method(meta, "seek", &["position"]);
        ensure_method(meta, "setVolume", &["volume"]);
        ensure_method(meta, "setMuted", &["muted"]);
        ensure_method(meta, "setLoops", &["loops"]);
    });
    install_enum(engine, "SoundEffect", &[
        ("Null", 0.0),
        ("Loading", 1.0),
        ("Ready", 2.0),
        ("Error", 3.0),
        ("Infinite", -1.0),
    ]);

    // AudioInput: explicitly unsupported (reports Error status/errorString).
    mutate_type(engine, "AudioInput", |meta| {
        for (prop, kind, value) in [
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("device", PropertyKind::Var, QmlValue::Undefined),
            ("deviceId", PropertyKind::String, QmlValue::String(String::new())),
            ("volume", PropertyKind::Real, QmlValue::Number(1.0)),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("state", PropertyKind::Int, QmlValue::Number(0.0)),
            ("error", PropertyKind::Int, QmlValue::Number(0.0)),
            ("errorString", PropertyKind::String, QmlValue::String(String::new())),
            ("duration", PropertyKind::Real, QmlValue::Number(0.0)),
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("activeChanged", vec![]),
            ("statusChanged", vec![]),
            ("stateChanged", vec![]),
            ("errorChanged", vec![]),
            ("errorOccurred", vec!["error", "errorString"]),
            ("sourceChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for method in ["start", "stop", "pause", "setDevice"] {
            ensure_method(meta, method, if method == "setDevice" { &["device"] } else { &[] });
        }
    });
    install_enum(engine, "AudioInput", &[
        ("NoError", 0.0),
        ("OpenError", 1.0),
        ("IOError", 2.0),
        ("UnderrunError", 3.0),
        ("FatalError", 4.0),
        ("Null", 0.0),
        ("Loading", 1.0),
        ("Ready", 2.0),
        ("Error", 3.0),
    ]);

    // MediaMetaData.
    mutate_type(engine, "MediaMetaData", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("artist", PropertyKind::String, QmlValue::String(String::new())),
            ("albumTitle", PropertyKind::String, QmlValue::String(String::new())),
            ("albumArtist", PropertyKind::String, QmlValue::String(String::new())),
            ("author", PropertyKind::String, QmlValue::String(String::new())),
            ("comment", PropertyKind::String, QmlValue::String(String::new())),
            ("date", PropertyKind::String, QmlValue::String(String::new())),
            ("genre", PropertyKind::String, QmlValue::String(String::new())),
            ("duration", PropertyKind::Int, QmlValue::Number(0.0)),
            ("mediaType", PropertyKind::Int, QmlValue::Number(0.0)),
            ("resolution", PropertyKind::Var, QmlValue::Undefined),
            ("videoFrameRate", PropertyKind::Real, QmlValue::Number(0.0)),
            ("videoCodec", PropertyKind::String, QmlValue::String(String::new())),
            ("audioCodec", PropertyKind::String, QmlValue::String(String::new())),
            ("audioBitRate", PropertyKind::Int, QmlValue::Number(0.0)),
            ("videoBitRate", PropertyKind::Int, QmlValue::Number(0.0)),
            ("pixelFormat", PropertyKind::String, QmlValue::String(String::new())),
            ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
            ("sampleRate", PropertyKind::Int, QmlValue::Number(0.0)),
            ("channelCount", PropertyKind::Int, QmlValue::Number(0.0)),
            ("url", PropertyKind::String, QmlValue::String(String::new())),
            ("coverArt", PropertyKind::Var, QmlValue::Undefined),
            ("albumCover", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("metaDataChanged", vec![]),
            ("titleChanged", vec![]),
            ("artistChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("value", vec!["key"]),
            ("stringValue", vec!["key"]),
            ("insert", vec!["key", "value"]),
            ("remove", vec!["key"]),
            ("clear", vec![]),
            ("keys", vec![]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    install_enum(engine, "MediaMetaData", &[
        ("Title", 0.0), ("Artist", 1.0), ("AlbumTitle", 2.0),
        ("AlbumArtist", 3.0), ("Author", 4.0), ("Comment", 5.0),
        ("Date", 6.0), ("Genre", 7.0), ("Duration", 8.0),
        ("MediaType", 9.0), ("Resolution", 10.0), ("VideoFrameRate", 11.0),
        ("VideoCodec", 12.0), ("AudioCodec", 13.0), ("AudioBitRate", 14.0),
        ("VideoBitRate", 15.0), ("PixelFormat", 16.0), ("Orientation", 17.0),
        ("SampleRate", 18.0), ("ChannelCount", 19.0), ("URL", 20.0),
        ("CoverArt", 21.0),
    ]);
}

fn install_media_extra_hooks(engine: &mut Engine) {
    for type_name in ["MediaPlayer", "Video"] {
        engine.register_native_factory(type_name, move |engine, object| {
            // Default metadata map so QML can read player.mediaMetaData.title.
            if matches!(engine.get_property(object, "mediaMetaData"), Ok(QmlValue::Undefined) | Ok(QmlValue::Null)) {
                let mut map = BTreeMap::new();
                for key in [
                    "title", "artist", "albumTitle", "albumArtist", "author", "comment",
                    "date", "genre", "videoCodec", "audioCodec", "pixelFormat", "url",
                ] {
                    map.insert(key.to_string(), QmlValue::String(String::new()));
                }
                map.insert("duration".into(), QmlValue::Number(0.0));
                map.insert("sampleRate".into(), QmlValue::Number(0.0));
                map.insert("channelCount".into(), QmlValue::Number(0.0));
                let _ = engine.set_property(object, "mediaMetaData", QmlValue::Map(map));
            }
            engine.register_native_property_listener(object, "audioOutput", |engine, object, _n, value| {
                if !matches!(engine.get_property(object, "audioOutput"), Ok(QmlValue::Undefined)) {
                    let _ = value;
                }
                emit(engine, object, "audioOutputChanged", Vec::new());
            });
            engine.register_native_method(object, "setPlaybackRate", |engine, object, args| {
                let rate = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0);
                let _ = engine.set_property(object, "playbackRate", QmlValue::Number(rate));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "setAudioOutput", |engine, object, args| {
                let value = args.first().cloned().unwrap_or(QmlValue::Null);
                let _ = engine.set_property(object, "audioOutput", value);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "setVideoOutput", |engine, object, args| {
                let value = args.first().cloned().unwrap_or(QmlValue::Null);
                let _ = engine.set_property(object, "videoOutput", value);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_property_listener(object, "source", |engine, object, _n, value| {
                let source = value.to_js_string();
                let loaded = !source.trim().is_empty();
                set_if_changed(engine, object, "available", QmlValue::Bool(true));
                if loaded {
                    let mut map = BTreeMap::new();
                    map.insert("url".into(), QmlValue::String(source));
                    if let Ok(QmlValue::Map(mut existing)) = engine.get_property(object, "mediaMetaData") {
                        for (k, v) in map {
                            existing.insert(k, v);
                        }
                        let _ = engine.set_property(object, "mediaMetaData", QmlValue::Map(existing));
                    }
                    emit(engine, object, "metaDataChanged", Vec::new());
                }
            });
        });
    }

    engine.register_native_factory("AudioOutput", |engine, object| {
        let state = Rc::new(RefCell::new(AudioOutputState::new()));
        AUDIO_OUTPUT_STATES.with(|map| {
            map.borrow_mut().insert(object, state.clone());
        });
        let _ = engine.set_property(
            object,
            "backend",
            QmlValue::String(audio_backend_label()),
        );
        {
            let state = state.clone();
            engine.register_native_property_listener(object, "volume", move |engine, object, _n, value| {
                let volume = value.as_f64().unwrap_or(1.0);
                let volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 1.0 };
                state.borrow_mut().volume = volume as f32;
                set_if_changed(engine, object, "volume", QmlValue::Number(volume));
                emit(engine, object, "volumeChanged", Vec::new());
            });
        }
        {
            let state = state.clone();
            engine.register_native_property_listener(object, "muted", move |engine, object, _n, value| {
                state.borrow_mut().muted = value.is_truthy();
                emit(engine, object, "mutedChanged", Vec::new());
            });
        }
        engine.register_native_method(object, "setVolume", |engine, object, args| {
            let volume = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0);
            let volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 1.0 };
            let _ = engine.set_property(object, "volume", QmlValue::Number(volume));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setMuted", |engine, object, args| {
            let muted = args.first().map(|v| v.is_truthy()).unwrap_or(false);
            let _ = engine.set_property(object, "muted", QmlValue::Bool(muted));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setDevice", |engine, object, args| {
            let value = args.first().cloned().unwrap_or(QmlValue::Null);
            let _ = engine.set_property(object, "device", value);
            emit(engine, object, "deviceChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        let state_for_destroy = state.clone();
        engine.register_native_destroy_hook(object, move |_engine, object| {
            let _ = &state_for_destroy;
            AUDIO_OUTPUT_STATES.with(|map| {
                map.borrow_mut().remove(&object);
            });
        });
    });

    engine.register_native_factory("SoundEffect", |engine, object| {
        let state = Rc::new(RefCell::new(SoundState::new()));
        SOUND_STATES.with(|map| {
            map.borrow_mut().insert(object, state.clone());
        });
        engine.add_native_property(
            object,
            "__kaniAudio",
            PropertyKind::Int,
            QmlValue::Number(1.0),
            true,
        );
        engine.register_native_property_listener(object, "source", {
            let state = state.clone();
            move |engine, object, _n, value| {
                let source = value.to_js_string();
                let status: f64 = if source.trim().is_empty() { 0.0 } else { 2.0 };
                let (duration, position) = {
                    let mut st = state.borrow_mut();
                    st.source = source;
                    st.loaded_attempted = false;
                    st.clip = None;
                    st.position_frames = 0;
                    st.loops_completed = 0;
                    st.produced_samples = 0;
                    st.status = status.round() as i64;
                    st.ensure_loaded();
                    (st.duration_ms(), st.position_ms())
                };
                set_if_changed(engine, object, "status", QmlValue::Number(status));
                set_if_changed(engine, object, "duration", QmlValue::Number(duration as f64));
                set_if_changed(engine, object, "position", QmlValue::Number(position as f64));
                set_if_changed(
                    engine,
                    object,
                    "backend",
                    QmlValue::String(audio_backend_label()),
                );
                if get_bool(engine, object, "autoPlay", false) && status > 0.0 {
                    let _ = engine.invoke(object, "play", Vec::new());
                }
            }
        });
        engine.register_native_property_listener(object, "loops", {
            let state = state.clone();
            move |engine, object, _n, value| {
                state.borrow_mut().loops = value.as_f64().unwrap_or(1.0).round() as i64;
                emit(engine, object, "loopsChanged", Vec::new());
            }
        });
        engine.register_native_property_listener(object, "volume", {
            let state = state.clone();
            move |engine, object, _n, value| {
                let raw = value.as_f64().unwrap_or(1.0);
                let volume = if raw.is_finite() { raw.clamp(0.0, 1.0) } else { 1.0 };
                state.borrow_mut().volume = volume as f32;
                set_if_changed(engine, object, "volume", QmlValue::Number(volume));
                emit(engine, object, "volumeChanged", Vec::new());
            }
        });
        engine.register_native_property_listener(object, "muted", {
            let state = state.clone();
            move |engine, object, _n, value| {
                state.borrow_mut().muted = value.is_truthy();
                emit(engine, object, "mutedChanged", Vec::new());
            }
        });
        engine.register_native_property_listener(object, "playing", {
            let state = state.clone();
            move |engine, object, _n, value| {
                let want = value.is_truthy();
                let changed = {
                    let mut st = state.borrow_mut();
                    let changed = st.playing != want;
                    if want && changed {
                        if let Some(clip) = &st.clip {
                            if clip.frames() > 0 && st.position_frames >= clip.frames() {
                                st.position_frames = 0;
                                st.loops_completed = 0;
                                st.produced_samples = 0;
                            }
                        }
                    }
                    st.playing = want;
                    changed
                };
                if changed {
                    if want {
                        emit(engine, object, "aboutToPlay", Vec::new());
                    }
                    emit(engine, object, "playingChanged", Vec::new());
                }
            }
        });
        engine.register_native_method(object, "play", {
            let state = state.clone();
            move |engine, object, _args| {
                let source = {
                    let mut st = state.borrow_mut();
                    if st.source.trim().is_empty() {
                        st.status = 0;
                        None
                    } else {
                        st.restart();
                        st.playing = true;
                        Some(st.status)
                    }
                };
                if source.is_none() {
                    set_if_changed(engine, object, "status", QmlValue::Number(0.0));
                    return Ok(QmlValue::Undefined);
                }
                set_if_changed(engine, object, "status", QmlValue::Number(2.0));
                let _ = engine.set_property(object, "playing", QmlValue::Bool(true));
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "stop", {
            let state = state.clone();
            move |engine, object, _args| {
                {
                    let mut st = state.borrow_mut();
                    st.playing = false;
                    st.position_frames = 0;
                    st.loops_completed = 0;
                }
                set_if_changed(engine, object, "playing", QmlValue::Bool(false));
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "pause", {
            let state = state.clone();
            move |engine, object, _args| {
                state.borrow_mut().playing = false;
                set_if_changed(engine, object, "playing", QmlValue::Bool(false));
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "seek", {
            let state = state.clone();
            move |engine, object, args| {
                let ms = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(0.0) as u64;
                let position = {
                    let mut st = state.borrow_mut();
                    st.seek_ms(ms);
                    st.position_ms()
                };
                set_if_changed(engine, object, "position", QmlValue::Number(position as f64));
                emit(engine, object, "positionChanged", Vec::new());
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "setVolume", {
            let state = state.clone();
            move |engine, object, args| {
                let raw = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0);
                let volume = if raw.is_finite() { raw.clamp(0.0, 1.0) } else { 1.0 };
                state.borrow_mut().volume = volume as f32;
                let _ = engine.set_property(object, "volume", QmlValue::Number(volume));
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "setMuted", {
            let state = state.clone();
            move |engine, object, args| {
                let muted = args.first().map(|v| v.is_truthy()).unwrap_or(false);
                state.borrow_mut().muted = muted;
                let _ = engine.set_property(object, "muted", QmlValue::Bool(muted));
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "setLoops", {
            let state = state.clone();
            move |engine, object, args| {
                let loops = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0).round() as i64;
                state.borrow_mut().loops = loops;
                let _ = engine.set_property(object, "loops", QmlValue::Number(loops as f64));
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_destroy_hook(object, move |_engine, object| {
            SOUND_STATES.with(|map| {
                map.borrow_mut().remove(&object);
            });
        });
    });

    // ShaderEffectSource methods for non-live capture refresh and textureSize.
    mutate_type(engine, "ShaderEffectSource", |meta| {
        for (prop, kind, value) in [
            ("sourceItem", PropertyKind::Var, QmlValue::Undefined),
            ("hideSource", PropertyKind::Bool, QmlValue::Bool(false)),
            ("live", PropertyKind::Bool, QmlValue::Bool(true)),
            ("recursive", PropertyKind::Bool, QmlValue::Bool(false)),
            ("textureSize", PropertyKind::Var, QmlValue::Undefined),
            ("smooth", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for method in ["update", "scheduleUpdate"] {
            ensure_method(meta, method, &[]);
        }
        ensure_signal(meta, "update", &[]);
    });
    static NEXT_CAPTURE_UID: AtomicU64 = AtomicU64::new(1);
    engine.register_native_factory("ShaderEffectSource", |engine, object| {
        engine.add_native_property(
            object,
            "__kaniCaptureGen",
            PropertyKind::Int,
            QmlValue::Number(0.0),
            false,
        );
        let uid = NEXT_CAPTURE_UID.fetch_add(1, Ordering::Relaxed);
        engine.add_native_property(
            object,
            "__kaniCaptureUid",
            PropertyKind::Int,
            QmlValue::Number(uid as f64),
            true,
        );
        let _ = engine.set_property(object, "__kaniCaptureUid", QmlValue::Number(uid as f64));
        for method in ["update", "scheduleUpdate"] {
            engine.register_native_method(object, method, |engine, object, _args| {
                let generation = match engine.get_property(object, "__kaniCaptureGen") {
                    Ok(QmlValue::Number(n)) => n.max(0.0).round() as u64 + 1,
                    _ => 1,
                };
                let _ = engine.set_property(
                    object,
                    "__kaniCaptureGen",
                    QmlValue::Number(generation as f64),
                );
                let _ = engine.emit_signal_now(object, "update", Vec::new());
                Ok(QmlValue::Undefined)
            });
        }
    });

    engine.register_native_factory("AudioInput", |engine, object| {
        engine.register_native_method(object, "start", |engine, object, _args| {
            let message = "AudioInput is not supported by the Kani headless runtime";
            set_if_changed(engine, object, "active", QmlValue::Bool(false));
            set_if_changed(engine, object, "status", QmlValue::Number(3.0));
            set_if_changed(engine, object, "state", QmlValue::Number(0.0));
            set_if_changed(engine, object, "error", QmlValue::Number(4.0));
            set_if_changed(engine, object, "errorString", QmlValue::String(message.into()));
            emit(engine, object, "errorChanged", Vec::new());
            emit(
                engine,
                object,
                "errorOccurred",
                vec![QmlValue::Number(4.0), QmlValue::String(message.into())],
            );
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "stop", |engine, object, _args| {
            set_if_changed(engine, object, "active", QmlValue::Bool(false));
            set_if_changed(engine, object, "state", QmlValue::Number(0.0));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "pause", |engine, object, _args| {
            set_if_changed(engine, object, "active", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setDevice", |engine, object, args| {
            let value = args.first().cloned().unwrap_or(QmlValue::Null);
            let _ = engine.set_property(object, "device", value);
            Ok(QmlValue::Undefined)
        });
    });

    engine.register_native_factory("MediaMetaData", |engine, object| {
        let fields = [
            "title", "artist", "albumTitle", "albumArtist", "author", "comment", "date",
            "genre", "duration", "mediaType", "resolution", "videoFrameRate", "videoCodec",
            "audioCodec", "audioBitRate", "videoBitRate", "pixelFormat", "orientation",
            "sampleRate", "channelCount", "url", "coverArt", "albumCover",
        ];
        engine.register_native_method(object, "value", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            Ok(engine.get_property(object, &key).unwrap_or(QmlValue::Undefined))
        });
        engine.register_native_method(object, "stringValue", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            Ok(QmlValue::String(
                engine.get_property(object, &key).map(|v| v.to_js_string()).unwrap_or_default(),
            ))
        });
        engine.register_native_method(object, "insert", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            if let Some(value) = args.get(1) {
                let _ = engine.set_property(object, &key, value.clone());
                emit(engine, object, "metaDataChanged", Vec::new());
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "remove", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            let _ = engine.set_property(object, &key, QmlValue::String(String::new()));
            emit(engine, object, "metaDataChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "clear", move |engine, object, _args| {
            for field in fields {
                let _ = engine.set_property(object, field, QmlValue::String(String::new()));
            }
            emit(engine, object, "metaDataChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "keys", move |_engine, _object, _args| {
            let keys: Vec<QmlValue> = fields
                .iter()
                .map(|k| QmlValue::String((*k).to_string()))
                .collect();
            Ok(QmlValue::Array(keys))
        });
    });
}

fn normalize_meta_key(key: &str) -> String {
    match key {
        "Title" | "title" => "title".into(),
        "Artist" | "artist" => "artist".into(),
        "AlbumTitle" | "albumTitle" => "albumTitle".into(),
        "AlbumArtist" | "albumArtist" => "albumArtist".into(),
        "Author" | "author" => "author".into(),
        "Comment" | "comment" => "comment".into(),
        "Date" | "date" => "date".into(),
        "Genre" | "genre" => "genre".into(),
        "Duration" | "duration" => "duration".into(),
        "MediaType" | "mediaType" => "mediaType".into(),
        "Resolution" | "resolution" => "resolution".into(),
        "VideoFrameRate" | "videoFrameRate" => "videoFrameRate".into(),
        "VideoCodec" | "videoCodec" => "videoCodec".into(),
        "AudioCodec" | "audioCodec" => "audioCodec".into(),
        "AudioBitRate" | "audioBitRate" => "audioBitRate".into(),
        "VideoBitRate" | "videoBitRate" => "videoBitRate".into(),
        "PixelFormat" | "pixelFormat" => "pixelFormat".into(),
        "Orientation" | "orientation" => "orientation".into(),
        "SampleRate" | "sampleRate" => "sampleRate".into(),
        "ChannelCount" | "channelCount" => "channelCount".into(),
        "URL" | "url" => "url".into(),
        "CoverArt" | "coverArt" => "coverArt".into(),
        other => other.to_string(),
    }
}

pub fn install_multimedia(engine: &mut Engine) {
    install_multimedia_types(engine);
    install_media_extra_hooks(engine);
    engine.register_native_flush_hook(move |engine| {
        flush_audio_objects(engine, 0);
        sync_shader_source_texture_sizes(engine);
    });
    // Global audio diagnostics: expose the resolved backend (capture vs
    // real command) on every engine object graph via the `backend` props
    // already installed on AudioOutput/SoundEffect. On a fresh install
    // (reload with a new engine) the previous real child is reaped here so
    // reload/destroy never leave orphans.
    shutdown_audio_backend();
}

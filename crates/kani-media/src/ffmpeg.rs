// SPDX-License-Identifier: AGPL-3.0-only
//! FFmpeg command-line backend.
//!
//! Metadata is probed with `ffprobe` and frames are extracted on demand by a
//! dedicated worker thread that runs `ffmpeg` with a bounded one-frame
//! rawvideo RGBA pipe. Arguments are always passed as a `Vec` (never through a
//! shell), the child process is killed on cancellation/drop, and the render
//! thread only ever waits on or polls the worker's result slot.
//!
//! No FFmpeg library is linked. If the binaries are missing, loading fails
//! with [`MediaError::Backend`] and callers can fall back to
//! [`crate::AnimatedImageBackend`] or [`crate::MediaHub`]'s automatic routing.

use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use kani_shell::media::{
    MediaBackend, MediaError, MediaFrame, MediaInfo, MediaSnapshot, VideoFrameSource,
};

use crate::transport::Transport;

/// Maximum decoded RGBA frame size accepted from a single ffmpeg invocation.
const MAX_FRAME_BYTES: u64 = 512 * 1024 * 1024;

/// Returns true when both `ffmpeg` and `ffprobe` can be executed from `PATH`.
pub fn ffmpeg_tools_available() -> bool {
    tools_available("ffmpeg", "ffprobe")
}

/// Checks a specific `ffmpeg` / `ffprobe` executable pair.
pub fn tools_available(ffmpeg: &str, ffprobe: &str) -> bool {
    let probe_ok = Command::new(ffprobe)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !probe_ok {
        return false;
    }
    Command::new(ffmpeg)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Converts a local source string into a safe positional argument for FFmpeg.
pub(crate) fn ffmpeg_input_arg(source: &str) -> String {
    let mut input = source.strip_prefix("file://").unwrap_or(source);
    if input.is_empty() {
        input = source;
    }
    if input.starts_with('-') {
        // Prevent a filename beginning with '-' from being parsed as an option.
        format!("./{input}")
    } else {
        input.to_string()
    }
}

fn format_seconds(position_ms: u64) -> String {
    format!("{}.{:03}", position_ms / 1000, position_ms % 1000)
}

fn parse_flat_value(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        raw.to_string()
    }
}

fn parse_seconds_ms(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "N/A" {
        return None;
    }
    let seconds: f64 = raw.parse().ok()?;
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    let ms = (seconds * 1000.0).round();
    if !ms.is_finite() || ms < 0.0 {
        return None;
    }
    let ms = ms.min(u64::MAX as f64) as u64;
    if ms == 0 { None } else { Some(ms) }
}

#[derive(Debug, Default)]
struct ProbeStream {
    codec_type: String,
    width: u32,
    height: u32,
    duration_ms: Option<u64>,
    attached_pic: bool,
    title: Option<String>,
    fps: Option<f64>,
}

fn parse_rate(raw: &str) -> Option<f64> {
    let raw = raw.trim().trim_matches('"');
    if raw.is_empty() {
        return None;
    }
    let value = if let Some((num, den)) = raw.split_once('/') {
        let num: f64 = num.parse().ok()?;
        let den: f64 = den.parse().ok()?;
        if den <= 0.0 {
            return None;
        }
        num / den
    } else {
        raw.parse().ok()?
    };
    (value.is_finite() && value > 0.0).then_some(value)
}

fn parse_ffprobe_flat_details(
    source: &str,
    text: &str,
) -> Result<(MediaInfo, Option<f64>), MediaError> {
    let mut streams: BTreeMap<u32, ProbeStream> = BTreeMap::new();
    let mut format_duration = None;
    let mut format_title: Option<String> = None;
    let mut saw_media = false;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let value = parse_flat_value(raw_value);
        if let Some(rest) = key.strip_prefix("streams.stream.") {
            let Some((index, field)) = rest.split_once('.') else {
                continue;
            };
            let Ok(index) = index.parse::<u32>() else {
                continue;
            };
            let stream = streams.entry(index).or_default();
            let lower = field.to_ascii_lowercase();
            match lower.as_str() {
                "codec_type" => stream.codec_type = value,
                "width" => stream.width = value.parse().unwrap_or(0),
                "height" => stream.height = value.parse().unwrap_or(0),
                "duration" => stream.duration_ms = parse_seconds_ms(&value),
                "disposition.attached_pic" => stream.attached_pic = value.trim() == "1",
                "avg_frame_rate" => {
                    if stream.fps.is_none() {
                        stream.fps = parse_rate(&value);
                    }
                }
                "r_frame_rate" => {
                    if stream.fps.is_none() {
                        stream.fps = parse_rate(&value);
                    }
                }
                "tags.title" => {
                    if !value.is_empty() {
                        stream.title = Some(value);
                    }
                }
                _ => {}
            }
            saw_media = true;
        } else if let Some(field) = key.strip_prefix("format.") {
            let lower = field.to_ascii_lowercase();
            match lower.as_str() {
                "duration" => format_duration = parse_seconds_ms(&value),
                "tags.title" => {
                    if !value.is_empty() {
                        format_title = Some(value);
                    }
                }
                _ => {}
            }
            if lower != "filename" {
                saw_media = true;
            }
        }
    }

    if !saw_media {
        return Err(MediaError::Backend(format!(
            "ffprobe returned no format or stream information for '{source}'"
        )));
    }

    let video: Option<&ProbeStream> = streams
        .values()
        .find(|s| s.codec_type == "video" && !s.attached_pic && s.width > 0 && s.height > 0)
        .or_else(|| {
            streams
                .values()
                .find(|s| s.codec_type == "video" && s.width > 0 && s.height > 0)
        });
    let has_video = video.is_some();
    let (width, height) = video.map_or((0, 0), |stream| (stream.width, stream.height));

    let has_audio = streams.values().any(|s| s.codec_type == "audio");
    let duration_ms = format_duration
        .or_else(|| video.and_then(|s| s.duration_ms))
        .or_else(|| streams.values().find_map(|s| s.duration_ms));

    let title = format_title
        .or_else(|| video.and_then(|s| s.title.clone()))
        .or_else(|| streams.values().find_map(|s| s.title.clone()))
        .filter(|title| !title.is_empty());

    let frame_rate = video.and_then(|stream| stream.fps);
    Ok((
        MediaInfo {
            source: source.to_string(),
            duration_ms,
            width,
            height,
            has_video,
            has_audio,
            title,
        },
        frame_rate,
    ))
}

/// Parses `ffprobe -show_format -show_streams -of flat` output into a
/// [`MediaInfo`]. Kept public so the parser can be tested without FFmpeg.
pub fn parse_ffprobe_flat(source: &str, text: &str) -> Result<MediaInfo, MediaError> {
    parse_ffprobe_flat_details(source, text).map(|(info, _)| info)
}

fn run_probe(ffprobe: &str, source: &str) -> Result<(MediaInfo, Option<f64>), MediaError> {
    if source.is_empty() {
        return Err(MediaError::Backend("empty source".into()));
    }
    let input = ffmpeg_input_arg(source);
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-show_format", "-show_streams", "-of", "flat"])
        .arg(&input)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| MediaError::Backend(format!("failed to run ffprobe: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        let detail = if stderr.is_empty() {
            format!("ffprobe exited with {}", output.status)
        } else {
            format!("ffprobe failed for '{source}': {stderr}")
        };
        return Err(MediaError::Backend(detail));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_ffprobe_flat_details(source, &text)
}

#[derive(Debug, Clone)]
struct WorkerConfig {
    ffmpeg: String,
    input: String,
    width: u32,
    height: u32,
    static_media: bool,
    frame_ms: Option<f64>,
}

#[derive(Debug, Clone)]
struct RawFrame {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    pts_ms: u64,
}

#[derive(Debug)]
struct WorkerState {
    active_child: Option<Child>,
    current_token: u64,
    completed_token: u64,
    completed: Option<Result<RawFrame, MediaError>>,
    alive: bool,
    shutting_down: bool,
    spawn_count: u64,
}

#[derive(Debug)]
struct SharedState {
    inner: Mutex<WorkerState>,
    cv: Condvar,
}

impl SharedState {
    fn lock(&self) -> MutexGuard<'_, WorkerState> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

struct AliveGuard {
    shared: Arc<SharedState>,
}

impl Drop for AliveGuard {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.alive = false;
        state.shutting_down = true;
        self.shared.cv.notify_all();
    }
}

enum WorkerCommand {
    Decode { token: u64, position_ms: u64 },
    Shutdown,
}

#[derive(Debug)]
struct FfmpegWorker {
    tx: mpsc::Sender<WorkerCommand>,
    shared: Arc<SharedState>,
    join: Option<JoinHandle<()>>,
}

impl FfmpegWorker {
    fn spawn(config: WorkerConfig) -> Result<Self, MediaError> {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(SharedState {
            inner: Mutex::new(WorkerState {
                active_child: None,
                current_token: 0,
                completed_token: 0,
                completed: None,
                alive: true,
                shutting_down: false,
                spawn_count: 0,
            }),
            cv: Condvar::new(),
        });
        let worker_shared = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("kani-media-ffmpeg".into())
            .spawn(move || worker_main(rx, worker_shared, config))
            .map_err(|err| MediaError::Backend(format!("failed to spawn decode worker: {err}")))?;
        Ok(Self {
            tx,
            shared,
            join: Some(join),
        })
    }

    fn spawn_count(&self) -> u64 {
        self.shared.lock().spawn_count
    }

    fn cancel_active(&self) {
        let mut state = self.shared.lock();
        state.current_token = 0;
        state.completed_token = 0;
        state.completed = None;
        let child = state.active_child.take();
        drop(state);
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.shared.cv.notify_all();
    }

    fn begin_request(
        &self,
        token: u64,
        position_ms: u64,
        cancel_pending: bool,
    ) -> Result<(), MediaError> {
        if cancel_pending {
            self.cancel_active();
        }
        {
            let mut state = self.shared.lock();
            if !state.alive || state.shutting_down {
                return Err(MediaError::Backend("ffmpeg worker stopped".into()));
            }
            state.current_token = token;
            state.completed_token = 0;
            state.completed = None;
        }
        self.tx
            .send(WorkerCommand::Decode { token, position_ms })
            .map_err(|_| MediaError::Backend("ffmpeg worker stopped".into()))
    }

    fn wait(&self, token: u64) -> Result<RawFrame, MediaError> {
        let mut state = self.shared.lock();
        loop {
            if state.current_token != token {
                return Err(MediaError::Backend("decode cancelled".into()));
            }
            if state.completed_token == token {
                if let Some(result) = state.completed.take() {
                    return result;
                }
            }
            if !state.alive || state.shutting_down {
                return Err(MediaError::Backend("ffmpeg worker stopped".into()));
            }
            let (guard, _timeout) = self
                .shared
                .cv
                .wait_timeout(state, Duration::from_millis(100))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
        }
    }

    fn try_take(&self, token: u64) -> Option<Result<RawFrame, MediaError>> {
        let mut state = self.shared.lock();
        if state.current_token != token {
            return Some(Err(MediaError::Backend("decode cancelled".into())));
        }
        if state.completed_token == token {
            if let Some(result) = state.completed.take() {
                return Some(result);
            }
        }
        if !state.alive || state.shutting_down {
            return Some(Err(MediaError::Backend("ffmpeg worker stopped".into())));
        }
        None
    }
}

impl Drop for FfmpegWorker {
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.shutting_down = true;
            state.current_token = 0;
            let child = state.active_child.take();
            drop(state);
            if let Some(mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let _ = self.tx.send(WorkerCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

struct StreamDecoder {
    shared: Arc<SharedState>,
    stdout: ChildStdout,
    stderr: Arc<Mutex<String>>,
    stderr_join: Option<JoinHandle<()>>,
    /// Timestamp of the next unread frame from the persistent pipe.
    next_pos_ms: f64,
}

impl StreamDecoder {
    fn stderr_text(&self) -> String {
        self.stderr
            .lock()
            .map(|text| text.clone())
            .unwrap_or_default()
    }
}

impl Drop for StreamDecoder {
    fn drop(&mut self) {
        let child = self.shared.lock().active_child.take();
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(join) = self.stderr_join.take() {
            let _ = join.join();
        }
    }
}

fn is_cancelled(shared: &Arc<SharedState>, token: u64) -> bool {
    let state = shared.lock();
    state.shutting_down || state.current_token != token
}

fn spawn_decoder(
    shared: &Arc<SharedState>,
    config: &WorkerConfig,
    start_ms: u64,
) -> Result<StreamDecoder, MediaError> {
    let mut command = Command::new(&config.ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if !config.static_media && start_ms > 0 {
        command.args(["-ss", &format_seconds(start_ms)]);
    }
    command.args(["-noautorotate", "-i", &config.input]);
    command.args([
        "-an",
        "-sn",
        "-dn",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-flush_packets",
        "1",
        "pipe:1",
    ]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|err| MediaError::Backend(format!("failed to run ffmpeg: {err}")))?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(MediaError::Backend("ffmpeg stdout pipe unavailable".into()));
    };
    let stderr = child.stderr.take();
    let stderr_buf = Arc::new(Mutex::new(String::new()));
    let stderr_join = stderr.and_then(|mut stderr| {
        let buf = Arc::clone(&stderr_buf);
        thread::Builder::new()
            .name("kani-media-ffmpeg-stderr".into())
            .spawn(move || drain_stderr(&mut stderr, buf))
            .ok()
    });
    {
        let mut state = shared.lock();
        if state.shutting_down {
            drop(state);
            let _ = child.kill();
            let _ = child.wait();
            if let Some(join) = stderr_join {
                let _ = join.join();
            }
            return Err(MediaError::Backend("decode cancelled".into()));
        }
        state.active_child = Some(child);
        state.spawn_count += 1;
    }
    Ok(StreamDecoder {
        shared: Arc::clone(shared),
        stdout,
        stderr: stderr_buf,
        stderr_join,
        next_pos_ms: start_ms as f64,
    })
}

fn drain_stderr(stderr: &mut ChildStderr, buf: Arc<Mutex<String>>) {
    let mut chunk = [0u8; 4096];
    loop {
        match stderr.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(mut text) = buf.lock() {
                    if text.len() < 16 * 1024 {
                        text.push_str(&String::from_utf8_lossy(&chunk[..n]));
                    }
                }
            }
            Err(_) => break,
        }
    }
}

fn read_raw_frame(stdout: &mut ChildStdout, expected: usize) -> std::io::Result<Vec<u8>> {
    let mut pixels = vec![0u8; expected];
    stdout.read_exact(&mut pixels)?;
    Ok(pixels)
}

fn failed_frame_error(err: &str, stderr: &str) -> MediaError {
    MediaError::Backend(format!(
        "failed to read ffmpeg frame: {err}{}",
        if stderr.trim().is_empty() {
            String::new()
        } else {
            format!(" ({})", stderr.trim())
        }
    ))
}

fn decode_request(
    shared: &Arc<SharedState>,
    config: &WorkerConfig,
    token: u64,
    position_ms: u64,
    stream: &mut Option<StreamDecoder>,
    static_frame: &mut Option<RawFrame>,
) -> Result<RawFrame, MediaError> {
    let expected_bytes = (config.width as u64)
        .checked_mul(config.height as u64)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| MediaError::Backend("frame dimensions overflow".into()))?;
    if expected_bytes == 0 {
        return Err(MediaError::Backend("invalid zero frame dimensions".into()));
    }
    if expected_bytes > MAX_FRAME_BYTES {
        return Err(MediaError::Backend(format!(
            "decoded frame of {expected_bytes} bytes exceeds limit"
        )));
    }
    let expected = expected_bytes as usize;
    if is_cancelled(shared, token) {
        return Err(MediaError::Backend("decode cancelled".into()));
    }

    if config.static_media {
        if let Some(frame) = static_frame {
            return Ok(frame.clone());
        }
        *stream = None;
        let mut decoder = spawn_decoder(shared, config, 0)?;
        let pixels = match read_raw_frame(&mut decoder.stdout, expected) {
            Ok(pixels) => pixels,
            Err(err) => {
                let stderr = decoder.stderr_text();
                *stream = None;
                return Err(failed_frame_error(&err.to_string(), &stderr));
            }
        };
        *stream = None;
        let frame = RawFrame {
            width: config.width,
            height: config.height,
            pixels,
            pts_ms: 0,
        };
        *static_frame = Some(frame.clone());
        return Ok(frame);
    }

    let frame_ms = config.frame_ms.unwrap_or(0.0);
    // Drop a decoder whose child was killed externally (cancel/seek).
    if stream.is_some() && shared.lock().active_child.is_none() {
        *stream = None;
    }
    if frame_ms <= 0.0 {
        *stream = None;
    } else if let Some(decoder) = stream.as_mut() {
        let delta = position_ms as f64 - decoder.next_pos_ms;
        let tolerance = 1.0;
        let max_skip_ms = frame_ms * 120.0;
        if delta >= -tolerance && delta <= max_skip_ms {
            let steps = if delta <= 0.0 {
                0usize
            } else {
                (delta / frame_ms).floor() as usize
            };
            let mut failed = false;
            for _ in 0..steps {
                if is_cancelled(shared, token) {
                    *stream = None;
                    return Err(MediaError::Backend("decode cancelled".into()));
                }
                if read_raw_frame(&mut decoder.stdout, expected).is_err() {
                    failed = true;
                    break;
                }
            }
            if !failed {
                if is_cancelled(shared, token) {
                    *stream = None;
                    return Err(MediaError::Backend("decode cancelled".into()));
                }
                match read_raw_frame(&mut decoder.stdout, expected) {
                    Ok(pixels) => {
                        decoder.next_pos_ms += (steps as f64 + 1.0) * frame_ms;
                        return Ok(RawFrame {
                            width: config.width,
                            height: config.height,
                            pixels,
                            pts_ms: position_ms,
                        });
                    }
                    Err(_) => {
                        failed = true;
                    }
                }
            }
            if failed && is_cancelled(shared, token) {
                *stream = None;
                return Err(MediaError::Backend("decode cancelled".into()));
            }
        }
    }

    // Start (or restart) the stream at the requested position.
    *stream = None;
    if is_cancelled(shared, token) {
        return Err(MediaError::Backend("decode cancelled".into()));
    }
    let mut decoder = spawn_decoder(shared, config, position_ms)?;
    let pixels = match read_raw_frame(&mut decoder.stdout, expected) {
        Ok(pixels) => pixels,
        Err(err) => {
            let stderr = decoder.stderr_text();
            *stream = None;
            if is_cancelled(shared, token) {
                return Err(MediaError::Backend("decode cancelled".into()));
            }
            return Err(failed_frame_error(&err.to_string(), &stderr));
        }
    };
    decoder.next_pos_ms = position_ms as f64 + frame_ms;
    if is_cancelled(shared, token) {
        *stream = None;
        return Err(MediaError::Backend("decode cancelled".into()));
    }
    *stream = Some(decoder);
    Ok(RawFrame {
        width: config.width,
        height: config.height,
        pixels,
        pts_ms: position_ms,
    })
}

fn worker_main(
    rx: mpsc::Receiver<WorkerCommand>,
    shared: Arc<SharedState>,
    config: WorkerConfig,
) {
    let _alive = AliveGuard {
        shared: Arc::clone(&shared),
    };
    let mut stream: Option<StreamDecoder> = None;
    let mut static_frame: Option<RawFrame> = None;
    loop {
        let command = match rx.recv() {
            Ok(command) => command,
            Err(_) => return,
        };
        let (mut token, mut position_ms) = match command {
            WorkerCommand::Shutdown => return,
            WorkerCommand::Decode { token, position_ms } => (token, position_ms),
        };
        // Coalesce queued requests: only the newest one matters.
        let mut shutdown = false;
        loop {
            match rx.try_recv() {
                Ok(WorkerCommand::Decode {
                    token: next_token,
                    position_ms: next_position,
                }) => {
                    token = next_token;
                    position_ms = next_position;
                }
                Ok(WorkerCommand::Shutdown) => {
                    shutdown = true;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    shutdown = true;
                    break;
                }
            }
        }
        if shutdown {
            return;
        }
        {
            let state = shared.lock();
            if state.shutting_down || state.current_token != token {
                continue;
            }
        }
        let result = decode_request(
            &shared,
            &config,
            token,
            position_ms,
            &mut stream,
            &mut static_frame,
        );
        let mut state = shared.lock();
        if state.current_token == token && !state.shutting_down {
            state.completed_token = token;
            state.completed = Some(result);
            shared.cv.notify_all();
        }
    }
}

/// FFmpeg CLI video/image backend.
///
/// * `ffprobe` supplies duration, dimensions, stream flags and title at load.
/// * `ffmpeg` extracts one tightly packed RGBA8 frame per request on a worker
///   thread into a bounded single-frame slot. [`frame_at`](VideoFrameSource::frame_at)
///   requests and waits synchronously; [`request_frame_async`](Self::request_frame_async)
///   plus [`try_take_frame`](Self::try_take_frame) let a render loop stay
///   non-blocking and pull the latest decoded frame when ready.
/// * Cancellation kills the active child immediately; dropping the backend
///   kills the child and joins the worker.
/// * Audio is not decoded: `-an` is always passed and volume/muted are
///   reported/kept as transport state for a future audio backend.
/// * Sources whose probe has no positive duration are treated as static
///   images (the frame is extracted once at position 0 and reused).
#[derive(Debug)]
pub struct FfmpegCliBackend {
    transport: Transport,
    ffprobe: String,
    ffmpeg: String,
    worker: Option<FfmpegWorker>,
    pending_token: Option<u64>,
    next_token: u64,
}

impl Default for FfmpegCliBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FfmpegCliBackend {
    pub fn new() -> Self {
        Self::with_tools("ffprobe", "ffmpeg")
    }

    /// Creates a backend using explicit `ffprobe` / `ffmpeg` executables.
    pub fn with_tools(ffprobe: impl Into<String>, ffmpeg: impl Into<String>) -> Self {
        Self {
            transport: Transport::new(),
            ffprobe: ffprobe.into(),
            ffmpeg: ffmpeg.into(),
            worker: None,
            pending_token: None,
            next_token: 1,
        }
    }

    fn clamp_position(&self, position_ms: u64) -> u64 {
        if self.transport.info.duration_ms.is_none() {
            return 0;
        }
        match self.transport.info.duration_ms {
            Some(duration) if duration > 0 => position_ms.min(duration.saturating_sub(1)),
            _ => position_ms,
        }
    }

    /// Starts an asynchronous decode request at `position_ms`. Only one frame
    /// may be pending; a new request cancels/replaces the previous one.
    pub fn request_frame_async(&mut self, position_ms: u64) -> Result<(), MediaError> {
        self.transport.require_loaded()?;
        if !self.transport.info.has_video || self.worker.is_none() {
            return Err(MediaError::Unsupported(
                "source has no video stream".into(),
            ));
        }
        let position = self.clamp_position(position_ms);
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1).max(1);
        let had_pending = self.pending_token.take().is_some();
        let worker = self
            .worker
            .as_ref()
            .ok_or_else(|| MediaError::Backend("ffmpeg worker unavailable".into()))?;
        worker.begin_request(token, position, had_pending)?;
        self.pending_token = Some(token);
        Ok(())
    }

    /// Number of FFmpeg decoder processes spawned so far. Sequential frame
    /// requests reuse one persistent streaming process, so this stays small.
    pub fn decode_process_spawns(&self) -> u64 {
        self.worker
            .as_ref()
            .map(|worker| worker.spawn_count())
            .unwrap_or(0)
    }

    /// Non-blocking poll for the frame requested by
    /// [`request_frame_async`](Self::request_frame_async).
    pub fn try_take_frame(&mut self) -> Option<Result<MediaFrame, MediaError>> {
        let token = self.pending_token?;
        let result = self.worker.as_ref()?.try_take(token);
        let result = match result {
            Some(result) => result,
            None => return None,
        };
        self.pending_token = None;
        Some(result.map(|raw| self.raw_to_frame(raw)))
    }

    /// Cancels any in-flight decode (killing the ffmpeg child) and discards
    /// the pending result.
    pub fn cancel_decode(&mut self) {
        self.pending_token = None;
        if let Some(worker) = self.worker.as_ref() {
            worker.cancel_active();
        }
    }

    fn raw_to_frame(&mut self, raw: RawFrame) -> MediaFrame {
        let sequence = self.transport.next_sequence();
        MediaFrame {
            width: raw.width,
            height: raw.height,
            pixels: raw.pixels,
            pts_ms: raw.pts_ms,
            sequence,
        }
    }
}

impl MediaBackend for FfmpegCliBackend {
    fn load(&mut self, source: &str) -> Result<MediaInfo, MediaError> {
        if source.is_empty() {
            return Err(MediaError::Backend("empty source".into()));
        }
        let (info, frame_rate) = run_probe(&self.ffprobe, source)?;
        let has_video = info.has_video && info.width > 0 && info.height > 0;
        let frame_ms = frame_rate
            .filter(|fps| fps.is_finite() && *fps > 0.0)
            .map(|fps| 1000.0 / fps);
        let worker = if has_video {
            Some(FfmpegWorker::spawn(WorkerConfig {
                ffmpeg: self.ffmpeg.clone(),
                input: ffmpeg_input_arg(source),
                width: info.width,
                height: info.height,
                static_media: info.duration_ms.is_none(),
                frame_ms,
            })?)
        } else {
            None
        };
        // Commit only after probing and worker creation succeeded.
        self.cancel_decode();
        self.worker = worker;
        self.pending_token = None;
        self.transport.set_loaded(info.clone());
        Ok(info)
    }

    fn play(&mut self) -> Result<(), MediaError> {
        self.transport.play()
    }

    fn pause(&mut self) -> Result<(), MediaError> {
        self.transport.pause()
    }

    fn stop(&mut self) -> Result<(), MediaError> {
        self.transport.stop()?;
        self.cancel_decode();
        Ok(())
    }

    fn seek(&mut self, position_ms: u64) -> Result<(), MediaError> {
        self.transport.seek(position_ms)?;
        self.cancel_decode();
        Ok(())
    }

    fn set_volume(&mut self, volume: f32) {
        self.transport.set_volume(volume);
    }

    fn set_muted(&mut self, muted: bool) {
        self.transport.set_muted(muted);
    }

    fn set_looping(&mut self, looping: bool) {
        self.transport.set_looping(looping);
    }

    fn tick(&mut self, delta_ms: u64) {
        self.transport.tick(delta_ms);
    }

    fn snapshot(&self) -> MediaSnapshot {
        self.transport.snapshot()
    }
}

impl VideoFrameSource for FfmpegCliBackend {
    fn video_info(&self) -> (u32, u32) {
        if self.transport.info.has_video {
            (self.transport.info.width, self.transport.info.height)
        } else {
            (0, 0)
        }
    }

    fn frame_at(&mut self, position_ms: u64) -> Result<MediaFrame, MediaError> {
        self.transport.require_loaded()?;
        if !self.transport.info.has_video || self.worker.is_none() {
            return Err(MediaError::Unsupported(
                "source has no video stream".into(),
            ));
        }
        self.request_frame_async(position_ms)?;
        let token = self
            .pending_token
            .take()
            .ok_or_else(|| MediaError::Backend("missing decode request token".into()))?;
        let result = self
            .worker
            .as_ref()
            .ok_or_else(|| MediaError::Backend("ffmpeg worker unavailable".into()))?
            .wait(token);
        match result {
            Ok(raw) => Ok(self.raw_to_frame(raw)),
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"streams.stream.0.index=0
streams.stream.0.codec_type="video"
streams.stream.0.width=1920
streams.stream.0.height=1080
streams.stream.0.duration="10.500000"
streams.stream.0.tags.title="Stream Title"
streams.stream.1.index=1
streams.stream.1.codec_type="audio"
format.filename="/tmp/movie.mkv"
format.format_name="matroska,webm"
format.duration="10.500000"
format.tags.title="Probe \"Movie\""
"#;

    const AUDIO_ONLY: &str = r#"streams.stream.0.index=0
streams.stream.0.codec_type="audio"
streams.stream.0.duration="3.250000"
format.format_name="mp3"
format.duration="3.250000"
"#;

    #[test]
    fn parses_flat_probe_output() {
        let info = parse_ffprobe_flat("/tmp/movie.mkv", SAMPLE).unwrap();
        assert_eq!(info.source, "/tmp/movie.mkv");
        assert_eq!(info.duration_ms, Some(10_500));
        assert_eq!((info.width, info.height), (1920, 1080));
        assert!(info.has_video);
        assert!(info.has_audio);
        assert_eq!(info.title.as_deref(), Some("Probe \"Movie\""));
    }

    #[test]
    fn parses_audio_only_and_missing_duration() {
        let info = parse_ffprobe_flat("song.mp3", AUDIO_ONLY).unwrap();
        assert_eq!(info.duration_ms, Some(3250));
        assert_eq!((info.width, info.height), (0, 0));
        assert!(!info.has_video);
        assert!(info.has_audio);

        let image_like = "streams.stream.0.codec_type=\"video\"\nstreams.stream.0.width=64\nstreams.stream.0.height=32\nformat.format_name=\"png_pipe\"\nformat.duration=\"N/A\"\n";
        let info = parse_ffprobe_flat("img.png", image_like).unwrap();
        assert_eq!(info.duration_ms, None);
        assert_eq!((info.width, info.height), (64, 32));
        assert!(info.has_video);
        assert!(!info.has_audio);
    }

    #[test]
    fn prefers_non_attached_video_stream() {
        let text = r#"streams.stream.0.codec_type="video"
streams.stream.0.width=100
streams.stream.0.height=100
streams.stream.0.disposition.attached_pic=1
streams.stream.1.codec_type="video"
streams.stream.1.width=640
streams.stream.1.height=360
format.duration="1.000000"
"#;
        let info = parse_ffprobe_flat("x.mkv", text).unwrap();
        assert_eq!((info.width, info.height), (640, 360));
    }

    #[test]
    fn probe_parser_rejects_empty_or_garbage() {
        assert!(matches!(parse_ffprobe_flat("x", ""), Err(MediaError::Backend(_))));
        assert!(matches!(
            parse_ffprobe_flat("x", "hello world\n"),
            Err(MediaError::Backend(_))
        ));
    }

    #[test]
    fn ffmpeg_input_arg_avoids_option_injection() {
        assert_eq!(ffmpeg_input_arg("-evil.mp4"), "./-evil.mp4");
        assert_eq!(ffmpeg_input_arg("file:///tmp/a.mp4"), "/tmp/a.mp4");
        assert_eq!(ffmpeg_input_arg("/tmp/a.mp4"), "/tmp/a.mp4");
    }

    #[test]
    fn missing_tool_load_fails_cleanly() {
        let mut backend =
            FfmpegCliBackend::with_tools("/nonexistent/ffprobe-kani", "/nonexistent/ffmpeg-kani");
        assert!(matches!(backend.load("/tmp/whatever.mp4"), Err(MediaError::Backend(_))));
        assert_eq!(backend.snapshot().source, None);
        assert_eq!(backend.frame_at(0), Err(MediaError::NotLoaded));
        assert!(!tools_available(
            "/nonexistent/ffmpeg-kani",
            "/nonexistent/ffprobe-kani"
        ));
    }
}

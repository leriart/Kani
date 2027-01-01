//! Pure port of `quickshell-io`'s raw 16-bit audio level normalizer and the
//! `RawLevelSource` state machine, with no Qt, threads or subprocess calls.
//!
//! Input is little-endian `u16` bands (`bands` per frame, default 128). Each
//! complete frame is normalized against an exponential moving reference peak
//! seeded with the first frame. Frames below the noise floor emit zeros.
//! The state machine mirrors `RawLevelSource`'s start/restart semantics so a
//! future platform layer can drive a real child process from it.

/// Bands in one raw frame by default (cava's 128-band output).
pub const DEFAULT_RAW_LEVELS_BANDS: usize = 128;
/// Full scale for raw input: cava-bg's `u16 / 65530` scaling.
pub const RAW_LEVELS_FULL_SCALE: f64 = 65530.0;
/// EMA rate of the reference peak per emitted frame.
pub const DEFAULT_REFERENCE_RATE: f64 = 0.12;
/// Noise floor in the 0..255 scale; frames below this emit all zeros.
pub const DEFAULT_NOISE_FLOOR: f64 = 6.0 / 255.0;
/// Hard cap on the retained partial frame.
pub const MAX_RAW_FRAME_BYTES: usize = 1024 * 1024;

/// Pure raw-16-bit level parser: bytes in, normalized levels out.
#[derive(Debug, Clone)]
pub struct RawLevels {
    bands: usize,
    reference: f64,
    reference_rate: f64,
    noise_floor: f64,
    pending: Vec<u8>,
}

impl RawLevels {
    pub fn new(bands: usize) -> Self {
        Self::with_params(bands, DEFAULT_REFERENCE_RATE, DEFAULT_NOISE_FLOOR)
    }

    pub fn with_params(bands: usize, reference_rate: f64, noise_floor: f64) -> Self {
        Self {
            bands: bands.max(1),
            reference: 0.0,
            reference_rate: reference_rate.clamp(0.0, 1.0),
            noise_floor: noise_floor.max(0.0),
            pending: Vec::new(),
        }
    }

    pub fn bands(&self) -> usize {
        self.bands
    }

    /// Drops any partial frame and forgets the reference peak.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.reference = 0.0;
    }

    pub fn pending_bytes(&self) -> usize {
        self.pending.len()
    }

    /// Feeds raw bytes, emitting one normalized frame per completed frame.
    pub fn feed(&mut self, incoming: &[u8], emit: &mut dyn FnMut(Vec<f32>)) {
        self.pending.extend_from_slice(incoming);
        let frame_bytes = self.bands.saturating_mul(2);
        if frame_bytes > 0 {
            let (bands, noise_floor, rate) = (self.bands, self.noise_floor, self.reference_rate);
            let mut start = 0;
            while start + frame_bytes <= self.pending.len() {
                let frame = &self.pending[start..start + frame_bytes];
                let peak = frame_peak(frame);
                let scale = if bands == 0 {
                    None
                } else {
                    frame_scale(peak, noise_floor, &mut self.reference, rate)
                };
                let level = match scale {
                    None => vec![0.0; bands],
                    Some(scale) => frame
                        .chunks_exact(2)
                        .map(|pair| {
                            let raw = u16::from_le_bytes([pair[0], pair[1]]);
                            ((raw as f64 / RAW_LEVELS_FULL_SCALE * scale).clamp(0.0, 1.0)) as f32
                        })
                        .collect(),
                };
                emit(level);
                start += frame_bytes;
            }
            if start > 0 {
                self.pending.drain(..start);
            }
        }
        if self.pending.len() > MAX_RAW_FRAME_BYTES {
            let dropped = self.pending.len() - MAX_RAW_FRAME_BYTES;
            self.pending.drain(..dropped);
        }
    }

    /// Coalescing variant: advances the reference for every complete frame but
    /// only builds the levels vector for the last one. Returns
    /// `(completed_frames, last_levels)`.
    pub fn feed_last(&mut self, incoming: &[u8]) -> (usize, Option<Vec<f32>>) {
        self.pending.extend_from_slice(incoming);
        let frame_bytes = self.bands.saturating_mul(2);
        let mut completed = 0usize;
        let mut last = None;
        if frame_bytes > 0 {
            let frames = self.pending.len() / frame_bytes;
            if frames > 0 {
                let (bands, noise_floor, rate) = (self.bands, self.noise_floor, self.reference_rate);
                let mut start = 0;
                for index in 0..frames {
                    let frame = &self.pending[start..start + frame_bytes];
                    start += frame_bytes;
                    let peak = frame_peak(frame);
                    let scale = if bands == 0 {
                        None
                    } else {
                        frame_scale(peak, noise_floor, &mut self.reference, rate)
                    };
                    if index + 1 == frames {
                        last = Some(match scale {
                            None => vec![0.0; bands],
                            Some(scale) => frame
                                .chunks_exact(2)
                                .map(|pair| {
                                    let raw = u16::from_le_bytes([pair[0], pair[1]]);
                                    ((raw as f64 / RAW_LEVELS_FULL_SCALE * scale).clamp(0.0, 1.0))
                                        as f32
                                })
                                .collect(),
                        });
                    }
                }
                completed = frames;
                self.pending.drain(..start);
            }
        }
        if self.pending.len() > MAX_RAW_FRAME_BYTES {
            let dropped = self.pending.len() - MAX_RAW_FRAME_BYTES;
            self.pending.drain(..dropped);
        }
        (completed, last)
    }
}

fn frame_peak(frame: &[u8]) -> f64 {
    let mut peak = 0.0f64;
    for pair in frame.chunks_exact(2) {
        let raw = u16::from_le_bytes([pair[0], pair[1]]);
        let scaled = raw as f64 / RAW_LEVELS_FULL_SCALE;
        if scaled > peak {
            peak = scaled;
        }
    }
    peak
}

fn frame_scale(peak: f64, noise_floor: f64, reference: &mut f64, reference_rate: f64) -> Option<f64> {
    if peak < noise_floor {
        return None;
    }
    if *reference <= 0.0 {
        *reference = peak;
    } else {
        *reference += (peak - *reference) * reference_rate;
    }
    Some(1.0 / reference.max(peak))
}

/// The cava configuration used for the raw 16-bit stdout stream.
pub fn cava_stdout_config(bands: i32, framerate: i32) -> String {
    format!(
        "[general]\nframerate = {framerate}\nbars = {bands}\n\
         autosens = 1\nsensitivity = 100\n\
         lower_cutoff_freq = 40\nhigher_cutoff_freq = 16000\nsleep_timer = 3\n\
         [output]\nmethod = raw\nchannels = mono\nmono_option = average\n\
         raw_target = /dev/stdout\ndata_format = binary\nbit_format = 16bit\n\
         [smoothing]\nmonstercat = 0\nwaves = 0\nnoise_reduction = 40\n"
    )
}

/// Pure model of `RawLevelSource`: tracks desired/actual running state,
/// configuration restarts, latest levels/peak/frame count and errors.
#[derive(Debug, Clone)]
pub struct RawLevelSource {
    /// Whether the child is alive right now.
    running: bool,
    /// Persisted `running = true` order, consumed at spawn.
    want_running: bool,
    command: String,
    bands: i32,
    framerate: i32,
    inner: RawLevels,
    levels: Vec<f32>,
    peak: f64,
    frame_count: i64,
    error: String,
    pid: Option<u32>,
    run_id: u64,
    /// Engine-clock timestamp (ms) of the last synthetic fallback frame, used
    /// to gate fallback generation to `framerate` instead of fabricating a
    /// frame on every flush.
    last_frame_clock_ms: Option<f64>,
}

impl Default for RawLevelSource {
    fn default() -> Self {
        Self {
            running: false,
            want_running: false,
            command: String::from("cava"),
            bands: 128,
            framerate: 30,
            inner: RawLevels::new(128),
            levels: Vec::new(),
            peak: 0.0,
            frame_count: 0,
            error: String::new(),
            pid: None,
            run_id: 0,
            last_frame_clock_ms: None,
        }
    }
}

impl RawLevelSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn bands(&self) -> i32 {
        self.bands
    }

    pub fn framerate(&self) -> i32 {
        self.framerate
    }

    pub fn levels(&self) -> &[f32] {
        &self.levels
    }

    pub fn peak(&self) -> f64 {
        self.peak
    }

    pub fn frame_count(&self) -> i64 {
        self.frame_count
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    /// Engine-clock timestamp (ms) of the last synthetic fallback frame.
    pub fn last_frame_clock(&self) -> Option<f64> {
        self.last_frame_clock_ms
    }

    /// Record the engine-clock timestamp of a synthetic fallback frame.
    pub fn set_last_frame_clock(&mut self, now_ms: f64) {
        self.last_frame_clock_ms = Some(now_ms);
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn is_active(&self) -> bool {
        self.running || self.want_running || self.pid.is_some()
    }

    /// Persists a `running = true` request; returns whether a start is pending.
    pub fn request_start(&mut self) -> bool {
        if self.is_active() {
            return false;
        }
        self.want_running = true;
        true
    }

    /// Consumes a pending start order; false if already alive or none pending.
    pub fn take_start_order(&mut self) -> bool {
        if !self.want_running || self.pid.is_some() {
            return false;
        }
        self.want_running = false;
        true
    }

    /// Keeps the desire to run across a restart; returns whether anything was
    /// active or pending.
    pub fn request_restart(&mut self) -> bool {
        let active = self.is_active();
        self.want_running = active;
        active
    }

    /// Config changes only restart a live child; a pending start picks the new
    /// settings when `start_now` runs.
    pub fn request_config_restart(&mut self) -> bool {
        if self.pid.is_none() && !self.running {
            return false;
        }
        self.want_running = true;
        true
    }

    /// Starts a run: consumes the pending order and records the pid, resetting
    /// parser state like a fresh spawn. Returns false if no order was pending.
    pub fn mark_started(&mut self, pid: u32) -> bool {
        if !self.take_start_order() {
            return false;
        }
        self.pid = Some(pid);
        self.run_id = self.run_id.wrapping_add(1);
        self.inner.reset();
        self.levels.clear();
        self.peak = 0.0;
        self.frame_count = 0;
        self.last_frame_clock_ms = None;
        self.running = true;
        self.error.clear();
        true
    }

    pub fn mark_spawn_failed(&mut self, message: impl Into<String>) {
        self.want_running = false;
        self.error = message.into();
    }

    /// Stops the live child without clearing a pending start desire.
    pub fn stop_child(&mut self) {
        self.run_id = self.run_id.wrapping_add(1);
        self.pid = None;
        self.running = false;
    }

    pub fn stop(&mut self) {
        self.want_running = false;
        self.stop_child();
    }

    /// Restart request: returns true when the caller should stop the child and
    /// later spawn again.
    pub fn restart(&mut self) -> bool {
        if !self.request_restart() {
            return false;
        }
        self.stop_child();
        true
    }

    pub fn set_command(&mut self, command: impl Into<String>) -> bool {
        let command = command.into();
        if self.command == command {
            return false;
        }
        self.command = command;
        self.restart_if_active();
        true
    }

    pub fn set_bands(&mut self, bands: i32) -> bool {
        let bands = bands.max(1);
        if self.bands == bands {
            return false;
        }
        self.bands = bands;
        self.inner = RawLevels::new(bands as usize);
        self.levels.clear();
        self.peak = 0.0;
        self.restart_if_active();
        true
    }

    pub fn set_framerate(&mut self, framerate: i32) -> bool {
        let framerate = framerate.clamp(1, 240);
        if self.framerate == framerate {
            return false;
        }
        self.framerate = framerate;
        self.last_frame_clock_ms = None;
        self.restart_if_active();
        true
    }

    fn restart_if_active(&mut self) -> bool {
        if self.request_config_restart() {
            self.stop_child();
            true
        } else {
            false
        }
    }

    /// Feeds stdout bytes. Returns true when at least one frame completed.
    pub fn feed(&mut self, bytes: &[u8]) -> bool {
        let (emitted, last) = self.inner.feed_last(bytes);
        let Some(last) = last else {
            return false;
        };
        self.peak = last.iter().fold(0.0f32, |m, v| m.max(*v)) as f64;
        self.frame_count = self.frame_count.saturating_add(emitted as i64);
        self.levels = last;
        true
    }

    /// Applies already-normalized levels from an external parser (for
    /// example the process adapter's reader thread) and updates peak/frame
    /// count.
    pub fn feed_normalized(&mut self, levels: &[f32], frame_count: i64) -> bool {
        if levels.is_empty() {
            return false;
        }
        self.peak = levels.iter().fold(0.0f32, |m, v| m.max(*v)) as f64;
        self.frame_count = self.frame_count.max(frame_count);
        self.levels = levels.to_vec();
        true
    }

    /// Handles child exit, clearing levels like the Qt wrapper.
    pub fn child_exited(&mut self) {
        self.stop_child();
        self.want_running = false;
        self.inner.reset();
        self.levels.clear();
        self.peak = 0.0;
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = message.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(bands: usize, values: &[u16]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bands * 2);
        for i in 0..bands {
            let v = values.get(i).copied().unwrap_or(0);
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    #[test]
    fn normalizes_loudest_band_to_one_and_emits_zeros_below_floor() {
        let mut levels = RawLevels::new(4);
        let mut frames = Vec::new();
        levels.feed(&frame(4, &[0, 65530 / 2, 65530, 0]), &mut |f| frames.push(f));
        assert_eq!(frames.len(), 1);
        assert!((frames[0][2] - 1.0).abs() < 1e-6);
        assert!((frames[0][0]).abs() < 1e-6);
        assert!((frames[0][1] - 0.5).abs() < 1e-3);

        // Below the noise floor emits an all-zero frame.
        let mut quiet = RawLevels::new(2);
        let mut out = Vec::new();
        quiet.feed(&frame(2, &[1, 1]), &mut |f| out.push(f));
        assert_eq!(out, vec![vec![0.0, 0.0]]);
    }

    #[test]
    fn partial_frames_buffer_until_complete_and_coalesce() {
        let mut levels = RawLevels::new(2);
        let mut out = Vec::new();
        levels.feed(&[0x01, 0x00, 0x02], &mut |f| out.push(f));
        assert!(out.is_empty());
        assert_eq!(levels.pending_bytes(), 3);
        let rest = frame(2, &[0x02, 0x04]);
        levels.feed(&rest[1..], &mut |f| out.push(f));
        assert_eq!(out.len(), 1);

        let mut multi = frame(2, &[100, 200]);
        multi.extend_from_slice(&frame(2, &[300, 50]));
        multi.extend_from_slice(&frame(2, &[10, 20]));
        let (completed, last) = levels.feed_last(&multi);
        assert_eq!(completed, 3);
        assert!(last.is_some());
        assert_eq!(last.unwrap().len(), 2);
        // 2 bytes of the partial frame from above remain buffered.
        assert_eq!(levels.pending_bytes(), 2);
    }

    #[test]
    fn reset_clears_pending_and_reference() {
        let mut levels = RawLevels::new(2);
        levels.feed(&[1, 2, 3], &mut |_| {});
        levels.reset();
        assert_eq!(levels.pending_bytes(), 0);
    }

    #[test]
    fn config_change_after_start_keeps_want_running_and_can_respawn() {
        let mut state = RawLevelSource::default();
        assert!(!state.take_start_order());
        assert!(state.request_start());
        assert!(state.take_start_order());
        state.pid = Some(1234);
        state.running = true;
        assert!(!state.request_start());
        assert!(state.request_config_restart());
        assert!(state.want_running, "config change must keep the restart pending");
        state.pid = None;
        state.running = false;
        assert!(state.take_start_order());
        assert!(!state.want_running);
        assert!(!state.is_active());
    }

    #[test]
    fn explicit_restart_while_stopped_does_nothing_and_while_running_restarts() {
        let mut state = RawLevelSource::default();
        assert!(!state.request_restart());
        assert!(!state.want_running);
        state.want_running = true;
        assert!(state.take_start_order());
        state.pid = Some(42);
        state.running = true;
        assert!(state.request_restart());
        assert!(state.want_running);
        state.pid = None;
        state.running = false;
        assert!(state.take_start_order());
    }

    #[test]
    fn source_feeds_frames_and_tracks_peak_and_count() {
        let mut source = RawLevelSource::default();
        source.set_bands(2);
        source.set_framerate(60);
        assert!(source.request_start());
        assert!(source.mark_started(77));
        assert!(source.running());
        assert_eq!(source.pid(), Some(77));
        let mut bytes = frame(2, &[65530, 32765]);
        bytes.extend_from_slice(&frame(2, &[16000, 8000]));
        assert!(source.feed(&bytes));
        assert_eq!(source.frame_count(), 2);
        assert_eq!(source.levels().len(), 2);
        assert!(source.peak() <= 1.0 && source.peak() > 0.0);
        source.child_exited();
        assert!(!source.running());
        assert!(source.levels().is_empty());
        assert_eq!(source.frame_count(), 2);
    }

    #[test]
    fn spawn_failure_clears_pending_order_and_records_error() {
        let mut source = RawLevelSource::default();
        assert!(source.request_start());
        source.mark_spawn_failed("no cava");
        assert_eq!(source.error(), "no cava");
        assert!(!source.want_running);
        assert!(!source.take_start_order());
    }

    /// Regression: the synthetic fallback gate relies on
    /// `last_frame_clock` being reset on start and on framerate change so the
    /// first frame after (re)start is immediate and later frames respect the
    /// configured interval.
    #[test]
    fn fallback_clock_resets_on_start_and_framerate_change() {
        let mut source = RawLevelSource::default();
        assert_eq!(source.last_frame_clock(), None);
        source.set_last_frame_clock(100.0);
        assert_eq!(source.last_frame_clock(), Some(100.0));
        source.set_framerate(60);
        assert_eq!(source.last_frame_clock(), None, "framerate change resets the gate");
        source.set_last_frame_clock(200.0);
        assert!(source.request_start());
        assert!(source.mark_started(42));
        assert_eq!(source.last_frame_clock(), None, "start resets the gate");
    }

    #[test]
    fn cava_config_contains_requested_bands_and_framerate() {
        let config = cava_stdout_config(64, 60);
        assert!(config.contains("bars = 64"));
        assert!(config.contains("framerate = 60"));
        assert!(config.contains("bit_format = 16bit"));
    }
}

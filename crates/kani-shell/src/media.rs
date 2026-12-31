//! Multimedia/video abstraction independent of QtMultimedia.
//!
//! [`MediaBackend`] covers transport state (load, play, pause, seek, volume,
//! looping) while [`VideoFrameSource`] supplies decoded RGBA frames for a
//! position. The crate ships [`TestMediaBackend`], a deterministic in-memory
//! backend used by tests and headless shells.
//!
//! # Future FFmpeg / GStreamer contract
//!
//! A production backend must:
//! - demux and decode audio/video off the render thread and keep frame
//!   delivery ordered by presentation timestamp (`MediaFrame::pts_ms`);
//! - implement [`MediaBackend`] synchronously for control calls (queuing
//!   commands internally) and [`VideoFrameSource`] for frame pulling, with
//!   frames in tightly packed RGBA8 (`width * height * 4` bytes);
//! - report accurate `duration_ms` once the container is probed, and clamp
//!   seeks to `[0, duration_ms]`;
//! - map end-of-stream to `PlaybackState::Ended`, wrapping to 0 and continuing
//!   when `looping` is enabled;
//! - keep all network/file IO and codec work outside `kani-render`, which only
//!   consumes [`MediaFrame`] buffers through a texture upload path.
//!
//! Neither FFmpeg nor GStreamer is linked in this crate; adapters can live in
//! separate crates behind these traits without pulling Qt into the engine.

/// Backend/media error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaError {
    NotLoaded,
    Unsupported(String),
    Backend(String),
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::NotLoaded => f.write_str("no media loaded"),
            MediaError::Unsupported(what) => write!(f, "unsupported media operation: {what}"),
            MediaError::Backend(message) => write!(f, "media backend error: {message}"),
        }
    }
}

impl std::error::Error for MediaError {}

/// Playback state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
    Ended,
}

/// Probe result for a loaded source.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaInfo {
    pub source: String,
    pub duration_ms: Option<u64>,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
    pub title: Option<String>,
}

/// Decoded frame in tightly packed RGBA8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFrame {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, row-major RGBA.
    pub pixels: Vec<u8>,
    /// Presentation timestamp in milliseconds.
    pub pts_ms: u64,
    /// Monotonic frame sequence number for a source.
    pub sequence: u64,
}

impl MediaFrame {
    pub fn rgba(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = ((y * self.width + x) * 4) as usize;
        let slice = self.pixels.get(offset..offset + 4)?;
        Some([slice[0], slice[1], slice[2], slice[3]])
    }

    pub fn len_bytes(&self) -> usize {
        self.pixels.len()
    }
}

/// Snapshot of transport state.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaSnapshot {
    pub source: Option<String>,
    pub state: PlaybackState,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub volume: f32,
    pub muted: bool,
    pub looping: bool,
    pub has_video: bool,
    pub width: u32,
    pub height: u32,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            source: None,
            state: PlaybackState::Stopped,
            position_ms: 0,
            duration_ms: None,
            volume: 1.0,
            muted: false,
            looping: false,
            has_video: false,
            width: 0,
            height: 0,
        }
    }
}

/// Control commands mirroring what QML (`MediaPlayer`-like) calls would map to.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaCommand {
    Load(String),
    Play,
    Pause,
    Stop,
    Seek(u64),
    SetVolume(f32),
    SetMuted(bool),
    SetLooping(bool),
}

/// Synchronous control backend contract.
pub trait MediaBackend {
    fn load(&mut self, source: &str) -> Result<MediaInfo, MediaError>;
    fn play(&mut self) -> Result<(), MediaError>;
    fn pause(&mut self) -> Result<(), MediaError>;
    fn stop(&mut self) -> Result<(), MediaError>;
    fn seek(&mut self, position_ms: u64) -> Result<(), MediaError>;
    fn set_volume(&mut self, volume: f32);
    fn set_muted(&mut self, muted: bool);
    fn set_looping(&mut self, looping: bool);
    /// Advances playback by `delta_ms`; must only change position/state, not
    /// decode synchronously.
    fn tick(&mut self, delta_ms: u64);
    fn snapshot(&self) -> MediaSnapshot;

    /// Applies a [`MediaCommand`] through the mode-specific methods.
    fn apply_command(&mut self, command: MediaCommand) -> Result<(), MediaError> {
        match command {
            MediaCommand::Load(source) => self.load(&source).map(|_| ()),
            MediaCommand::Play => self.play(),
            MediaCommand::Pause => self.pause(),
            MediaCommand::Stop => self.stop(),
            MediaCommand::Seek(position) => self.seek(position),
            MediaCommand::SetVolume(volume) => {
                self.set_volume(volume);
                Ok(())
            }
            MediaCommand::SetMuted(muted) => {
                self.set_muted(muted);
                Ok(())
            }
            MediaCommand::SetLooping(looping) => {
                self.set_looping(looping);
                Ok(())
            }
        }
    }
}

/// Frame-provider boundary. Deterministic for tests: pulling a frame at the
/// same position always yields identical pixels.
pub trait VideoFrameSource {
    fn video_info(&self) -> (u32, u32);
    fn frame_at(&mut self, position_ms: u64) -> Result<MediaFrame, MediaError>;
}

/// Deterministic test backend: generates a synthetic gradient/checker frame
/// per position, with no codecs, files or threads.
#[derive(Debug, Clone)]
pub struct TestMediaBackend {
    source: Option<String>,
    duration_ms: Option<u64>,
    position_ms: u64,
    state: PlaybackState,
    volume: f32,
    muted: bool,
    looping: bool,
    width: u32,
    height: u32,
    frame_interval_ms: u64,
    sequence: u64,
}

impl Default for TestMediaBackend {
    fn default() -> Self {
        Self::new(16, 16)
    }
}

impl TestMediaBackend {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            source: None,
            duration_ms: None,
            position_ms: 0,
            state: PlaybackState::Stopped,
            volume: 1.0,
            muted: false,
            looping: false,
            width: width.max(1),
            height: height.max(1),
            frame_interval_ms: 40,
            sequence: 0,
        }
    }

    /// Sets a fixed fake duration for deterministic loop/end tests. The test
    /// backend otherwise uses a `video.ms` parser for synthetic durations.
    pub fn with_duration(mut self, duration_ms: u64) -> Self {
        self.duration_ms = Some(duration_ms);
        self
    }

    pub fn set_frame_interval_ms(&mut self, interval: u64) {
        self.frame_interval_ms = interval.max(1);
    }

    /// Synthetic frame index for a position.
    pub fn frame_index_at(&self, position_ms: u64) -> u64 {
        position_ms / self.frame_interval_ms
    }

    /// Deterministic pixel pattern for `(width, height, frame_index)`.
    pub fn pattern_frame(width: u32, height: u32, frame_index: u64) -> Vec<u8> {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        let phase = (frame_index % 256) as u8;
        for y in 0..height {
            for x in 0..width {
                let r = ((x + frame_index as u32) % 256) as u8;
                let g = ((y + frame_index as u32 * 3) % 256) as u8;
                let b = phase.wrapping_add(((x + y) % 16) as u8 * 8);
                pixels.extend_from_slice(&[r, g, b, 255]);
            }
        }
        pixels
    }
}

impl VideoFrameSource for TestMediaBackend {
    fn video_info(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn frame_at(&mut self, position_ms: u64) -> Result<MediaFrame, MediaError> {
        if self.source.is_none() {
            return Err(MediaError::NotLoaded);
        }
        let index = self.frame_index_at(position_ms);
        let pixels = Self::pattern_frame(self.width, self.height, index);
        self.sequence = self.sequence.wrapping_add(1);
        Ok(MediaFrame {
            width: self.width,
            height: self.height,
            pixels,
            pts_ms: index * self.frame_interval_ms,
            sequence: self.sequence,
        })
    }
}

impl MediaBackend for TestMediaBackend {
    fn load(&mut self, source: &str) -> Result<MediaInfo, MediaError> {
        if source.is_empty() {
            return Err(MediaError::Backend("empty source".into()));
        }
        self.source = Some(source.to_string());
        self.position_ms = 0;
        self.state = PlaybackState::Paused;
        self.sequence = 0;
        if let Some(rest) = source.strip_prefix("test://")
            && let Some(ms) = rest.strip_prefix("video.").and_then(|s| s.parse::<u64>().ok())
        {
            self.duration_ms = Some(ms);
        }
        Ok(MediaInfo {
            source: source.to_string(),
            duration_ms: self.duration_ms,
            width: self.width,
            height: self.height,
            has_video: true,
            has_audio: false,
            title: Some(source.to_string()),
        })
    }

    fn play(&mut self) -> Result<(), MediaError> {
        if self.source.is_none() {
            return Err(MediaError::NotLoaded);
        }
        if self.duration_ms == Some(self.position_ms) {
            self.position_ms = 0;
        }
        self.state = PlaybackState::Playing;
        Ok(())
    }

    fn pause(&mut self) -> Result<(), MediaError> {
        if self.source.is_none() {
            return Err(MediaError::NotLoaded);
        }
        if self.state == PlaybackState::Playing {
            self.state = PlaybackState::Paused;
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<(), MediaError> {
        if self.source.is_none() {
            return Err(MediaError::NotLoaded);
        }
        self.state = PlaybackState::Stopped;
        self.position_ms = 0;
        Ok(())
    }

    fn seek(&mut self, position_ms: u64) -> Result<(), MediaError> {
        if self.source.is_none() {
            return Err(MediaError::NotLoaded);
        }
        let target = self.duration_ms.map_or(position_ms, |duration| position_ms.min(duration));
        self.position_ms = target;
        if self.state == PlaybackState::Ended {
            self.state = PlaybackState::Paused;
        }
        Ok(())
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 };
    }

    fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    fn tick(&mut self, delta_ms: u64) {
        if self.state != PlaybackState::Playing {
            return;
        }
        let next = self.position_ms.saturating_add(delta_ms);
        match self.duration_ms {
            Some(duration) if duration > 0 && next >= duration => {
                if self.looping {
                    self.position_ms = next % duration;
                } else {
                    self.position_ms = duration;
                    self.state = PlaybackState::Ended;
                }
            }
            _ => self.position_ms = next,
        }
    }

    fn snapshot(&self) -> MediaSnapshot {
        MediaSnapshot {
            source: self.source.clone(),
            state: self.state,
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            volume: self.volume,
            muted: self.muted,
            looping: self.looping,
            has_video: self.source.is_some(),
            width: self.width,
            height: self.height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_play_pause_stop_and_tick() {
        let mut backend = TestMediaBackend::new(8, 8).with_duration(1000);
        assert_eq!(backend.play(), Err(MediaError::NotLoaded));
        assert_eq!(backend.frame_at(0), Err(MediaError::NotLoaded));
        let info = backend.load("test://clip").unwrap();
        assert_eq!(info.duration_ms, Some(1000));
        assert!(info.has_video);
        assert_eq!(backend.snapshot().state, PlaybackState::Paused);
        backend.play().unwrap();
        backend.tick(250);
        assert_eq!(backend.snapshot().position_ms, 250);
        backend.pause().unwrap();
        backend.tick(250);
        assert_eq!(backend.snapshot().position_ms, 250);
        backend.apply_command(MediaCommand::Play).unwrap();
        backend.tick(250);
        assert_eq!(backend.snapshot().position_ms, 500);
        backend.apply_command(MediaCommand::Stop).unwrap();
        assert_eq!(backend.snapshot().state, PlaybackState::Stopped);
        assert_eq!(backend.snapshot().position_ms, 0);
    }

    #[test]
    fn end_of_stream_and_looping() {
        let mut backend = TestMediaBackend::default().with_duration(1000);
        backend.load("test://video").unwrap();
        backend.play().unwrap();
        backend.tick(1200);
        assert_eq!(backend.snapshot().state, PlaybackState::Ended);
        assert_eq!(backend.snapshot().position_ms, 1000);
        // Playing again after EOS restarts from zero.
        backend.play().unwrap();
        assert_eq!(backend.snapshot().position_ms, 0);

        backend.set_looping(true);
        backend.tick(2300);
        assert_eq!(backend.snapshot().state, PlaybackState::Playing);
        assert_eq!(backend.snapshot().position_ms, 300);
        backend.seek(900).unwrap();
        backend.tick(250);
        assert_eq!(backend.snapshot().position_ms, 150);
    }

    #[test]
    fn seek_clamps_and_duration_parses_from_test_uri() {
        let mut backend = TestMediaBackend::default();
        let info = backend.load("test://video.2500").unwrap();
        assert_eq!(info.duration_ms, Some(2500));
        backend.seek(9999).unwrap();
        assert_eq!(backend.snapshot().position_ms, 2500);
        assert_eq!(backend.snapshot().state, PlaybackState::Paused);
        assert_eq!(backend.load(""), Err(MediaError::Backend("empty source".into())));
    }

    #[test]
    fn frames_are_deterministic_rgba_and_position_sensitive() {
        let mut backend = TestMediaBackend::new(4, 2);
        backend.load("test://clip").unwrap();
        let frame_a = backend.frame_at(0).unwrap();
        let frame_b = backend.frame_at(0).unwrap();
        assert_eq!(frame_a.pixels, frame_b.pixels);
        assert_eq!(frame_a.len_bytes(), 4 * 2 * 4);
        assert_eq!(frame_a.rgba(0, 0), Some([0, 0, 0, 255]));
        assert_eq!(frame_a.rgba(4, 0), None);

        let frame_c = backend.frame_at(80).unwrap();
        assert_ne!(frame_a.pixels, frame_c.pixels);
        assert_eq!(frame_a.pts_ms, 0);
        assert_eq!(frame_c.pts_ms, 80);
        assert_eq!(backend.video_info(), (4, 2));
        assert_ne!(frame_a.sequence, frame_c.sequence);
    }

    #[test]
    fn volume_mute_and_commands() {
        let mut backend = TestMediaBackend::default();
        backend.load("test://clip").unwrap();
        backend.apply_command(MediaCommand::SetVolume(2.0)).unwrap();
        assert_eq!(backend.snapshot().volume, 1.0);
        backend.apply_command(MediaCommand::SetVolume(-1.0)).unwrap();
        assert_eq!(backend.snapshot().volume, 0.0);
        backend.apply_command(MediaCommand::SetMuted(true)).unwrap();
        assert!(backend.snapshot().muted);
        backend.apply_command(MediaCommand::SetLooping(true)).unwrap();
        assert!(backend.snapshot().looping);
        backend.apply_command(MediaCommand::Seek(120)).unwrap();
        assert_eq!(backend.snapshot().position_ms, 120);
    }
}

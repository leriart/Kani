// SPDX-License-Identifier: AGPL-3.0-only
//! Shared transport state machine for the media backends.

use kani_shell::media::{MediaError, MediaInfo, MediaSnapshot, PlaybackState};

/// Transport/state-machine state shared by the concrete backends.
///
/// The semantics match `kani_shell::media::TestMediaBackend` so QML-facing
/// behaviour is identical regardless of the selected backend.
#[derive(Debug, Clone)]
pub(crate) struct Transport {
    pub(crate) source: Option<String>,
    pub(crate) info: MediaInfo,
    pub(crate) position_ms: u64,
    pub(crate) state: PlaybackState,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    pub(crate) looping: bool,
    pub(crate) sequence: u64,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            source: None,
            info: MediaInfo::default(),
            position_ms: 0,
            state: PlaybackState::Stopped,
            volume: 1.0,
            muted: false,
            looping: false,
            sequence: 0,
        }
    }
}

impl Transport {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.source.is_some()
    }

    pub(crate) fn require_loaded(&self) -> Result<(), MediaError> {
        if self.is_loaded() {
            Ok(())
        } else {
            Err(MediaError::NotLoaded)
        }
    }

    /// Installs freshly probed/decoded media info and resets transport
    /// position/state/sequence. Volume, mute and looping preferences persist
    /// across loads, matching the test backend.
    pub(crate) fn set_loaded(&mut self, info: MediaInfo) {
        self.source = Some(info.source.clone());
        self.info = info;
        self.position_ms = 0;
        self.state = PlaybackState::Paused;
        self.sequence = 0;
    }

    pub(crate) fn play(&mut self) -> Result<(), MediaError> {
        self.require_loaded()?;
        if self.info.duration_ms == Some(self.position_ms) {
            self.position_ms = 0;
        }
        self.state = PlaybackState::Playing;
        Ok(())
    }

    pub(crate) fn pause(&mut self) -> Result<(), MediaError> {
        self.require_loaded()?;
        if self.state == PlaybackState::Playing {
            self.state = PlaybackState::Paused;
        }
        Ok(())
    }

    pub(crate) fn stop(&mut self) -> Result<(), MediaError> {
        self.require_loaded()?;
        self.state = PlaybackState::Stopped;
        self.position_ms = 0;
        Ok(())
    }

    pub(crate) fn seek(&mut self, position_ms: u64) -> Result<(), MediaError> {
        self.require_loaded()?;
        let target = self
            .info
            .duration_ms
            .map_or(position_ms, |duration| position_ms.min(duration));
        self.position_ms = target;
        if self.state == PlaybackState::Ended {
            self.state = PlaybackState::Paused;
        }
        Ok(())
    }

    pub(crate) fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub(crate) fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    pub(crate) fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// Advances playback by `delta_ms` purely in the state machine. Decoding
    /// is never triggered here.
    pub(crate) fn tick(&mut self, delta_ms: u64) {
        if self.state != PlaybackState::Playing {
            return;
        }
        let next = self.position_ms.saturating_add(delta_ms);
        match self.info.duration_ms {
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

    pub(crate) fn snapshot(&self) -> MediaSnapshot {
        MediaSnapshot {
            source: self.source.clone(),
            state: self.state,
            position_ms: self.position_ms,
            duration_ms: self.info.duration_ms,
            volume: self.volume,
            muted: self.muted,
            looping: self.looping,
            has_video: self.info.has_video,
            width: self.info.width,
            height: self.info.height,
        }
    }

    pub(crate) fn next_sequence(&mut self) -> u64 {
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(duration_ms: Option<u64>) -> MediaInfo {
        MediaInfo {
            source: "test://clip".into(),
            duration_ms,
            width: 16,
            height: 8,
            has_video: true,
            has_audio: false,
            title: Some("clip".into()),
        }
    }

    #[test]
    fn transport_state_machine_matches_contract() {
        let mut t = Transport::new();
        assert_eq!(t.play(), Err(MediaError::NotLoaded));
        assert_eq!(t.seek(10), Err(MediaError::NotLoaded));
        assert_eq!(t.stop(), Err(MediaError::NotLoaded));
        t.set_looping(true);
        t.set_volume(2.0);
        t.set_muted(true);
        t.set_loaded(info(Some(1000)));
        assert_eq!(t.state, PlaybackState::Paused);
        assert_eq!(t.volume, 1.0);
        assert!(t.muted);
        assert!(t.looping);

        t.play().unwrap();
        t.tick(2300);
        assert_eq!(t.state, PlaybackState::Playing);
        assert_eq!(t.position_ms, 300);

        t.set_looping(false);
        t.seek(900).unwrap();
        t.tick(250);
        assert_eq!(t.state, PlaybackState::Ended);
        assert_eq!(t.position_ms, 1000);
        t.play().unwrap();
        assert_eq!(t.position_ms, 0);

        t.pause().unwrap();
        t.tick(40);
        assert_eq!(t.position_ms, 0);
        t.stop().unwrap();
        assert_eq!(t.state, PlaybackState::Stopped);

        t.set_volume(f32::NAN);
        assert_eq!(t.volume, 0.0);
        t.set_volume(0.25);
        assert_eq!(t.volume, 0.25);
    }

    #[test]
    fn durationless_transport_ticks_without_ending() {
        let mut t = Transport::new();
        t.set_loaded(info(None));
        t.play().unwrap();
        t.tick(500);
        assert_eq!(t.position_ms, 500);
        assert_eq!(t.state, PlaybackState::Playing);
        let snap = t.snapshot();
        assert_eq!(snap.duration_ms, None);
        assert!(snap.has_video);
        assert_eq!((snap.width, snap.height), (16, 8));
    }
}

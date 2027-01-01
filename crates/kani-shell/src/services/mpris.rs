//! MPRIS (`org.mpris.MediaPlayer2`) pure-Rust model plus a zbus 5 proxy
//! contract for the real session-bus adapter.
//!
//! Tests never touch a session bus: they build [`MprisPlayerModel`]s from
//! interface property maps ([`VariantValue`]) and drive position extrapolation
//! with an injectable clock. The zbus proxy below is compiled to keep the
//! interface contract checked; connecting to a bus is left to the future
//! platform/D-Bus task and documented in the module.

use std::collections::BTreeMap;

/// D-Bus constants for MPRIS players.
pub const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2";
pub const MPRIS_ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
pub const MPRIS_PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
pub const MPRIS_OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
pub const MPRIS_PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";

/// Value subset used by MPRIS property maps in tests and adapters.
#[derive(Debug, Clone, PartialEq)]
pub enum VariantValue {
    String(String),
    Bool(bool),
    Int(i64),
    UInt(u64),
    Double(f64),
    StringList(Vec<String>),
    /// Any other D-Bus value; carried opaquely.
    Other(String),
}

impl VariantValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            VariantValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            VariantValue::Bool(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            VariantValue::Int(v) => Some(*v),
            VariantValue::UInt(v) => i64::try_from(*v).ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            VariantValue::Double(v) => Some(*v),
            VariantValue::Int(v) => Some(*v as f64),
            VariantValue::UInt(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn as_string_list(&self) -> Option<Vec<String>> {
        match self {
            VariantValue::StringList(v) => Some(v.clone()),
            _ => None,
        }
    }
}

/// Parses a freedesktop metadata dict (`a{sv}`) from our variant subset.
pub fn parse_metadata(map: &BTreeMap<String, VariantValue>) -> MprisMetadata {
    MprisMetadata {
        track_id: map.get("mpris:trackid").and_then(VariantValue::as_str).map(str::to_string),
        title: map
            .get("xesam:title")
            .or_else(|| map.get("title"))
            .and_then(VariantValue::as_str)
            .map(str::to_string),
        artists: map
            .get("xesam:artist")
            .and_then(VariantValue::as_string_list)
            .unwrap_or_default(),
        album: map
            .get("xesam:album")
            .and_then(VariantValue::as_str)
            .map(str::to_string),
        length_us: map
            .get("mpris:length")
            .and_then(VariantValue::as_i64),
        art_url: map
            .get("mpris:artUrl")
            .and_then(VariantValue::as_str)
            .map(str::to_string),
        track_number: map
            .get("xesam:trackNumber")
            .and_then(VariantValue::as_i64)
            .and_then(|v| i32::try_from(v).ok()),
    }
}

/// MPRIS playback status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaybackStatus {
    #[default]
    Stopped,
    Playing,
    Paused,
}

impl PlaybackStatus {
    pub fn parse(value: &str) -> Self {
        match value {
            "Playing" => PlaybackStatus::Playing,
            "Paused" => PlaybackStatus::Paused,
            _ => PlaybackStatus::Stopped,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            PlaybackStatus::Stopped => "Stopped",
            PlaybackStatus::Playing => "Playing",
            PlaybackStatus::Paused => "Paused",
        }
    }
}

/// MPRIS loop status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopStatus {
    #[default]
    None,
    Track,
    Playlist,
}

impl LoopStatus {
    pub fn parse(value: &str) -> Self {
        match value {
            "Track" => LoopStatus::Track,
            "Playlist" => LoopStatus::Playlist,
            _ => LoopStatus::None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LoopStatus::None => "None",
            LoopStatus::Track => "Track",
            LoopStatus::Playlist => "Playlist",
        }
    }
}

/// Parsed `mpris:metadata` dictionary.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MprisMetadata {
    pub track_id: Option<String>,
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub length_us: Option<i64>,
    pub art_url: Option<String>,
    pub track_number: Option<i32>,
}

impl MprisMetadata {
    pub fn artist_line(&self) -> String {
        self.artists.join(", ")
    }

    pub fn length_ms(&self) -> Option<i64> {
        self.length_us.map(|us| us / 1000)
    }
}

/// Complete state of one player, merged from both MPRIS interfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct MprisPlayerModel {
    pub bus_name: String,
    pub identity: String,
    pub desktop_entry: Option<String>,
    pub can_quit: bool,
    pub can_raise: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_seek: bool,
    pub can_control: bool,
    pub playback_status: PlaybackStatus,
    pub loop_status: LoopStatus,
    pub shuffle: bool,
    pub rate: f64,
    pub volume: f64,
    pub position_us: i64,
    /// Clock timestamp (ms) when `position_us` was last authoritative.
    pub position_updated_ms: u64,
    pub metadata: MprisMetadata,
    pub ready: bool,
    seen_interfaces: Vec<String>,
}

impl Default for MprisPlayerModel {
    fn default() -> Self {
        Self {
            bus_name: String::new(),
            identity: String::new(),
            desktop_entry: None,
            can_quit: false,
            can_raise: false,
            can_play: false,
            can_pause: false,
            can_go_next: false,
            can_go_previous: false,
            can_seek: false,
            can_control: false,
            playback_status: PlaybackStatus::Stopped,
            loop_status: LoopStatus::None,
            shuffle: false,
            rate: 1.0,
            volume: 1.0,
            position_us: 0,
            position_updated_ms: 0,
            metadata: MprisMetadata::default(),
            ready: false,
            seen_interfaces: Vec::new(),
        }
    }
}

impl MprisPlayerModel {
    pub fn new(bus_name: impl Into<String>) -> Self {
        Self { bus_name: bus_name.into(), ..Self::default() }
    }

    /// Applies a property map for one interface and returns the changed
    /// property names (empty when the map contained nothing relevant).
    pub fn apply_properties(
        &mut self,
        interface: &str,
        properties: &BTreeMap<String, VariantValue>,
        now_ms: u64,
    ) -> Vec<String> {
        let mut changed = Vec::new();
        match interface {
            MPRIS_ROOT_INTERFACE => {
                if let Some(v) = properties.get("Identity").and_then(VariantValue::as_str) {
                    if self.identity != v {
                        self.identity = v.to_string();
                        changed.push("identity".into());
                    }
                }
                if let Some(v) = properties.get("DesktopEntry").and_then(VariantValue::as_str) {
                    if self.desktop_entry.as_deref() != Some(v) {
                        self.desktop_entry = Some(v.to_string());
                        changed.push("desktopEntry".into());
                    }
                }
                if let Some(v) = properties.get("CanQuit").and_then(VariantValue::as_bool) {
                    self.can_quit = v;
                }
                if let Some(v) = properties.get("CanRaise").and_then(VariantValue::as_bool) {
                    self.can_raise = v;
                }
            }
            MPRIS_PLAYER_INTERFACE => {
                if let Some(v) = properties.get("PlaybackStatus").and_then(VariantValue::as_str) {
                    let status = PlaybackStatus::parse(v);
                    if status != self.playback_status {
                        // Re-base extrapolation using the current position.
                        self.position_us = self.position_at(now_ms);
                        self.position_updated_ms = now_ms;
                        self.playback_status = status;
                        changed.push("playbackStatus".into());
                    }
                }
                if let Some(v) = properties.get("LoopStatus").and_then(VariantValue::as_str) {
                    self.loop_status = LoopStatus::parse(v);
                    changed.push("loopStatus".into());
                }
                if let Some(v) = properties.get("Shuffle").and_then(VariantValue::as_bool) {
                    self.shuffle = v;
                    changed.push("shuffle".into());
                }
                if let Some(v) = properties.get("Rate").and_then(VariantValue::as_f64) {
                    self.rate = v;
                    changed.push("rate".into());
                }
                if let Some(v) = properties.get("Volume").and_then(VariantValue::as_f64) {
                    self.volume = v.clamp(0.0, 1.0);
                    changed.push("volume".into());
                }
                if let Some(v) = properties.get("Position").and_then(VariantValue::as_i64) {
                    self.position_us = v;
                    self.position_updated_ms = now_ms;
                    changed.push("position".into());
                }
                if let Some(v) = properties.get("CanGoNext").and_then(VariantValue::as_bool) {
                    self.can_go_next = v;
                }
                if let Some(v) = properties.get("CanGoPrevious").and_then(VariantValue::as_bool) {
                    self.can_go_previous = v;
                }
                if let Some(v) = properties.get("CanPlay").and_then(VariantValue::as_bool) {
                    self.can_play = v;
                }
                if let Some(v) = properties.get("CanPause").and_then(VariantValue::as_bool) {
                    self.can_pause = v;
                }
                if let Some(v) = properties.get("CanSeek").and_then(VariantValue::as_bool) {
                    self.can_seek = v;
                }
                if let Some(v) = properties.get("CanControl").and_then(VariantValue::as_bool) {
                    self.can_control = v;
                }
                if let Some(raw) = properties.get("Metadata") {
                    // D-Bus sends metadata as an a{sv}; in this subset it is
                    // either another variant map encoded as `Other` or passed
                    // through `apply_metadata`.
                    if let VariantValue::Other(_) = raw {
                        // Opaque values are applied via `apply_metadata`.
                    }
                }
            }
            _ => {}
        }
        if !self.seen_interfaces.iter().any(|i| i == interface)
            && matches!(interface, MPRIS_ROOT_INTERFACE | MPRIS_PLAYER_INTERFACE)
        {
            self.seen_interfaces.push(interface.to_string());
        }
        if !self.ready && self.seen_interfaces.len() == 2 {
            self.ready = true;
        }
        changed
    }

    /// Applies metadata separately (from an `a{sv}` dictionary).
    pub fn apply_metadata(
        &mut self,
        metadata: &BTreeMap<String, VariantValue>,
    ) -> bool {
        let parsed = parse_metadata(metadata);
        if parsed == self.metadata {
            return false;
        }
        self.metadata = parsed;
        true
    }

    /// Resets the extrapolation base after a `Seeked` signal.
    pub fn apply_seeked(&mut self, position_us: i64, now_ms: u64) {
        self.position_us = position_us.max(0);
        self.position_updated_ms = now_ms;
    }

    /// Extrapolated position at `now_ms`, clamped to [0, length] when known.
    pub fn position_at(&self, now_ms: u64) -> i64 {
        let mut position = self.position_us;
        if self.playback_status == PlaybackStatus::Playing {
            let elapsed_ms = now_ms.saturating_sub(self.position_updated_ms);
            position = position.saturating_add((elapsed_ms as f64 * self.rate * 1000.0) as i64);
        }
        if let Some(length) = self.metadata.length_us {
            position = position.clamp(0, length);
        } else {
            position = position.max(0);
        }
        position
    }

    /// Extrapolated position in milliseconds.
    pub fn position_ms_at(&self, now_ms: u64) -> i64 {
        self.position_at(now_ms) / 1000
    }
}

/// Control commands issued to a player.
#[derive(Debug, Clone, PartialEq)]
pub enum MprisCommand {
    Play,
    Pause,
    PlayPause,
    Next,
    Previous,
    Stop,
    Seek(i64),
    SetPosition { track_id: String, position_us: i64 },
    SetVolume(f64),
    SetLoopStatus(LoopStatus),
    SetShuffle(bool),
    SetRate(f64),
    OpenUri(String),
    Raise,
    Quit,
}

/// Injectable transport used by [`MprisService`] to execute commands.
/// The future zbus adapter implements this by calling the generated
/// [`MprisPlayerProxy`] methods on the session bus.
pub trait MprisTransport {
    fn execute(&mut self, bus_name: &str, command: &MprisCommand) -> Result<(), String>;
}

/// Default transport used when no D-Bus connection is wired: records nothing
/// and reports the bus as unavailable.
#[derive(Debug, Default)]
pub struct NullMprisTransport;

impl MprisTransport for NullMprisTransport {
    fn execute(&mut self, _bus_name: &str, _command: &MprisCommand) -> Result<(), String> {
        Err("MPRIS D-Bus transport not connected".into())
    }
}

/// Service model managing a set of MPRIS players.
pub struct MprisService<T: MprisTransport = NullMprisTransport> {
    players: BTreeMap<String, MprisPlayerModel>,
    transport: T,
}

impl<T: MprisTransport> MprisService<T> {
    pub fn new(transport: T) -> Self {
        Self { players: BTreeMap::new(), transport }
    }

    pub fn players(&self) -> impl Iterator<Item = &MprisPlayerModel> {
        self.players.values()
    }

    pub fn player(&self, bus_name: &str) -> Option<&MprisPlayerModel> {
        self.players.get(bus_name)
    }

    pub fn player_mut(&mut self, bus_name: &str) -> Option<&mut MprisPlayerModel> {
        self.players.get_mut(bus_name)
    }

    pub fn add_player(&mut self, model: MprisPlayerModel) {
        self.players.insert(model.bus_name.clone(), model);
    }

    pub fn remove_player(&mut self, bus_name: &str) -> Option<MprisPlayerModel> {
        self.players.remove(bus_name)
    }

    pub fn execute(&mut self, bus_name: &str, command: &MprisCommand) -> Result<(), String> {
        if !self.players.contains_key(bus_name) {
            return Err(format!("unknown MPRIS player: {bus_name}"));
        }
        self.transport.execute(bus_name, command)
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }
}

impl MprisService<NullMprisTransport> {
    pub fn offline() -> Self {
        Self::new(NullMprisTransport)
    }
}

/// zbus 5 proxy for `org.mpris.MediaPlayer2.Player`.
///
/// This compiles against the real interface so the future D-Bus layer can use
/// `MprisPlayerProxy::builder(&connection).destination(name)?.path("/org/mpris/MediaPlayer2")?.build().await?`.
/// Tests only check the metadata/type compilation and never construct a
/// connection.
#[zbus::proxy(
    interface = "org.mpris.MediaPlayer2.Player",
    default_service = "org.mpris.MediaPlayer2.player",
    default_path = "/org/mpris/MediaPlayer2"
)]
pub trait MprisPlayer {
    fn play(&self) -> zbus::Result<()>;
    fn pause(&self) -> zbus::Result<()>;
    fn play_pause(&self) -> zbus::Result<()>;
    fn next(&self) -> zbus::Result<()>;
    fn previous(&self) -> zbus::Result<()>;
    fn stop(&self) -> zbus::Result<()>;
    fn seek(&self, offset: i64) -> zbus::Result<()>;
    fn open_uri(&self, uri: &str) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn loop_status(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn rate(&self) -> zbus::Result<f64>;
    #[zbus(property)]
    fn shuffle(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn volume(&self) -> zbus::Result<f64>;
    #[zbus(property)]
    fn position(&self) -> zbus::Result<i64>;
    #[zbus(property)]
    fn can_play(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn can_pause(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn can_go_next(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn can_go_previous(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn can_seek(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn can_control(&self) -> zbus::Result<bool>;
}

/// Builds a proxy for the given well-known MPRIS player name on a connection.
/// Async and only called by the real D-Bus adapter; never used in tests.
pub async fn build_player_proxy<'a>(
    connection: &zbus::Connection,
    bus_name: &str,
) -> zbus::Result<MprisPlayerProxy<'a>> {
    MprisPlayerProxy::builder(connection)
        .destination(bus_name.to_string())?
        .path(MPRIS_OBJECT_PATH)?
        .build()
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> VariantValue {
        VariantValue::String(v.into())
    }

    #[test]
    fn applies_root_and_player_properties_and_becomes_ready() {
        let mut player = MprisPlayerModel::new("org.mpris.MediaPlayer2.vlc");
        let mut root = BTreeMap::new();
        root.insert("Identity".into(), s("VLC"));
        root.insert("DesktopEntry".into(), s("vlc"));
        root.insert("CanQuit".into(), VariantValue::Bool(true));
        let changed = player.apply_properties(MPRIS_ROOT_INTERFACE, &root, 0);
        assert_eq!(player.identity, "VLC");
        assert_eq!(player.desktop_entry.as_deref(), Some("vlc"));
        assert!(player.can_quit);
        assert!(changed.contains(&"identity".to_string()));
        assert!(!player.ready);

        let mut props = BTreeMap::new();
        props.insert("PlaybackStatus".into(), s("Playing"));
        props.insert("CanPlay".into(), VariantValue::Bool(true));
        props.insert("CanPause".into(), VariantValue::Bool(true));
        props.insert("CanGoNext".into(), VariantValue::Bool(true));
        props.insert("Volume".into(), VariantValue::Double(0.5));
        props.insert("LoopStatus".into(), s("Track"));
        player.apply_properties(MPRIS_PLAYER_INTERFACE, &props, 0);
        assert!(player.ready);
        assert_eq!(player.playback_status, PlaybackStatus::Playing);
        assert!(player.can_play && player.can_pause && player.can_go_next);
        assert_eq!(player.volume, 0.5);
        assert_eq!(player.loop_status, LoopStatus::Track);
    }

    #[test]
    fn metadata_parses_all_fields() {
        let mut meta = BTreeMap::new();
        meta.insert("mpris:trackid".into(), s("/track/1"));
        meta.insert("xesam:title".into(), s("Song"));
        meta.insert("xesam:artist".into(), VariantValue::StringList(vec!["A".into(), "B".into()]));
        meta.insert("xesam:album".into(), s("Album"));
        meta.insert("mpris:length".into(), VariantValue::Int(180_000_000));
        meta.insert("mpris:artUrl".into(), s("file:///art.png"));
        meta.insert("xesam:trackNumber".into(), VariantValue::Int(4));
        let mut player = MprisPlayerModel::new("p");
        assert!(player.apply_metadata(&meta));
        assert_eq!(player.metadata.title.as_deref(), Some("Song"));
        assert_eq!(player.metadata.artist_line(), "A, B");
        assert_eq!(player.metadata.length_ms(), Some(180_000));
        assert_eq!(player.metadata.track_number, Some(4));
        assert_eq!(player.metadata.art_url.as_deref(), Some("file:///art.png"));
        assert!(!player.apply_metadata(&meta));
    }

    #[test]
    fn position_extrapolates_while_playing_and_clamps_to_length() {
        let mut player = MprisPlayerModel::new("p");
        player.playback_status = PlaybackStatus::Playing;
        player.position_us = 1_000_000;
        player.position_updated_ms = 100;
        let mut meta = BTreeMap::new();
        meta.insert("mpris:length".into(), VariantValue::Int(3_000_000));
        player.apply_metadata(&meta);
        assert_eq!(player.position_at(100), 1_000_000);
        assert_eq!(player.position_at(600), 1_500_000);
        assert_eq!(player.position_ms_at(600), 1_500);
        assert_eq!(player.position_at(10_000), 3_000_000);

        player.apply_seeked(2_500_000, 2000);
        assert_eq!(player.position_at(2000), 2_500_000);

        player.playback_status = PlaybackStatus::Paused;
        assert_eq!(player.position_at(9000), 2_500_000);
    }

    #[test]
    fn seeked_and_status_change_rebase_position() {
        let mut player = MprisPlayerModel::new("p");
        player.playback_status = PlaybackStatus::Playing;
        player.position_updated_ms = 0;
        player.position_us = 0;
        let mut props = BTreeMap::new();
        props.insert("PlaybackStatus".into(), s("Paused"));
        player.apply_properties(MPRIS_PLAYER_INTERFACE, &props, 500);
        assert_eq!(player.position_us, 500_000);
        assert_eq!(player.position_at(900), 500_000);
    }

    struct RecordingTransport {
        calls: Vec<(String, MprisCommand)>,
    }

    impl MprisTransport for RecordingTransport {
        fn execute(&mut self, bus_name: &str, command: &MprisCommand) -> Result<(), String> {
            self.calls.push((bus_name.to_string(), command.clone()));
            Ok(())
        }
    }

    #[test]
    fn service_dispatches_commands_through_injected_transport() {
        let mut service = MprisService::new(RecordingTransport { calls: Vec::new() });
        service.add_player(MprisPlayerModel::new("player.one"));
        service.execute("player.one", &MprisCommand::Play).unwrap();
        service.execute("player.one", &MprisCommand::Seek(5_000_000)).unwrap();
        assert!(service.execute("missing", &MprisCommand::Pause).is_err());
        assert_eq!(service.transport_mut().calls.len(), 2);
        assert_eq!(service.transport_mut().calls[0], ("player.one".into(), MprisCommand::Play));
        assert!(service.remove_player("player.one").is_some());
        assert_eq!(service.players().count(), 0);
        assert!(MprisService::offline().players().next().is_none());
    }

    #[test]
    fn enums_roundtrip_dbus_strings() {
        for status in [PlaybackStatus::Stopped, PlaybackStatus::Playing, PlaybackStatus::Paused] {
            assert_eq!(PlaybackStatus::parse(status.as_str()), status);
        }
        for loop_status in [LoopStatus::None, LoopStatus::Track, LoopStatus::Playlist] {
            assert_eq!(LoopStatus::parse(loop_status.as_str()), loop_status);
        }
        assert_eq!(PlaybackStatus::parse("bogus"), PlaybackStatus::Stopped);
    }
}

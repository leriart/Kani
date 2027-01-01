//! MPRIS watcher and player control over zbus 5.
//!
//! [`MprisRegistry`] is the pure state machine (fed by name-owner and
//! property events); [`MprisService`] adds the zbus proxies, the watcher loop
//! and an injectable [`MprisCommandTransport`] so commands can be tested
//! offline as well.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::{Arc, Mutex};

use futures_util::future::{Either, select};
use futures_util::StreamExt;
use kani_shell::services::mpris::{
    LoopStatus, MPRIS_OBJECT_PATH, MPRIS_PLAYER_INTERFACE, MPRIS_PROPERTIES_INTERFACE,
    MPRIS_ROOT_INTERFACE, MprisCommand as ShellMprisCommand, MprisPlayerModel, MprisTransport,
    VariantValue,
};
use zbus::names::{BusName, InterfaceName};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{DynamicTuple, ObjectPath, OwnedValue};

use crate::convert::{owned_map_to_variants, value_to_variant, value_as_raw_dict_entries};
use crate::{Error, Result};

/// Prefix for well-known MPRIS player bus names.
pub const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2";

/// Control requests accepted by [`MprisService`].
#[derive(Debug, Clone, PartialEq)]
pub enum MprisCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    /// Relative seek in microseconds.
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

impl MprisCommand {
    /// Maps a control to the legacy `kani-shell` command enum where possible.
    pub fn to_shell_command(&self) -> Option<ShellMprisCommand> {
        match self {
            MprisCommand::Play => Some(ShellMprisCommand::Play),
            MprisCommand::Pause => Some(ShellMprisCommand::Pause),
            MprisCommand::PlayPause => Some(ShellMprisCommand::PlayPause),
            MprisCommand::Stop => Some(ShellMprisCommand::Stop),
            MprisCommand::Next => Some(ShellMprisCommand::Next),
            MprisCommand::Previous => Some(ShellMprisCommand::Previous),
            MprisCommand::Seek(offset) => Some(ShellMprisCommand::Seek(*offset)),
            MprisCommand::SetPosition { track_id, position_us } => {
                Some(ShellMprisCommand::SetPosition {
                    track_id: track_id.clone(),
                    position_us: *position_us,
                })
            }
            MprisCommand::SetVolume(volume) => Some(ShellMprisCommand::SetVolume(*volume)),
            MprisCommand::OpenUri(uri) => Some(ShellMprisCommand::OpenUri(uri.clone())),
            MprisCommand::SetLoopStatus(_)
            | MprisCommand::SetShuffle(_)
            | MprisCommand::SetRate(_)
            | MprisCommand::Raise
            | MprisCommand::Quit => None,
        }
    }
}

/// Injectable command transport used by [`MprisService`].
pub trait MprisCommandTransport {
    fn execute(
        &self,
        bus_name: &str,
        command: &MprisCommand,
    ) -> impl Future<Output = Result<()>> + Send;
}

/// Real zbus command transport built from a session connection.
#[derive(Clone)]
pub struct ZbusMprisTransport {
    connection: zbus::Connection,
}

impl ZbusMprisTransport {
    pub fn new(connection: zbus::Connection) -> Self {
        Self { connection }
    }

    pub fn connection(&self) -> &zbus::Connection {
        &self.connection
    }
}

impl MprisCommandTransport for ZbusMprisTransport {
    fn execute(
        &self,
        bus_name: &str,
        command: &MprisCommand,
    ) -> impl Future<Output = Result<()>> + Send {
        let connection = self.connection.clone();
        let bus_name = bus_name.to_string();
        let command = command.clone();
        async move { execute_zbus(&connection, &bus_name, &command).await }
    }
}

/// Errors or events produced by applying MPRIS signals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MprisEvent {
    PlayerAppeared { bus_name: String },
    PlayerDisappeared { bus_name: String },
    PlayerUpdated { bus_name: String, changed: Vec<String> },
    Seeked { bus_name: String, position_us: i64 },
}

/// Extra metadata fields not represented in `kani_shell`'s [`MprisMetadata`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MprisMetadataExt {
    /// `xesam:albumArtist` entries (a list, or a single string promoted to one).
    pub album_artists: Vec<String>,
}

impl MprisMetadataExt {
    pub fn album_artist_line(&self) -> String {
        self.album_artists.join(", ")
    }
}

fn parse_album_artists(metadata: &BTreeMap<String, VariantValue>) -> Vec<String> {
    let value = metadata
        .get("xesam:albumArtist")
        .or_else(|| metadata.get("albumArtist"));
    match value {
        Some(VariantValue::StringList(list)) => list.clone(),
        Some(VariantValue::String(value)) => vec![value.clone()],
        _ => Vec::new(),
    }
}

/// Pure MPRIS registry built on `kani_shell`'s [`MprisPlayerModel`].
#[derive(Debug, Default)]
pub struct MprisRegistry {
    players: BTreeMap<String, MprisPlayerModel>,
    metadata_ext: BTreeMap<String, MprisMetadataExt>,
    /// Unique bus name -> well-known MPRIS player name.
    owners: BTreeMap<String, String>,
}

impl MprisRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn players(&self) -> impl Iterator<Item = &MprisPlayerModel> {
        self.players.values()
    }

    pub fn player(&self, bus_name: &str) -> Option<&MprisPlayerModel> {
        self.players.get(bus_name)
    }

    pub fn len(&self) -> usize {
        self.players.len()
    }

    pub fn is_empty(&self) -> bool {
        self.players.is_empty()
    }

    pub fn metadata_ext(&self, bus_name: &str) -> Option<&MprisMetadataExt> {
        self.metadata_ext.get(bus_name)
    }

    pub fn album_artists(&self, bus_name: &str) -> Vec<String> {
        self.metadata_ext
            .get(bus_name)
            .map(|ext| ext.album_artists.clone())
            .unwrap_or_default()
    }

    pub fn bus_name_for_owner(&self, unique_owner: &str) -> Option<&str> {
        self.owners.get(unique_owner).map(String::as_str)
    }

    pub fn owner_for(&self, bus_name: &str) -> Option<&str> {
        self.owners
            .iter()
            .find(|(_, owner_bus)| owner_bus.as_str() == bus_name)
            .map(|(unique, _)| unique.as_str())
    }

    pub fn set_owner(&mut self, bus_name: &str, unique_owner: &str) {
        if !unique_owner.is_empty() {
            self.owners
                .insert(unique_owner.to_string(), bus_name.to_string());
        }
    }

    fn ensure_player(&mut self, bus_name: &str) -> bool {
        if self.players.contains_key(bus_name) {
            return false;
        }
        self.players
            .insert(bus_name.to_string(), MprisPlayerModel::new(bus_name));
        true
    }

    /// Applies `NameOwnerChanged` for the player namespace.
    pub fn apply_name_owner_changed(
        &mut self,
        name: &str,
        old_owner: Option<&str>,
        new_owner: Option<&str>,
    ) -> Vec<MprisEvent> {
        let mut events = Vec::new();
        if !is_mpris_player_name(name) {
            return events;
        }
        if let Some(old) = old_owner.filter(|s| !s.is_empty()) {
            if self.owners.get(old).is_some_and(|bus| bus == name) {
                self.owners.remove(old);
            }
        }
        match new_owner.filter(|s| !s.is_empty()) {
            Some(new) => {
                self.owners.insert(new.to_string(), name.to_string());
                if self.ensure_player(name) {
                    events.push(MprisEvent::PlayerAppeared {
                        bus_name: name.to_string(),
                    });
                }
            }
            None => {
                if self.players.remove(name).is_some() {
                    self.owners.retain(|_, bus| bus != name);
                    self.metadata_ext.remove(name);
                    events.push(MprisEvent::PlayerDisappeared {
                        bus_name: name.to_string(),
                    });
                }
            }
        }
        events
    }

    /// Removes a player explicitly.
    pub fn remove_player(&mut self, bus_name: &str) -> Option<MprisPlayerModel> {
        self.owners.retain(|_, bus| bus != bus_name);
        self.metadata_ext.remove(bus_name);
        self.players.remove(bus_name)
    }

    /// Applies property values for one interface (pure injection path).
    pub fn apply_properties(
        &mut self,
        bus_name: &str,
        interface: &str,
        properties: &BTreeMap<String, VariantValue>,
        now_ms: u64,
    ) -> Vec<MprisEvent> {
        let mut events = Vec::new();
        if self.ensure_player(bus_name) {
            events.push(MprisEvent::PlayerAppeared {
                bus_name: bus_name.to_string(),
            });
        }
        let changed = self
            .players
            .get_mut(bus_name)
            .expect("player was just ensured")
            .apply_properties(interface, properties, now_ms);
        if !changed.is_empty() {
            events.push(MprisEvent::PlayerUpdated {
                bus_name: bus_name.to_string(),
                changed,
            });
        }
        events
    }

    /// Applies a metadata dictionary (pure injection path).
    pub fn apply_metadata(
        &mut self,
        bus_name: &str,
        metadata: &BTreeMap<String, VariantValue>,
    ) -> Vec<MprisEvent> {
        let mut events = Vec::new();
        if self.ensure_player(bus_name) {
            events.push(MprisEvent::PlayerAppeared {
                bus_name: bus_name.to_string(),
            });
        }
        let changed = self
            .players
            .get_mut(bus_name)
            .expect("player was just ensured")
            .apply_metadata(metadata);
        let new_ext = MprisMetadataExt {
            album_artists: parse_album_artists(metadata),
        };
        let ext_changed = self.metadata_ext.get(bus_name) != Some(&new_ext);
        if ext_changed {
            self.metadata_ext.insert(bus_name.to_string(), new_ext);
        }
        if changed || ext_changed {
            events.push(MprisEvent::PlayerUpdated {
                bus_name: bus_name.to_string(),
                changed: vec!["metadata".into()],
            });
        }
        events
    }

    /// Applies a `Seeked` signal position.
    pub fn apply_seeked(
        &mut self,
        bus_name: &str,
        position_us: i64,
        now_ms: u64,
    ) -> Vec<MprisEvent> {
        let mut events = Vec::new();
        if self.ensure_player(bus_name) {
            events.push(MprisEvent::PlayerAppeared {
                bus_name: bus_name.to_string(),
            });
        }
        self.players
            .get_mut(bus_name)
            .expect("player was just ensured")
            .apply_seeked(position_us, now_ms);
        events.push(MprisEvent::Seeked {
            bus_name: bus_name.to_string(),
            position_us: position_us.max(0),
        });
        events
    }

    /// Applies a raw `a{sv}` `PropertiesChanged` payload, including the
    /// structured `Metadata` dictionary.
    pub fn apply_owned_properties(
        &mut self,
        bus_name: &str,
        interface: &str,
        properties: &HashMap<String, OwnedValue>,
        now_ms: u64,
    ) -> Vec<MprisEvent> {
        let mut events = Vec::new();
        if interface == MPRIS_PLAYER_INTERFACE {
            if let Some(metadata) = properties.get("Metadata") {
                let converted = metadata_from_owned_value(metadata);
                events.extend(self.apply_metadata(bus_name, &converted));
            }
        }
        let converted = owned_map_to_variants(properties);
        events.extend(self.apply_properties(bus_name, interface, &converted, now_ms));
        events
    }

    /// Updates a player's extrapolated position base from an on-demand query.
    pub fn apply_position(&mut self, bus_name: &str, position_us: i64, now_ms: u64) {
        self.ensure_player(bus_name);
        if let Some(player) = self.players.get_mut(bus_name) {
            let mut props = BTreeMap::new();
            props.insert("Position".into(), VariantValue::Int(position_us));
            player.apply_properties(MPRIS_PLAYER_INTERFACE, &props, now_ms);
        }
    }
}

/// True when a bus name belongs to an MPRIS player instance.
pub fn is_mpris_player_name(name: &str) -> bool {
    name.len() > MPRIS_PREFIX.len() + 1
        && name.starts_with(MPRIS_PREFIX)
        && name.as_bytes()[MPRIS_PREFIX.len()] == b'.'
}

/// Parses an MPRIS `a{sv}` metadata value into the Kani metadata subset.
pub fn metadata_from_owned_value(value: &OwnedValue) -> BTreeMap<String, VariantValue> {
    let mut metadata = BTreeMap::new();
    for (key, value) in value_as_raw_dict_entries(value) {
        metadata.insert(key, value_to_variant(value));
    }
    metadata
}

/// zbus proxy for the MPRIS root interface (`org.mpris.MediaPlayer2`).
#[zbus::proxy(
    interface = "org.mpris.MediaPlayer2",
    default_path = "/org/mpris/MediaPlayer2"
)]
pub trait MprisRoot {
    fn raise(&self) -> zbus::Result<()>;
    fn quit(&self) -> zbus::Result<()>;

    #[zbus(property)]
    fn identity(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn desktop_entry(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn can_quit(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn can_raise(&self) -> zbus::Result<bool>;
}

/// zbus proxy for `org.mpris.MediaPlayer2.Player`.
#[zbus::proxy(
    interface = "org.mpris.MediaPlayer2.Player",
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
    fn set_position(&self, track_id: &ObjectPath<'_>, position: i64) -> zbus::Result<()>;
    fn open_uri(&self, uri: &str) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn loop_status(&self) -> zbus::Result<String>;

    #[zbus(property)]
    fn set_loop_status(&self, value: String) -> zbus::Result<()>;

    #[zbus(property)]
    fn shuffle(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn set_shuffle(&self, value: bool) -> zbus::Result<()>;

    #[zbus(property)]
    fn rate(&self) -> zbus::Result<f64>;

    #[zbus(property)]
    fn set_rate(&self, value: f64) -> zbus::Result<()>;

    #[zbus(property)]
    fn volume(&self) -> zbus::Result<f64>;

    #[zbus(property)]
    fn set_volume(&self, value: f64) -> zbus::Result<()>;

    #[zbus(property)]
    fn position(&self) -> zbus::Result<i64>;

    #[zbus(property)]
    fn metadata(&self) -> zbus::Result<HashMap<String, OwnedValue>>;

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

/// MPRIS service handle. The default transport talks to a zbus connection;
/// tests can supply a mock [`MprisCommandTransport`] via [`Self::with_transport`].
#[derive(Clone)]
pub struct MprisService<T: MprisCommandTransport = ZbusMprisTransport> {
    registry: Arc<Mutex<MprisRegistry>>,
    transport: T,
}

impl MprisService<ZbusMprisTransport> {
    /// Creates a service around an existing connection. No bus I/O happens
    /// until [`Self::refresh`], [`Self::sync_player`], [`Self::execute`] or
    /// [`Self::watch`] is called.
    pub fn new(connection: zbus::Connection) -> Self {
        Self::with_transport(ZbusMprisTransport::new(connection))
    }

    pub fn connection(&self) -> &zbus::Connection {
        self.transport.connection()
    }
}

impl<T: MprisCommandTransport> MprisService<T> {
    pub fn with_transport(transport: T) -> Self {
        Self {
            registry: Arc::new(Mutex::new(MprisRegistry::new())),
            transport,
        }
    }

    pub fn registry(&self) -> std::sync::MutexGuard<'_, MprisRegistry> {
        self.registry.lock().expect("MPRIS registry lock poisoned")
    }

    /// Returns snapshots of all known players.
    pub fn players(&self) -> Vec<MprisPlayerModel> {
        self.registry().players().cloned().collect()
    }

    pub fn player(&self, bus_name: &str) -> Option<MprisPlayerModel> {
        self.registry().player(bus_name).cloned()
    }

    /// Returns `xesam:albumArtist` values for a player.
    pub fn album_artists(&self, bus_name: &str) -> Vec<String> {
        self.registry().album_artists(bus_name)
    }

    /// Returns metadata fields not carried by the kani-shell model.
    pub fn metadata_ext(&self, bus_name: &str) -> Option<MprisMetadataExt> {
        self.registry().metadata_ext(bus_name).cloned()
    }

    /// Applies a `NameOwnerChanged` event to pure state.
    pub fn apply_name_owner_changed(
        &self,
        name: &str,
        old_owner: Option<&str>,
        new_owner: Option<&str>,
    ) -> Vec<MprisEvent> {
        self.registry
            .lock()
            .expect("MPRIS registry lock poisoned")
            .apply_name_owner_changed(name, old_owner, new_owner)
    }

    /// Applies a property map for one interface to pure state.
    pub fn apply_properties(
        &self,
        bus_name: &str,
        interface: &str,
        properties: &BTreeMap<String, VariantValue>,
        now_ms: u64,
    ) -> Vec<MprisEvent> {
        self.registry
            .lock()
            .expect("MPRIS registry lock poisoned")
            .apply_properties(bus_name, interface, properties, now_ms)
    }

    /// Applies metadata to pure state.
    pub fn apply_metadata(
        &self,
        bus_name: &str,
        metadata: &BTreeMap<String, VariantValue>,
    ) -> Vec<MprisEvent> {
        self.registry
            .lock()
            .expect("MPRIS registry lock poisoned")
            .apply_metadata(bus_name, metadata)
    }

    /// Applies a `Seeked` event to pure state.
    pub fn apply_seeked(
        &self,
        bus_name: &str,
        position_us: i64,
        now_ms: u64,
    ) -> Vec<MprisEvent> {
        self.registry
            .lock()
            .expect("MPRIS registry lock poisoned")
            .apply_seeked(bus_name, position_us, now_ms)
    }

    /// Executes a player command through the injected transport.
    pub async fn execute(&self, bus_name: &str, command: &MprisCommand) -> Result<()> {
        if !self
            .registry
            .lock()
            .expect("MPRIS registry lock poisoned")
            .players
            .contains_key(bus_name)
        {
            return Err(Error::NotFound(format!("MPRIS player {bus_name}")));
        }
        self.transport.execute(bus_name, command).await
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }
}

impl MprisService<ZbusMprisTransport> {
    /// Lists currently owned MPRIS player names on the bus.
    pub async fn list_players(&self) -> Result<Vec<String>> {
        list_mpris_names(&self.transport.connection).await
    }

    /// Full refresh: reconcile the player list and load properties for all
    /// currently owned MPRIS players.
    pub async fn refresh(&self) -> Result<Vec<MprisEvent>> {
        self.refresh_at(crate::now_ms()).await
    }

    /// Full refresh with an explicit clock value.
    pub async fn refresh_at(&self, now_ms: u64) -> Result<Vec<MprisEvent>> {
        let connection = &self.transport.connection;
        let names = list_mpris_names(connection).await?;
        let mut events = Vec::new();
        let mut snapshots = Vec::new();

        for name in &names {
            let owner = fetch_name_owner(connection, name).await;
            let root = fetch_properties(
                connection,
                name,
                MPRIS_ROOT_INTERFACE,
            )
            .await
            .unwrap_or_default();
            let player = fetch_properties(
                connection,
                name,
                MPRIS_PLAYER_INTERFACE,
            )
            .await
            .unwrap_or_default();
            snapshots.push((name.clone(), owner, root, player));
        }

        let mut removed = Vec::new();
        {
            let mut registry = self.registry.lock().expect("MPRIS registry lock poisoned");
            let current: std::collections::BTreeSet<String> = names.iter().cloned().collect();
            for existing in registry.players.keys() {
                if !current.contains(existing) {
                    removed.push(existing.clone());
                }
            }
            for name in removed {
                if registry.remove_player(&name).is_some() {
                    events.push(MprisEvent::PlayerDisappeared { bus_name: name });
                }
            }
            for (name, owner, root, player) in snapshots {
                if let Some(owner) = owner.as_deref() {
                    registry.apply_name_owner_changed(&name, None, Some(owner));
                    registry.set_owner(&name, owner);
                } else {
                    registry.ensure_player(&name);
                }
                if !root.is_empty() {
                    events.extend(registry.apply_properties(
                        &name,
                        MPRIS_ROOT_INTERFACE,
                        &owned_map_to_variants(&root),
                        now_ms,
                    ));
                } else if registry.player(&name).is_some_and(|p| p.identity.is_empty()) {
                    // Still mark the root interface as seen so `ready` tracks
                    // both interfaces even for empty snapshots.
                    events.extend(registry.apply_properties(
                        &name,
                        MPRIS_ROOT_INTERFACE,
                        &BTreeMap::new(),
                        now_ms,
                    ));
                }
                events.extend(registry.apply_owned_properties(
                    &name,
                    MPRIS_PLAYER_INTERFACE,
                    &player,
                    now_ms,
                ));
            }
        }
        Ok(events)
    }

    /// Loads and applies a single player's root and player properties.
    pub async fn sync_player(&self, bus_name: &str) -> Result<Vec<MprisEvent>> {
        self.sync_player_at(bus_name, crate::now_ms()).await
    }

    /// Same as [`Self::sync_player`] with an explicit clock value.
    pub async fn sync_player_at(
        &self,
        bus_name: &str,
        now_ms: u64,
    ) -> Result<Vec<MprisEvent>> {
        let connection = &self.transport.connection;
        let owner = fetch_name_owner(connection, bus_name).await;
        let root = fetch_properties(connection, bus_name, MPRIS_ROOT_INTERFACE).await?;
        let player = fetch_properties(connection, bus_name, MPRIS_PLAYER_INTERFACE).await?;
        let mut registry = self.registry.lock().expect("MPRIS registry lock poisoned");
        if let Some(owner) = owner.as_deref() {
            registry.apply_name_owner_changed(bus_name, None, Some(owner));
            registry.set_owner(bus_name, owner);
        } else {
            registry.ensure_player(bus_name);
        }
        let mut events = registry.apply_properties(
            bus_name,
            MPRIS_ROOT_INTERFACE,
            &owned_map_to_variants(&root),
            now_ms,
        );
        events.extend(registry.apply_owned_properties(
            bus_name,
            MPRIS_PLAYER_INTERFACE,
            &player,
            now_ms,
        ));
        Ok(events)
    }

    /// Queries the player's current position on demand and re-bases the
    /// extrapolated position in the model.
    pub async fn sync_position(&self, bus_name: &str, now_ms: u64) -> Result<i64> {
        let connection = &self.transport.connection;
        let player = player_proxy(connection, bus_name).await?;
        let position = player.position().await?;
        let mut registry = self.registry.lock().expect("MPRIS registry lock poisoned");
        registry.apply_position(bus_name, position, now_ms);
        Ok(position)
    }

    /// Watches `NameOwnerChanged`, `PropertiesChanged` and `Seeked` until the
    /// connection closes or the callback stops the task by dropping the
    /// connection. The callback runs on the polling executor and must not
    /// block.
    pub async fn watch<F>(&self, mut on_event: F) -> Result<()>
    where
        F: FnMut(&MprisEvent) + Send,
    {
        let connection = &self.transport.connection;
        let name_rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")
            .map_err(|e| Error::InvalidArgument(e.to_string()))?
            .interface("org.freedesktop.DBus")
            .map_err(|e| Error::InvalidArgument(e.to_string()))?
            .member("NameOwnerChanged")
            .map_err(|e| Error::InvalidArgument(e.to_string()))?
            .build();
        let player_rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path_namespace(MPRIS_OBJECT_PATH)
            .map_err(|e| Error::InvalidArgument(e.to_string()))?
            .build();
        let name_stream =
            zbus::MessageStream::for_match_rule(name_rule, connection, None).await?;
        let player_stream =
            zbus::MessageStream::for_match_rule(player_rule, connection, None).await?;

        // Initial snapshot after the match rules are registered.
        let initial = self.refresh_at(crate::now_ms()).await?;
        for event in &initial {
            on_event(event);
        }

        let mut name_stream = std::pin::pin!(name_stream);
        let mut player_stream = std::pin::pin!(player_stream);
        loop {
            let item = match select(name_stream.next(), player_stream.next()).await {
                Either::Left((Some(item), _)) => (false, item),
                Either::Right((Some(item), _)) => (true, item),
                Either::Left((None, _)) | Either::Right((None, _)) => return Ok(()),
            };
            let (is_player_signal, message) = item;
            let message = message?;
            let events = self
                .handle_watch_message(&message, is_player_signal)
                .await;
            for event in &events {
                on_event(event);
            }
        }
    }

    /// Spawns [`Self::watch`] on the connection's executor, detached.
    pub fn spawn_watch<F>(&self, on_event: F)
    where
        F: FnMut(&MprisEvent) + Send + 'static,
    {
        let service = self.clone();
        self.transport
            .connection
            .executor()
            .spawn(
                async move {
                    let _ = service.watch(on_event).await;
                },
                "kani-mpris-watch",
            )
            .detach();
    }

    async fn handle_watch_message(
        &self,
        message: &zbus::Message,
        is_player_signal: bool,
    ) -> Vec<MprisEvent> {
        if !is_player_signal {
            let Ok((name, old_owner, new_owner)) =
                message.body().deserialize::<(String, String, String)>()
            else {
                return Vec::new();
            };
            let old = (!old_owner.is_empty()).then_some(old_owner.as_str());
            let new = (!new_owner.is_empty()).then_some(new_owner.as_str());
            let appeared = {
                let mut registry = self.registry.lock().expect("MPRIS registry lock poisoned");
                let events = registry.apply_name_owner_changed(&name, old, new);
                if let Some(owner) = new {
                    registry.set_owner(&name, owner);
                }
                events
            };
            let mut events = appeared.clone();
            let should_sync = new.is_some()
                && (old != new
                    || appeared
                        .iter()
                        .any(|e| matches!(e, MprisEvent::PlayerAppeared { .. })));
            if should_sync {
                if let Ok(mut synced) = self.sync_player(&name).await {
                    events.append(&mut synced);
                }
            }
            return events;
        }

        let header = message.header();
        let member = header.member().map(|m| m.to_string()).unwrap_or_default();
        let _interface = header.interface().map(|i| i.to_string()).unwrap_or_default();
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let (bus_name, position, changed, interface) = {
            let registry = self.registry.lock().expect("MPRIS registry lock poisoned");
            let Some(bus_name) = registry
                .bus_name_for_owner(&sender)
                .map(str::to_string)
                .or_else(|| is_mpris_player_name(&sender).then(|| sender.clone()))
            else {
                return Vec::new();
            };
            match member.as_str() {
                "Seeked" => {
                    let Ok(position) = message.body().deserialize::<i64>() else {
                        return Vec::new();
                    };
                    (
                        bus_name,
                        Some(position),
                        None,
                        MPRIS_PLAYER_INTERFACE.to_string(),
                    )
                }
                "PropertiesChanged" => {
                    let Ok((interface, changed, _invalidated)) = message.body().deserialize::<(
                        String,
                        HashMap<String, OwnedValue>,
                        Vec<String>,
                    )>() else {
                        return Vec::new();
                    };
                    (bus_name, None, Some(changed), interface)
                }
                _ => return Vec::new(),
            }
        };

        let now_ms = crate::now_ms();
        let mut registry = self.registry.lock().expect("MPRIS registry lock poisoned");
        if let Some(position) = position {
            return registry.apply_seeked(&bus_name, position, now_ms);
        }
        if let Some(changed) = changed {
            return registry.apply_owned_properties(&bus_name, &interface, &changed, now_ms);
        }
        Vec::new()
    }
}

async fn execute_zbus(
    connection: &zbus::Connection,
    bus_name: &str,
    command: &MprisCommand,
) -> Result<()> {
    match command {
        MprisCommand::Raise => {
            let root = root_proxy(connection, bus_name).await?;
            root.raise().await?;
        }
        MprisCommand::Quit => {
            let root = root_proxy(connection, bus_name).await?;
            root.quit().await?;
        }
        MprisCommand::Play => player_proxy(connection, bus_name).await?.play().await?,
        MprisCommand::Pause => player_proxy(connection, bus_name).await?.pause().await?,
        MprisCommand::PlayPause => {
            player_proxy(connection, bus_name).await?.play_pause().await?
        }
        MprisCommand::Stop => player_proxy(connection, bus_name).await?.stop().await?,
        MprisCommand::Next => player_proxy(connection, bus_name).await?.next().await?,
        MprisCommand::Previous => {
            player_proxy(connection, bus_name).await?.previous().await?
        }
        MprisCommand::Seek(offset) => {
            player_proxy(connection, bus_name).await?.seek(*offset).await?
        }
        MprisCommand::SetPosition { track_id, position_us } => {
            let track_path = ObjectPath::try_from(track_id.as_str())
                .map_err(|e| Error::InvalidArgument(format!("invalid track id {track_id}: {e}")))?;
            player_proxy(connection, bus_name)
                .await?
                .set_position(&track_path, *position_us)
                .await?;
        }
        MprisCommand::SetVolume(volume) => {
            player_proxy(connection, bus_name)
                .await?
                .set_volume(*volume)
                .await?
        }
        MprisCommand::SetLoopStatus(loop_status) => {
            player_proxy(connection, bus_name)
                .await?
                .set_loop_status(loop_status.as_str().to_string())
                .await?
        }
        MprisCommand::SetShuffle(shuffle) => {
            player_proxy(connection, bus_name)
                .await?
                .set_shuffle(*shuffle)
                .await?
        }
        MprisCommand::SetRate(rate) => {
            player_proxy(connection, bus_name)
                .await?
                .set_rate(*rate)
                .await?
        }
        MprisCommand::OpenUri(uri) => {
            player_proxy(connection, bus_name).await?.open_uri(uri).await?
        }
    }
    Ok(())
}

async fn root_proxy<'a>(
    connection: &'a zbus::Connection,
    bus_name: &str,
) -> Result<MprisRootProxy<'a>> {
    Ok(MprisRootProxy::builder(connection)
        .destination(bus_name.to_string())?
        .path(MPRIS_OBJECT_PATH)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?)
}

async fn player_proxy<'a>(
    connection: &'a zbus::Connection,
    bus_name: &str,
) -> Result<MprisPlayerProxy<'a>> {
    Ok(MprisPlayerProxy::builder(connection)
        .destination(bus_name.to_string())?
        .path(MPRIS_OBJECT_PATH)?
        .cache_properties(CacheProperties::No)
        .build()
        .await?)
}

async fn properties_proxy<'a>(
    connection: &'a zbus::Connection,
    bus_name: &str,
) -> Result<zbus::Proxy<'a>> {
    Ok(zbus::proxy::Builder::<zbus::Proxy<'_>>::new(connection)
        .destination(bus_name.to_string())?
        .path(MPRIS_OBJECT_PATH)?
        .interface(MPRIS_PROPERTIES_INTERFACE.to_string())?
        .cache_properties(CacheProperties::No)
        .build()
        .await?)
}

async fn fetch_properties(
    connection: &zbus::Connection,
    bus_name: &str,
    interface: &str,
) -> Result<HashMap<String, OwnedValue>> {
    let proxy = properties_proxy(connection, bus_name).await?;
    let interface = InterfaceName::try_from(interface.to_string())
        .map_err(|e| Error::InvalidName(e.to_string()))?;
    Ok(proxy
        .call("GetAll", &DynamicTuple((interface,)))
        .await?)
}

async fn list_mpris_names(connection: &zbus::Connection) -> Result<Vec<String>> {
    let dbus = zbus::fdo::DBusProxy::new(connection).await?;
    let names = dbus.list_names().await?;
    let mut players: Vec<String> = names
        .into_iter()
        .map(|name| name.to_string())
        .filter(|name| is_mpris_player_name(name))
        .collect();
    players.sort();
    Ok(players)
}

async fn fetch_name_owner(connection: &zbus::Connection, bus_name: &str) -> Option<String> {
    let dbus = zbus::fdo::DBusProxy::new(connection).await.ok()?;
    let name = BusName::try_from(bus_name.to_string()).ok()?;
    dbus.get_name_owner(name).await.ok().map(|owner| owner.to_string())
}

/// Helper exposing the legacy kani-shell transport conversion.
pub fn shell_command_to_control(command: &ShellMprisCommand) -> Option<MprisCommand> {
    match command {
        ShellMprisCommand::Play => Some(MprisCommand::Play),
        ShellMprisCommand::Pause => Some(MprisCommand::Pause),
        ShellMprisCommand::PlayPause => Some(MprisCommand::PlayPause),
        ShellMprisCommand::Next => Some(MprisCommand::Next),
        ShellMprisCommand::Previous => Some(MprisCommand::Previous),
        ShellMprisCommand::Stop => Some(MprisCommand::Stop),
        ShellMprisCommand::Seek(offset) => Some(MprisCommand::Seek(*offset)),
        ShellMprisCommand::SetPosition { track_id, position_us } => {
            Some(MprisCommand::SetPosition {
                track_id: track_id.clone(),
                position_us: *position_us,
            })
        }
        ShellMprisCommand::SetVolume(volume) => Some(MprisCommand::SetVolume(*volume)),
        ShellMprisCommand::SetLoopStatus(loop_status) => {
            Some(MprisCommand::SetLoopStatus(*loop_status))
        }
        ShellMprisCommand::SetShuffle(shuffle) => Some(MprisCommand::SetShuffle(*shuffle)),
        ShellMprisCommand::SetRate(rate) => Some(MprisCommand::SetRate(*rate)),
        ShellMprisCommand::OpenUri(uri) => Some(MprisCommand::OpenUri(uri.clone())),
        ShellMprisCommand::Raise => Some(MprisCommand::Raise),
        ShellMprisCommand::Quit => Some(MprisCommand::Quit),
    }
}

/// Convenience helper making sure `kani-shell`'s transport trait still lines
/// up with the model types used by this adapter.
pub fn dispatch_shell_command<T: MprisTransport>(
    transport: &mut T,
    bus_name: &str,
    command: &ShellMprisCommand,
) -> std::result::Result<(), String> {
    transport.execute(bus_name, command)
}

/// Re-export of playback/loop statuses for callers that only depend on this
/// crate.
pub use kani_shell::services::mpris::{LoopStatus as MprisLoopStatus, PlaybackStatus};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    fn v_str(s: &str) -> VariantValue {
        VariantValue::String(s.into())
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        zbus::block_on(future)
    }

    struct RecordingTransport {
        calls: Arc<StdMutex<Vec<(String, MprisCommand)>>>,
    }

    impl MprisCommandTransport for RecordingTransport {
        fn execute(
            &self,
            bus_name: &str,
            command: &MprisCommand,
        ) -> impl Future<Output = Result<()>> + Send {
            let calls = self.calls.clone();
            let bus_name = bus_name.to_string();
            let command = command.clone();
            async move {
                calls.lock().unwrap().push((bus_name, command));
                Ok(())
            }
        }
    }

    #[test]
    fn registry_tracks_names_properties_metadata_and_seeked() {
        let mut registry = MprisRegistry::new();
        let events = registry.apply_name_owner_changed(
            "org.mpris.MediaPlayer2.vlc",
            None,
            Some(":1.42"),
        );
        assert_eq!(
            events,
            vec![MprisEvent::PlayerAppeared {
                bus_name: "org.mpris.MediaPlayer2.vlc".into()
            }]
        );
        assert_eq!(
            registry.bus_name_for_owner(":1.42"),
            Some("org.mpris.MediaPlayer2.vlc")
        );
        assert!(registry
            .apply_name_owner_changed("org.example.Other", None, Some(":1.9"))
            .is_empty());

        let mut root = BTreeMap::new();
        root.insert("Identity".into(), v_str("VLC"));
        root.insert("CanRaise".into(), VariantValue::Bool(true));
        registry.apply_properties("org.mpris.MediaPlayer2.vlc", MPRIS_ROOT_INTERFACE, &root, 0);

        let mut player = BTreeMap::new();
        player.insert("PlaybackStatus".into(), v_str("Playing"));
        player.insert("LoopStatus".into(), v_str("Playlist"));
        player.insert("Shuffle".into(), VariantValue::Bool(true));
        player.insert("Rate".into(), VariantValue::Double(1.0));
        player.insert("Volume".into(), VariantValue::Double(0.75));
        player.insert("CanSeek".into(), VariantValue::Bool(true));
        registry.apply_properties(
            "org.mpris.MediaPlayer2.vlc",
            MPRIS_PLAYER_INTERFACE,
            &player,
            100,
        );

        let mut metadata = BTreeMap::new();
        metadata.insert("mpris:trackid".into(), v_str("/track/1"));
        metadata.insert("xesam:title".into(), v_str("Song"));
        metadata.insert(
            "xesam:artist".into(),
            VariantValue::StringList(vec!["A".into(), "B".into()]),
        );
        metadata.insert("xesam:album".into(), v_str("Album"));
        metadata.insert(
            "xesam:albumArtist".into(),
            VariantValue::StringList(vec!["Album Artist".into()]),
        );
        metadata.insert("mpris:length".into(), VariantValue::Int(180_000_000));
        metadata.insert("mpris:artUrl".into(), v_str("file:///art.png"));
        let events = registry.apply_metadata("org.mpris.MediaPlayer2.vlc", &metadata);
        assert_eq!(
            events,
            vec![MprisEvent::PlayerUpdated {
                bus_name: "org.mpris.MediaPlayer2.vlc".into(),
                changed: vec!["metadata".into()]
            }]
        );
        let model = registry.player("org.mpris.MediaPlayer2.vlc").unwrap();
        assert_eq!(model.identity, "VLC");
        assert!(model.ready);
        assert_eq!(model.playback_status, PlaybackStatus::Playing);
        assert_eq!(model.loop_status, LoopStatus::Playlist);
        assert!(model.shuffle);
        assert_eq!(model.volume, 0.75);
        assert!(model.can_seek);
        assert_eq!(model.metadata.title.as_deref(), Some("Song"));
        assert_eq!(model.metadata.artist_line(), "A, B");
        assert_eq!(
            registry.album_artists("org.mpris.MediaPlayer2.vlc"),
            vec!["Album Artist".to_string()]
        );
        assert_eq!(
            registry
                .metadata_ext("org.mpris.MediaPlayer2.vlc")
                .unwrap()
                .album_artist_line(),
            "Album Artist"
        );
        assert_eq!(model.metadata.length_ms(), Some(180_000));
        assert_eq!(model.position_at(100), 0);
        assert_eq!(model.position_at(600), 500_000);

        registry.apply_seeked("org.mpris.MediaPlayer2.vlc", 2_000_000, 1000);
        assert_eq!(
            registry
                .player("org.mpris.MediaPlayer2.vlc")
                .unwrap()
                .position_at(1000),
            2_000_000
        );

        let removed = registry.apply_name_owner_changed(
            "org.mpris.MediaPlayer2.vlc",
            Some(":1.42"),
            None,
        );
        assert_eq!(
            removed,
            vec![MprisEvent::PlayerDisappeared {
                bus_name: "org.mpris.MediaPlayer2.vlc".into()
            }]
        );
        assert!(registry.is_empty());
    }

    #[test]
    fn metadata_from_raw_zvariant_dict_maps_all_fields() {
        let mut map = HashMap::new();
        map.insert(
            "mpris:trackid".to_string(),
            OwnedValue::from(ObjectPath::try_from("/track/9").unwrap()),
        );
        map.insert(
            "xesam:title".to_string(),
            OwnedValue::from(zbus::zvariant::Str::from("Raw Title")),
        );
        map.insert(
            "xesam:artist".to_string(),
            OwnedValue::try_from(
                zbus::zvariant::Value::from(vec!["A".to_string(), "B".to_string()]),
            )
            .unwrap(),
        );
        map.insert(
            "xesam:albumArtist".to_string(),
            OwnedValue::from(zbus::zvariant::Str::from("Raw Album Artist")),
        );
        map.insert(
            "mpris:length".to_string(),
            OwnedValue::from(240_000_000_i64),
        );
        let value = OwnedValue::try_from(zbus::zvariant::Value::from(map)).unwrap();
        let metadata = metadata_from_owned_value(&value);
        let mut registry = MprisRegistry::new();
        registry.apply_metadata("org.mpris.MediaPlayer2.test", &metadata);
        let model = registry.player("org.mpris.MediaPlayer2.test").unwrap();
        assert_eq!(model.metadata.track_id.as_deref(), Some("/track/9"));
        assert_eq!(model.metadata.title.as_deref(), Some("Raw Title"));
        assert_eq!(model.metadata.artists, vec!["A", "B"]);
        assert_eq!(
            registry.album_artists("org.mpris.MediaPlayer2.test"),
            vec!["Raw Album Artist".to_string()]
        );
        assert_eq!(model.metadata.length_ms(), Some(240_000));
    }

    #[test]
    fn commands_dispatch_through_mock_transport() {
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let service = MprisService::with_transport(RecordingTransport {
            calls: calls.clone(),
        });
        service.apply_name_owner_changed(
            "org.mpris.MediaPlayer2.mpd",
            None,
            Some(":1.7"),
        );
        for command in [
            MprisCommand::Play,
            MprisCommand::Pause,
            MprisCommand::Stop,
            MprisCommand::Next,
            MprisCommand::Previous,
            MprisCommand::Seek(1_000_000),
            MprisCommand::OpenUri("file:///a.flac".into()),
            MprisCommand::Raise,
            MprisCommand::Quit,
        ] {
            block_on(service.execute("org.mpris.MediaPlayer2.mpd", &command)).unwrap();
        }
        assert!(block_on(service.execute("org.mpris.MediaPlayer2.missing", &MprisCommand::Play)).is_err());
        assert_eq!(calls.lock().unwrap().len(), 9);
        assert_eq!(calls.lock().unwrap()[0].1, MprisCommand::Play);
        assert_eq!(calls.lock().unwrap()[8].1, MprisCommand::Quit);
    }

    #[test]
    fn player_name_filter_and_command_conversion() {
        assert!(is_mpris_player_name("org.mpris.MediaPlayer2.spotify"));
        assert!(!is_mpris_player_name("org.mpris.MediaPlayer2"));
        assert!(!is_mpris_player_name("org.mpris.MediaPlayer2."));
        assert!(!is_mpris_player_name("org.example.spotify"));
        let command = MprisCommand::SetPosition {
            track_id: "/track/1".into(),
            position_us: 42,
        };
        assert_eq!(
            command.to_shell_command(),
            Some(ShellMprisCommand::SetPosition {
                track_id: "/track/1".into(),
                position_us: 42
            })
        );
        assert_eq!(MprisCommand::Raise.to_shell_command(), None);
        assert_eq!(
            shell_command_to_control(&ShellMprisCommand::PlayPause),
            Some(MprisCommand::PlayPause)
        );
    }
}

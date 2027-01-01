//! Real PipeWire/WirePlumber client without linking libpipewire.
//!
//! State is read by running `pw-dump` and parsed with the dependency-free JSON
//! parser in [`crate::json`]. Mutations go through `wpctl`. Both the command
//! runner and the `pw-dump` output are injectable so the parser/model can be
//! tested without a running audio server.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::json::{self, JsonValue};
use crate::services::pipewire::{AudioNode, NodeClass, DEFAULT_MAX_VOLUME};

/// Maximum time a single `pw-dump`/`wpctl` invocation may take.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
/// Default polling interval for [`PipeWirePoller`].
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// One PipeWire node (audio sink/source, stream, video, midi, ...).
#[derive(Debug, Clone, PartialEq)]
pub struct PipeWireNode {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub nick: String,
    pub media_class: String,
    pub class: NodeClass,
    pub state: String,
    pub volume: f32,
    pub volumes: Vec<f32>,
    pub muted: bool,
    pub channels: u8,
    pub device_id: Option<u32>,
    pub is_stream: bool,
    pub is_sink: bool,
    pub is_source: bool,
    pub properties: BTreeMap<String, String>,
}

impl PipeWireNode {
    pub fn new(id: u32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            description: String::new(),
            nick: String::new(),
            media_class: String::new(),
            class: NodeClass::Unknown,
            state: String::new(),
            volume: 1.0,
            volumes: Vec::new(),
            muted: false,
            channels: 0,
            device_id: None,
            is_stream: false,
            is_sink: false,
            is_source: false,
            properties: BTreeMap::new(),
        }
    }

    pub fn is_audio(&self) -> bool {
        self.class != NodeClass::Unknown || self.media_class.starts_with("Audio/")
    }

    pub fn volume_percent(&self) -> f32 {
        self.volume * 100.0
    }

    pub fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    pub fn to_audio_node(&self) -> AudioNode {
        let mut node = AudioNode::new(self.id, self.name.clone(), self.class);
        node.description = if self.description.is_empty() {
            self.nick.clone()
        } else {
            self.description.clone()
        };
        node.volume = self.volume;
        node.muted = self.muted;
        node.channels = self.channels.max(1);
        node
    }
}

/// One PipeWire device (ALSA card, USB interface, ...).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PipeWireDevice {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub alias: String,
    pub api: String,
    pub properties: BTreeMap<String, String>,
}

/// One PipeWire link between two nodes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PipeWireLink {
    pub id: u32,
    pub source_node_id: Option<u32>,
    pub target_node_id: Option<u32>,
    pub state: i32,
    pub group: Option<String>,
    pub properties: BTreeMap<String, String>,
}

impl PipeWireLink {
    /// PipeWire's link state name mapped to the QML `PwLinkState` enum value.
    pub fn state_enum(&self) -> i32 {
        self.state
    }
}

/// Complete graph snapshot produced by `pw-dump`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PipeWireSnapshot {
    pub nodes: Vec<PipeWireNode>,
    pub devices: Vec<PipeWireDevice>,
    pub links: Vec<PipeWireLink>,
    pub default_sink: Option<u32>,
    pub default_source: Option<u32>,
    pub preferred_sink: Option<u32>,
    pub preferred_source: Option<u32>,
    pub defaults_available: bool,
}

impl PipeWireSnapshot {
    pub fn node(&self, id: u32) -> Option<&PipeWireNode> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn default_sink_node(&self) -> Option<&PipeWireNode> {
        self.default_sink.and_then(|id| self.node(id))
    }

    pub fn default_source_node(&self) -> Option<&PipeWireNode> {
        self.default_source.and_then(|id| self.node(id))
    }

    pub fn audio_nodes(&self) -> impl Iterator<Item = &PipeWireNode> {
        self.nodes.iter().filter(|node| node.is_audio())
    }
}

/// Events produced by refreshing or mutating a [`PipeWireClient`].
#[derive(Debug, Clone, PartialEq)]
pub enum PipeWireEvent {
    NodeAdded(u32),
    NodeRemoved(u32),
    NodeUpdated(u32),
    DeviceAdded(u32),
    DeviceRemoved(u32),
    DeviceUpdated(u32),
    LinkAdded(u32),
    LinkRemoved(u32),
    LinkUpdated(u32),
    DefaultSinkChanged(Option<u32>),
    DefaultSourceChanged(Option<u32>),
    Error(String),
}

/// Injectable subprocess runner.
pub trait CommandRunner: Send {
    fn run(&mut self, program: &str, args: &[String]) -> Result<String, String>;
}

/// Runner executing real processes with a hard timeout and bounded output.
#[derive(Debug, Clone, Default)]
pub struct SystemCommandRunner {
    pub timeout: Option<Duration>,
}

impl SystemCommandRunner {
    pub fn new() -> Self {
        Self {
            timeout: Some(COMMAND_TIMEOUT),
        }
    }

    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            timeout: Some(timeout),
        }
    }
}

/// Runs a command with injected output, recording every invocation.
#[derive(Debug, Default)]
pub struct RecordingCommandRunner {
    pub responses: std::collections::VecDeque<Result<String, String>>,
    pub calls: Vec<(String, Vec<String>)>,
    /// When set, this response is returned after the queue is exhausted.
    pub fallback: Option<Result<String, String>>,
}

impl RecordingCommandRunner {
    pub fn new(responses: impl IntoIterator<Item = Result<String, String>>) -> Self {
        Self {
            responses: responses.into_iter().collect(),
            calls: Vec::new(),
            fallback: None,
        }
    }

    pub fn push(&mut self, response: Result<String, String>) {
        self.responses.push_back(response);
    }
}

impl CommandRunner for RecordingCommandRunner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<String, String> {
        self.calls.push((program.to_string(), args.to_vec()));
        if let Some(response) = self.responses.pop_front() {
            return response;
        }
        match &self.fallback {
            Some(response) => response.clone(),
            None => Err(format!("no scripted response for {program}")),
        }
    }
}

impl CommandRunner for SystemCommandRunner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<String, String> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("failed to spawn {program}: {err}"))?;
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let stdout_reader = stdout_pipe.map(|mut pipe| {
            thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.by_ref().take(16 * 1024 * 1024).read_to_end(&mut buf);
                String::from_utf8_lossy(&buf).into_owned()
            })
        });
        let stderr_reader = stderr_pipe.map(|mut pipe| {
            thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.by_ref().take(1024 * 1024).read_to_end(&mut buf);
                String::from_utf8_lossy(&buf).into_owned()
            })
        });
        let timeout = self.timeout.unwrap_or(COMMAND_TIMEOUT);
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        if let Some(reader) = stdout_reader {
                            let _ = reader.join();
                        }
                        if let Some(reader) = stderr_reader {
                            let _ = reader.join();
                        }
                        return Err(format!("{program} timed out after {timeout:?}"));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(reader) = stdout_reader {
                        let _ = reader.join();
                    }
                    if let Some(reader) = stderr_reader {
                        let _ = reader.join();
                    }
                    return Err(format!("failed to poll {program}: {err}"));
                }
            }
        };
        let stdout = stdout_reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        let stderr = stderr_reader
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        if status.success() {
            Ok(stdout)
        } else {
            Err(format!(
                "{program} exited with status {}: {}",
                status.code().unwrap_or(-1),
                stderr.trim()
            ))
        }
    }
}

/// PipeWire graph model backed by `pw-dump`/`wpctl` or a fake runner.
pub struct PipeWireClient<R: CommandRunner = SystemCommandRunner> {
    runner: R,
    snapshot: PipeWireSnapshot,
    events: Vec<PipeWireEvent>,
    max_volume: f32,
    last_error: Option<String>,
}

impl PipeWireClient<SystemCommandRunner> {
    pub fn system() -> Self {
        Self::new(SystemCommandRunner::new())
    }
}

impl<R: CommandRunner> PipeWireClient<R> {
    pub fn new(runner: R) -> Self {
        Self {
            runner,
            snapshot: PipeWireSnapshot::default(),
            events: Vec::new(),
            max_volume: DEFAULT_MAX_VOLUME,
            last_error: None,
        }
    }

    pub fn with_max_volume(mut self, max_volume: f32) -> Self {
        self.max_volume = if max_volume.is_finite() {
            max_volume.max(0.0)
        } else {
            DEFAULT_MAX_VOLUME
        };
        self
    }

    pub fn runner(&self) -> &R {
        &self.runner
    }

    pub fn runner_mut(&mut self) -> &mut R {
        &mut self.runner
    }

    pub fn snapshot(&self) -> &PipeWireSnapshot {
        &self.snapshot
    }

    pub fn nodes(&self) -> &[PipeWireNode] {
        &self.snapshot.nodes
    }

    pub fn node(&self, id: u32) -> Option<&PipeWireNode> {
        self.snapshot.node(id)
    }

    pub fn devices(&self) -> &[PipeWireDevice] {
        &self.snapshot.devices
    }

    pub fn links(&self) -> &[PipeWireLink] {
        &self.snapshot.links
    }

    pub fn default_sink(&self) -> Option<&PipeWireNode> {
        self.snapshot.default_sink_node()
    }

    pub fn default_source(&self) -> Option<&PipeWireNode> {
        self.snapshot.default_source_node()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn drain_events(&mut self) -> Vec<PipeWireEvent> {
        std::mem::take(&mut self.events)
    }

    /// Applies a pre-fetched `pw-dump` document (or runs `pw-dump` when
    /// `None`) and emits diff events.
    pub fn refresh_from_dump(&mut self, dump: Option<&str>) -> Result<Vec<PipeWireEvent>, String> {
        let output = match dump {
            Some(text) => text.to_string(),
            None => {
                let result = self.runner.run("pw-dump", &[]);
                match result {
                    Ok(output) => output,
                    Err(err) => {
                        // Graceful fallback: allow injected/cached dump? If no
                        // server is available report the error without
                        // panicking and clear availability state.
                        self.last_error = Some(err.clone());
                        self.events.push(PipeWireEvent::Error(err.clone()));
                        return Err(err);
                    }
                }
            }
        };
        let new_snapshot = parse_pw_dump(&output)?;
        let events = diff_snapshots(&self.snapshot, &new_snapshot);
        self.snapshot = new_snapshot;
        self.last_error = None;
        self.events.extend(events.iter().cloned());
        Ok(events)
    }

    /// Runs `pw-dump` and refreshes the local model.
    pub fn refresh(&mut self) -> Result<Vec<PipeWireEvent>, String> {
        self.refresh_from_dump(None)
    }

    fn run_wpctl(&mut self, args: &[String]) -> Result<(), String> {
        self.runner
            .run("wpctl", args)
            .map(|_| ())
            .map_err(|err| {
                self.last_error = Some(err.clone());
                self.events.push(PipeWireEvent::Error(err.clone()));
                err
            })
    }

    fn clamp(&self, volume: f32) -> Result<f32, String> {
        if !volume.is_finite() {
            return Err("invalid volume".into());
        }
        Ok(volume.clamp(0.0, self.max_volume))
    }

    fn find_node(&self, id: u32) -> Result<usize, String> {
        self.snapshot
            .nodes
            .iter()
            .position(|node| node.id == id)
            .ok_or_else(|| format!("unknown PipeWire node {id}"))
    }

    /// Sets a node's scalar volume through `wpctl set-volume`.
    pub fn set_volume(&mut self, node_id: u32, volume: f32) -> Result<f32, String> {
        let clamped = self.clamp(volume)?;
        let index = self.find_node(node_id)?;
        let args = vec![
            "set-volume".to_string(),
            node_id.to_string(),
            format!("{clamped:.6}"),
        ];
        self.run_wpctl(&args)?;
        if let Some(node) = self.snapshot.nodes.get_mut(index) {
            let old = if node.volumes.is_empty() {
                vec![node.volume]
            } else {
                node.volumes.clone()
            };
            let ratio = if node.volume > 0.001 {
                clamped / node.volume
            } else {
                1.0
            };
            node.volumes = old
                .iter()
                .map(|v| (v * ratio).clamp(0.0, self.max_volume))
                .collect();
            if node.volumes.len() == 1 {
                node.volume = node.volumes[0];
            } else if !node.volumes.is_empty() {
                node.volume = node.volumes.iter().sum::<f32>() / node.volumes.len() as f32;
            } else {
                node.volume = clamped;
            }
            node.volume = clamped;
        }
        self.events.push(PipeWireEvent::NodeUpdated(node_id));
        Ok(clamped)
    }

    /// Sets a node's per-channel volumes (falls back to their average).
    pub fn set_volumes(&mut self, node_id: u32, volumes: &[f32]) -> Result<Vec<f32>, String> {
        if volumes.is_empty() || volumes.iter().any(|v| !v.is_finite()) {
            return Err("invalid volumes".into());
        }
        let clamped: Vec<f32> = volumes
            .iter()
            .map(|v| v.clamp(0.0, self.max_volume))
            .collect();
        let average = clamped.iter().sum::<f32>() / clamped.len() as f32;
        let index = self.find_node(node_id)?;
        let args = vec![
            "set-volume".to_string(),
            node_id.to_string(),
            format!("{average:.6}"),
        ];
        self.run_wpctl(&args)?;
        if let Some(node) = self.snapshot.nodes.get_mut(index) {
            if node.volumes.len() == clamped.len() && clamped.len() > 1 {
                node.volumes = clamped.clone();
            } else {
                node.volumes = clamped.clone();
            }
            node.volume = average;
        }
        self.events.push(PipeWireEvent::NodeUpdated(node_id));
        Ok(clamped)
    }

    pub fn set_muted(&mut self, node_id: u32, muted: bool) -> Result<(), String> {
        let index = self.find_node(node_id)?;
        let args = vec![
            "set-mute".to_string(),
            node_id.to_string(),
            if muted { "1" } else { "0" }.to_string(),
        ];
        self.run_wpctl(&args)?;
        if let Some(node) = self.snapshot.nodes.get_mut(index) {
            node.muted = muted;
        }
        self.events.push(PipeWireEvent::NodeUpdated(node_id));
        Ok(())
    }

    pub fn toggle_mute(&mut self, node_id: u32) -> Result<bool, String> {
        let index = self.find_node(node_id)?;
        let muted = self.snapshot.nodes[index].muted;
        self.set_muted(node_id, !muted)?;
        Ok(!muted)
    }

    fn set_default(&mut self, node_id: u32, class: NodeClass) -> Result<(), String> {
        let index = self.find_node(node_id)?;
        let node = &self.snapshot.nodes[index];
        let matches_class = match class {
            NodeClass::Sink => node.class == NodeClass::Sink,
            NodeClass::Source => node.class == NodeClass::Source,
            _ => false,
        };
        if !matches_class {
            return Err(match class {
                NodeClass::Sink => format!("node {node_id} is not a sink"),
                NodeClass::Source => format!("node {node_id} is not a source"),
                _ => format!("node {node_id} is not an audio endpoint"),
            });
        }
        let args = vec!["set-default".to_string(), node_id.to_string()];
        self.run_wpctl(&args)?;
        match class {
            NodeClass::Sink => {
                if self.snapshot.default_sink != Some(node_id) {
                    self.snapshot.default_sink = Some(node_id);
                    self.events
                        .push(PipeWireEvent::DefaultSinkChanged(Some(node_id)));
                }
            }
            NodeClass::Source => {
                if self.snapshot.default_source != Some(node_id) {
                    self.snapshot.default_source = Some(node_id);
                    self.events
                        .push(PipeWireEvent::DefaultSourceChanged(Some(node_id)));
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn set_default_sink(&mut self, node_id: u32) -> Result<(), String> {
        self.set_default(node_id, NodeClass::Sink)
    }

    pub fn set_default_source(&mut self, node_id: u32) -> Result<(), String> {
        self.set_default(node_id, NodeClass::Source)
    }

    /// Updates local snapshot from an externally supplied dump (tests/injection).
    pub fn apply_snapshot(&mut self, snapshot: PipeWireSnapshot) -> Vec<PipeWireEvent> {
        let events = diff_snapshots(&self.snapshot, &snapshot);
        self.snapshot = snapshot;
        self.events.extend(events.iter().cloned());
        events
    }

}

impl<R: CommandRunner + 'static> PipeWireClient<R> {
    /// Consumes the client and starts a background polling thread.
    pub fn spawn_polling(
        self,
        interval: Duration,
        events: Sender<PipeWireEvent>,
    ) -> PipeWirePoller {
        PipeWirePoller::spawn(self, interval, events)
    }
}

fn diff_snapshots(old: &PipeWireSnapshot, new: &PipeWireSnapshot) -> Vec<PipeWireEvent> {
    let mut events = Vec::new();
    let old_nodes: BTreeMap<u32, &PipeWireNode> =
        old.nodes.iter().map(|node| (node.id, node)).collect();
    let new_nodes: BTreeMap<u32, &PipeWireNode> =
        new.nodes.iter().map(|node| (node.id, node)).collect();
    for id in old_nodes.keys() {
        if !new_nodes.contains_key(id) {
            events.push(PipeWireEvent::NodeRemoved(*id));
        }
    }
    for (id, node) in &new_nodes {
        match old_nodes.get(id) {
            None => events.push(PipeWireEvent::NodeAdded(*id)),
            Some(previous) if *previous != *node => {
                events.push(PipeWireEvent::NodeUpdated(*id))
            }
            _ => {}
        }
    }
    let old_devices: BTreeMap<u32, &PipeWireDevice> =
        old.devices.iter().map(|device| (device.id, device)).collect();
    let new_devices: BTreeMap<u32, &PipeWireDevice> =
        new.devices.iter().map(|device| (device.id, device)).collect();
    for id in old_devices.keys() {
        if !new_devices.contains_key(id) {
            events.push(PipeWireEvent::DeviceRemoved(*id));
        }
    }
    for (id, device) in &new_devices {
        match old_devices.get(id) {
            None => events.push(PipeWireEvent::DeviceAdded(*id)),
            Some(previous) if *previous != *device => {
                events.push(PipeWireEvent::DeviceUpdated(*id))
            }
            _ => {}
        }
    }
    let old_links: BTreeMap<u32, &PipeWireLink> =
        old.links.iter().map(|link| (link.id, link)).collect();
    let new_links: BTreeMap<u32, &PipeWireLink> =
        new.links.iter().map(|link| (link.id, link)).collect();
    for id in old_links.keys() {
        if !new_links.contains_key(id) {
            events.push(PipeWireEvent::LinkRemoved(*id));
        }
    }
    for (id, link) in &new_links {
        match old_links.get(id) {
            None => events.push(PipeWireEvent::LinkAdded(*id)),
            Some(previous) if *previous != *link => {
                events.push(PipeWireEvent::LinkUpdated(*id))
            }
            _ => {}
        }
    }
    if old.default_sink != new.default_sink {
        events.push(PipeWireEvent::DefaultSinkChanged(new.default_sink));
    }
    if old.default_source != new.default_source {
        events.push(PipeWireEvent::DefaultSourceChanged(new.default_source));
    }
    events
}

fn media_class_of(props: &BTreeMap<String, String>) -> String {
    props.get("media.class").cloned().unwrap_or_default()
}

fn parse_link_state(value: Option<&JsonValue>, props: &BTreeMap<String, String>) -> i32 {
    if let Some(value) = value {
        if let Some(number) = value.as_i64() {
            return number as i32;
        }
        if let Some(text) = value.as_str() {
            return match text {
                "error" => -2,
                "unlinked" => -1,
                "init" => 0,
                "negotiating" => 1,
                "allocating" => 2,
                "paused" => 3,
                "active" => 4,
                _ => props
                    .get("link.state")
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(0),
            };
        }
    }
    if let Some(text) = props.get("link.state") {
        if let Ok(number) = text.parse::<i32>() {
            return number;
        }
        return match text.as_str() {
            "error" => -2,
            "unlinked" => -1,
            "init" => 0,
            "negotiating" => 1,
            "allocating" => 2,
            "paused" => 3,
            "active" => 4,
            _ => 0,
        };
    }
    0
}

/// Parses a `pw-dump` JSON document into a [`PipeWireSnapshot`].
pub fn parse_pw_dump(input: &str) -> Result<PipeWireSnapshot, String> {
    let value = json::parse(input)?;
    let objects = value
        .as_array()
        .ok_or_else(|| "pw-dump output is not an array".to_string())?;
    let mut snapshot = PipeWireSnapshot::default();
    let mut default_sink_name: Option<String> = None;
    let mut default_source_name: Option<String> = None;
    let mut preferred_sink_name: Option<String> = None;
    let mut preferred_source_name: Option<String> = None;

    for object in objects {
        let Some(obj) = object.as_object() else {
            continue;
        };
        let id = obj.get("id").and_then(JsonValue::as_u64).unwrap_or(0) as u32;
        let kind = obj.get("type").and_then(JsonValue::as_str).unwrap_or("");
        let info = obj.get("info");
        let info_props: BTreeMap<String, String> = info
            .and_then(|info| info.get_object("props"))
            .map(properties_from_object)
            .unwrap_or_default();
        let top_props: BTreeMap<String, String> = obj
            .get("props")
            .and_then(JsonValue::as_object)
            .map(properties_from_object)
            .unwrap_or_default();
        let mut props = info_props;
        for (key, value) in top_props {
            props.entry(key).or_insert(value);
        }
        match kind {
            "PipeWire:Interface:Node" => {
                let name = props
                    .get("node.name")
                    .cloned()
                    .unwrap_or_else(|| format!("node-{id}"));
                let description = props
                    .get("node.description")
                    .or_else(|| props.get("node.nick"))
                    .cloned()
                    .unwrap_or_default();
                let nick = props
                    .get("node.nick")
                    .or_else(|| props.get("node.description"))
                    .cloned()
                    .unwrap_or_default();
                let media_class = media_class_of(&props);
                let class = NodeClass::parse(&media_class);
                let is_stream = media_class.starts_with("Stream/")
                    || props.get("media.type").is_some_and(|v| v == "Audio" && class == NodeClass::Stream);
                let (mut volume, mut volumes, mut muted) = parse_node_audio(info);
                if props.contains_key("channelVolumes") {
                    if let Some(text) = props.get("channelVolumes") {
                        if let Ok(values) = parse_float_list(text) {
                            volumes = values.clone();
                            if !values.is_empty() {
                                volume = values.iter().sum::<f32>() / values.len() as f32;
                            }
                        }
                    }
                }
                if let Some(text) = props.get("channelVolumes").or_else(|| props.get("volume")) {
                    if volume == 1.0 {
                        if let Ok(v) = text.parse::<f32>() {
                            volume = v;
                        }
                    }
                }
                if let Some(mute) = props.get("muted").or_else(|| props.get("mute")) {
                    muted = muted || mute == "true" || mute == "1";
                }
                let channels = props
                    .get("audio.channels")
                    .and_then(|value| value.parse::<u8>().ok())
                    .or_else(|| props.get("audio.channels").and_then(|v| v.parse().ok()))
                    .unwrap_or_else(|| {
                        if volumes.is_empty() {
                            0
                        } else {
                            volumes.len() as u8
                        }
                    });
                if volumes.is_empty() && channels > 0 {
                    volumes = vec![volume; channels as usize];
                }
                let device_id = props
                    .get("device.id")
                    .and_then(|value| value.parse::<u32>().ok());
                let state = info
                    .and_then(|info| info.get_str("state"))
                    .unwrap_or("")
                    .to_string();
                snapshot.nodes.push(PipeWireNode {
                    id,
                    name,
                    description,
                    nick,
                    media_class: media_class.clone(),
                    class,
                    state,
                    volume,
                    volumes,
                    muted,
                    channels,
                    device_id,
                    is_stream,
                    is_sink: class == NodeClass::Sink,
                    is_source: class == NodeClass::Source,
                    properties: props,
                });
            }
            "PipeWire:Interface:Device" => {
                let name = props
                    .get("device.name")
                    .or_else(|| props.get("api.alsa.path"))
                    .cloned()
                    .unwrap_or_else(|| format!("device-{id}"));
                let description = props
                    .get("device.description")
                    .or_else(|| props.get("device.alias"))
                    .cloned()
                    .unwrap_or_default();
                let alias = props.get("device.alias").cloned().unwrap_or_default();
                let api = props.get("device.api").cloned().unwrap_or_default();
                snapshot.devices.push(PipeWireDevice {
                    id,
                    name,
                    description,
                    alias,
                    api,
                    properties: props,
                });
            }
            "PipeWire:Interface:Link" => {
                let source = info
                    .and_then(|info| info.get_u64("output-node-id"))
                    .or_else(|| {
                        props
                            .get("link.output.node")
                            .and_then(|value| value.parse::<u64>().ok())
                    })
                    .map(|value| value as u32);
                let target = info
                    .and_then(|info| info.get_u64("input-node-id"))
                    .or_else(|| {
                        props
                            .get("link.input.node")
                            .and_then(|value| value.parse::<u64>().ok())
                    })
                    .map(|value| value as u32);
                let state = parse_link_state(info.and_then(|info| info.get("state")), &props);
                let group = props
                    .get("node.group")
                    .or_else(|| props.get("link.group"))
                    .cloned();
                snapshot.links.push(PipeWireLink {
                    id,
                    source_node_id: source,
                    target_node_id: target,
                    state,
                    group,
                    properties: props,
                });
            }
            "PipeWire:Interface:Metadata" => {
                let metadata_name = obj
                    .get("props")
                    .and_then(|p| p.get_str("metadata.name"))
                    .or_else(|| props.get("metadata.name").map(String::as_str))
                    .unwrap_or("");
                if let Some(entries) = obj.get("metadata").and_then(JsonValue::as_array) {
                    for entry in entries {
                        let key = entry.get_str("key").unwrap_or("");
                        let value = entry.get("value");
                        let raw = match value {
                            Some(JsonValue::String(text)) => text.clone(),
                            Some(other) => other.to_json_string(),
                            None => String::new(),
                        };
                        let parsed_name = value
                            .and_then(|value| value.as_str())
                            .and_then(extract_default_name)
                            .or_else(|| extract_default_name(&raw));
                        match key {
                            "default.audio.sink" => {
                                default_sink_name = parsed_name;
                            }
                            "default.audio.source" => {
                                default_source_name = parsed_name;
                            }
                            "default.configured.audio.sink" => {
                                preferred_sink_name = parsed_name;
                            }
                            "default.configured.audio.source" => {
                                preferred_source_name = parsed_name;
                            }
                            _ => {
                                let _ = metadata_name;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let find_by_name = |name: &str| -> Option<u32> {
        snapshot
            .nodes
            .iter()
            .find(|node| node.name == name || node.nick == name || node.description == name)
            .map(|node| node.id)
    };
    snapshot.defaults_available = default_sink_name.is_some()
        || default_source_name.is_some()
        || preferred_sink_name.is_some()
        || preferred_source_name.is_some();
    if let Some(name) = default_sink_name {
        snapshot.default_sink = find_by_name(&name);
    }
    if let Some(name) = default_source_name {
        snapshot.default_source = find_by_name(&name);
    }
    if let Some(name) = preferred_sink_name {
        snapshot.preferred_sink = find_by_name(&name);
    }
    if let Some(name) = preferred_source_name {
        snapshot.preferred_source = find_by_name(&name);
    }
    // Heuristic fallback when no metadata object is present: first audio
    // sink/source in id order.
    if snapshot.default_sink.is_none() {
        snapshot.default_sink = snapshot
            .nodes
            .iter()
            .find(|node| node.class == NodeClass::Sink)
            .map(|node| node.id);
    }
    if snapshot.default_source.is_none() {
        snapshot.default_source = snapshot
            .nodes
            .iter()
            .find(|node| node.class == NodeClass::Source)
            .map(|node| node.id);
    }
    snapshot.nodes.sort_by_key(|node| node.id);
    snapshot.devices.sort_by_key(|device| device.id);
    snapshot.links.sort_by_key(|link| link.id);
    Ok(snapshot)
}

fn properties_from_object(map: &BTreeMap<String, JsonValue>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (key, value) in map {
        let text = match value {
            JsonValue::String(text) => text.clone(),
            JsonValue::Bool(value) => value.to_string(),
            JsonValue::Number(number) => {
                if number.fract() == 0.0 {
                    format!("{}", *number as i64)
                } else {
                    number.to_string()
                }
            }
            JsonValue::Array(values) => {
                let items: Vec<String> = values
                    .iter()
                    .filter_map(|value| match value {
                        JsonValue::String(s) => Some(s.clone()),
                        JsonValue::Number(n) => Some(format!("{n}")),
                        JsonValue::Bool(b) => Some(b.to_string()),
                        _ => None,
                    })
                    .collect();
                format!("[{}]", items.join(","))
            }
            JsonValue::Null => String::new(),
            JsonValue::Object(_) => value.to_json_string(),
        };
        out.insert(key.clone(), text);
    }
    out
}

fn parse_node_audio(
    info: Option<&JsonValue>,
) -> (f32, Vec<f32>, bool) {
    let mut volume = 1.0f32;
    let mut volumes = Vec::new();
    let mut muted = false;
    let Some(info) = info else {
        return (volume, volumes, muted);
    };
    // `info.params.Props` can be an array of objects or an array containing a
    // single params map in various PipeWire versions.
    if let Some(params) = info.get("params") {
        if let Some(props_params) = params.get("Props") {
            let candidates: Vec<&JsonValue> = match props_params {
                JsonValue::Array(values) => values.iter().collect(),
                _ => Vec::new(),
            };
            for candidate in candidates {
                if let Some(raw_volumes) = candidate.get_array("channelVolumes") {
                    let parsed: Vec<f32> = raw_volumes
                        .iter()
                        .filter_map(|v| v.as_f64().map(|v| v as f32))
                        .collect();
                    if !parsed.is_empty() {
                        volumes = parsed;
                        volume = volumes.iter().sum::<f32>() / volumes.len() as f32;
                    }
                }
                if let Some(value) = candidate.get_f64("volume") {
                    if volumes.is_empty() {
                        volume = value as f32;
                    }
                }
                if let Some(value) = candidate.get_bool("mute") {
                    muted = value;
                }
            }
        }
    }
    if let Some(props) = info.get("props") {
        if let Some(raw_volumes) = props.get_array("channelVolumes") {
            let parsed: Vec<f32> = raw_volumes
                .iter()
                .filter_map(|v| v.as_f64().map(|v| v as f32))
                .collect();
            if !parsed.is_empty() && volumes.is_empty() {
                volumes = parsed;
                volume = volumes.iter().sum::<f32>() / volumes.len() as f32;
            }
        }
        if let Some(value) = props.get_f64("volume") {
            if volume == 1.0 {
                volume = value as f32;
            }
        }
        if let Some(value) = props.get_bool("mute") {
            muted |= value;
        }
    }
    (volume, volumes, muted)
}

fn parse_float_list(text: &str) -> Result<Vec<f32>, String> {
    let trimmed = text.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    trimmed
        .split(',')
        .map(|part| {
            part.trim()
                .parse::<f32>()
                .map_err(|_| format!("invalid float '{part}'"))
        })
        .collect()
}

fn extract_default_name(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        if let Ok(value) = json::parse(trimmed) {
            if let Some(name) = value.get_str("name") {
                return Some(name.to_string());
            }
        }
    }
    Some(trimmed.to_string())
}

/// Background polling thread that refreshes a [`PipeWireClient`] periodically
/// and sends events. Dropping stops the thread and joins it.
pub struct PipeWirePoller {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    wake: Option<Sender<()>>,
}

impl PipeWirePoller {
    fn spawn<R: CommandRunner + 'static>(
        mut client: PipeWireClient<R>,
        interval: Duration,
        events: Sender<PipeWireEvent>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let interval = interval.max(Duration::from_millis(10));
        let (wake_tx, wake_rx) = mpsc::channel::<()>();
        let wake_thread = wake_tx.clone();
        let handle = thread::Builder::new()
            .name("kani-pw-poll".into())
            .spawn(move || {
                // Adaptive interval (doubles up to 30s while unchanged);
                // recv_timeout blocks instead of a 5ms sleep spin, and the
                // stop handle wakes us via channel drop in `stop()`.
                let mut current = interval;
                let mut last_snapshot = client.snapshot().clone();
                while !stop_flag.load(Ordering::Relaxed) {
                    match client.refresh() {
                        Ok(new_events) => {
                            for event in new_events {
                                if events.send(event).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(err) => {
                            let _ = events.send(PipeWireEvent::Error(err));
                        }
                    }
                    if client.snapshot() == &last_snapshot {
                        current = (current * 2).min(Duration::from_secs(30));
                    } else {
                        last_snapshot = client.snapshot().clone();
                        current = interval;
                    }
                    match wake_rx.recv_timeout(current) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                let _ = wake_thread;
            })
            .ok();
        let wake_tx_keep = wake_tx;
        Self {
            stop,
            handle,
            wake: Some(wake_tx_keep),
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(tx) = self.wake.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    pub fn is_running(&self) -> bool {
        self.handle.as_ref().is_some_and(|handle| !handle.is_finished())
    }
}

impl Drop for PipeWirePoller {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Commands accepted by a live worker with a command channel.
#[derive(Debug, Clone, PartialEq)]
pub enum PipeWireRequest {
    Refresh,
    SetVolume { node_id: u32, volume: f32 },
    SetVolumes { node_id: u32, volumes: Vec<f32> },
    SetMuted { node_id: u32, muted: bool },
    SetDefaultSink(u32),
    SetDefaultSource(u32),
}

impl<R: CommandRunner> PipeWireClient<R> {
    /// Applies a [`PipeWireRequest`] and returns an event list.
    ///
    /// Kept as a separate impl block so the type parameter does not require
    /// `'static` for non-spawning callers.
    pub fn apply_request(&mut self, request: &PipeWireRequest) -> Result<Vec<PipeWireEvent>, String> {
        match request {
            PipeWireRequest::Refresh => self.refresh(),
            PipeWireRequest::SetVolume { node_id, volume } => {
                self.set_volume(*node_id, *volume)?;
                Ok(self.drain_events())
            }
            PipeWireRequest::SetVolumes { node_id, volumes } => {
                self.set_volumes(*node_id, volumes)?;
                Ok(self.drain_events())
            }
            PipeWireRequest::SetMuted { node_id, muted } => {
                self.set_muted(*node_id, *muted)?;
                Ok(self.drain_events())
            }
            PipeWireRequest::SetDefaultSink(node_id) => {
                self.set_default_sink(*node_id)?;
                Ok(self.drain_events())
            }
            PipeWireRequest::SetDefaultSource(node_id) => {
                self.set_default_source(*node_id)?;
                Ok(self.drain_events())
            }
        }
    }
}

/// Spawns a command-driven worker over a `PipeWireClient` (used by the QML
/// runtime); returns request sender and stop handle.
pub fn spawn_pipewire_worker<R: CommandRunner + 'static>(
    mut client: PipeWireClient<R>,
    interval: Duration,
    events: Sender<PipeWireEvent>,
) -> (Sender<PipeWireRequest>, PipeWirePoller) {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let (tx, rx): (Sender<PipeWireRequest>, Receiver<PipeWireRequest>) = mpsc::channel();
    let interval = interval.max(Duration::from_millis(10));
    let handle = thread::Builder::new()
        .name("kani-pw-worker".into())
        .spawn(move || {
            let mut last_refresh = Instant::now() - interval;
            let mut current = interval;
            let mut last_snapshot = client.snapshot().clone();
            while !stop_flag.load(Ordering::Relaxed) {
                let wait = current.saturating_sub(last_refresh.elapsed());
                match rx.recv_timeout(wait) {
                    Ok(request) => {
                        match client.apply_request(&request) {
                            Ok(list) => {
                                for event in list {
                                    if events.send(event).is_err() {
                                        return;
                                    }
                                }
                            }
                            Err(err) => {
                                let _ = events.send(PipeWireEvent::Error(err));
                            }
                        }
                        current = interval;
                        if client.snapshot() != &last_snapshot {
                            last_snapshot = client.snapshot().clone();
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                if last_refresh.elapsed() >= current {
                    let _ = client.refresh();
                    let mut any = false;
                    for event in client.drain_events() {
                        any = true;
                        if events.send(event).is_err() {
                            return;
                        }
                    }
                    if any || client.snapshot() != &last_snapshot {
                        last_snapshot = client.snapshot().clone();
                        current = interval;
                    } else {
                        current = (current * 2).min(Duration::from_secs(30));
                    }
                    last_refresh = Instant::now();
                }
            }
        })
        .ok();
    (
        tx,
        PipeWirePoller {
            stop,
            handle: if handle.is_some() { handle } else { None },
            wake: None,
        },
    )
}

/// Helper for tests: returns whether a node id set differs from another.
pub fn changed_node_ids(old: &PipeWireSnapshot, new: &PipeWireSnapshot) -> Vec<u32> {
    let old_ids: BTreeSet<u32> = old.nodes.iter().map(|node| node.id).collect();
    let new_ids: BTreeSet<u32> = new.nodes.iter().map(|node| node.id).collect();
    old_ids.symmetric_difference(&new_ids).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
      {"id": 30, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"node.name": "alsa_output.pci", "node.description": "Speakers", "media.class": "Audio/Sink", "audio.channels": 2, "device.id": 40}, "params": {"Props": [{"channelVolumes": [0.5, 0.5], "mute": false}]}}},
      {"id": 31, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"node.name": "alsa_input.pci", "node.description": "Mic", "media.class": "Audio/Source", "audio.channels": 1}, "params": {"Props": [{"channelVolumes": [0.8], "mute": true}]}}},
      {"id": 40, "type": "PipeWire:Interface:Device", "info": {"props": {"device.name": "alsa_card.pci", "device.description": "Built-in Audio", "device.alias": "Card", "device.api": "alsa"}}},
      {"id": 60, "type": "PipeWire:Interface:Link", "info": {"output-node-id": 31, "input-node-id": 30, "state": "active"}},
      {"id": 70, "type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"}, "metadata": [{"key": "default.audio.sink", "value": "{\"name\":\"alsa_output.pci\"}"}, {"key": "default.audio.source", "value": "{\"name\":\"alsa_input.pci\"}"}]}
    ]"#;

    #[test]
    fn parses_pw_dump_nodes_devices_links_and_defaults() {
        let snapshot = parse_pw_dump(SAMPLE).unwrap();
        assert_eq!(snapshot.nodes.len(), 2);
        assert_eq!(snapshot.devices.len(), 1);
        assert_eq!(snapshot.links.len(), 1);
        let sink = snapshot.node(30).unwrap();
        assert_eq!(sink.class, NodeClass::Sink);
        assert_eq!(sink.description, "Speakers");
        assert_eq!(sink.channels, 2);
        assert!((sink.volume - 0.5).abs() < 1e-6);
        assert_eq!(sink.device_id, Some(40));
        let source = snapshot.node(31).unwrap();
        assert_eq!(source.class, NodeClass::Source);
        assert!(source.muted);
        assert_eq!(snapshot.default_sink, Some(30));
        assert_eq!(snapshot.default_source, Some(31));
        assert_eq!(snapshot.links[0].source_node_id, Some(31));
        assert_eq!(snapshot.links[0].target_node_id, Some(30));
        assert_eq!(snapshot.links[0].state, 4);
        assert_eq!(snapshot.devices[0].description, "Built-in Audio");
    }

    #[test]
    fn refresh_diffs_and_mutations_invoke_wpctl() {
        let runner = RecordingCommandRunner::new([
            Ok(SAMPLE.to_string()),
            Err("no second dump".to_string()),
        ]);
        let mut client = PipeWireClient::new(runner);
        client.runner_mut().fallback = Some(Ok(String::new()));
        let events = client.refresh().unwrap();
        assert_eq!(events.len(), 6); // 2 nodes, 1 device, 1 link, 2 defaults
        assert_eq!(client.runner().calls[0].0, "pw-dump");
        assert!(client.refresh().is_err(), "no more scripted responses is error path");
        client.drain_events();

        assert_eq!(client.set_volume(30, 0.75).unwrap(), 0.75);
        assert_eq!(client.node(30).unwrap().volume, 0.75);
        assert_eq!(
            client.runner().calls.last().unwrap(),
            &(
                "wpctl".to_string(),
                vec!["set-volume".to_string(), "30".to_string(), "0.750000".to_string()]
            )
        );
        assert_eq!(client.set_volume(30, 9.0).unwrap(), DEFAULT_MAX_VOLUME);
        client.set_muted(30, true).unwrap();
        assert!(client.node(30).unwrap().muted);
        client.set_default_sink(30).unwrap();
        assert!(client.set_default_sink(31).is_err());
        assert!(client.set_volume(999, 0.5).is_err());
    }

    #[test]
    fn missing_pw_dump_is_reported_gracefully() {
        let runner = RecordingCommandRunner::new([Err("pw-dump: not found".to_string())]);
        let mut client = PipeWireClient::new(runner);
        let err = client.refresh().unwrap_err();
        assert!(err.contains("not found"));
        assert_eq!(client.last_error(), Some(err.as_str()));
        assert!(client.drain_events().iter().any(|e| matches!(e, PipeWireEvent::Error(_))));
    }

    #[test]
    fn request_dispatch_works_for_injected_worker() {
        let runner = RecordingCommandRunner::new([
            Ok(SAMPLE.to_string()),
            Ok(String::new()),
        ]);
        let mut client = PipeWireClient::new(runner);
        let _ = client.refresh().unwrap();
        client.drain_events();
        let events = client
            .apply_request(&PipeWireRequest::SetMuted { node_id: 30, muted: true })
            .unwrap();
        assert!(events.contains(&PipeWireEvent::NodeUpdated(30)));
        assert!(client.node(30).unwrap().muted);
    }
}

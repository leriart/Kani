//! PipeWire/WirePlumber audio node and volume model.
//!
//! No PipeWire library is linked: this is the pure model plus an injectable
//! command transport. A future adapter implements [`PipeWireBackend`] using
//! the PipeWire client API or `wpctl`/`pactl` through `Process`.

use std::collections::BTreeMap;

pub const DEFAULT_MAX_VOLUME: f32 = 1.5;

/// Audio node classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeClass {
    Sink,
    Source,
    Stream,
    #[default]
    Unknown,
}

impl NodeClass {
    pub fn parse(media_class: &str) -> Self {
        match media_class {
            "Audio/Sink" | "Audio/Duplex" => NodeClass::Sink,
            "Audio/Source" | "Audio/Source/Virtual" => NodeClass::Source,
            c if c.starts_with("Stream/") => NodeClass::Stream,
            _ => NodeClass::Unknown,
        }
    }
}

/// One audio node.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioNode {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub media_class: NodeClass,
    /// Linear volume scalar (1.0 = 100%).
    pub volume: f32,
    pub muted: bool,
    pub channels: u8,
    pub is_default: bool,
}

impl AudioNode {
    pub fn new(id: u32, name: impl Into<String>, media_class: NodeClass) -> Self {
        Self {
            id,
            name: name.into(),
            description: String::new(),
            media_class,
            volume: 1.0,
            muted: false,
            channels: 2,
            is_default: false,
        }
    }

    pub fn volume_percent(&self) -> f32 {
        self.volume * 100.0
    }

    pub fn effective_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }
}

/// Commands a real PipeWire adapter would apply.
#[derive(Debug, Clone, PartialEq)]
pub enum PipeWireCommand {
    SetVolume { node_id: u32, volume: f32 },
    SetMuted { node_id: u32, muted: bool },
    SetDefault { node_id: u32, class: NodeClass },
}

/// Injectable backend contract for the future PipeWire adapter.
pub trait PipeWireBackend {
    fn apply(&mut self, command: &PipeWireCommand) -> Result<(), String>;
}

/// No-op backend that rejects commands (used when no audio server is wired).
#[derive(Debug, Default)]
pub struct OfflinePipeWireBackend;

impl PipeWireBackend for OfflinePipeWireBackend {
    fn apply(&mut self, _command: &PipeWireCommand) -> Result<(), String> {
        Err("PipeWire backend not connected".into())
    }
}

/// Audio node collection with default sink/source tracking.
pub struct PipeWireModel<T: PipeWireBackend = OfflinePipeWireBackend> {
    nodes: BTreeMap<u32, AudioNode>,
    default_sink: Option<u32>,
    default_source: Option<u32>,
    max_volume: f32,
    backend: T,
}

impl<T: PipeWireBackend> PipeWireModel<T> {
    pub fn new(backend: T) -> Self {
        Self {
            nodes: BTreeMap::new(),
            default_sink: None,
            default_source: None,
            max_volume: DEFAULT_MAX_VOLUME,
            backend,
        }
    }

    pub fn set_max_volume(&mut self, max_volume: f32) {
        self.max_volume = max_volume.max(0.0);
    }

    fn clamp_volume(&self, volume: f32) -> f32 {
        if volume.is_finite() { volume.clamp(0.0, self.max_volume) } else { 0.0 }
    }

    pub fn add_node(&mut self, node: AudioNode) {
        let id = node.id;
        let default = node.is_default;
        self.nodes.insert(id, node);
        if default {
            match self.nodes[&id].media_class {
                NodeClass::Sink => self.default_sink = Some(id),
                NodeClass::Source => self.default_source = Some(id),
                _ => {}
            }
        }
    }

    pub fn update_node(&mut self, node: AudioNode) -> bool {
        if let Some(existing) = self.nodes.get_mut(&node.id) {
            let changed = *existing != node;
            *existing = node;
            changed
        } else {
            self.add_node(node);
            true
        }
    }

    pub fn remove_node(&mut self, id: u32) -> Option<AudioNode> {
        let removed = self.nodes.remove(&id)?;
        if self.default_sink == Some(id) {
            self.default_sink = self
                .nodes
                .values()
                .find(|n| n.media_class == NodeClass::Sink)
                .map(|n| n.id);
        }
        if self.default_source == Some(id) {
            self.default_source = self
                .nodes
                .values()
                .find(|n| n.media_class == NodeClass::Source)
                .map(|n| n.id);
        }
        Some(removed)
    }

    pub fn node(&self, id: u32) -> Option<&AudioNode> {
        self.nodes.get(&id)
    }

    pub fn nodes(&self) -> impl Iterator<Item = &AudioNode> {
        self.nodes.values()
    }

    pub fn default_sink(&self) -> Option<&AudioNode> {
        self.default_sink.and_then(|id| self.nodes.get(&id))
    }

    pub fn default_source(&self) -> Option<&AudioNode> {
        self.default_source.and_then(|id| self.nodes.get(&id))
    }

    pub fn set_default_sink(&mut self, id: u32) -> Result<(), String> {
        let node = self.nodes.get(&id).ok_or_else(|| format!("unknown node {id}"))?;
        if node.media_class != NodeClass::Sink {
            return Err(format!("node {id} is not a sink"));
        }
        self.backend.apply(&PipeWireCommand::SetDefault { node_id: id, class: NodeClass::Sink })?;
        if let Some(old) = self.default_sink.and_then(|old| self.nodes.get_mut(&old)) {
            old.is_default = false;
        }
        if let Some(node) = self.nodes.get_mut(&id) {
            node.is_default = true;
        }
        self.default_sink = Some(id);
        Ok(())
    }

    pub fn set_volume(&mut self, id: u32, volume: f32) -> Result<f32, String> {
        if !volume.is_finite() {
            return Err("invalid volume".into());
        }
        let clamped = self.clamp_volume(volume);
        self.nodes.get(&id).ok_or_else(|| format!("unknown node {id}"))?;
        self.backend.apply(&PipeWireCommand::SetVolume { node_id: id, volume: clamped })?;
        if let Some(node) = self.nodes.get_mut(&id) {
            node.volume = clamped;
        }
        Ok(clamped)
    }

    pub fn set_muted(&mut self, id: u32, muted: bool) -> Result<(), String> {
        self.nodes.get(&id).ok_or_else(|| format!("unknown node {id}"))?;
        self.backend.apply(&PipeWireCommand::SetMuted { node_id: id, muted })?;
        if let Some(node) = self.nodes.get_mut(&id) {
            node.muted = muted;
        }
        Ok(())
    }

    pub fn toggle_mute(&mut self, id: u32) -> Result<bool, String> {
        let muted = self.nodes.get(&id).ok_or_else(|| format!("unknown node {id}"))?.muted;
        self.set_muted(id, !muted)?;
        Ok(!muted)
    }

    pub fn backend_mut(&mut self) -> &mut T {
        &mut self.backend
    }
}

impl PipeWireModel<OfflinePipeWireBackend> {
    pub fn offline() -> Self {
        Self::new(OfflinePipeWireBackend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RecordingBackend {
        commands: Vec<PipeWireCommand>,
    }

    impl PipeWireBackend for RecordingBackend {
        fn apply(&mut self, command: &PipeWireCommand) -> Result<(), String> {
            self.commands.push(command.clone());
            Ok(())
        }
    }

    #[test]
    fn adds_nodes_tracks_defaults_and_removes() {
        let mut model = PipeWireModel::new(RecordingBackend { commands: Vec::new() });
        let mut sink = AudioNode::new(10, "speakers", NodeClass::Sink);
        sink.is_default = true;
        model.add_node(sink);
        model.add_node(AudioNode::new(11, "mic", NodeClass::Source));
        model.add_node(AudioNode::new(20, "player", NodeClass::Stream));
        assert_eq!(model.default_sink().unwrap().id, 10);
        assert_eq!(model.nodes().count(), 3);
        assert_eq!(NodeClass::parse("Audio/Sink"), NodeClass::Sink);
        assert_eq!(NodeClass::parse("Stream/Output/Audio"), NodeClass::Stream);
        assert_eq!(NodeClass::parse("Video"), NodeClass::Unknown);
        // Removing the default sink picks another sink or none.
        model.remove_node(10);
        assert!(model.default_sink().is_none());
        model.remove_node(20);
        assert_eq!(model.nodes().count(), 1);
    }

    #[test]
    fn volume_clamps_mutes_and_applies_backend_commands() {
        let mut model = PipeWireModel::new(RecordingBackend { commands: Vec::new() });
        model.add_node(AudioNode::new(1, "sink", NodeClass::Sink));
        assert_eq!(model.set_volume(1, 0.5).unwrap(), 0.5);
        assert_eq!(model.set_volume(1, 9.0).unwrap(), DEFAULT_MAX_VOLUME);
        assert_eq!(model.set_volume(1, -1.0).unwrap(), 0.0);
        assert_eq!(model.node(1).unwrap().volume_percent(), 0.0);
        assert!(model.set_volume(1, f32::NAN).is_err());
        assert!(model.set_volume(99, 0.5).is_err());

        assert!(model.toggle_mute(1).unwrap());
        assert_eq!(model.node(1).unwrap().effective_volume(), 0.0);
        model.set_muted(1, false).unwrap();
        assert!((model.node(1).unwrap().effective_volume() - 0.0).abs() < 1e-6);
        model.set_volume(1, 0.5).unwrap();
        assert_eq!(model.node(1).unwrap().effective_volume(), 0.5);
        assert_eq!(model.backend_mut().commands.len(), 6);
    }

    #[test]
    fn default_sink_validates_class_and_updates_flags() {
        let mut model = PipeWireModel::new(RecordingBackend { commands: Vec::new() });
        model.add_node(AudioNode::new(1, "sink1", NodeClass::Sink));
        let mut sink2 = AudioNode::new(2, "sink2", NodeClass::Sink);
        sink2.is_default = true;
        model.add_node(sink2);
        assert_eq!(model.default_sink().unwrap().id, 2);
        model.set_default_sink(1).unwrap();
        assert!(!model.node(2).unwrap().is_default);
        assert!(model.node(1).unwrap().is_default);
        assert!(model.set_default_sink(42).is_err());

        let mut source = AudioNode::new(3, "mic", NodeClass::Source);
        source.is_default = true;
        model.add_node(source);
        assert_eq!(model.default_source().unwrap().id, 3);
        assert!(model.set_default_sink(3).is_err());
        assert!(PipeWireModel::offline().set_volume(1, 0.5).is_err());
    }
}

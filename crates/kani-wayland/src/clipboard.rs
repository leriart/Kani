//! Pure Wayland clipboard, primary selection and drag-and-drop state machine.
//!
//! Models `wl_data_device`/`wl_data_offer` and
//! `zwp_primary_selection_device_v1`/`zwp_primary_selection_offer_v1`:
//! offers and MIME types, selection changes, local/foreign ownership
//! transitions, chunked receive transfers, bounded clipboard history and
//! basic drag-and-drop negotiation/accept/drop/finish.  No file descriptors
//! are opened here; the protocol layer streams chunks into a transfer with
//! [`ClipboardState::push_chunk`] and completes it with
//! [`ClipboardState::finish_transfer`].

use std::collections::BTreeMap;

use crate::state::SurfaceId;

pub const MIME_TEXT: &str = "text/plain;charset=utf-8";
pub const MIME_TEXT_PLAIN: &str = "text/plain";
pub const MIME_UTF8: &str = "UTF-8_STRING";
pub const MIME_URI_LIST: &str = "text/uri-list";
pub const MIME_HTML: &str = "text/html";
pub const MIME_PNG: &str = "image/png";

pub const DEFAULT_MAX_HISTORY: usize = 20;
pub const DEFAULT_MAX_TRANSFER_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OfferId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TransferId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum SelectionKind {
    #[default]
    Clipboard,
    Primary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DndAction(pub u32);

impl DndAction {
    pub const NONE: Self = Self(0);
    pub const COPY: Self = Self(1);
    pub const MOVE: Self = Self(2);
    pub const ASK: Self = Self(4);
    pub const ALL: Self = Self(1 | 2 | 4);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub const fn from_wire(value: u32) -> Self {
        Self(value & 0x7)
    }

    pub const fn to_wire(self) -> u32 {
        self.0 & 0x7
    }

    /// Pick a concrete action from a source's advertised actions and the
    /// actions supported by the destination.
    pub fn negotiate(source: Self, supported: Self) -> Self {
        let available = source.intersection(supported);
        if available.contains(Self::COPY) {
            Self::COPY
        } else if available.contains(Self::MOVE) {
            Self::MOVE
        } else if available.contains(Self::ASK) {
            Self::ASK
        } else {
            Self::NONE
        }
    }
}

impl std::ops::BitOr for DndAction {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl std::ops::BitAnd for DndAction {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self::Output {
        self.intersection(rhs)
    }
}

/// Multi-MIME clipboard payload.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipboardContent {
    pub data: BTreeMap<String, Vec<u8>>,
    pub source: Option<String>,
    pub timestamp_ms: u64,
}

impl ClipboardContent {
    pub fn from_text(text: impl Into<String>) -> Self {
        let bytes = text.into().into_bytes();
        let mut data = BTreeMap::new();
        data.insert(MIME_TEXT.to_string(), bytes.clone());
        data.insert(MIME_UTF8.to_string(), bytes.clone());
        data.insert(MIME_TEXT_PLAIN.to_string(), bytes);
        Self {
            data,
            source: None,
            timestamp_ms: 0,
        }
    }

    pub fn from_mime(mime: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        let mut data = BTreeMap::new();
        data.insert(mime.into(), bytes.into());
        Self {
            data,
            source: None,
            timestamp_ms: 0,
        }
    }

    pub fn insert(&mut self, mime: impl Into<String>, bytes: impl Into<Vec<u8>>) {
        self.data.insert(mime.into(), bytes.into());
    }

    pub fn mime_types(&self) -> Vec<&str> {
        self.data.keys().map(String::as_str).collect()
    }

    pub fn text(&self) -> Option<String> {
        self.data
            .get(MIME_TEXT)
            .or_else(|| self.data.get(MIME_UTF8))
            .or_else(|| self.data.get(MIME_TEXT_PLAIN))
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn payload(&self, mime: &str) -> Option<&[u8]> {
        self.data.get(mime).map(Vec::as_slice)
    }

    /// Best matching MIME payload according to a preference order, falling
    /// back to the first offered MIME.
    pub fn best(&self, preferred: &[&str]) -> Option<(&str, &[u8])> {
        for mime in preferred {
            if let Some((key, data)) = self.data.iter().find(|(k, _)| k.as_str() == *mime) {
                return Some((key.as_str(), data.as_slice()));
            }
        }
        self.data
            .iter()
            .next()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectionOwner {
    #[default]
    None,
    Local,
    Remote(OfferId),
}

impl SelectionOwner {
    pub fn is_none(self) -> bool {
        matches!(self, SelectionOwner::None)
    }

    pub fn is_local(self) -> bool {
        matches!(self, SelectionOwner::Local)
    }

    pub fn remote(self) -> Option<OfferId> {
        match self {
            SelectionOwner::Remote(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardOffer {
    pub id: OfferId,
    pub mime_types: Vec<String>,
    pub source_actions: DndAction,
    pub origin: OfferOrigin,
    pub received_mimes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferOrigin {
    Foreign,
    Dragged,
}

impl ClipboardOffer {
    fn new(id: OfferId) -> Self {
        Self {
            id,
            mime_types: Vec::new(),
            source_actions: DndAction::ALL,
            origin: OfferOrigin::Foreign,
            received_mimes: Vec::new(),
        }
    }

    pub fn supports(&self, mime: &str) -> bool {
        self.mime_types.iter().any(|m| m == mime)
    }

    pub fn best_mime(&self, preferred: &[&str]) -> Option<&str> {
        for mime in preferred {
            if let Some(found) = self.mime_types.iter().find(|m| m.as_str() == *mime) {
                return Some(found.as_str());
            }
        }
        self.mime_types.first().map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectionState {
    pub owner: SelectionOwner,
    pub offer: Option<OfferId>,
    pub content: Option<ClipboardContent>,
    pub mime_types: Vec<String>,
}

impl SelectionState {
    pub fn is_empty(&self) -> bool {
        self.owner.is_none()
    }

    pub fn mime_types(&self) -> &[String] {
        &self.mime_types
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardHistoryEntry {
    pub content: ClipboardContent,
    pub selection: SelectionKind,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardTransfer {
    pub id: TransferId,
    pub offer: OfferId,
    pub mime: String,
    pub selection: Option<SelectionKind>,
    pub dnd: bool,
    pub data: Vec<u8>,
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DndState {
    pub active: bool,
    pub offer: Option<OfferId>,
    pub surface: Option<SurfaceId>,
    pub position: (f64, f64),
    pub serial: u32,
    pub source_actions: DndAction,
    pub accepted_mime: Option<String>,
    pub accepted_action: DndAction,
    pub dropped: bool,
    pub finished_action: Option<DndAction>,
}

impl Default for DndState {
    fn default() -> Self {
        Self {
            active: false,
            offer: None,
            surface: None,
            position: (0.0, 0.0),
            serial: 0,
            source_actions: DndAction::NONE,
            accepted_mime: None,
            accepted_action: DndAction::NONE,
            dropped: false,
            finished_action: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClipboardEvent {
    Offer {
        offer: OfferId,
    },
    OfferMime {
        offer: OfferId,
        mime: String,
    },
    OfferSourceActions {
        offer: OfferId,
        actions: DndAction,
    },
    Selection {
        selection: SelectionKind,
        offer: Option<OfferId>,
    },
    DndEnter {
        offer: OfferId,
        surface: SurfaceId,
        x: f64,
        y: f64,
        serial: u32,
    },
    DndMotion {
        x: f64,
        y: f64,
        time: u32,
    },
    DndLeave,
    DndDrop,
    DndFinished {
        offer: OfferId,
        action: DndAction,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardRequest {
    OfferSelection {
        selection: SelectionKind,
        mime_types: Vec<String>,
    },
    ClearSelection(SelectionKind),
    Receive {
        offer: OfferId,
        mime: String,
        transfer: TransferId,
    },
    AcceptDnd {
        serial: u32,
        mime: String,
        action: DndAction,
    },
    FinishDnd {
        offer: OfferId,
        action: DndAction,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardError {
    UnknownOffer(OfferId),
    UnknownTransfer(TransferId),
    MimeNotOffered { offer: OfferId, mime: String },
    NoSelection(SelectionKind),
    SelectionNotRemote(SelectionKind),
    NotRemoteOffer(OfferId),
    TransferTooLarge {
        transfer: TransferId,
        size: usize,
        limit: usize,
    },
    TransferFinished(TransferId),
    DndNotActive,
    DndNothingDropped,
    DndOfferMissing,
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipboardError::UnknownOffer(id) => write!(f, "unknown clipboard offer {}", id.0),
            ClipboardError::UnknownTransfer(id) => write!(f, "unknown transfer {}", id.0),
            ClipboardError::MimeNotOffered { offer, mime } => {
                write!(f, "offer {} does not provide {mime}", offer.0)
            }
            ClipboardError::NoSelection(selection) => {
                write!(f, "no active {selection:?} selection")
            }
            ClipboardError::SelectionNotRemote(selection) => {
                write!(f, "{selection:?} selection is not owned by a remote offer")
            }
            ClipboardError::NotRemoteOffer(id) => {
                write!(f, "offer {} is not a remote data offer", id.0)
            }
            ClipboardError::TransferTooLarge {
                transfer,
                size,
                limit,
            } => write!(
                f,
                "transfer {} exceeds size limit ({size} > {limit})",
                transfer.0
            ),
            ClipboardError::TransferFinished(id) => {
                write!(f, "transfer {} is already finished", id.0)
            }
            ClipboardError::DndNotActive => write!(f, "no active drag-and-drop operation"),
            ClipboardError::DndNothingDropped => write!(f, "drag-and-drop has not been dropped"),
            ClipboardError::DndOfferMissing => write!(f, "drag-and-drop offer is missing"),
        }
    }
}

impl std::error::Error for ClipboardError {}

/// Complete clipboard/data-device state machine.
#[derive(Debug, Clone)]
pub struct ClipboardState {
    offers: BTreeMap<OfferId, ClipboardOffer>,
    selections: BTreeMap<SelectionKind, SelectionState>,
    history: Vec<ClipboardHistoryEntry>,
    max_history: usize,
    transfers: BTreeMap<TransferId, ClipboardTransfer>,
    next_transfer_id: u64,
    max_transfer_bytes: usize,
    dnd: DndState,
    outbox: Vec<ClipboardRequest>,
    last_dnd_finished: Option<(OfferId, DndAction)>,
}

impl Default for ClipboardState {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardState {
    pub fn new() -> Self {
        let mut selections = BTreeMap::new();
        selections.insert(SelectionKind::Clipboard, SelectionState::default());
        selections.insert(SelectionKind::Primary, SelectionState::default());
        Self {
            offers: BTreeMap::new(),
            selections,
            history: Vec::new(),
            max_history: DEFAULT_MAX_HISTORY,
            transfers: BTreeMap::new(),
            next_transfer_id: 1,
            max_transfer_bytes: DEFAULT_MAX_TRANSFER_BYTES,
            dnd: DndState::default(),
            outbox: Vec::new(),
            last_dnd_finished: None,
        }
    }

    pub fn set_max_history(&mut self, max: usize) {
        self.max_history = max;
        if self.history.len() > max {
            let excess = self.history.len() - max;
            self.history.drain(..excess);
        }
    }

    pub fn max_history(&self) -> usize {
        self.max_history
    }

    pub fn set_max_transfer_bytes(&mut self, max: usize) {
        self.max_transfer_bytes = max;
    }

    pub fn max_transfer_bytes(&self) -> usize {
        self.max_transfer_bytes
    }

    pub fn offers(&self) -> impl Iterator<Item = &ClipboardOffer> {
        self.offers.values()
    }

    pub fn offer(&self, id: OfferId) -> Option<&ClipboardOffer> {
        self.offers.get(&id)
    }

    pub fn offers_len(&self) -> usize {
        self.offers.len()
    }

    pub fn selection(&self, selection: SelectionKind) -> &SelectionState {
        self.selections
            .get(&selection)
            .expect("all selection kinds initialized")
    }

    pub fn selection_owner(&self, selection: SelectionKind) -> SelectionOwner {
        self.selection(selection).owner
    }

    pub fn history(&self) -> &[ClipboardHistoryEntry] {
        &self.history
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    pub fn transfers(&self) -> impl Iterator<Item = &ClipboardTransfer> {
        self.transfers.values()
    }

    pub fn transfer(&self, id: TransferId) -> Option<&ClipboardTransfer> {
        self.transfers.get(&id)
    }

    pub fn dnd(&self) -> &DndState {
        &self.dnd
    }

    pub fn last_dnd_finished(&self) -> Option<(OfferId, DndAction)> {
        self.last_dnd_finished
    }

    pub fn take_requests(&mut self) -> Vec<ClipboardRequest> {
        std::mem::take(&mut self.outbox)
    }

    /// Add or reset a data offer (compositor `data_offer`/`primary_offer`).
    pub fn offer_new(&mut self, id: OfferId) {
        self.offers.insert(id, ClipboardOffer::new(id));
    }

    pub fn offer_mime(&mut self, id: OfferId, mime: impl Into<String>) {
        let offer = self
            .offers
            .entry(id)
            .or_insert_with(|| ClipboardOffer::new(id));
        let mime = mime.into();
        if !offer.mime_types.contains(&mime) {
            offer.mime_types.push(mime);
        }
    }

    pub fn offer_source_actions(&mut self, id: OfferId, actions: DndAction) {
        let offer = self
            .offers
            .entry(id)
            .or_insert_with(|| ClipboardOffer::new(id));
        offer.source_actions = actions;
    }

    pub fn remove_offer(&mut self, id: OfferId) -> Option<ClipboardOffer> {
        // Clear selections that referenced this offer.
        for selection in self.selections.values_mut() {
            if selection.owner == SelectionOwner::Remote(id) {
                selection.owner = SelectionOwner::None;
                selection.offer = None;
                selection.content = None;
                selection.mime_types.clear();
            }
        }
        if self.dnd.offer == Some(id) && !self.dnd.dropped {
            self.dnd = DndState::default();
        }
        self.offers.remove(&id)
    }

    fn prune_offer_if_unused(&mut self, id: OfferId) {
        let used_by_selection = self
            .selections
            .values()
            .any(|sel| sel.owner == SelectionOwner::Remote(id) || sel.offer == Some(id));
        let used_by_dnd = self.dnd.active && self.dnd.offer == Some(id);
        let used_by_transfer = self.transfers.values().any(|t| t.offer == id && !t.finished);
        if !used_by_selection && !used_by_dnd && !used_by_transfer {
            self.offers.remove(&id);
        }
    }

    /// Handle a protocol event and update offers/selection/DnD state.
    pub fn handle_event(&mut self, event: ClipboardEvent) {
        match event {
            ClipboardEvent::Offer { offer } => {
                self.offer_new(offer);
            }
            ClipboardEvent::OfferMime { offer, mime } => {
                self.offer_mime(offer, mime);
            }
            ClipboardEvent::OfferSourceActions { offer, actions } => {
                self.offer_source_actions(offer, actions);
            }
            ClipboardEvent::Selection { selection, offer } => {
                self.set_foreign_selection(selection, offer);
            }
            ClipboardEvent::DndEnter {
                offer,
                surface,
                x,
                y,
                serial,
            } => {
                let source_actions = self
                    .offers
                    .get(&offer)
                    .map(|o| o.source_actions)
                    .unwrap_or(DndAction::ALL);
                if let Some(existing) = self.offers.get_mut(&offer) {
                    existing.origin = OfferOrigin::Dragged;
                } else {
                    let mut new_offer = ClipboardOffer::new(offer);
                    new_offer.source_actions = source_actions;
                    new_offer.origin = OfferOrigin::Dragged;
                    self.offers.insert(offer, new_offer);
                }
                self.dnd = DndState {
                    active: true,
                    offer: Some(offer),
                    surface: Some(surface),
                    position: (x, y),
                    serial,
                    source_actions,
                    accepted_mime: None,
                    accepted_action: DndAction::NONE,
                    dropped: false,
                    finished_action: None,
                };
            }
            ClipboardEvent::DndMotion { x, y, time: _ } => {
                if self.dnd.active {
                    self.dnd.position = (x, y);
                }
            }
            ClipboardEvent::DndLeave => {
                if self.dnd.active && !self.dnd.dropped {
                    self.finish_clearing_dnd();
                }
            }
            ClipboardEvent::DndDrop => {
                if self.dnd.active {
                    self.dnd.dropped = true;
                }
            }
            ClipboardEvent::DndFinished { offer, action } => {
                self.last_dnd_finished = Some((offer, action));
                if self.dnd.active && self.dnd.offer == Some(offer) {
                    self.dnd.finished_action = Some(action);
                    self.finish_clearing_dnd();
                }
            }
        }
    }

    fn finish_clearing_dnd(&mut self) {
        let old_offer = self.dnd.offer;
        let finished = self.dnd.finished_action;
        self.dnd = DndState {
            finished_action: finished,
            ..DndState::default()
        };
        if let Some(id) = old_offer {
            self.prune_offer_if_unused(id);
        }
    }

    fn set_foreign_selection(&mut self, selection: SelectionKind, offer: Option<OfferId>) {
        let old_owner = self.selection(selection).owner;
        match offer {
            Some(id) => {
                let offer_info = self
                    .offers
                    .entry(id)
                    .or_insert_with(|| ClipboardOffer::new(id));
                offer_info.origin = OfferOrigin::Foreign;
                let mimes = offer_info.mime_types.clone();
                let state = self
                    .selections
                    .get_mut(&selection)
                    .expect("selection initialized");
                state.owner = SelectionOwner::Remote(id);
                state.offer = Some(id);
                state.content = None;
                state.mime_types = mimes;
            }
            None => {
                let state = self
                    .selections
                    .get_mut(&selection)
                    .expect("selection initialized");
                state.owner = SelectionOwner::None;
                state.offer = None;
                state.content = None;
                state.mime_types.clear();
            }
        }
        if let SelectionOwner::Remote(old_id) = old_owner {
            if Some(old_id) != offer {
                self.prune_offer_if_unused(old_id);
            }
        }
    }

    /// Claim a selection locally (wl_data_source / primary_selection_source).
    pub fn claim_selection(
        &mut self,
        selection: SelectionKind,
        content: ClipboardContent,
        now_ms: u64,
    ) -> Result<(), ClipboardError> {
        let mut content = content;
        content.timestamp_ms = now_ms;
        let mime_types: Vec<String> = content.data.keys().cloned().collect();
        let old_owner = self.selection(selection).owner;
        let state = self
            .selections
            .get_mut(&selection)
            .expect("selection initialized");
        state.owner = SelectionOwner::Local;
        state.offer = None;
        state.content = Some(content.clone());
        state.mime_types = mime_types.clone();
        if selection == SelectionKind::Clipboard {
            self.record_history(content, now_ms);
        }
        if let SelectionOwner::Remote(old_id) = old_owner {
            self.prune_offer_if_unused(old_id);
        }
        self.outbox.push(ClipboardRequest::OfferSelection {
            selection,
            mime_types,
        });
        Ok(())
    }

    pub fn copy_text(
        &mut self,
        text: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), ClipboardError> {
        self.claim_selection(
            SelectionKind::Clipboard,
            ClipboardContent::from_text(text),
            now_ms,
        )
    }

    pub fn set_primary_text(
        &mut self,
        text: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), ClipboardError> {
        self.claim_selection(
            SelectionKind::Primary,
            ClipboardContent::from_text(text),
            now_ms,
        )
    }

    pub fn clear_selection(&mut self, selection: SelectionKind) {
        let old_owner = self.selection(selection).owner;
        let state = self
            .selections
            .get_mut(&selection)
            .expect("selection initialized");
        state.owner = SelectionOwner::None;
        state.offer = None;
        state.content = None;
        state.mime_types.clear();
        if let SelectionOwner::Remote(old_id) = old_owner {
            self.prune_offer_if_unused(old_id);
        }
        self.outbox
            .push(ClipboardRequest::ClearSelection(selection));
    }

    fn record_history(&mut self, content: ClipboardContent, timestamp_ms: u64) {
        if self.max_history == 0 {
            return;
        }
        self.history.push(ClipboardHistoryEntry {
            content,
            selection: SelectionKind::Clipboard,
            timestamp_ms,
        });
        if self.history.len() > self.max_history {
            let excess = self.history.len() - self.max_history;
            self.history.drain(..excess);
        }
    }

    /// Best locally cached/previously received payload for a selection.
    pub fn paste(&self, selection: SelectionKind, mime: &str) -> Option<&[u8]> {
        self.selection(selection)
            .content
            .as_ref()?
            .payload(mime)
    }

    pub fn paste_text(&self, selection: SelectionKind) -> Option<String> {
        self.selection(selection)
            .content
            .as_ref()
            .and_then(ClipboardContent::text)
    }

    /// Choose a MIME type from a remote selection offer.
    pub fn best_remote_mime(
        &self,
        selection: SelectionKind,
        preferred: &[&str],
    ) -> Result<Option<String>, ClipboardError> {
        let state = self.selection(selection);
        match state.owner {
            SelectionOwner::Remote(id) => {
                let offer = self
                    .offers
                    .get(&id)
                    .ok_or(ClipboardError::UnknownOffer(id))?;
                Ok(offer.best_mime(preferred).map(str::to_string))
            }
            SelectionOwner::Local => Ok(None),
            SelectionOwner::None => Err(ClipboardError::NoSelection(selection)),
        }
    }

    /// Start receiving a MIME type from the active remote selection.
    pub fn receive(
        &mut self,
        selection: SelectionKind,
        mime: &str,
    ) -> Result<TransferId, ClipboardError> {
        let state = self.selection(selection);
        match state.owner {
            SelectionOwner::Remote(offer) => {
                let offer_info = self
                    .offers
                    .get(&offer)
                    .ok_or(ClipboardError::UnknownOffer(offer))?;
                if !offer_info.supports(mime) {
                    return Err(ClipboardError::MimeNotOffered {
                        offer,
                        mime: mime.to_string(),
                    });
                }
                Ok(self.start_transfer(offer, mime, Some(selection), false))
            }
            SelectionOwner::Local => Err(ClipboardError::SelectionNotRemote(selection)),
            SelectionOwner::None => Err(ClipboardError::NoSelection(selection)),
        }
    }

    /// Start receiving the best available MIME from the active remote
    /// selection.  Returns the chosen MIME and transfer id.
    pub fn receive_best(
        &mut self,
        selection: SelectionKind,
        preferred: &[&str],
    ) -> Result<Option<(String, TransferId)>, ClipboardError> {
        let Some(mime) = self.best_remote_mime(selection, preferred)? else {
            return Ok(None);
        };
        let id = self.receive(selection, &mime)?;
        Ok(Some((mime, id)))
    }

    fn start_transfer(
        &mut self,
        offer: OfferId,
        mime: &str,
        selection: Option<SelectionKind>,
        dnd: bool,
    ) -> TransferId {
        let id = TransferId(self.next_transfer_id);
        self.next_transfer_id += 1;
        self.transfers.insert(
            id,
            ClipboardTransfer {
                id,
                offer,
                mime: mime.to_string(),
                selection,
                dnd,
                data: Vec::new(),
                finished: false,
            },
        );
        self.outbox.push(ClipboardRequest::Receive {
            offer,
            mime: mime.to_string(),
            transfer: id,
        });
        id
    }

    /// Append a received data chunk to an active transfer.
    pub fn push_chunk(
        &mut self,
        transfer: TransferId,
        chunk: &[u8],
    ) -> Result<(), ClipboardError> {
        let limit = self.max_transfer_bytes;
        let entry = self
            .transfers
            .get_mut(&transfer)
            .ok_or(ClipboardError::UnknownTransfer(transfer))?;
        if entry.finished {
            return Err(ClipboardError::TransferFinished(transfer));
        }
        let new_size = entry.data.len().saturating_add(chunk.len());
        if new_size > limit {
            return Err(ClipboardError::TransferTooLarge {
                transfer,
                size: new_size,
                limit,
            });
        }
        entry.data.extend_from_slice(chunk);
        Ok(())
    }

    /// Finish a transfer, publish the payload into the selection cache and
    /// bounded clipboard history, and return the resulting content.
    pub fn finish_transfer(
        &mut self,
        transfer: TransferId,
    ) -> Result<ClipboardContent, ClipboardError> {
        let entry = self
            .transfers
            .get_mut(&transfer)
            .ok_or(ClipboardError::UnknownTransfer(transfer))?;
        if entry.finished {
            return Err(ClipboardError::TransferFinished(transfer));
        }
        entry.finished = true;
        let completed = entry.clone();
        let payload = completed.data.clone();
        let mut content = ClipboardContent::from_mime(completed.mime.clone(), payload.clone());
        let now = 0;
        content.timestamp_ms = now;
        let mut history_added = false;
        if let Some(selection) = completed.selection {
            let state = self
                .selections
                .get_mut(&selection)
                .expect("selection initialized");
            // Only publish if the selection still belongs to the same offer.
            if state.owner == SelectionOwner::Remote(completed.offer) {
                let merged = if let Some(existing) = state.content.as_mut() {
                    existing
                        .data
                        .insert(completed.mime.clone(), payload.clone());
                    existing.timestamp_ms = now;
                    existing.clone()
                } else {
                    state.content = Some(content.clone());
                    content.clone()
                };
                if !state.mime_types.contains(&completed.mime) {
                    state.mime_types.push(completed.mime.clone());
                }
                if selection == SelectionKind::Clipboard {
                    self.record_history(merged, now);
                    history_added = true;
                }
            }
        }
        let _ = history_added;
        if let Some(offer) = self.offers.get_mut(&completed.offer) {
            if !offer.received_mimes.contains(&completed.mime) {
                offer.received_mimes.push(completed.mime.clone());
            }
        }
        if let Some(selection) = completed.selection {
            let still_selected = self.selection(selection).owner
                == SelectionOwner::Remote(completed.offer);
            if !still_selected {
                self.prune_offer_if_unused(completed.offer);
            }
        }
        Ok(content)
    }

    pub fn cancel_transfer(&mut self, transfer: TransferId) -> bool {
        let Some(entry) = self.transfers.remove(&transfer) else {
            return false;
        };
        if !entry.finished {
            self.prune_offer_if_unused(entry.offer);
        }
        true
    }

    /// Convenience helper for deterministic tests: receive a complete chunked
    /// payload in one call.
    pub fn receive_chunks(
        &mut self,
        selection: SelectionKind,
        mime: &str,
        chunks: &[&[u8]],
    ) -> Result<ClipboardContent, ClipboardError> {
        let id = self.receive(selection, mime)?;
        for chunk in chunks {
            if let Err(err) = self.push_chunk(id, chunk) {
                self.cancel_transfer(id);
                return Err(err);
            }
        }
        self.finish_transfer(id)
    }

    /// Accept a drag-and-drop offer with a MIME type and action.
    pub fn accept_dnd(
        &mut self,
        mime: &str,
        action: DndAction,
    ) -> Result<(), ClipboardError> {
        if !self.dnd.active {
            return Err(ClipboardError::DndNotActive);
        }
        let offer_id = self.dnd.offer.ok_or(ClipboardError::DndOfferMissing)?;
        let offer = self
            .offers
            .get(&offer_id)
            .ok_or(ClipboardError::UnknownOffer(offer_id))?;
        if !offer.supports(mime) {
            return Err(ClipboardError::MimeNotOffered {
                offer: offer_id,
                mime: mime.to_string(),
            });
        }
        let negotiated = if action.is_empty() {
            DndAction::negotiate(offer.source_actions, DndAction::ALL)
        } else if offer.source_actions.is_empty()
            || offer.source_actions.contains(action)
        {
            action
        } else {
            DndAction::negotiate(offer.source_actions, action)
        };
        if negotiated.is_empty() {
            return Err(ClipboardError::MimeNotOffered {
                offer: offer_id,
                mime: mime.to_string(),
            });
        }
        self.dnd.accepted_mime = Some(mime.to_string());
        self.dnd.accepted_action = negotiated;
        self.dnd.source_actions = offer.source_actions;
        let serial = self.dnd.serial;
        self.outbox.push(ClipboardRequest::AcceptDnd {
            serial,
            mime: mime.to_string(),
            action: negotiated,
        });
        Ok(())
    }

    /// Start receiving data for the dropped drag-and-drop offer.
    pub fn receive_drop(&mut self) -> Result<TransferId, ClipboardError> {
        if !self.dnd.active {
            return Err(ClipboardError::DndNotActive);
        }
        if !self.dnd.dropped {
            return Err(ClipboardError::DndNothingDropped);
        }
        let offer_id = self.dnd.offer.ok_or(ClipboardError::DndOfferMissing)?;
        let mime = if let Some(mime) = self.dnd.accepted_mime.clone() {
            Some(mime)
        } else {
            self.offers
                .get(&offer_id)
                .and_then(|o| o.best_mime(&[MIME_TEXT, MIME_TEXT_PLAIN, MIME_UTF8]))
                .map(str::to_string)
        };
        let Some(mime) = mime else {
            return Err(ClipboardError::NoSelection(SelectionKind::Clipboard));
        };
        let offer = self
            .offers
            .get(&offer_id)
            .ok_or(ClipboardError::UnknownOffer(offer_id))?;
        if !offer.supports(&mime) {
            return Err(ClipboardError::MimeNotOffered {
                offer: offer_id,
                mime,
            });
        }
        Ok(self.start_transfer(offer_id, &mime, None, true))
    }

    /// Send `wl_data_offer.finish` for a dropped drag after receiving data.
    pub fn finish_dnd(&mut self, action: DndAction) -> Result<(), ClipboardError> {
        if !self.dnd.active {
            return Err(ClipboardError::DndNotActive);
        }
        if !self.dnd.dropped {
            return Err(ClipboardError::DndNothingDropped);
        }
        let offer = self.dnd.offer.ok_or(ClipboardError::DndOfferMissing)?;
        let chosen = if action.is_empty() {
            self.dnd.accepted_action
        } else {
            action
        };
        self.outbox
            .push(ClipboardRequest::FinishDnd { offer, action: chosen });
        self.dnd.finished_action = Some(chosen);
        self.finish_clearing_dnd();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer_with_mimes(state: &mut ClipboardState, id: u64, mimes: &[&str]) -> OfferId {
        let offer = OfferId(id);
        state.handle_event(ClipboardEvent::Offer { offer });
        for mime in mimes {
            state.handle_event(ClipboardEvent::OfferMime {
                offer,
                mime: (*mime).to_string(),
            });
        }
        offer
    }

    #[test]
    fn offers_selection_and_ownership_transitions() {
        let mut clipboard = ClipboardState::new();
        let offer = offer_with_mimes(&mut clipboard, 1, &[MIME_TEXT, MIME_PNG]);
        assert!(clipboard.offer(offer).unwrap().supports(MIME_TEXT));
        assert!(clipboard.offer(offer).unwrap().supports(MIME_PNG));
        assert!(!clipboard.offer(offer).unwrap().supports(MIME_HTML));
        assert_eq!(clipboard.offers_len(), 1);

        clipboard.handle_event(ClipboardEvent::OfferSourceActions {
            offer,
            actions: DndAction::COPY,
        });
        assert_eq!(clipboard.offer(offer).unwrap().source_actions, DndAction::COPY);

        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: Some(offer),
        });
        assert_eq!(
            clipboard.selection_owner(SelectionKind::Clipboard),
            SelectionOwner::Remote(offer)
        );
        assert_eq!(clipboard.selection(SelectionKind::Clipboard).mime_types, vec![MIME_TEXT.to_string(), MIME_PNG.to_string()]);
        assert_eq!(clipboard.selection_owner(SelectionKind::Primary), SelectionOwner::None);
        assert!(clipboard.take_requests().is_empty());

        // Local copy takes ownership and emits an offer request.
        clipboard.copy_text("local", 100).unwrap();
        assert_eq!(
            clipboard.selection_owner(SelectionKind::Clipboard),
            SelectionOwner::Local
        );
        assert_eq!(clipboard.paste_text(SelectionKind::Clipboard).as_deref(), Some("local"));
        assert_eq!(clipboard.history().len(), 1);
        assert_eq!(clipboard.history()[0].timestamp_ms, 100);
        let requests = clipboard.take_requests();
        assert_eq!(requests.len(), 1);
        match &requests[0] {
            ClipboardRequest::OfferSelection { selection, mime_types } => {
                assert_eq!(*selection, SelectionKind::Clipboard);
                assert_eq!(mime_types.len(), 3);
                assert!(mime_types.contains(&MIME_TEXT.to_string()));
                assert!(mime_types.contains(&MIME_TEXT_PLAIN.to_string()));
                assert!(mime_types.contains(&MIME_UTF8.to_string()));
            }
            other => panic!("unexpected request: {other:?}"),
        }
        // The replaced remote offer is pruned.
        assert_eq!(clipboard.offers_len(), 0);

        // A new foreign selection replaces local ownership.
        let offer2 = offer_with_mimes(&mut clipboard, 2, &[MIME_TEXT]);
        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: Some(offer2),
        });
        assert_eq!(
            clipboard.selection_owner(SelectionKind::Clipboard),
            SelectionOwner::Remote(offer2)
        );
        assert!(clipboard.selection(SelectionKind::Clipboard).content.is_none());
        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: Some(offer2),
        });
        assert_eq!(clipboard.offers_len(), 1);

        // Clearing selection drops the remote offer.
        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: None,
        });
        assert_eq!(
            clipboard.selection_owner(SelectionKind::Clipboard),
            SelectionOwner::None
        );
        assert_eq!(clipboard.offers_len(), 0);

        clipboard.clear_selection(SelectionKind::Primary);
        assert_eq!(
            clipboard.take_requests(),
            vec![ClipboardRequest::ClearSelection(SelectionKind::Primary)]
        );
    }

    #[test]
    fn receive_transfer_chunks_and_publish_selection() {
        let mut clipboard = ClipboardState::new();
        let offer = offer_with_mimes(&mut clipboard, 10, &[MIME_TEXT, MIME_PNG]);
        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: Some(offer),
        });
        assert_eq!(
            clipboard.best_remote_mime(SelectionKind::Clipboard, &[MIME_TEXT]).unwrap(),
            Some(MIME_TEXT.to_string())
        );
        let (mime, transfer) = clipboard
            .receive_best(SelectionKind::Clipboard, &[MIME_TEXT, MIME_PNG])
            .unwrap()
            .unwrap();
        assert_eq!(mime, MIME_TEXT);
        assert_eq!(
            clipboard.take_requests(),
            vec![ClipboardRequest::Receive {
                offer,
                mime: MIME_TEXT.to_string(),
                transfer,
            }]
        );
        clipboard.push_chunk(transfer, b"hel").unwrap();
        clipboard.push_chunk(transfer, b"lo").unwrap();
        assert_eq!(clipboard.transfer(transfer).unwrap().data, b"hello");
        let content = clipboard.finish_transfer(transfer).unwrap();
        assert_eq!(content.text().as_deref(), Some("hello"));
        assert_eq!(clipboard.paste_text(SelectionKind::Clipboard).as_deref(), Some("hello"));
        assert_eq!(
            clipboard.paste(SelectionKind::Clipboard, MIME_TEXT),
            Some(&b"hello"[..])
        );
        assert_eq!(clipboard.history().len(), 1);
        assert_eq!(clipboard.history()[0].content.text().as_deref(), Some("hello"));
        assert!(clipboard.offer(offer).unwrap().received_mimes.contains(&MIME_TEXT.to_string()));
        assert_eq!(
            clipboard.push_chunk(transfer, b"!"),
            Err(ClipboardError::TransferFinished(transfer))
        );
        assert_eq!(
            clipboard.finish_transfer(transfer),
            Err(ClipboardError::TransferFinished(transfer))
        );
        assert_eq!(
            clipboard.receive(SelectionKind::Clipboard, MIME_HTML),
            Err(ClipboardError::MimeNotOffered {
                offer,
                mime: MIME_HTML.to_string()
            })
        );
        assert_eq!(
            clipboard.receive(SelectionKind::Primary, MIME_TEXT),
            Err(ClipboardError::NoSelection(SelectionKind::Primary))
        );
    }

    #[test]
    fn stale_transfer_does_not_overwrite_new_selection() {
        let mut clipboard = ClipboardState::new();
        let offer = offer_with_mimes(&mut clipboard, 11, &[MIME_TEXT]);
        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: Some(offer),
        });
        let transfer = clipboard.receive(SelectionKind::Clipboard, MIME_TEXT).unwrap();
        clipboard.push_chunk(transfer, b"old").unwrap();
        // Selection changes before the old transfer completes.
        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: None,
        });
        let content = clipboard.finish_transfer(transfer).unwrap();
        assert_eq!(content.text().as_deref(), Some("old"));
        // Not published because selection no longer references the old offer.
        assert_eq!(
            clipboard.selection_owner(SelectionKind::Clipboard),
            SelectionOwner::None
        );
        assert_eq!(clipboard.paste_text(SelectionKind::Clipboard), None);
        assert!(clipboard.history().is_empty());
    }

    #[test]
    fn transfer_limits_and_cancel() {
        let mut clipboard = ClipboardState::new();
        clipboard.set_max_transfer_bytes(4);
        let offer = offer_with_mimes(&mut clipboard, 12, &[MIME_TEXT]);
        clipboard.handle_event(ClipboardEvent::Selection {
            selection: SelectionKind::Clipboard,
            offer: Some(offer),
        });
        let transfer = clipboard.receive(SelectionKind::Clipboard, MIME_TEXT).unwrap();
        clipboard.push_chunk(transfer, b"abcd").unwrap();
        assert_eq!(
            clipboard.push_chunk(transfer, b"e"),
            Err(ClipboardError::TransferTooLarge {
                transfer,
                size: 5,
                limit: 4
            })
        );
        assert!(clipboard.cancel_transfer(transfer));
        assert_eq!(
            clipboard.push_chunk(transfer, b"x"),
            Err(ClipboardError::UnknownTransfer(transfer))
        );
        assert_eq!(
            clipboard.finish_transfer(transfer),
            Err(ClipboardError::UnknownTransfer(transfer))
        );
        assert!(!clipboard.cancel_transfer(transfer));
    }

    #[test]
    fn bounded_history_and_primary_selection() {
        let mut clipboard = ClipboardState::new();
        clipboard.set_max_history(2);
        clipboard.copy_text("a", 1).unwrap();
        clipboard.copy_text("b", 2).unwrap();
        clipboard.copy_text("c", 3).unwrap();
        let _ = clipboard.take_requests();
        assert_eq!(clipboard.history().len(), 2);
        assert_eq!(clipboard.history()[0].content.text().as_deref(), Some("b"));
        assert_eq!(clipboard.history()[1].content.text().as_deref(), Some("c"));

        clipboard.set_primary_text("selected", 4).unwrap();
        assert_eq!(
            clipboard.paste_text(SelectionKind::Primary).as_deref(),
            Some("selected")
        );
        assert_eq!(
            clipboard.paste_text(SelectionKind::Clipboard).as_deref(),
            Some("c")
        );
        assert_eq!(clipboard.history().len(), 2);

        clipboard.clear_selection(SelectionKind::Primary);
        assert!(clipboard.selection(SelectionKind::Primary).is_empty());
        assert_eq!(clipboard.history().len(), 2);
        clipboard.set_max_history(1);
        assert_eq!(clipboard.history().len(), 1);
        clipboard.set_max_history(0);
        assert!(clipboard.history().is_empty());
        clipboard.copy_text("no history", 5).unwrap();
        assert!(clipboard.history().is_empty());
        clipboard.clear_history();
    }

    #[test]
    fn dnd_basic_negotiation_accept_drop_and_finish() {
        assert_eq!(
            DndAction::negotiate(DndAction::ALL, DndAction::MOVE | DndAction::COPY),
            DndAction::COPY
        );
        assert_eq!(
            DndAction::negotiate(DndAction::MOVE, DndAction::COPY | DndAction::MOVE),
            DndAction::MOVE
        );
        assert_eq!(
            DndAction::negotiate(DndAction::COPY, DndAction::MOVE),
            DndAction::NONE
        );

        let mut clipboard = ClipboardState::new();
        let offer = offer_with_mimes(&mut clipboard, 20, &[MIME_TEXT, MIME_PNG]);
        clipboard.handle_event(ClipboardEvent::OfferSourceActions {
            offer,
            actions: DndAction::COPY | DndAction::MOVE,
        });
        let surface = SurfaceId(3);
        clipboard.handle_event(ClipboardEvent::DndEnter {
            offer,
            surface,
            x: 10.0,
            y: 20.0,
            serial: 99,
        });
        assert!(clipboard.dnd().active);
        assert_eq!(clipboard.dnd().offer, Some(offer));
        assert_eq!(clipboard.dnd().surface, Some(surface));
        assert_eq!(clipboard.dnd().position, (10.0, 20.0));
        assert_eq!(clipboard.dnd().serial, 99);
        assert_eq!(clipboard.accept_dnd(MIME_HTML, DndAction::COPY), Err(ClipboardError::MimeNotOffered {
            offer,
            mime: MIME_HTML.to_string()
        }));
        clipboard.accept_dnd(MIME_TEXT, DndAction::COPY).unwrap();
        assert_eq!(clipboard.dnd().accepted_mime.as_deref(), Some(MIME_TEXT));
        assert_eq!(clipboard.dnd().accepted_action, DndAction::COPY);
        assert_eq!(
            clipboard.take_requests(),
            vec![ClipboardRequest::AcceptDnd {
                serial: 99,
                mime: MIME_TEXT.to_string(),
                action: DndAction::COPY,
            }]
        );
        assert_eq!(clipboard.receive_drop(), Err(ClipboardError::DndNothingDropped));

        clipboard.handle_event(ClipboardEvent::DndMotion {
            x: 30.0,
            y: 40.0,
            time: 5,
        });
        assert_eq!(clipboard.dnd().position, (30.0, 40.0));
        clipboard.handle_event(ClipboardEvent::DndDrop);
        assert!(clipboard.dnd().dropped);
        let transfer = clipboard.receive_drop().unwrap();
        let requests = clipboard.take_requests();
        assert!(requests.contains(&ClipboardRequest::Receive {
            offer,
            mime: MIME_TEXT.to_string(),
            transfer,
        }));
        clipboard.push_chunk(transfer, b"dropped").unwrap();
        let content = clipboard.finish_transfer(transfer).unwrap();
        assert_eq!(content.text().as_deref(), Some("dropped"));
        clipboard.finish_dnd(DndAction::COPY).unwrap();
        assert_eq!(
            clipboard.take_requests(),
            vec![ClipboardRequest::FinishDnd {
                offer,
                action: DndAction::COPY,
            }]
        );
        assert!(!clipboard.dnd().active);
        assert_eq!(clipboard.dnd().finished_action, Some(DndAction::COPY));

        // Drag leave cancels without drop.
        let offer2 = offer_with_mimes(&mut clipboard, 21, &[MIME_TEXT]);
        clipboard.handle_event(ClipboardEvent::DndEnter {
            offer: offer2,
            surface,
            x: 1.0,
            y: 2.0,
            serial: 100,
        });
        clipboard.handle_event(ClipboardEvent::DndLeave);
        assert!(!clipboard.dnd().active);
        assert_eq!(clipboard.offer(offer2), None);

        // DndFinished event from the source side is recorded.
        let offer3 = offer_with_mimes(&mut clipboard, 22, &[MIME_TEXT]);
        clipboard.handle_event(ClipboardEvent::DndEnter {
            offer: offer3,
            surface,
            x: 0.0,
            y: 0.0,
            serial: 101,
        });
        clipboard.handle_event(ClipboardEvent::DndFinished {
            offer: offer3,
            action: DndAction::MOVE,
        });
        assert_eq!(clipboard.last_dnd_finished(), Some((offer3, DndAction::MOVE)));
        assert!(!clipboard.dnd().active);
    }
}

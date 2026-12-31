//! Desktop service models: pure-Rust state machines and minimal D-Bus
//! adapter contracts testable without a session bus or audio server.

pub mod bluetooth;
pub mod clipboard;
pub mod dbusmenu;
pub mod mpris;
pub mod network;
pub mod notifications;
pub mod pipewire;
pub mod polkit_pam;
pub mod systemtray;
pub mod upower;

pub use bluetooth::{
    BluetoothAdapter, BluetoothBackend, BluetoothCommand, BluetoothDevice, BluetoothEvent,
    BluetoothModel, OfflineBluetoothBackend,
};
pub use clipboard::{
    ClipboardBackend, ClipboardContent, ClipboardModel, ClipboardSelection, MemoryClipboardBackend,
    MIME_HTML, MIME_PNG, MIME_TEXT, MIME_URI_LIST, MIME_UTF8,
};
pub use dbusmenu::{
    DbusMenuBackend, DbusMenuModel, MenuEvent, MenuItem, MenuItemKind, RecordingMenuBackend,
};
pub use mpris::{
    LoopStatus, MprisCommand, MprisMetadata, MprisPlayerModel, MprisService, MprisTransport,
    PlaybackStatus, VariantValue,
};
pub use network::{
    ConnectionState, NetworkAction, NetworkConnection, NetworkEvent, NetworkManagerModel,
};
pub use notifications::{
    CloseReason, MemoryTransport, NotificationEvent, NotificationRecord, NotificationServer,
    NotificationTransport, NotifyRequest, Urgency,
};
pub use pipewire::{
    AudioNode, NodeClass, OfflinePipeWireBackend, PipeWireBackend, PipeWireCommand, PipeWireModel,
};
pub use polkit_pam::{
    MockPamAuthenticator, MockPolkitAgent, PamAuthenticator, PamConversation, PamError, PamPrompt,
    PolkitAgent, PolkitRequest, PolkitResponse, PolkitSession, ScriptedConversation,
};
pub use systemtray::{
    StatusNotifierItem, SystemTrayModel, TrayCategory, TrayEvent, TrayStatus,
};
pub use upower::{BatteryDevice, BatteryState, UPowerModel};

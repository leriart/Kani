//! Desktop service models: pure-Rust state machines and minimal D-Bus
//! adapter contracts testable without a session bus or audio server.

pub mod bluetooth;
pub mod clipboard;
pub mod dbusmenu;
pub mod greetd;
pub mod live;
pub mod live_notifications;
pub mod mpris;
pub mod network;
pub mod notifications;
pub mod pipewire;
pub mod pipewire_client;
pub mod polkit_pam;
pub mod qsmenu;
pub mod raw_level_process;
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
pub use greetd::{
    GreetdClient, GreetdEvent, GreetdRequest, GreetdResponse, GreetdSession, GreetdState,
    GreetdTransport, MemoryGreetdTransport, UnixGreetdClient,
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
pub use pipewire_client::{
    parse_pw_dump, CommandRunner, PipeWireClient, PipeWireDevice, PipeWireEvent, PipeWireLink,
    PipeWireNode, PipeWirePoller, PipeWireRequest, PipeWireSnapshot, RecordingCommandRunner,
    SystemCommandRunner,
};
pub use qsmenu::{
    QsMenuBridge, QsMenuButtonType, QsMenuEntryData, QsMenuModel,
};
pub use live_notifications::{
    spawn_live_notification_server, LiveNotificationServer,
};
pub use live::{
    spawn_live_worker, BluetoothSnapshot, LiveCommand, LiveValue, LiveWorkerHandle,
    NetworkDeviceInfo, NetworkSettingInfo, NetworkSnapshot, NotificationEventInfo,
    NotificationsSnapshot, PowerProfilesInfo, ServiceEvent, TraySnapshot, UPowerSnapshot,
    WifiNetworkInfo,
};
pub use raw_level_process::{
    CavaProcess, FallbackSource, LevelSnapshot, RawLevelSourceProcess,
};
pub use polkit_pam::{
    MockPamAuthenticator, MockPolkitAgent, PamAuthenticator, PamConversation, PamError, PamPrompt,
    PolkitAgent, PolkitRequest, PolkitResponse, PolkitSession, ScriptedConversation,
};
pub use systemtray::{
    StatusNotifierItem, SystemTrayModel, TrayCategory, TrayEvent, TrayStatus,
};
pub use upower::{BatteryDevice, BatteryState, UPowerModel};

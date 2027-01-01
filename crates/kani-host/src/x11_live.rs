//! Live X11 connection worker and runtime action/event pump.
//!
//! The worker owns the blocking [`X11Session`] on a background thread, sends
//! immutable state snapshots and translated input events to the runtime, and
//! executes actions from the QML `Quickshell.X11` backend over the client.
//! It reconnects with bounded exponential backoff and shuts down cleanly when
//! dropped or when the runtime reloads/shuts down.

use std::collections::BTreeMap;

use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use kani_runtime::x11::{
    X11HeadlessAction, X11HeadlessScreen, X11HeadlessWindow, X11LiveEvent, X11LiveInput,
    X11LiveSnapshot,
};
use kani_runtime::Runtime;
use kani_runtime::x11::X11RuntimeKeyboardMap;
use kani_wayland::x11::{
    encode_client_message_longs, ClientConfig, Transport, WindowClass, WindowType, X11Client,
    X11Error, X11InputEvent, X11KeyboardMap, X11Session, X11SessionEvent, X11WindowSpec,
};

/// Configuration for the live X11 worker.
#[derive(Debug, Clone)]
pub struct X11LiveConfig {
    pub client: ClientConfig,
    pub enable_extensions: bool,
    pub enable_ewmh: bool,
    pub reconnect: bool,
    pub reconnect_initial_ms: u64,
    pub reconnect_max_ms: u64,
    pub poll_interval_ms: u64,
}

impl Default for X11LiveConfig {
    fn default() -> Self {
        Self {
            client: ClientConfig::default(),
            enable_extensions: true,
            enable_ewmh: true,
            reconnect: true,
            reconnect_initial_ms: 100,
            reconnect_max_ms: 2_000,
            poll_interval_ms: 10,
        }
    }
}

impl X11LiveConfig {
    pub fn headless() -> Self {
        Self {
            client: ClientConfig::headless(),
            enable_extensions: false,
            enable_ewmh: false,
            reconnect: false,
            reconnect_initial_ms: 10,
            reconnect_max_ms: 100,
            poll_interval_ms: 5,
        }
    }
}

/// Snapshot of worker connection status for diagnostics/tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct X11LiveStatus {
    pub display: String,
    pub connected: bool,
    pub reconnect_count: u32,
    pub reconnect_attempts: u32,
    pub last_error: String,
    pub extension_status: String,
    pub snapshots_sent: u64,
    pub input_events: u64,
    pub actions_executed: u64,
}

type Connector =
    Box<dyn FnMut() -> Result<Box<dyn Transport>, X11Error> + Send>;

enum LiveCommand {
    Action(X11HeadlessAction),
    Shutdown(SyncSender<()>),
}

/// Handle to a background X11 reader thread. Drop or [`Self::shutdown`]
/// stops the thread and joins it.
pub struct X11LiveController {
    cmd_tx: Option<Sender<LiveCommand>>,
    event_rx: Receiver<X11LiveEvent>,
    join: Option<JoinHandle<()>>,
    status: Arc<Mutex<X11LiveStatus>>,
}

impl X11LiveController {
    /// Connect to an explicit display in a background thread.
    pub fn from_display(display: impl Into<String>, config: X11LiveConfig) -> Self {
        let display = display.into();
        let client_config = config.client.clone();
        let connector_display = display.clone();
        Self::spawn(
            display,
            config,
            Box::new(move || {
                let target = kani_wayland::x11::DisplayTarget::parse(&connector_display)
                    .map_err(X11Error::from)?;
                let mut cfg = client_config.clone();
                cfg.display_number = target.display;
                cfg.screen_index = target.screen;
                if cfg.auth.is_none() && cfg.read_authority {
                    cfg.auth = kani_wayland::x11::load_auth(
                        cfg.authority_path.as_deref(),
                        target.display,
                    )?;
                }
                target.connect(cfg.timeout)
            }),
        )
    }

    /// Start from an already-open injected transport (deterministic tests).
    pub fn from_transport(
        transport: Box<dyn Transport>,
        config: X11LiveConfig,
    ) -> Self {
        let transport = Arc::new(Mutex::new(Some(transport)));
        Self::spawn(
            "<transport>".to_string(),
            config,
            Box::new(move || {
                let mut slot = transport.lock().unwrap_or_else(|e| e.into_inner());
                slot.take().ok_or(X11Error::ConnectionClosed)
            }),
        )
    }

    /// Start from a transport factory (supports reconnect tests with mocks).
    pub fn from_factory<F>(
        display: impl Into<String>,
        config: X11LiveConfig,
        mut factory: F,
    ) -> Self
    where
        F: FnMut() -> Result<Box<dyn Transport>, X11Error> + Send + 'static,
    {
        Self::spawn(display.into(), config, Box::new(move || factory()))
    }

    /// Production auto-connect helper: honors `DISPLAY`, `KANI_X11` /
    /// `KANI_X11_DISPLAY` overrides and the `KANI_X11_DISABLE` /
    /// `KANI_HEADLESS` opt-outs.
    pub fn from_environment(production: bool) -> Option<Self> {
        if !production {
            return None;
        }
        if env_truthy("KANI_HEADLESS") || env_truthy("KANI_X11_DISABLE") {
            return None;
        }
        let override_value = std::env::var("KANI_X11").ok();
        let disabled = override_value
            .as_deref()
            .map(|v| {
                let v = v.trim().to_ascii_lowercase();
                matches!(v.as_str(), "0" | "false" | "off" | "no" | "disable")
            })
            .unwrap_or(false);
        if disabled {
            return None;
        }
        let explicit = override_value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty() && !matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
            .map(str::to_string)
            .or_else(|| {
                std::env::var("KANI_X11_DISPLAY")
                    .ok()
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            });
        let display = match explicit {
            Some(display) => display,
            None => std::env::var("DISPLAY")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())?,
        };
        Some(Self::from_display(display, X11LiveConfig::default()))
    }

    fn spawn(display: String, config: X11LiveConfig, connector: Connector) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(X11LiveStatus {
            display: display.clone(),
            ..X11LiveStatus::default()
        }));
        let thread_status = status.clone();
        let join = thread::Builder::new()
            .name("Kani-x11-live".into())
            .spawn(move || {
                worker_main(display, config, connector, cmd_rx, event_tx, thread_status);
            })
            .ok();
        Self {
            cmd_tx: Some(cmd_tx),
            event_rx,
            join,
            status,
        }
    }

    /// Current worker status snapshot.
    pub fn status(&self) -> X11LiveStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_connected(&self) -> bool {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .connected
    }

    /// Queue an action for the X11 client thread.
    pub fn send_action(&self, action: X11HeadlessAction) -> bool {
        self.cmd_tx
            .as_ref()
            .is_some_and(|tx| tx.send(LiveCommand::Action(action)).is_ok())
    }

    /// Pump pending X11 events into `runtime` and forward runtime actions back
    /// to the client. Returns `(events_applied, actions_sent)`.
    pub fn pump(&mut self, runtime: &mut Runtime) -> (usize, usize) {
        let mut events = 0usize;
        while let Ok(event) = self.event_rx.try_recv() {
            runtime.apply_x11_live_event(event);
            events += 1;
        }
        let actions = runtime.x11_take_actions();
        let mut sent = 0usize;
        let tx = self.cmd_tx.clone();
        if let Some(tx) = tx {
            for action in actions {
                if tx.send(LiveCommand::Action(action)).is_ok() {
                    sent += 1;
                }
            }
        }
        (events, sent)
    }

    /// Stop the worker, wait for it to acknowledge shutdown and join it.
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let (ack_tx, ack_rx) = mpsc::sync_channel(1);
            let _ = tx.send(LiveCommand::Shutdown(ack_tx));
            drop(tx);
            let _ = ack_rx.recv_timeout(Duration::from_secs(2));
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Ok(mut status) = self.status.lock() {
            status.connected = false;
        }
    }
}

impl Drop for X11LiveController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|value| {
            let value = value.trim().to_ascii_lowercase();
            !value.is_empty() && !matches!(value.as_str(), "0" | "false" | "off" | "no")
        })
        .unwrap_or(false)
}

fn worker_main(
    display: String,
    config: X11LiveConfig,
    mut connector: Connector,
    cmd_rx: Receiver<LiveCommand>,
    event_tx: Sender<X11LiveEvent>,
    status: Arc<Mutex<X11LiveStatus>>,
) {
    let mut session: Option<X11Session> = None;
    let mut backoff = config.reconnect_initial_ms.max(1);
    let mut reconnect_count = 0u32;
    let mut reconnect_attempts = 0u32;
    let mut running = true;
    while running {
        // Drain queued commands before connecting / polling.
        loop {
            match cmd_rx.try_recv() {
                Ok(LiveCommand::Shutdown(ack)) => {
                    if let Some(mut active) = session.take() {
                        active.disconnect();
                    }
                    update_status(&status, |s| s.connected = false);
                    let _ = event_tx.send(X11LiveEvent::Diagnostic(
                        "X11 worker stopped".to_string(),
                    ));
                    let _ = ack.send(());
                    return;
                }
                Ok(LiveCommand::Action(action)) => {
                    if let Some(active) = session.as_mut() {
                        apply_action(active, action, &event_tx, &status);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if let Some(mut active) = session.take() {
                        active.disconnect();
                    }
                    return;
                }
            }
        }

        if session.is_none() {
            let client_config = config.client.clone();
            let connected = match connector() {
                Ok(transport) => X11Client::from_transport(transport, client_config)
                    .map(X11Session::from_client),
                Err(error) => Err(error),
            };
            match connected {
                Ok(mut active) => {
                    if config.enable_extensions {
                        let extensions = active.enable_extensions();
                        update_status(&status, |s| {
                            s.extension_status = extensions.summary();
                        });
                        for diagnostic in extensions.diagnostics.clone() {
                            let _ = event_tx.send(X11LiveEvent::Diagnostic(diagnostic));
                        }
                    }
                    if config.enable_ewmh {
                        if let Err(error) = active.enable_ewmh() {
                            let message = format!("X11 EWMH setup failed: {error}");
                            update_status(&status, |s| s.last_error = message.clone());
                            let _ = event_tx.send(X11LiveEvent::Diagnostic(message));
                        }
                    }
                    // Server keyboard map (deterministic US fallback on failure).
                    match active.refresh_keyboard_mapping() {
                        Ok(_) => {}
                        Err(error) => {
                            let message = format!(
                                "X11 keyboard mapping unavailable (US fallback): {error}"
                            );
                            update_status(&status, |s| s.last_error = message.clone());
                            let _ = event_tx.send(X11LiveEvent::Diagnostic(message));
                        }
                    }
                    if config.enable_ewmh {
                        let extensions = active.probe_render_extensions();
                        update_status(&status, |s| {
                            s.extension_status = extensions.summary();
                        });
                        for diagnostic in extensions.diagnostics.clone() {
                            let _ = event_tx.send(X11LiveEvent::Diagnostic(diagnostic));
                        }
                    }
                    if reconnect_count > 0 || reconnect_attempts > 0 {
                        reconnect_count = reconnect_count.saturating_add(1);
                    }
                    let snapshot = snapshot_from_session(&active, &display, reconnect_count);
                    update_status(&status, |s| {
                        s.connected = true;
                        s.reconnect_count = reconnect_count;
                        s.reconnect_attempts = reconnect_attempts;
                        s.last_error.clear();
                        s.snapshots_sent += 1;
                    });
                    let _ = event_tx.send(X11LiveEvent::Snapshot(Box::new(snapshot)));
                    session = Some(active);
                    backoff = config.reconnect_initial_ms.max(1);
                }
                Err(error) => {
                    let message = error.to_string();
                    reconnect_attempts = reconnect_attempts.saturating_add(1);
                    update_status(&status, |s| {
                        s.connected = false;
                        s.reconnect_attempts = reconnect_attempts;
                        s.last_error = message.clone();
                    });
                    let snapshot = X11LiveSnapshot {
                        display: display.clone(),
                        connected: false,
                        error: message,
                        reconnect_count,
                        ..X11LiveSnapshot::default()
                    };
                    let _ = event_tx.send(X11LiveEvent::Snapshot(Box::new(snapshot)));
                    if !config.reconnect {
                        // Stay alive for an explicit Shutdown command.
                        match cmd_rx.recv() {
                            Ok(LiveCommand::Shutdown(ack)) => {
                                let _ = ack.send(());
                                return;
                            }
                            Ok(LiveCommand::Action(_)) => continue,
                            Err(_) => return,
                        }
                    }
                    // Bounded exponential backoff while remaining responsive to
                    // shutdown commands.
                    let wait = Duration::from_millis(backoff);
                    match cmd_rx.recv_timeout(wait) {
                        Ok(LiveCommand::Shutdown(ack)) => {
                            let _ = ack.send(());
                            return;
                        }
                        Ok(LiveCommand::Action(_)) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            backoff = (backoff.saturating_mul(2)).min(config.reconnect_max_ms.max(1));
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                    continue;
                }
            }
        }

        let mut dirty_snapshot = false;
        let mut session_failed: Option<String> = None;
        if let Some(active) = session.as_mut() {
            match active.poll_events(Duration::from_millis(config.poll_interval_ms.max(1))) {
                Ok(events) => {
                    for event in events {
                        match event {
                            X11SessionEvent::Input(input) => {
                                if let Some(input) = translate_input(input) {
                                    update_status(&status, |s| s.input_events += 1);
                                    let _ = event_tx.send(X11LiveEvent::Input(input));
                                }
                            }
                            X11SessionEvent::ExtensionsChanged { status: ext } => {
                                update_status(&status, |s| {
                                    s.extension_status = ext.summary();
                                });
                                for diagnostic in ext.diagnostics {
                                    let _ = event_tx
                                        .send(X11LiveEvent::Diagnostic(diagnostic));
                                }
                                dirty_snapshot = true;
                            }
                            X11SessionEvent::Exposed { .. } => {}
                            X11SessionEvent::SelectionNotify { .. } => {
                                // Selection converted: re-read text lazily via
                                // dirty snapshot (session caches clipboard).
                                dirty_snapshot = true;
                            }
                            X11SessionEvent::KeyboardMapUpdated { .. } => {
                                dirty_snapshot = true;
                            }
                            _ => dirty_snapshot = true,
                        }
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    session_failed = Some(message);
                }
            }
        }
        if let Some(error) = session_failed {
            if let Some(mut active) = session.take() {
                active.disconnect();
            }
            update_status(&status, |s| {
                s.connected = false;
                s.last_error = error.clone();
            });
            let still_reconnect = config.reconnect;
            let snapshot = X11LiveSnapshot {
                display: display.clone(),
                connected: false,
                error,
                reconnect_count,
                ..X11LiveSnapshot::default()
            };
            let _ = event_tx.send(X11LiveEvent::Snapshot(Box::new(snapshot)));
            if !still_reconnect {
                match cmd_rx.recv() {
                    Ok(LiveCommand::Shutdown(ack)) => {
                        let _ = ack.send(());
                        return;
                    }
                    _ => return,
                }
            }
            continue;
        }
        if dirty_snapshot {
            if let Some(active) = session.as_ref() {
                let snapshot = snapshot_from_session(active, &display, reconnect_count);
                update_status(&status, |s| s.snapshots_sent += 1);
                let _ = event_tx.send(X11LiveEvent::Snapshot(Box::new(snapshot)));
            }
        }
        let _ = running;
        running = true;
    }
}

fn update_status(status: &Arc<Mutex<X11LiveStatus>>, f: impl FnOnce(&mut X11LiveStatus)) {
    if let Ok(mut guard) = status.lock() {
        f(&mut guard);
    }
}

fn translate_input(input: X11InputEvent) -> Option<X11LiveInput> {
    Some(match input {
        X11InputEvent::KeyPress(key) => X11LiveInput::Key {
            keycode: key.keycode,
            time: key.time,
            state: key.state,
            pressed: true,
            keysym: key.keysym,
            base_keysym: key.base_keysym,
        },
        X11InputEvent::KeyRelease(key) => X11LiveInput::Key {
            keycode: key.keycode,
            time: key.time,
            state: key.state,
            pressed: false,
            keysym: key.keysym,
            base_keysym: key.base_keysym,
        },
        X11InputEvent::ButtonPress(pointer) => X11LiveInput::Button {
            button: pointer.button,
            time: pointer.time,
            x: pointer.root_x,
            y: pointer.root_y,
            state: pointer.state,
            pressed: true,
        },
        X11InputEvent::ButtonRelease(pointer) => X11LiveInput::Button {
            button: pointer.button,
            time: pointer.time,
            x: pointer.root_x,
            y: pointer.root_y,
            state: pointer.state,
            pressed: false,
        },
        X11InputEvent::Motion(pointer) => X11LiveInput::Motion {
            time: pointer.time,
            x: pointer.root_x,
            y: pointer.root_y,
            state: pointer.state,
        },
        X11InputEvent::FocusIn { window } => X11LiveInput::Focus {
            window,
            focused: true,
        },
        X11InputEvent::FocusOut { window } => X11LiveInput::Focus {
            window,
            focused: false,
        },
        X11InputEvent::RawKey {
            keycode,
            time,
            pressed,
            state,
        } => X11LiveInput::RawKey {
            keycode,
            time,
            pressed,
            state,
        },
        X11InputEvent::RawButton {
            button,
            time,
            pressed,
            x,
            y,
            state,
        } => X11LiveInput::RawButton {
            button,
            time,
            pressed,
            x,
            y,
            state,
        },
        X11InputEvent::RawMotion { time, x, y, state } => X11LiveInput::RawMotion {
            time,
            x,
            y,
            state,
        },
        X11InputEvent::TouchBegin {
            slot,
            time,
            x,
            y,
            window,
        } => X11LiveInput::TouchBegin {
            slot,
            time,
            x,
            y,
            window,
        },
        X11InputEvent::TouchUpdate { slot, time, x, y } => X11LiveInput::TouchUpdate {
            slot,
            time,
            x,
            y,
        },
        X11InputEvent::TouchEnd { slot, time } => X11LiveInput::TouchEnd { slot, time },
        X11InputEvent::Wheel {
            time,
            x,
            y,
            dx,
            dy,
            state,
        } => X11LiveInput::Wheel {
            time,
            x,
            y,
            dx,
            dy,
            state,
        },
        X11InputEvent::Enter { .. } | X11InputEvent::Leave { .. } => return None,
    })
}

fn runtime_keyboard_map(map: &X11KeyboardMap) -> X11RuntimeKeyboardMap {
    X11RuntimeKeyboardMap {
        keysyms: map.keysyms.clone(),
        altgr_bit: if map.altgr_mask != 0 { map.altgr_mask } else { 0x80 },
    }
}

fn window_type_name(window_type: WindowType) -> &'static str {
    match window_type {
        WindowType::Normal => "normal",
        WindowType::Desktop => "desktop",
        WindowType::Dock => "dock",
        WindowType::Dialog => "dialog",
        WindowType::Toolbar => "toolbar",
        WindowType::Utility => "utility",
        WindowType::Splash => "splash",
        WindowType::Notification => "notification",
        WindowType::Menu => "menu",
        WindowType::Other(_) => "other",
    }
}

fn window_type_from_name(name: &str) -> WindowType {
    match name.trim().to_ascii_lowercase().as_str() {
        "desktop" => WindowType::Desktop,
        "dock" | "panel" | "bar" => WindowType::Dock,
        "dialog" => WindowType::Dialog,
        "toolbar" => WindowType::Toolbar,
        "utility" => WindowType::Utility,
        "splash" => WindowType::Splash,
        "notification" => WindowType::Notification,
        "menu" => WindowType::Menu,
        _ => WindowType::Normal,
    }
}

fn snapshot_from_session(
    session: &X11Session,
    display: &str,
    reconnect_count: u32,
) -> X11LiveSnapshot {
    let state = session.state();
    let server_name = session
        .client()
        .map(|client| {
            let setup = client.setup();
            if setup.vendor.is_empty() {
                display.to_string()
            } else {
                format!("{} ({} {})", display, setup.vendor, setup.release)
            }
        })
        .unwrap_or_else(|| display.to_string());
    let screens = if state.outputs.is_empty() {
        state
            .screens
            .iter()
            .map(|screen| X11HeadlessScreen {
                name: format!("X11-{}", screen.number),
                x: 0,
                y: 0,
                width: screen.width as u32,
                height: screen.height as u32,
                scale: 1.0,
                primary: screen.number == 0,
                refresh_mhz: 0,
                rotation: 0,
                output_id: 0,
                crtc_id: 0,
            })
            .collect()
    } else {
        state
            .outputs
            .iter()
            .map(|output| X11HeadlessScreen {
                name: output.name.clone(),
                x: output.geometry.x as i32,
                y: output.geometry.y as i32,
                width: output.geometry.width as u32,
                height: output.geometry.height as u32,
                scale: 1.0,
                primary: output.primary,
                refresh_mhz: output.refresh_mhz,
                rotation: output.rotation,
                output_id: output.output_id,
                crtc_id: output.crtc_id,
            })
            .collect()
    };
    let windows = state
        .windows
        .values()
        .map(|window| {
            let mut properties = BTreeMap::new();
            properties.insert(
                "_NET_WM_WINDOW_TYPE".to_string(),
                window_type_name(window.window_type).to_string(),
            );
            if window.sticky {
                properties.insert("_NET_WM_STATE".to_string(), "sticky".to_string());
            }
            if let Some(strut) = window.strut {
                properties.insert(
                    "_NET_WM_STRUT".to_string(),
                    format!("{},{},{},{}", strut.0, strut.1, strut.2, strut.3),
                );
            }
            X11HeadlessWindow {
                id: window.id,
                parent: window.parent,
                title: window.title.clone(),
                class_name: window.class_name.clone(),
                instance_name: window.instance_name.clone(),
                app_id: if window.instance_name.is_empty() {
                    window.class_name.clone()
                } else {
                    window.instance_name.clone()
                },
                window_type: window_type_name(window.window_type).to_string(),
                workspace: window.workspace.filter(|workspace| *workspace != u32::MAX),
                mapped: window.mapped,
                override_redirect: window.override_redirect,
                x: window.geometry.x as i32,
                y: window.geometry.y as i32,
                width: window.geometry.width as u32,
                height: window.geometry.height as u32,
                pid: window.pid,
                properties,
            }
        })
        .collect();
    let atoms = state
        .atoms
        .entries()
        .map(|(name, atom)| (name.to_string(), atom))
        .collect();
    let mut diagnostics = state.extensions.diagnostics.clone();
    if let Some(error) = &state.last_error {
        diagnostics.push(error.to_string());
    }
    X11LiveSnapshot {
        display: display.to_string(),
        server_name,
        connected: session.is_connected(),
        error: String::new(),
        reconnect_count,
        screens,
        windows,
        active_window: state.active_window,
        current_workspace: state.current_workspace,
        workspace_count: state.number_of_desktops.max(1),
        atoms,
        root_properties: state.root_properties.clone(),
        extension_status: state.extensions.summary(),
        diagnostics,
        keyboard_map: runtime_keyboard_map(&state.keyboard_map),
        randr_output_properties: state.randr_output_properties.clone(),
        selection_clipboard: state.selection_clipboard.clone(),
        selection_primary: state.selection_primary.clone(),
    }
}

fn apply_action(
    session: &mut X11Session,
    action: X11HeadlessAction,
    event_tx: &Sender<X11LiveEvent>,
    status: &Arc<Mutex<X11LiveStatus>>,
) {
    let result = execute_action(session, action);
    match result {
        Ok(()) => update_status(status, |s| s.actions_executed += 1),
        Err(error) => {
            let message = format!("X11 action failed: {error}");
            update_status(status, |s| s.last_error = message.clone());
            let _ = event_tx.send(X11LiveEvent::Diagnostic(message));
        }
    }
}

fn execute_action(session: &mut X11Session, action: X11HeadlessAction) -> Result<(), X11Error> {
    match action {
        X11HeadlessAction::Connect { display } => {
            let _ = display;
            session.reconnect()
        }
        X11HeadlessAction::Disconnect => {
            session.disconnect();
            Ok(())
        }
        X11HeadlessAction::Reconnect => session.reconnect(),
        X11HeadlessAction::CreateWindow {
            window: _,
            parent,
            x,
            y,
            width,
            height,
            title,
            class_name,
            window_type,
            override_redirect,
            workspace,
        } => {
            let mut spec = X11WindowSpec::new(width.max(1) as u16, height.max(1) as u16);
            let root = session.state().root_window().unwrap_or(0);
            spec.parent = (parent != 0 && parent != root).then_some(parent);
            spec.x = x as i16;
            spec.y = y as i16;
            spec.override_redirect = override_redirect;
            spec.title = Some(title);
            spec.instance_name = Some("kani".to_string());
            spec.class_name = Some(class_name);
            spec.window_type = window_type_from_name(&window_type);
            spec.apply_window_type = true;
            spec.workspace = workspace;
            spec.class = WindowClass::InputOutput;
            let _id = session.create_window(&spec)?;
            Ok(())
        }
        X11HeadlessAction::MapWindow { window } => session.map_window(window),
        X11HeadlessAction::UnmapWindow { window } => session.unmap_window(window),
        X11HeadlessAction::ConfigureWindow {
            window,
            x,
            y,
            width,
            height,
        } => session.configure_window(window, x as i16, y as i16, width as u16, height as u16),
        X11HeadlessAction::DestroyWindow { window } => session.destroy_window(window),
        X11HeadlessAction::ChangeProperty {
            window,
            property,
            value,
        } => {
            if matches!(property.as_str(), "WM_NAME" | "_NET_WM_NAME") {
                session.set_title(window, &value)
            } else if property == "_NET_WM_DESKTOP" {
                let workspace = value.trim().parse::<u32>().ok();
                session.set_workspace(window, workspace)
            } else {
                session.set_property_string(window, &property, "UTF8_STRING", &value)
            }
        }
        X11HeadlessAction::SetWorkspace { window, workspace } => {
            session.set_workspace(window, workspace)
        }
        X11HeadlessAction::ActivateWindow { window } => session.activate_window(window),
        X11HeadlessAction::SetCurrentWorkspace { workspace } => {
            let events = session.state_mut().set_current_workspace(workspace);
            let _ = events;
            session.flush_actions()
        }
        X11HeadlessAction::SetWorkspaceCount { count } => {
            session.state_mut().number_of_desktops = count.max(1);
            session.state_mut().queue_root_ewmh_properties();
            session.flush_actions()
        }
        X11HeadlessAction::SendEvent {
            destination,
            message_type,
        } => {
            let protocols = session.intern_atom("WM_PROTOCOLS", false)?;
            let delete = session.intern_atom("WM_DELETE_WINDOW", false)?;
            let event = if message_type == "WM_DELETE_WINDOW" {
                encode_client_message_longs(destination, protocols, [delete, 0, 0, 0, 0])
            } else {
                let atom = session.intern_atom(&message_type, false)?;
                encode_client_message_longs(destination, atom, [0, 0, 0, 0, 0])
            };
            session.send_event(destination, 0, false, event)
        }
        X11HeadlessAction::InternAtom { name } => {
            let _ = session.intern_atom(&name, false)?;
            Ok(())
        }
        X11HeadlessAction::ConvertSelection { selection } => {
            session.request_selection_text(&selection, 0)
        }
        X11HeadlessAction::UpdatePanelStack { .. }
        | X11HeadlessAction::UpdateDimensionsSlot { .. }
        | X11HeadlessAction::OnScreenVirtualGeometryChanged { .. } => Ok(()),
    }
}


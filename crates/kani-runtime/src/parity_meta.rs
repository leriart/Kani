// SPDX-License-Identifier: AGPL-3.0-only
//! Generated from the Quickshell 0.3.2 API fixture. Merges every exported
//! type and member into the runtime engine so metadata never drifts from
//! the parity matrix; behavioural modules refine kinds and install hooks.

use qml_runtime::{Engine, MethodMeta, PropertyMeta, QmlValue, SignalMeta, TypeMetadata};
use qml_syntax::PropertyKind;

pub(crate) struct FixtureType {
    pub name: &'static str,
    pub properties: &'static [(&'static str, bool, bool)],
    pub signals: &'static [&'static str],
    pub methods: &'static [&'static str],
}

pub(crate) static FIXTURE_TYPES: &[FixtureType] = &[
    // Quickshell
    FixtureType {
        name: "BoundComponent",
        properties: &[("bindValues", false, false), ("implicitHeight", true, false), ("implicitWidth", true, false), ("item", true, false), ("source", false, false), ("sourceComponent", false, false)],
        signals: &["bindValuesChanged", "loaded", "sourceChanged", "sourceComponentChanged"],
        methods: &["onComponentDestroyed", "onIncubationCompleted", "onIncubationFailed", "updateImplicitSize", "updateSize"],
    },
    FixtureType {
        name: "ColorQuantizer",
        properties: &[("colors", true, true), ("depth", false, false), ("imageRect", false, false), ("rescaleSize", false, false), ("source", false, false)],
        signals: &["colorsChanged", "depthChanged", "imageRectChanged", "rescaleSizeChanged", "sourceChanged"],
        methods: &["operationFinished"],
    },
    FixtureType {
        name: "DesktopAction",
        properties: &[("command", false, true), ("execString", false, false), ("icon", false, false), ("id", false, false)],
        signals: &["commandChanged", "execStringChanged", "iconChanged", "nameChanged"],
        methods: &["execute"],
    },
    FixtureType {
        name: "DesktopEntries",
        properties: &[("applications", true, false)],
        signals: &["applicationsChanged"],
        methods: &["byId", "heuristicLookup"],
    },
    FixtureType {
        name: "DesktopEntry",
        properties: &[("actions", true, false), ("categories", false, true), ("command", false, true), ("comment", false, false), ("execString", false, false), ("genericName", false, false), ("icon", false, false), ("id", false, false), ("keywords", false, true), ("noDisplay", false, false), ("runInTerminal", false, false), ("startupClass", false, false), ("workingDirectory", false, false)],
        signals: &["categoriesChanged", "commandChanged", "commentChanged", "execStringChanged", "genericNameChanged", "iconChanged", "keywordsChanged", "nameChanged", "noDisplayChanged", "runInTerminalChanged", "startupClassChanged", "workingDirectoryChanged"],
        methods: &["execute"],
    },
    FixtureType {
        name: "EasingCurve",
        properties: &[("curve", false, false)],
        signals: &["curveChanged"],
        methods: &["interpolate", "valueAt"],
    },
    FixtureType {
        name: "Edges",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "ElapsedTimer",
        properties: &[],
        signals: &[],
        methods: &["elapsed", "elapsedMs", "elapsedNs", "restart", "restartMs", "restartNs"],
    },
    FixtureType {
        name: "Intersection",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "LazyLoader",
        properties: &[("active", false, false), ("activeAsync", false, false), ("component", false, false), ("item", true, false), ("loading", false, false), ("source", false, false)],
        signals: &["activeChanged", "componentChanged", "itemChanged", "loadingChanged", "sourceChanged"],
        methods: &["onComponentDestroyed", "onIncubationCompleted", "onIncubationFailed"],
    },
    FixtureType {
        name: "ObjectModel",
        properties: &[("values", true, false)],
        signals: &["objectInsertedPost", "objectRemovedPost", "objectRemovedPre", "valuesChanged"],
        methods: &["indexOf"],
    },
    FixtureType {
        name: "PersistentProperties",
        properties: &[],
        signals: &["loaded", "reloaded"],
        methods: &[],
    },
    FixtureType {
        name: "PopupAdjustment",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "PopupAnchor",
        properties: &[("adjustment", false, false), ("edges", false, false), ("gravity", false, false), ("item", false, false), ("margins", false, false), ("rect", false, false), ("window", false, false)],
        signals: &["adjustmentChanged", "anchoring", "backingWindowVisibilityChanged", "edgesChanged", "gravityChanged", "itemChanged", "marginsChanged", "rectChanged", "windowChanged", "windowRectChanged"],
        methods: &["onItemDestroyed", "onItemWindowChanged", "onWindowDestroyed", "updateAnchor"],
    },
    FixtureType {
        name: "QsMenuAnchor",
        properties: &[("anchor", true, false), ("menu", false, false), ("visible", true, false)],
        signals: &["closed", "menuChanged", "opened", "visibleChanged"],
        methods: &["close", "onMenuChanged", "onMenuDestroyed", "open"],
    },
    FixtureType {
        name: "QsMenuButtonType",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "QsMenuEntry",
        properties: &[("buttonType", true, false), ("checkState", true, false), ("enabled", true, false), ("hasChildren", true, false), ("icon", true, false), ("isSeparator", true, false), ("text", true, false)],
        signals: &["buttonTypeChanged", "checkStateChanged", "closed", "enabledChanged", "hasChildrenChanged", "iconChanged", "isSeparatorChanged", "opened", "textChanged", "triggered"],
        methods: &["display"],
    },
    FixtureType {
        name: "QsMenuHandle",
        properties: &[],
        signals: &["menuChanged"],
        methods: &[],
    },
    FixtureType {
        name: "QsMenuOpener",
        properties: &[("children", true, false), ("menu", false, false)],
        signals: &["childrenChanged", "menuChanged"],
        methods: &["onMenuDestroyed"],
    },
    FixtureType {
        name: "Quickshell",
        properties: &[("appId", true, false), ("cacheDir", true, false), ("clipboardText", false, false), ("configDir", true, false), ("dataDir", true, false), ("instanceId", true, false), ("launchTime", true, false), ("processId", true, false), ("screens", true, true), ("shellDir", true, false), ("shellId", true, false), ("shellRoot", true, false), ("stateDir", true, false), ("watchFiles", false, false), ("workingDirectory", false, false)],
        signals: &["clipboardTextChanged", "lastWindowClosed", "reloadCompleted", "screensChanged", "watchFilesChanged", "workingDirectoryChanged"],
        methods: &["cachePath", "configPath", "dataPath", "env", "execDetached", "hasQtVersion", "hasThemeIcon", "hasVersion", "iconPath", "inhibitReloadPopup", "onClipboardChanged", "reload", "shellPath", "statePath"],
    },
    FixtureType {
        name: "QuickshellSettings",
        properties: &[("watchFiles", false, false), ("workingDirectory", false, false)],
        signals: &["lastWindowClosed", "watchFilesChanged", "workingDirectoryChanged"],
        methods: &[],
    },
    FixtureType {
        name: "Region",
        properties: &[("bottomLeftRadius", false, false), ("bottomRightRadius", false, false), ("intersection", false, false), ("item", false, false), ("regions", true, true), ("shape", false, false), ("topLeftRadius", false, false), ("topRightRadius", false, false), ("x", false, false)],
        signals: &["bottomLeftRadiusChanged", "bottomRightRadiusChanged", "changed", "childrenChanged", "heightChanged", "intersectionChanged", "itemChanged", "radiusChanged", "shapeChanged", "topLeftRadiusChanged", "topRightRadiusChanged", "widthChanged", "xChanged", "yChanged"],
        methods: &["onChildDestroyed", "onItemDestroyed"],
    },
    FixtureType {
        name: "RegionShape",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "Reloadable",
        properties: &[],
        signals: &[],
        methods: &["onGenerationDestroyed", "onReloadFinished"],
    },
    FixtureType {
        name: "Retainable",
        properties: &[("retained", true, false)],
        signals: &["aboutToDestroy", "dropped", "retainedChanged"],
        methods: &["forceUnlock", "lock", "unlock"],
    },
    FixtureType {
        name: "RetainableLock",
        properties: &[("locked", false, false), ("object", false, false), ("retained", true, false)],
        signals: &["aboutToDestroy", "dropped", "lockedChanged", "objectChanged", "retainedChanged"],
        methods: &["onObjectDestroyed"],
    },
    FixtureType {
        name: "Scope",
        properties: &[("children", true, true)],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "ScriptModel",
        properties: &[("objectProp", false, false), ("values", false, false)],
        signals: &["objectPropChanged", "valuesChanged"],
        methods: &[],
    },
    FixtureType {
        name: "ShellRoot",
        properties: &[("settings", true, false)],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "ShellScreen",
        properties: &[("devicePixelRatio", true, false), ("height", true, false), ("logicalPixelDensity", true, false), ("model", true, false), ("name", true, false), ("orientation", true, false), ("physicalPixelDensity", true, false), ("primaryOrientation", true, false), ("serialNumber", true, false), ("width", true, false), ("x", true, false), ("y", true, false)],
        signals: &["geometryChanged", "logicalPixelDensityChanged", "orientationChanged", "physicalPixelDensityChanged", "primaryOrientationChanged"],
        methods: &["screenDestroyed", "toString"],
    },
    FixtureType {
        name: "Singleton",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "SystemClock",
        properties: &[("date", true, false), ("enabled", false, false), ("hours", true, false), ("minutes", true, false), ("precision", false, false), ("seconds", true, false)],
        signals: &["dateChanged", "enabledChanged", "precisionChanged"],
        methods: &["onTimeout"],
    },
    FixtureType {
        name: "TransformWatcher",
        properties: &[("a", false, false), ("b", false, false), ("commonParent", false, false), ("transform", true, false)],
        signals: &["aChanged", "bChanged", "commonParentChanged", "transformChanged"],
        methods: &["aDestroyed", "bDestroyed", "itemDestroyed", "recalcChains"],
    },
    FixtureType {
        name: "Variants",
        properties: &[("delegate", false, false), ("instances", true, true)],
        signals: &["instancesChanged", "modelChanged"],
        methods: &[],
    },
    FixtureType {
        name: "box",
        properties: &[("x", false, false)],
        signals: &[],
        methods: &["Box"],
    },
    FixtureType {
        name: "margins",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    // Quickshell.Bluetooth
    FixtureType {
        name: "Bluetooth",
        properties: &[("adapters", true, false), ("defaultAdapter", true, false), ("devices", true, false)],
        signals: &["defaultAdapterChanged"],
        methods: &[],
    },
    FixtureType {
        name: "BluetoothAdapter",
        properties: &[("adapterId", true, false), ("dbusPath", true, false), ("devices", true, false), ("discoverable", false, false), ("discoverableTimeout", false, false), ("discovering", false, false), ("enabled", false, false), ("name", true, false), ("pairable", false, false), ("pairableTimeout", false, false), ("state", true, false)],
        signals: &["discoverableChanged", "discoverableTimeoutChanged", "discoveringChanged", "enabledChanged", "nameChanged", "pairableChanged", "pairableTimeoutChanged", "stateChanged"],
        methods: &[],
    },
    FixtureType {
        name: "BluetoothAdapterState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "BluetoothDevice",
        properties: &[("adapter", true, false), ("address", true, false), ("battery", true, false), ("batteryAvailable", true, false), ("blocked", false, false), ("bonded", true, false), ("connected", false, false), ("dbusPath", true, false), ("deviceName", true, false), ("icon", true, false), ("name", false, false), ("paired", true, false), ("pairing", true, false), ("state", true, false), ("trusted", false, false), ("wakeAllowed", false, false)],
        signals: &["adapterChanged", "addressChanged", "batteryAvailableChanged", "batteryChanged", "blockedChanged", "bondedChanged", "connectedChanged", "deviceNameChanged", "iconChanged", "nameChanged", "pairedChanged", "pairingChanged", "stateChanged", "trustedChanged", "wakeAllowedChanged"],
        methods: &["cancelPair", "connect", "disconnect", "forget", "pair"],
    },
    FixtureType {
        name: "BluetoothDeviceState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    // Quickshell.DBusMenu
    FixtureType {
        name: "DBusMenuHandle",
        properties: &[("menu", true, false)],
        signals: &["iconThemePathChanged"],
        methods: &["onItemPropertiesUpdated", "onLayoutUpdated"],
    },
    FixtureType {
        name: "DBusMenuItem",
        properties: &[("menuHandle", true, false)],
        signals: &["layoutUpdated"],
        methods: &["sendClosed", "sendOpened", "sendTriggered", "updateLayout"],
    },
    // Quickshell.Hyprland._FocusGrab
    FixtureType {
        name: "HyprlandFocusGrab",
        properties: &[("active", false, false), ("windows", false, false)],
        signals: &["activeChanged", "cleared", "windowsChanged"],
        methods: &["onGrabActivated", "onGrabCleared", "onProxyConnected"],
    },
    // Quickshell.Hyprland._GlobalShortcuts
    FixtureType {
        name: "GlobalShortcut",
        properties: &[("appid", false, false), ("description", false, false), ("name", false, false), ("pressed", true, false), ("triggerDescription", false, false)],
        signals: &["appidChanged", "descriptionChanged", "nameChanged", "pressed", "pressedChanged", "released", "triggerDescriptionChanged"],
        methods: &["onPressed", "onReleased"],
    },
    // Quickshell.Hyprland._Ipc
    FixtureType {
        name: "Hyprland",
        properties: &[("activeToplevel", true, false), ("eventSocketPath", true, false), ("focusedMonitor", true, false), ("focusedWorkspace", true, false), ("monitors", true, false), ("requestSocketPath", true, false), ("toplevels", true, false), ("usingLua", true, false), ("workspaces", true, false)],
        signals: &["activeToplevelChanged", "focusedMonitorChanged", "focusedWorkspaceChanged", "rawEvent", "usingLuaChanged"],
        methods: &["dispatch", "monitorFor", "refreshMonitors", "refreshToplevels", "refreshWorkspaces"],
    },
    FixtureType {
        name: "HyprlandEvent",
        properties: &[("data", true, false), ("name", true, false)],
        signals: &[],
        methods: &["parse"],
    },
    FixtureType {
        name: "HyprlandMonitor",
        properties: &[("activeWorkspace", true, false), ("description", true, false), ("focused", true, false), ("height", true, false), ("id", true, false), ("lastIpcObject", true, false), ("name", true, false), ("scale", true, false), ("width", true, false), ("x", true, false), ("y", true, false)],
        signals: &["activeWorkspaceChanged", "descriptionChanged", "focusedChanged", "heightChanged", "idChanged", "lastIpcObjectChanged", "nameChanged", "scaleChanged", "widthChanged", "xChanged", "yChanged"],
        methods: &["onActiveWorkspaceDestroyed"],
    },
    FixtureType {
        name: "HyprlandToplevel",
        properties: &[("activated", true, false), ("address", true, false), ("handle", true, false), ("lastIpcObject", true, false), ("monitor", true, false), ("title", true, false), ("urgent", true, false), ("wayland", true, false), ("workspace", true, false)],
        signals: &["activatedChanged", "addressChanged", "hyprlandHandleChanged", "lastIpcObjectChanged", "monitorChanged", "titleChanged", "urgentChanged", "waylandHandleChanged", "workspaceChanged"],
        methods: &["onActivatedChanged"],
    },
    FixtureType {
        name: "HyprlandWorkspace",
        properties: &[("active", true, false), ("focused", true, false), ("hasFullscreen", true, false), ("id", true, false), ("lastIpcObject", true, false), ("monitor", true, false), ("name", true, false), ("toplevels", true, false), ("urgent", true, false)],
        signals: &["activeChanged", "focusedChanged", "hasFullscreenChanged", "idChanged", "lastIpcObjectChanged", "monitorChanged", "nameChanged", "urgentChanged"],
        methods: &["activate", "onMonitorDestroyed", "updateUrgent"],
    },
    // Quickshell.Hyprland._SurfaceExtensions
    FixtureType {
        name: "HyprlandWindow",
        properties: &[("opacity", false, false), ("visibleMask", false, false)],
        signals: &["opacityChanged", "visibleMaskChanged"],
        methods: &["onProxyWindowDestroyed", "onVisibleMaskDestroyed", "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed", "onWaylandWindowDestroyed", "onWindowConnected", "onWindowPolished", "onWindowVisibleChanged", "updateVisibleMask"],
    },
    // Quickshell.I3._Ipc
    FixtureType {
        name: "I3",
        properties: &[("focusedMonitor", true, false), ("focusedWorkspace", true, false), ("monitors", true, false), ("socketPath", true, false), ("workspaces", true, false)],
        signals: &["connected", "focusedMonitorChanged", "focusedWorkspaceChanged", "rawEvent"],
        methods: &["dispatch", "findMonitorByName", "monitorFor", "refreshMonitors", "refreshWorkspaces"],
    },
    FixtureType {
        name: "I3Event",
        properties: &[("data", true, false), ("type", true, false)],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "I3IpcListener",
        properties: &[("subscriptions", false, true)],
        signals: &["ipcEvent", "subscriptionsChanged"],
        methods: &[],
    },
    FixtureType {
        name: "I3Monitor",
        properties: &[("activeWorkspace", true, false), ("focused", true, false), ("focusedWorkspace", true, false), ("height", true, false), ("id", true, false), ("lastIpcObject", true, false), ("name", true, false), ("power", true, false), ("scale", true, false), ("width", true, false), ("x", true, false), ("y", true, false)],
        signals: &["activeWorkspaceChanged", "focusedChanged", "heightChanged", "idChanged", "lastIpcObjectChanged", "nameChanged", "powerChanged", "scaleChanged", "widthChanged", "xChanged", "yChanged"],
        methods: &["onActiveWorkspaceDestroyed"],
    },
    FixtureType {
        name: "I3Workspace",
        properties: &[("active", true, false), ("focused", true, false), ("id", true, false), ("lastIpcObject", true, false), ("monitor", true, false), ("name", true, false), ("num", true, false), ("number", true, false), ("urgent", true, false)],
        signals: &["activeChanged", "focusedChanged", "idChanged", "lastIpcObjectChanged", "monitorChanged", "nameChanged", "numberChanged", "urgentChanged"],
        methods: &["activate", "onMonitorDestroyed"],
    },
    // Quickshell.Io
    FixtureType {
        name: "DataStream",
        properties: &[("parser", false, false)],
        signals: &["readerChanged"],
        methods: &["onBytesAvailable", "onReaderDestroyed"],
    },
    FixtureType {
        name: "DataStreamParser",
        properties: &[],
        signals: &["read"],
        methods: &[],
    },
    FixtureType {
        name: "FileViewAdapter",
        properties: &[],
        signals: &["adapterUpdated"],
        methods: &["onDataChanged"],
    },
    FixtureType {
        name: "FileViewError",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "FileViewInternal",
        properties: &[("__blockAllReads", false, false), ("__blockLoading", false, false), ("__data", true, false), ("__path", false, false), ("__preload", false, false), ("__printErrors", false, false), ("__text", true, false), ("adapter", false, false), ("atomicWrites", false, false), ("blockWrites", false, false), ("loaded", true, false), ("watchChanges", false, false)],
        signals: &["adapterChanged", "adapterUpdated", "atomicWritesChanged", "blockAllReadsChanged", "blockLoadingChanged", "blockWritesChanged", "dataChanged", "fileChanged", "internalDataChanged", "internalTextChanged", "loaded", "loadedOrAsyncChanged", "pathChanged", "preloadChanged", "printErrorsChanged", "saved", "textChanged", "watchChangesChanged"],
        methods: &["onAdapterDestroyed", "operationFinished", "reload", "setText", "waitForJob", "writeAdapter"],
    },
    FixtureType {
        name: "IpcHandler",
        properties: &[("enabled", false, false), ("target", false, false)],
        signals: &["enabledChanged", "targetChanged"],
        methods: &["onSignalTriggered"],
    },
    FixtureType {
        name: "JsonAdapter",
        properties: &[],
        signals: &[],
        methods: &["onPropertyChanged"],
    },
    FixtureType {
        name: "JsonObject",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "Process",
        properties: &[("clearEnvironment", false, false), ("command", false, true), ("environment", false, false), ("processId", true, false), ("running", false, false), ("stderr", false, false), ("stdinEnabled", false, false), ("stdout", false, false), ("workingDirectory", false, false)],
        signals: &["commandChanged", "environmentChanged", "environmentClearChanged", "processIdChanged", "runningChanged", "started", "stderrParserChanged", "stdinEnabledChanged", "stdoutParserChanged", "workingDirectoryChanged"],
        methods: &["exec", "onErrorOccurred", "onGlobalWorkingDirectoryChanged", "onStarted", "onStderrParserDestroyed", "onStderrReadyRead", "onStdoutParserDestroyed", "onStdoutReadyRead", "signal", "startDetached", "write"],
    },
    FixtureType {
        name: "Socket",
        properties: &[("connected", false, false), ("path", false, false)],
        signals: &["connectionStateChanged", "error", "pathChanged"],
        methods: &["flush", "onSocketConnected", "onSocketDisconnected", "write"],
    },
    FixtureType {
        name: "SocketServer",
        properties: &[("active", false, false), ("handler", false, false), ("path", false, false)],
        signals: &["activeStatusChanged", "handlerChanged", "pathChanged"],
        methods: &["onNewConnection"],
    },
    FixtureType {
        name: "SplitParser",
        properties: &[("splitMarker", false, false)],
        signals: &["splitMarkerChanged"],
        methods: &[],
    },
    FixtureType {
        name: "StdioCollector",
        properties: &[("data", true, false), ("text", true, false), ("waitForEnd", false, false)],
        signals: &["dataChanged", "streamFinished", "waitForEndChanged"],
        methods: &[],
    },
    FixtureType {
        name: "processContext",
        properties: &[("clearEnvironment", false, false), ("command", false, true), ("environment", false, false), ("workingDirectory", false, false)],
        signals: &[],
        methods: &[],
    },
    // Quickshell.Networking
    FixtureType {
        name: "ConnectionFailReason",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "ConnectionState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "DeviceType",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "Network",
        properties: &[("connected", true, false), ("device", true, false), ("known", true, false), ("name", true, false), ("nmSettings", true, false), ("state", true, false), ("stateChanging", true, false)],
        signals: &["connectedChanged", "connectionFailed", "knownChanged", "nameChanged", "nmSettingsChanged", "requestConnect", "requestDisconnect", "requestForget", "stateChanged", "stateChangingChanged"],
        methods: &["connect", "disconnect", "forget"],
    },
    FixtureType {
        name: "NetworkBackendType",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "NetworkConnectivity",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "NetworkDevice",
        properties: &[("address", true, false), ("autoconnect", false, false), ("connected", true, false), ("name", true, false), ("networks", true, false), ("nmManaged", false, false), ("state", true, false), ("type", true, false)],
        signals: &["addressChanged", "autoconnectChanged", "connectedChanged", "nameChanged", "nmManagedChanged", "requestDisconnect", "requestSetNmManaged", "stateChanged"],
        methods: &["disconnect"],
    },
    FixtureType {
        name: "Networking",
        properties: &[("backend", true, false), ("canCheckConnectivity", true, false), ("connectivity", true, false), ("connectivityCheckEnabled", false, false), ("devices", true, false), ("wifiEnabled", false, false), ("wifiHardwareEnabled", true, false)],
        signals: &["canCheckConnectivityChanged", "connectivityChanged", "connectivityCheckEnabledChanged", "wifiEnabledChanged", "wifiHardwareEnabledChanged"],
        methods: &["checkConnectivity"],
    },
    FixtureType {
        name: "WifiDevice",
        properties: &[("mode", true, false), ("scannerEnabled", false, false)],
        signals: &["modeChanged"],
        methods: &[],
    },
    FixtureType {
        name: "WifiDeviceMode",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "WifiNetwork",
        properties: &[("security", true, false), ("signalStrength", true, false)],
        signals: &["requestConnectWithPsk", "securityChanged", "signalStrengthChanged"],
        methods: &["connectWithPsk"],
    },
    FixtureType {
        name: "WifiSecurityType",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "WiredDevice",
        properties: &[("hasLink", true, false), ("linkSpeed", true, false), ("network", true, false)],
        signals: &["hasLinkChanged", "linkSpeedChanged", "networkChanged"],
        methods: &[],
    },
    // Quickshell.Services.Greetd
    FixtureType {
        name: "Greetd",
        properties: &[("available", true, false), ("state", true, false), ("user", true, false)],
        signals: &["authFailure", "authMessage", "launched", "readyToLaunch", "stateChanged", "userChanged"],
        methods: &["cancelSession", "createSession", "launch"],
    },
    FixtureType {
        name: "GreetdState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    // Quickshell.Services.Mpris
    FixtureType {
        name: "Mpris",
        properties: &[("players", true, false)],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "MprisLoopState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "MprisPlaybackState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "MprisPlayer",
        properties: &[("canControl", true, false), ("canGoNext", true, false), ("canGoPrevious", true, false), ("canPause", true, false), ("canPlay", true, false), ("canQuit", true, false), ("canRaise", true, false), ("canSeek", true, false), ("canSetFullscreen", true, false), ("canTogglePlaying", true, false), ("dbusName", true, false), ("desktopEntry", true, false), ("fullscreen", false, false), ("identity", true, false), ("isPlaying", false, false), ("length", true, false), ("lengthSupported", true, false), ("loopState", false, false), ("loopSupported", true, false), ("maxRate", true, false), ("metadata", true, false), ("minRate", true, false), ("playbackState", false, false), ("position", false, false), ("positionSupported", true, false), ("rate", false, false), ("shuffle", false, false), ("shuffleSupported", true, false), ("supportedMimeTypes", true, true), ("supportedUriSchemes", true, true), ("trackAlbum", true, false), ("trackAlbumArtist", true, false), ("trackArtUrl", true, false), ("trackArtist", true, false), ("trackArtists", true, false), ("trackTitle", true, false), ("uniqueId", true, false), ("volume", false, false), ("volumeSupported", true, false)],
        signals: &["canControlChanged", "canGoNextChanged", "canGoPreviousChanged", "canPauseChanged", "canPlayChanged", "canQuitChanged", "canRaiseChanged", "canSeekChanged", "canSetFullscreenChanged", "canTogglePlayingChanged", "desktopEntryChanged", "fullscreenChanged", "identityChanged", "isPlayingChanged", "lengthChanged", "lengthSupportedChanged", "loopStateChanged", "loopSupportedChanged", "maxRateChanged", "metadataChanged", "minRateChanged", "playbackStateChanged", "positionChanged", "positionSupportedChanged", "postTrackChanged", "rateChanged", "ready", "shuffleChanged", "shuffleSupportedChanged", "supportedMimeTypesChanged", "supportedUriSchemesChanged", "trackAlbumArtistChanged", "trackAlbumChanged", "trackArtUrlChanged", "trackArtistChanged", "trackChanged", "trackTitleChanged", "uniqueIdChanged", "volumeChanged", "volumeSupportedChanged"],
        methods: &["next", "onExportedPositionChanged", "onGetAllFinished", "pause", "play", "previous", "quit", "raise", "stop", "togglePlaying"],
    },
    // Quickshell.Services.Notifications
    FixtureType {
        name: "Notification",
        properties: &[("actions", true, false), ("appIcon", true, false), ("appName", true, false), ("body", true, false), ("desktopEntry", true, false), ("expireTimeout", true, false), ("hasActionIcons", true, false), ("hasInlineReply", true, false), ("hints", true, false), ("id", true, false), ("image", true, false), ("inlineReplyPlaceholder", true, false), ("lastGeneration", true, false), ("resident", true, false), ("summary", true, false), ("tracked", false, false), ("transient", true, false), ("urgency", true, false)],
        signals: &["actionsChanged", "appIconChanged", "appNameChanged", "bodyChanged", "closed", "desktopEntryChanged", "expireTimeoutChanged", "hasActionIconsChanged", "hasInlineReplyChanged", "hintsChanged", "imageChanged", "inlineReplyPlaceholderChanged", "residentChanged", "summaryChanged", "trackedChanged", "transientChanged", "urgencyChanged"],
        methods: &["dismiss", "expire"],
    },
    FixtureType {
        name: "NotificationAction",
        properties: &[("identifier", true, false), ("text", true, false)],
        signals: &["textChanged"],
        methods: &["invoke"],
    },
    FixtureType {
        name: "NotificationServer",
        properties: &[("actionIconsSupported", false, false), ("actionsSupported", false, false), ("bodyHyperlinksSupported", false, false), ("bodyImagesSupported", false, false), ("bodyMarkupSupported", false, false), ("bodySupported", false, false), ("extraHints", false, true), ("imageSupported", false, false), ("inlineReplySupported", false, false), ("keepOnReload", false, false), ("persistenceSupported", false, false), ("trackedNotifications", true, false)],
        signals: &["actionIconsSupportedChanged", "actionsSupportedChanged", "bodyHyperlinksSupportedChanged", "bodyImagesSupportedChanged", "bodyMarkupSupportedChanged", "bodySupportedChanged", "extraHintsChanged", "imageSupportedChanged", "inlineReplySupportedChanged", "keepOnReloadChanged", "notification", "persistenceSupportedChanged", "trackedNotificationsChanged"],
        methods: &[],
    },
    FixtureType {
        name: "NotificationUrgency",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    // Quickshell.Services.Pam
    FixtureType {
        name: "PamContext",
        properties: &[("active", false, false), ("config", false, false), ("configDirectory", false, false), ("message", true, false), ("messageIsError", true, false), ("responseRequired", true, false), ("responseVisible", true, false), ("user", false, false)],
        signals: &["activeChanged", "completed", "configChanged", "configDirectoryChanged", "error", "messageChanged", "messageIsErrorChanged", "pamMessage", "responseRequiredChanged", "responseVisibleChanged", "userChanged"],
        methods: &["abort", "onCompleted", "onError", "onMessage", "start"],
    },
    FixtureType {
        name: "PamError",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "PamResult",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    // Quickshell.Services.Pipewire
    FixtureType {
        name: "Pipewire",
        properties: &[("defaultAudioSink", true, false), ("defaultAudioSource", true, false), ("linkGroups", true, false), ("links", true, false), ("nodes", true, false), ("preferredDefaultAudioSink", false, false), ("preferredDefaultAudioSource", false, false), ("ready", true, false)],
        signals: &["defaultAudioSinkChanged", "defaultAudioSourceChanged", "defaultConfiguredAudioSinkChanged", "defaultConfiguredAudioSourceChanged", "readyChanged"],
        methods: &["onLinkAdded", "onLinkGroupAdded", "onLinkGroupRemoved", "onLinkRemoved", "onNodeAdded", "onNodeRemoved"],
    },
    FixtureType {
        name: "PwAudioChannel",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "PwLink",
        properties: &[("id", true, false), ("source", true, false), ("state", true, false), ("target", true, false)],
        signals: &["stateChanged"],
        methods: &[],
    },
    FixtureType {
        name: "PwLinkGroup",
        properties: &[("source", true, false), ("state", true, false), ("target", true, false)],
        signals: &["stateChanged"],
        methods: &[],
    },
    FixtureType {
        name: "PwLinkState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "PwNode",
        properties: &[("audio", true, false), ("description", true, false), ("id", true, false), ("isSink", true, false), ("isStream", true, false), ("name", true, false), ("nickname", true, false), ("properties", true, false), ("ready", true, false), ("type", true, false)],
        signals: &["propertiesChanged", "readyChanged"],
        methods: &[],
    },
    FixtureType {
        name: "PwNodeAudio",
        properties: &[("channels", true, true), ("muted", false, false), ("volume", false, false), ("volumes", false, true)],
        signals: &["channelsChanged", "mutedChanged", "volumesChanged"],
        methods: &[],
    },
    FixtureType {
        name: "PwNodeLinkTracker",
        properties: &[("linkGroups", true, true), ("node", false, false)],
        signals: &["linkGroupsChanged", "nodeChanged"],
        methods: &["onLinkGroupDestroyed", "onNodeDestroyed"],
    },
    FixtureType {
        name: "PwNodePeakMonitor",
        properties: &[("channels", true, true), ("enabled", false, false), ("node", false, false), ("peak", true, false), ("peaks", true, true)],
        signals: &["channelsChanged", "enabledChanged", "nodeChanged", "peakChanged", "peaksChanged"],
        methods: &["onNodeDestroyed"],
    },
    FixtureType {
        name: "PwNodeType",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "PwObjectTracker",
        properties: &[("objects", false, false)],
        signals: &["objectsChanged"],
        methods: &["objectDestroyed"],
    },
    // Quickshell.Services.Polkit
    FixtureType {
        name: "AuthFlow",
        properties: &[("actionId", true, false), ("cookie", true, false), ("failed", true, false), ("iconName", true, false), ("identities", true, false), ("inputPrompt", true, false), ("isCancelled", true, false), ("isCompleted", true, false), ("isResponseRequired", true, false), ("isSuccessful", true, false), ("message", true, false), ("responseVisible", true, false), ("selectedIdentity", false, false), ("supplementaryIsError", true, false), ("supplementaryMessage", true, false)],
        signals: &["authenticationFailed", "authenticationRequestCancelled", "authenticationSucceeded", "failedChanged", "inputPromptChanged", "isCancelledChanged", "isCompletedChanged", "isResponseRequiredChanged", "isSuccessfulChanged", "responseVisibleChanged", "selectedIdentityChanged", "supplementaryIsErrorChanged", "supplementaryMessageChanged"],
        methods: &["cancelAuthenticationRequest", "completed", "request", "showError", "showInfo", "submit"],
    },
    FixtureType {
        name: "PolkitAgent",
        properties: &[("flow", true, false), ("isActive", true, false), ("path", true, false)],
        signals: &["authenticationRequestStarted", "flowChanged", "isActiveChanged", "isRegisteredChanged"],
        methods: &[],
    },
    // Quickshell.Services.SystemTray
    FixtureType {
        name: "Category",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "Status",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "SystemTray",
        properties: &[("items", true, false)],
        signals: &[],
        methods: &["onItemRegistered", "onItemUnregistered"],
    },
    FixtureType {
        name: "SystemTrayItem",
        properties: &[("category", true, false), ("hasMenu", true, false), ("icon", true, false), ("id", true, false), ("menu", true, false), ("onlyMenu", true, false), ("status", true, false), ("title", true, false), ("tooltipDescription", true, false), ("tooltipTitle", true, false)],
        signals: &["categoryChanged", "hasMenuChanged", "iconChanged", "idChanged", "onlyMenuChanged", "ready", "statusChanged", "titleChanged", "tooltipDescriptionChanged", "tooltipTitleChanged"],
        methods: &["activate", "display", "onGetAllFailed", "onGetAllFinished", "secondaryActivate"],
    },
    // Quickshell.Services.UPower
    FixtureType {
        name: "PowerProfile",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "PowerProfiles",
        properties: &[("degradationReason", true, false), ("hasPerformanceProfile", true, false), ("holds", true, true), ("profile", false, false)],
        signals: &["degradationReasonChanged", "hasPerformanceProfileChanged", "holdsChanged", "profileChanged"],
        methods: &[],
    },
    FixtureType {
        name: "UPower",
        properties: &[("devices", true, false), ("displayDevice", true, false), ("onBattery", true, false)],
        signals: &["onBatteryChanged"],
        methods: &[],
    },
    FixtureType {
        name: "UPowerDevice",
        properties: &[("changeRate", true, false), ("energy", true, false), ("energyCapacity", true, false), ("healthPercentage", true, false), ("healthSupported", true, false), ("iconName", true, false), ("isLaptopBattery", true, false), ("isPresent", true, false), ("model", true, false), ("nativePath", true, false), ("percentage", true, false), ("powerSupply", true, false), ("ready", true, false), ("state", true, false), ("timeToEmpty", true, false), ("timeToFull", true, false), ("type", true, false)],
        signals: &["changeRateChanged", "energyCapacityChanged", "energyChanged", "healthPercentageChanged", "healthSupportedChanged", "iconNameChanged", "isLaptopBatteryChanged", "isPresentChanged", "modelChanged", "nativePathChanged", "percentageChanged", "powerSupplyChanged", "readyChanged", "stateChanged", "timeToEmptyChanged", "timeToFullChanged", "typeChanged"],
        methods: &["onGetAllFinished"],
    },
    FixtureType {
        name: "UPowerDeviceState",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "UPowerDeviceType",
        properties: &[],
        signals: &[],
        methods: &["toString"],
    },
    FixtureType {
        name: "powerProfileHold",
        properties: &[("applicationId", false, false), ("profile", false, false)],
        signals: &[],
        methods: &[],
    },
    // Quickshell.Wayland
    FixtureType {
        name: "WlSessionLock",
        properties: &[("locked", false, false), ("secure", true, false), ("surface", false, false)],
        signals: &["lockStateChanged", "secureStateChanged", "surfaceComponentChanged"],
        methods: &["onScreensChanged", "unlock"],
    },
    FixtureType {
        name: "WlSessionLockSurface",
        properties: &[("color", false, false), ("contentItem", true, false), ("data", true, true), ("height", true, false), ("screen", true, false), ("visible", true, false), ("width", true, false)],
        signals: &["colorChanged", "heightChanged", "screenChanged", "visibleChanged", "widthChanged"],
        methods: &["onHeightChanged", "onScreenDestroyed", "onWidthChanged"],
    },
    // Quickshell.Wayland._BackgroundEffect
    FixtureType {
        name: "BackgroundEffect",
        properties: &[("blurRegion", false, false)],
        signals: &["blurRegionChanged"],
        methods: &["onBlurRegionDestroyed", "onProxyWindowDestroyed", "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed", "onWaylandWindowDestroyed", "onWindowConnected", "onWindowPolished", "onWindowVisibleChanged", "updateBlurRegion"],
    },
    // Quickshell.Wayland._IdleInhibitor
    FixtureType {
        name: "IdleInhibitor",
        properties: &[("enabled", false, false), ("window", false, false)],
        signals: &["enabledChanged", "windowChanged"],
        methods: &["onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed", "onWaylandWindowDestroyed", "onWindowDestroyed", "onWindowVisibilityChanged"],
    },
    // Quickshell.Wayland._IdleNotify
    FixtureType {
        name: "IdleMonitor",
        properties: &[("enabled", false, false), ("isIdle", true, false), ("respectInhibitors", false, false), ("timeout", false, false)],
        signals: &["enabledChanged", "isIdleChanged", "respectInhibitorsChanged", "timeoutChanged"],
        methods: &[],
    },
    // Quickshell.Wayland._Screencopy
    FixtureType {
        name: "ScreencopyView",
        properties: &[("captureSource", false, false), ("constraintSize", false, false), ("hasContent", true, false), ("live", false, false), ("paintCursor", false, false), ("sourceSize", true, false)],
        signals: &["captureSourceChanged", "constraintSizeChanged", "hasContentChanged", "liveChanged", "paintCursorsChanged", "sourceSizeChanged", "stopped"],
        methods: &["captureFrame", "destroyContextWithUpdate", "onBuffersReady", "onCaptureSourceDestroyed", "onFrameCaptured"],
    },
    // Quickshell.Wayland._ToplevelManagement
    FixtureType {
        name: "Toplevel",
        properties: &[("activated", true, false), ("appId", true, false), ("fullscreen", false, false), ("maximized", false, false), ("minimized", false, false), ("parent", true, false), ("screens", true, false), ("title", true, false)],
        signals: &["activatedChanged", "appIdChanged", "closed", "fullscreenChanged", "maximizedChanged", "minimizedChanged", "parentChanged", "screensChanged", "titleChanged"],
        methods: &["activate", "close", "onClosed", "onRectangleProxyConnected", "onRectangleProxyDestroyed", "setRectangle", "unsetRectangle"],
    },
    // Quickshell.Wayland._WlrLayerShell
    FixtureType {
        name: "WlrKeyboardFocus",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "WlrLayer",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "WlrLayershell",
        properties: &[("aboveWindows", false, false), ("anchors", false, false), ("exclusionMode", false, false), ("exclusiveZone", false, false), ("focusable", false, false), ("keyboardFocus", false, false), ("layer", false, false), ("margins", false, false), ("namespace", false, false)],
        signals: &["anchorsChanged", "exclusionModeChanged", "exclusiveZoneChanged", "keyboardFocusChanged", "layerChanged", "marginsChanged", "namespaceChanged"],
        methods: &["onBridgeDestroyed", "updateAutoExclusion"],
    },
    // Quickshell.Widgets
    FixtureType {
        name: "MarginWrapperManager",
        properties: &[("bottomMargin", false, false), ("extraMargin", false, false), ("implicitHeight", false, false), ("implicitWidth", false, false), ("leftMargin", false, false), ("margin", false, false), ("resizeChild", false, false), ("rightMargin", false, false), ("topMargin", false, false)],
        signals: &["baseMarginChanged", "bottomMarginChanged", "implicitHeightChanged", "implicitWidthChanged", "leftMarginChanged", "marginChanged", "resizeChildChanged", "rightMarginChanged", "topMarginChanged"],
        methods: &["onChildImplicitHeightChanged", "onChildImplicitWidthChanged", "setWrapperImplicitHeight", "setWrapperImplicitWidth"],
    },
    FixtureType {
        name: "WrapperManager",
        properties: &[("child", false, false), ("wrapper", false, false)],
        signals: &["childChanged", "initializedChildChanged", "wrapperChanged"],
        methods: &["onChildDestroyed"],
    },
    FixtureType {
        name: "clippingRectangleBorder",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    // Quickshell.WindowManager
    FixtureType {
        name: "ScreenProjection",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "WindowManager",
        properties: &[("windowsetProjections", true, false), ("windowsets", true, false)],
        signals: &[],
        methods: &["screenProjection"],
    },
    FixtureType {
        name: "Windowset",
        properties: &[("active", true, false), ("canActivate", true, false), ("canDeactivate", true, false), ("canRemove", true, false), ("canSetProjection", true, false), ("coordinates", true, true), ("id", true, false), ("name", true, false), ("projection", true, false), ("shouldDisplay", true, false), ("urgent", true, false)],
        signals: &["activeChanged", "canActivateChanged", "canDeactivateChanged", "canRemoveChanged", "canSetProjectionChanged", "coordinatesChanged", "idChanged", "nameChanged", "projectionChanged", "shouldDisplayChanged", "urgentChanged"],
        methods: &["activate", "deactivate", "remove"],
    },
    FixtureType {
        name: "WindowsetProjection",
        properties: &[("screens", true, false), ("windowsets", true, false)],
        signals: &["screensChanged", "windowsetsChanged"],
        methods: &[],
    },
    // Quickshell.X11
    FixtureType {
        name: "XPanelWindow",
        properties: &[("aboveWindows", false, false), ("anchors", false, false), ("exclusionMode", false, false), ("exclusiveZone", false, false), ("focusable", false, false), ("margins", false, false)],
        signals: &["aboveWindowsChanged", "anchorsChanged", "exclusionModeChanged", "exclusiveZoneChanged", "focusableChanged", "marginsChanged"],
        methods: &["onScreenVirtualGeometryChanged", "updateDimensionsSlot", "updatePanelStack", "xInit"],
    },
    // Quickshell._Window
    FixtureType {
        name: "ExclusionMode",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "FloatingWindow",
        properties: &[("fullscreen", false, false), ("maximized", false, false), ("maximumSize", false, false), ("minimized", false, false), ("minimumSize", false, false), ("parentWindow", false, false), ("title", false, false)],
        signals: &["fullscreenChanged", "maximizedChanged", "maximumSizeChanged", "minimizedChanged", "minimumSizeChanged", "parentWindowChanged", "titleChanged"],
        methods: &["onWindowConnected", "onWindowStateChanged", "startSystemMove"],
    },
    FixtureType {
        name: "PanelWindow",
        properties: &[("aboveWindows", false, false), ("anchors", false, false), ("exclusionMode", false, false), ("exclusiveZone", false, false), ("focusable", false, false), ("margins", false, false)],
        signals: &["aboveWindowsChanged", "anchorsChanged", "exclusionModeChanged", "exclusiveZoneChanged", "focusableChanged", "marginsChanged"],
        methods: &[],
    },
    FixtureType {
        name: "PopupWindow",
        properties: &[("anchor", true, false), ("grabFocus", false, false), ("parentWindow", false, false), ("relativeX", false, false), ("relativeY", false, false)],
        signals: &["grabFocusChanged", "parentWindowChanged", "relativeXChanged", "relativeYChanged"],
        methods: &["onClosed", "onParentWindowChanged", "reposition"],
    },
    FixtureType {
        name: "QsWindow",
        properties: &[("backingWindowVisible", true, false), ("color", false, false), ("contentItem", true, false), ("data", true, true), ("devicePixelRatio", true, false), ("height", false, false), ("implicitHeight", false, false), ("implicitWidth", false, false), ("mask", false, false), ("screen", false, false), ("surfaceFormat", false, false), ("updatesEnabled", false, false), ("visible", false, false), ("width", false, false), ("windowTransform", true, false)],
        signals: &["backingWindowVisibleChanged", "closed", "colorChanged", "devicePixelRatioChanged", "heightChanged", "implicitHeightChanged", "implicitWidthChanged", "maskChanged", "resourcesLost", "screenChanged", "surfaceFormatChanged", "updatesEnabledChanged", "visibleChanged", "widthChanged", "windowConnected", "windowTransformChanged"],
        methods: &["itemPosition", "itemRect", "mapFromItem"],
    },
    FixtureType {
        name: "panelAnchors",
        properties: &[],
        signals: &[],
        methods: &[],
    },
    FixtureType {
        name: "surfaceFormat",
        properties: &[],
        signals: &[],
        methods: &[],
    },
];

fn is_real(name: &str) -> bool {
    matches!(
        name,
        "x" | "y" | "z" | "width" | "height" | "implicitWidth" | "implicitHeight"
            | "opacity" | "scale" | "rotation" | "radius" | "size" | "length"
            | "position" | "rate" | "volume" | "percentage" | "timeout" | "interval"
            | "battery" | "signalStrength" | "linkSpeed" | "power" | "peak"
            | "changeRate" | "energy" | "energyCapacity" | "healthPercentage"
            | "timeToEmpty" | "timeToFull" | "minRate" | "maxRate"
            | "constraintSize" | "margins" | "rect" | "maximumSize" | "minimumSize"
    )
}

fn is_bool(name: &str) -> bool {
    matches!(
        name,
        "active" | "enabled" | "visible" | "focused" | "connected" | "pressed"
            | "isIdle" | "isSeparator" | "hasChildren" | "locked" | "secure"
            | "running" | "loading" | "known" | "stateChanging" | "ready" | "onBattery"
            | "blocked" | "bonded" | "pairing" | "trusted" | "wakeAllowed"
            | "discovering" | "discoverable" | "pairable" | "noDisplay" | "runInTerminal"
            | "terminal" | "hidden" | "watchFiles" | "live" | "paintCursor"
            | "hasContent" | "respectInhibitors" | "resizeChild" | "fullscreen"
            | "maximized" | "minimized" | "focusable" | "aboveWindows" | "updatesEnabled"
            | "grabFocus" | "longitudinal" | "onlyMenu" | "hasMenu" | "hasLink"
            | "isPresent" | "powerSupply" | "healthSupported" | "isLaptopBattery"
            | "wifiEnabled" | "wifiHardwareEnabled" | "scannerEnabled" | "nmManaged"
            | "autoconnect" | "activeAsync" | "inhibiting" | "applyOnMask"
            | "antialiasing" | "contentUnderBorder" | "contentInsideBorder" | "exit"
    )
}

fn is_color(name: &str) -> bool {
    matches!(name, "color" | "backgroundColor")
}

pub(crate) fn property_kind(name: &str, list: bool) -> PropertyKind {
    if list {
        PropertyKind::List
    } else if is_color(name) {
        PropertyKind::Color
    } else if is_bool(name) {
        PropertyKind::Bool
    } else if is_real(name) {
        PropertyKind::Real
    } else {
        PropertyKind::Var
    }
}

pub(crate) fn property_default(name: &str, kind: PropertyKind) -> QmlValue {
    match kind {
        PropertyKind::Bool => QmlValue::Bool(matches!(name, "visible" | "enabled" | "respectInhibitors" | "resizeChild" | "grabFocus" | "aboveWindows" | "updatesEnabled" | "live" | "active" | "terminal")),
        PropertyKind::Real | PropertyKind::Int => QmlValue::Number(if matches!(name, "scale" | "devicePixelRatio" | "opacity" | "volume" | "rate") { 1.0 } else { 0.0 }),
        PropertyKind::String => QmlValue::String(String::new()),
        PropertyKind::Color => QmlValue::String("transparent".into()),
        PropertyKind::List => QmlValue::Array(Vec::new()),
        _ => QmlValue::Undefined,
    }
}

fn ensure_property(meta: &mut TypeMetadata, name: &str, readonly: bool, list: bool) {
    if meta.properties.iter().any(|p| p.name == name) {
        return;
    }
    let kind = property_kind(name, list);
    let default = property_default(name, kind);
    meta.properties.push(PropertyMeta {
        name: name.to_string(),
        kind,
        default,
        readonly,
    });
}

pub(crate) fn install_parity_types(engine: &mut Engine) {
    for entry in FIXTURE_TYPES {
        let mut meta = engine
            .types()
            .get(entry.name)
            .cloned()
            .unwrap_or_else(|| TypeMetadata::new(entry.name));
        for (name, readonly, list) in entry.properties {
            ensure_property(&mut meta, name, *readonly, *list);
        }
        for signal in entry.signals {
            if !meta.signals.iter().any(|s| s.name == *signal) {
                meta.signals.push(SignalMeta {
                    name: (*signal).to_string(),
                    params: Vec::new(),
                });
            }
        }
        for method in entry.methods {
            if !meta.methods.iter().any(|m| m.name == *method) {
                meta.methods.push(MethodMeta {
                    name: (*method).to_string(),
                    params: Vec::new(),
                    description: String::new(),
                });
            }
        }
        engine.register_type(meta);
    }
}


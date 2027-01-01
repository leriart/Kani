// SPDX-License-Identifier: AGPL-3.0-only
//! Quickshell 0.3.2 parity metadata merge plus enum singletons and small
//! behavioural adapters for service/IO surfaces that previously only had
//! metadata stubs.

use std::collections::BTreeMap;

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::parity_meta;
use crate::state::SharedState;
use crate::services::send_live_command;
use crate::types::add_prop;

/// Install the full fixture metadata matrix, then upgrade Quickshell enum
/// namespaces from plain maps to singleton objects with real `toString`
/// implementations and numeric values.
pub(crate) fn install_parity_types(engine: &mut Engine) {
    parity_meta::install_parity_types(engine);

    install_enum_object(
        engine,
        "Edges",
        &[
            ("None", 0.0),
            ("Top", 4.0),
            ("Left", 1.0),
            ("Right", 2.0),
            ("Bottom", 8.0),
        ],
    );
    install_enum_object(
        engine,
        "Intersection",
        &[
            ("Combine", 0.0),
            ("Subtract", 1.0),
            ("Intersect", 2.0),
            ("Xor", 3.0),
        ],
    );
    install_enum_object(
        engine,
        "PopupAdjustment",
        &[
            ("None", 0.0),
            ("SlideX", 1.0),
            ("SlideY", 2.0),
            ("Slide", 3.0),
            ("FlipX", 4.0),
            ("FlipY", 8.0),
            ("Flip", 12.0),
            ("ResizeX", 16.0),
            ("ResizeY", 32.0),
            ("Resize", 48.0),
            ("All", 63.0),
        ],
    );
    install_enum_object(
        engine,
        "RegionShape",
        &[("Rect", 0.0), ("Ellipse", 1.0)],
    );
    install_enum_object(
        engine,
        "ExclusionMode",
        &[("Normal", 0.0), ("Ignore", 1.0), ("Auto", 2.0)],
    );
    install_enum_object(
        engine,
        "QsMenuButtonType",
        &[("None", 0.0), ("CheckBox", 1.0), ("RadioButton", 2.0)],
    );
    install_enum_object(
        engine,
        "NotificationUrgency",
        &[("Low", 0.0), ("Normal", 1.0), ("Critical", 2.0)],
    );
    install_enum_object(
        engine,
        "NotificationCloseReason",
        &[
            ("Expired", 1.0),
            ("Dismissed", 2.0),
            ("CloseRequested", 3.0),
        ],
    );
    install_enum_object(
        engine,
        "PamError",
        &[
            ("StartFailed", 1.0),
            ("TryAuthFailed", 2.0),
            ("InternalError", 3.0),
        ],
    );
    install_enum_object(
        engine,
        "PamResult",
        &[
            ("Success", 0.0),
            ("Failed", 1.0),
            ("Error", 2.0),
            ("MaxTries", 3.0),
        ],
    );
    install_enum_object(
        engine,
        "MprisLoopState",
        &[("None", 0.0), ("Track", 1.0), ("Playlist", 2.0)],
    );
    install_enum_object(
        engine,
        "MprisPlaybackState",
        &[("Stopped", 0.0), ("Playing", 1.0), ("Paused", 2.0)],
    );
    install_enum_object(
        engine,
        "Category",
        &[
            ("Hardware", 0.0),
            ("SystemServices", 1.0),
            ("ApplicationStatus", 2.0),
            ("Communications", 3.0),
        ],
    );
    install_enum_object(
        engine,
        "Status",
        &[("Passive", 0.0), ("Active", 1.0), ("NeedsAttention", 2.0)],
    );
    install_enum_object(
        engine,
        "GreetdState",
        &[
            ("Inactive", 0.0),
            ("Authenticating", 1.0),
            ("ReadyToLaunch", 2.0),
            ("Launching", 3.0),
            ("Launched", 4.0),
        ],
    );
    install_enum_object(
        engine,
        "PowerProfile",
        &[
            ("PowerSaver", 0.0),
            ("Balanced", 1.0),
            ("Performance", 2.0),
        ],
    );
    install_enum_object(
        engine,
        "PerformanceDegradationReason",
        &[
            ("None", 0.0),
            ("LapDetected", 1.0),
            ("HighTemperature", 2.0),
        ],
    );
    install_enum_object(
        engine,
        "UPowerDeviceState",
        &[
            ("Unknown", 0.0),
            ("Charging", 1.0),
            ("Discharging", 2.0),
            ("Empty", 3.0),
            ("FullyCharged", 4.0),
            ("PendingCharge", 5.0),
            ("PendingDischarge", 6.0),
        ],
    );
    install_enum_object(
        engine,
        "UPowerDeviceType",
        &[
            ("Unknown", 0.0),
            ("LinePower", 1.0),
            ("Battery", 2.0),
            ("Ups", 3.0),
            ("Monitor", 4.0),
            ("Mouse", 5.0),
            ("Keyboard", 6.0),
            ("Pda", 7.0),
            ("Phone", 8.0),
            ("MediaPlayer", 9.0),
            ("Tablet", 10.0),
            ("Computer", 11.0),
            ("GamingInput", 12.0),
            ("Pen", 13.0),
            ("Touchpad", 14.0),
            ("Modem", 15.0),
            ("Network", 16.0),
            ("Headset", 17.0),
            ("Speakers", 18.0),
            ("Headphones", 19.0),
            ("Video", 20.0),
            ("OtherAudio", 21.0),
            ("RemoteControl", 22.0),
            ("Printer", 23.0),
            ("Scanner", 24.0),
            ("Camera", 25.0),
            ("Wearable", 26.0),
            ("Toy", 27.0),
            ("BluetoothGeneric", 28.0),
        ],
    );
    install_enum_object(
        engine,
        "PwAudioChannel",
        &[
            ("Unknown", 0.0),
            ("NA", 1.0),
            ("Mono", 2.0),
            ("FrontCenter", 3.0),
            ("FrontLeft", 4.0),
            ("FrontRight", 5.0),
            ("FrontLeftCenter", 6.0),
            ("FrontRightCenter", 7.0),
            ("FrontLeftWide", 8.0),
            ("FrontRightWide", 9.0),
            ("FrontCenterHigh", 10.0),
            ("FrontLeftHigh", 11.0),
            ("FrontRightHigh", 12.0),
            ("LowFrequencyEffects", 13.0),
            ("LowFrequencyEffects2", 14.0),
            ("LowFrequencyEffectsLeft", 15.0),
            ("LowFrequencyEffectsRight", 16.0),
            ("SideLeft", 17.0),
            ("SideRight", 18.0),
            ("RearCenter", 19.0),
            ("RearLeft", 20.0),
            ("RearRight", 21.0),
            ("RearLeftCenter", 22.0),
            ("RearRightCenter", 23.0),
            ("TopCenter", 24.0),
            ("TopFrontCenter", 25.0),
            ("TopFrontLeft", 26.0),
            ("TopFrontRight", 27.0),
            ("TopFrontLeftCenter", 28.0),
            ("TopFrontRightCenter", 29.0),
            ("TopSideLeft", 30.0),
            ("TopSideRight", 31.0),
            ("TopRearCenter", 32.0),
            ("TopRearLeft", 33.0),
            ("TopRearRight", 34.0),
            ("BottomCenter", 35.0),
            ("BottomLeftCenter", 36.0),
            ("BottomRightCenter", 37.0),
            ("AuxRangeStart", 38.0),
            ("AuxRangeEnd", 39.0),
            ("CustomRangeStart", 40.0),
        ],
    );
    install_enum_object(
        engine,
        "PwLinkState",
        &[
            ("Error", -2.0),
            ("Unlinked", -1.0),
            ("Init", 0.0),
            ("Negotiating", 1.0),
            ("Allocating", 2.0),
            ("Paused", 3.0),
            ("Active", 4.0),
        ],
    );
    install_enum_object(
        engine,
        "PwNodeType",
        &[
            ("Untracked", 0.0),
            ("Audio", 1.0),
            ("Video", 2.0),
            ("Stream", 4.0),
            ("Source", 8.0),
            ("Sink", 16.0),
            ("AudioSink", 17.0),
            ("AudioSource", 9.0),
            ("AudioDuplex", 25.0),
            ("AudioOutStream", 21.0),
            ("AudioInStream", 13.0),
            ("VideoSource", 10.0),
            ("VideoSink", 18.0),
        ],
    );
    install_enum_object(
        engine,
        "BluetoothAdapterState",
        &[
            ("Disabled", 0.0),
            ("Enabled", 1.0),
            ("Enabling", 2.0),
            ("Disabling", 3.0),
            ("Blocked", 4.0),
        ],
    );
    install_enum_object(
        engine,
        "BluetoothDeviceState",
        &[
            ("Disconnected", 0.0),
            ("Connected", 1.0),
            ("Disconnecting", 2.0),
            ("Connecting", 3.0),
        ],
    );
    install_enum_object(
        engine,
        "ConnectionFailReason",
        &[
            ("Unknown", 0.0),
            ("NoSecrets", 1.0),
            ("WifiClientDisconnected", 2.0),
            ("WifiClientFailed", 3.0),
            ("WifiAuthTimeout", 4.0),
            ("WifiNetworkLost", 5.0),
        ],
    );
    install_enum_object(
        engine,
        "ConnectionState",
        &[
            ("Unknown", 0.0),
            ("Connecting", 1.0),
            ("Connected", 2.0),
            ("Disconnecting", 3.0),
            ("Disconnected", 4.0),
        ],
    );
    install_enum_object(
        engine,
        "DeviceType",
        &[("None", 0.0), ("Wifi", 1.0), ("Wired", 2.0)],
    );
    install_enum_object(
        engine,
        "NetworkBackendType",
        &[("None", 0.0), ("NetworkManager", 1.0)],
    );
    install_enum_object(
        engine,
        "NetworkConnectivity",
        &[
            ("Unknown", 0.0),
            ("None", 1.0),
            ("Portal", 2.0),
            ("Limited", 3.0),
            ("Full", 4.0),
        ],
    );
    install_enum_object(
        engine,
        "WifiDeviceMode",
        &[
            ("AdHoc", 0.0),
            ("Station", 1.0),
            ("AccessPoint", 2.0),
            ("Mesh", 3.0),
            ("Unknown", 4.0),
        ],
    );
    install_enum_object(
        engine,
        "WifiSecurityType",
        &[
            ("Wpa3SuiteB192", 0.0),
            ("Sae", 1.0),
            ("Wpa2Eap", 2.0),
            ("Wpa2Psk", 3.0),
            ("WpaEap", 4.0),
            ("WpaPsk", 5.0),
            ("StaticWep", 6.0),
            ("DynamicWep", 7.0),
            ("Leap", 8.0),
            ("Owe", 9.0),
            ("Open", 10.0),
            ("Unknown", 11.0),
        ],
    );
    install_enum_object(
        engine,
        "WlrLayer",
        &[
            ("Background", 0.0),
            ("Bottom", 1.0),
            ("Top", 2.0),
            ("Overlay", 3.0),
        ],
    );
    install_enum_object(
        engine,
        "WlrKeyboardFocus",
        &[("None", 0.0), ("Exclusive", 1.0), ("OnDemand", 2.0)],
    );
    install_enum_object(
        engine,
        "FileViewError",
        &[
            ("Success", 0.0),
            ("Unknown", 1.0),
            ("FileNotFound", 2.0),
            ("PermissionDenied", 3.0),
            ("NotAFile", 4.0),
        ],
    );
    install_enum_object(
        engine,
        "SystemClock",
        &[
            ("Hours", 0.0),
            ("Minutes", 1.0),
            ("Seconds", 2.0),
        ],
    );

    // Private helper types exposed by Quickshell metadata.
    qml_extra_types(engine);
}

fn qml_extra_types(engine: &mut Engine) {
    use crate::types::mutate_type;
    // Box/margins value types used by PopupAnchor / Region.
    mutate_type(engine, "box", |meta| {
        for prop in ["x", "y", "w", "h", "width", "height"] {
            let default = if prop == "w" || prop == "width" { 0.0 } else { 0.0 };
            add_prop(meta, prop, PropertyKind::Int, QmlValue::Number(default), false);
        }
    });
    mutate_type(engine, "margins", |meta| {
        for prop in ["left", "right", "top", "bottom"] {
            add_prop(meta, prop, PropertyKind::Int, QmlValue::Number(0.0), false);
        }
    });
    for name in [
        "minimumSize", "maximumSize", "size", "constraintSize", "sourceSize",
        "anchor.rect", "anchor.margins",
    ] {
        mutate_type(engine, name, |meta| {
            for prop in ["width", "height"] {
                add_prop(meta, prop, PropertyKind::Real, QmlValue::Number(0.0), false);
            }
        });
    }
    mutate_type(engine, "offset", |meta| {
        add_prop(meta, "x", PropertyKind::Real, QmlValue::Number(0.0), false);
        add_prop(meta, "y", PropertyKind::Real, QmlValue::Number(0.0), false);
    });
    mutate_type(engine, "anchorRect", |meta| {
        for prop in ["x", "y", "width", "height"] {
            add_prop(meta, prop, PropertyKind::Real, QmlValue::Number(0.0), false);
        }
    });
    mutate_type(engine, "anchor.rect", |meta| {
        for prop in ["x", "y", "width", "height", "w", "h"] {
            add_prop(meta, prop, PropertyKind::Real, QmlValue::Number(0.0), false);
        }
    });
    mutate_type(engine, "anchor.margins", |meta| {
        for prop in ["left", "right", "top", "bottom"] {
            add_prop(meta, prop, PropertyKind::Real, QmlValue::Number(0.0), false);
        }
    });
    mutate_type(engine, "clippingRectangleBorder", |meta| {
        add_prop(meta, "width", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "color", PropertyKind::Color, QmlValue::String("black".into()), false);
        add_prop(meta, "pixelAligned", PropertyKind::Bool, QmlValue::Bool(true), false);
    });
}

fn install_enum_object(engine: &mut Engine, name: &str, entries: &[(&str, f64)]) {
    // Ensure the enum has type metadata even if the fixture only lists it as a
    // no-member namespace.
    if engine.types().get(name).is_none() {
        engine.register_type(qml_runtime::TypeMetadata::new(name));
    }
    // GreetdState is consumed as a QML enum map by the service contract;
    // other enums use the richer singleton object with toString().
    if name == "GreetdState" && engine.global_value(name).is_some() {
        return;
    }
    let object = engine.create_object(name, None);
    for (key, value) in entries {
        engine.add_native_property(
            object,
            *key,
            PropertyKind::Var,
            QmlValue::Number(*value),
            true,
        );
    }
    let entries_owned: Vec<(String, f64)> = entries
        .iter()
        .map(|(name, value)| ((*name).to_string(), *value))
        .collect();
    engine.register_native_method(object, "toString", move |_engine, _object, args| {
        let value = args.first().and_then(QmlValue::as_f64).unwrap_or(-1.0);
        let label = entries_owned
            .iter()
            .find(|(_, v)| *v == value)
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| format!("Unknown({value})"));
        Ok(QmlValue::String(label))
    });
    engine.install_global_value(name, QmlValue::Object(object));
}

/// Install behavioural adapters for the service/IO member gaps left after
/// Phase 5 part 1. Behaviour-heavy modules (shell/window/menu/widgets/greetd)
/// install their own hooks separately.
pub(crate) fn register_parity_hooks(engine: &mut Engine, shared: SharedState) {
    parity_service_hooks(engine, shared.clone());
    parity_io_hooks(engine, shared);
    // All type-registration modules have run by now. Reassert the generated
    // Quickshell 0.3.2 contract (property kinds/readonly/list, signals/method
    // params, inherited members) without discarding runtime-only extras.
    parity_meta::align_fixture_metadata(engine);
}

fn parity_service_hooks(engine: &mut Engine, shared: SharedState) {
    use crate::types::mutate_type;

    // --- Mpris ------------------------------------------------------------
    mutate_type(engine, "MprisPlayer", |meta| {
        add_prop(meta, "fullscreen", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "maxRate", PropertyKind::Real, QmlValue::Number(1.0), true);
        add_prop(meta, "minRate", PropertyKind::Real, QmlValue::Number(1.0), true);
        add_prop(meta, "supportedMimeTypes", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "supportedUriSchemes", PropertyKind::List, QmlValue::Array(Vec::new()), true);
    });
    engine.register_native_factory("MprisPlayer", |engine, object| {
        for method in ["quit", "raise", "onExportedPositionChanged", "onGetAllFinished"] {
            let method_name = method.to_string();
            engine.register_native_method(object, method, move |engine, object, _args| {
                if engine.object(object).is_none() {
                    return Ok(QmlValue::Undefined);
                }
                if method_name == "quit" {
                    let _ = engine.set_property(object, "canQuit", QmlValue::Bool(false));
                } else if method_name == "raise" {
                    let _ = engine.emit_signal(object, "ready", Vec::new());
                }
                Ok(QmlValue::Undefined)
            });
        }
        // Keep playback state convenience properties coherent.
        engine.register_native_property_listener(object, "volume", |_engine, _o, _n, _v| {});
    });

    // --- Notifications ----------------------------------------------------
    mutate_type(engine, "Notification", |meta| {
        for name in [
            "actionsChanged", "appIconChanged", "appNameChanged", "bodyChanged",
            "desktopEntryChanged", "expireTimeoutChanged", "hasActionIconsChanged",
            "hasInlineReplyChanged", "hintsChanged", "imageChanged",
            "inlineReplyPlaceholderChanged", "residentChanged", "summaryChanged",
            "trackedChanged", "transientChanged", "urgencyChanged",
        ] {
            ensure_signal(meta, name);
        }
    });
    mutate_type(engine, "NotificationAction", |meta| {
        ensure_signal(meta, "textChanged");
    });
    mutate_type(engine, "NotificationServer", |meta| {
        for name in [
            "actionIconsSupportedChanged", "actionsSupportedChanged",
            "bodyHyperlinksSupportedChanged", "bodyImagesSupportedChanged",
            "bodyMarkupSupportedChanged", "bodySupportedChanged",
            "extraHintsChanged", "imageSupportedChanged", "inlineReplySupportedChanged",
            "keepOnReloadChanged", "persistenceSupportedChanged",
            "trackedNotificationsChanged", "notification",
        ] {
            ensure_signal(meta, name);
        }
    });

    // --- UPower / PowerProfiles ------------------------------------------
    mutate_type(engine, "UPower", |meta| {
        ensure_signal(meta, "onBatteryChanged");
        add_prop(meta, "onBattery", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "displayDevice", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "devices", PropertyKind::Var, model_value(Vec::new()), true);
    });
    mutate_type(engine, "UPowerDevice", |meta| {
        for name in [
            "changeRateChanged", "energyCapacityChanged", "energyChanged",
            "healthPercentageChanged", "healthSupportedChanged", "iconNameChanged",
            "isLaptopBatteryChanged", "isPresentChanged", "modelChanged",
            "nativePathChanged", "percentageChanged", "powerSupplyChanged",
            "readyChanged", "stateChanged", "timeToEmptyChanged",
            "timeToFullChanged", "typeChanged",
        ] {
            ensure_signal(meta, name);
        }
    });
    mutate_type(engine, "PowerProfiles", |meta| {
        add_prop(
            meta,
            "degradationReason",
            PropertyKind::String,
            QmlValue::String(String::new()),
            true,
        );
        add_prop(meta, "hasPerformanceProfile", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "holds", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "profile", PropertyKind::Int, QmlValue::Number(1.0), false);
        for s in [
            "degradationReasonChanged", "hasPerformanceProfileChanged",
            "holdsChanged", "profileChanged",
        ] {
            ensure_signal(meta, s);
        }
    });
    mutate_type(engine, "powerProfileHold", |meta| {
        add_prop(meta, "applicationId", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "profile", PropertyKind::Int, QmlValue::Number(1.0), false);
    });
    // PowerProfiles singleton
    if engine.global_value("PowerProfiles").is_none() {
        let profiles = engine.create_object("PowerProfiles", None);
        engine.install_singleton("PowerProfiles", profiles);
    }

    // --- PipeWire ---------------------------------------------------------
    mutate_type(engine, "Pipewire", |meta| {
        add_prop(meta, "ready", PropertyKind::Bool, QmlValue::Bool(true), true);
        for s in [
            "defaultAudioSinkChanged", "defaultAudioSourceChanged",
            "defaultConfiguredAudioSinkChanged", "defaultConfiguredAudioSourceChanged",
            "readyChanged", "onLinkAdded", "onLinkGroupAdded", "onLinkGroupRemoved",
            "onLinkRemoved", "onNodeAdded", "onNodeRemoved",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "onLinkAdded", "onLinkGroupAdded", "onLinkGroupRemoved", "onLinkRemoved",
            "onNodeAdded", "onNodeRemoved",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "PwLink", |meta| ensure_signal(meta, "stateChanged"));
    mutate_type(engine, "PwLinkGroup", |meta| ensure_signal(meta, "stateChanged"));
    mutate_type(engine, "PwNode", |meta| {
        ensure_signal(meta, "propertiesChanged");
        ensure_signal(meta, "readyChanged");
    });
    mutate_type(engine, "PwNodeAudio", |meta| {
        for s in ["channelsChanged", "mutedChanged", "volumesChanged"] {
            ensure_signal(meta, s);
        }
    });
    mutate_type(engine, "PwObjectTracker", |meta| ensure_signal(meta, "objectsChanged"));
    mutate_type(engine, "PwNodeLinkTracker", |meta| {
        add_prop(meta, "linkGroups", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "node", PropertyKind::Var, QmlValue::Null, false);
        ensure_signal(meta, "linkGroupsChanged");
        ensure_signal(meta, "nodeChanged");
        for m in ["onLinkGroupDestroyed", "onNodeDestroyed"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "PwNodePeakMonitor", |meta| {
        add_prop(meta, "channels", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "node", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "peak", PropertyKind::Real, QmlValue::Number(0.0), true);
        add_prop(meta, "peaks", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        for s in ["channelsChanged", "enabledChanged", "nodeChanged", "peakChanged", "peaksChanged"] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onNodeDestroyed");
    });
    engine.register_native_factory("PwNodePeakMonitor", |engine, object| {
        engine.register_native_method(object, "onNodeDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
        engine.register_native_property_listener(object, "node", |engine, object, _n, _v| {
            refresh_peak_monitor(engine, object);
        });
        engine.register_native_property_listener(object, "channels", |engine, object, _n, _v| {
            refresh_peak_monitor(engine, object);
        });
        engine.register_native_property_listener(object, "enabled", |engine, object, _n, _v| {
            refresh_peak_monitor(engine, object);
        });
    });
    engine.register_native_factory("PwNodeLinkTracker", |engine, object| {
        for m in ["onLinkGroupDestroyed", "onNodeDestroyed"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });

    // --- SystemTray -------------------------------------------------------
    mutate_type(engine, "SystemTray", |meta| {
        for m in ["onItemRegistered", "onItemUnregistered"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "SystemTrayItem", |meta| {
        for s in [
            "categoryChanged", "hasMenuChanged", "iconChanged", "idChanged",
            "onlyMenuChanged", "ready", "statusChanged", "titleChanged",
            "tooltipDescriptionChanged", "tooltipTitleChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["onGetAllFailed", "onGetAllFinished", "display"] {
            ensure_method(meta, m);
        }
    });
    engine.register_native_factory("SystemTray", |engine, object| {
        for m in ["onItemRegistered", "onItemUnregistered"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });
    engine.register_native_factory("SystemTrayItem", |engine, object| {
        for m in ["onGetAllFailed", "onGetAllFinished"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
        engine.register_native_method(object, "display", |_engine, object, args| {
            // Return the item's menu handle if available, otherwise the item.
            let menu = _engine
                .get_property(object, "menu")
                .ok()
                .filter(|value| !value.is_nullish())
                .unwrap_or(QmlValue::Object(object));
            let _ = args;
            Ok(menu)
        });
    });

    // --- Pam / Polkit -----------------------------------------------------
    mutate_type(engine, "PamContext", |meta| {
        for (name, kind, default) in [
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("config", PropertyKind::String, QmlValue::String("login".into())),
            ("configDirectory", PropertyKind::String, QmlValue::String(String::new())),
            ("message", PropertyKind::String, QmlValue::String(String::new())),
            ("messageIsError", PropertyKind::Bool, QmlValue::Bool(false)),
            ("responseRequired", PropertyKind::Bool, QmlValue::Bool(false)),
            ("responseVisible", PropertyKind::Bool, QmlValue::Bool(false)),
            ("user", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "activeChanged", "configChanged", "configDirectoryChanged", "messageChanged",
            "messageIsErrorChanged", "pamMessage", "responseRequiredChanged",
            "responseVisibleChanged", "userChanged", "completed", "error",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["abort", "onCompleted", "onError", "onMessage", "start", "authenticate", "respond", "cancel"] {
            ensure_method(meta, m);
        }
    });
    engine.register_native_factory("PamContext", |engine, object| {
        engine.register_native_method(object, "start", |engine, object, _args| {
            let _ = engine.set_property(object, "active", QmlValue::Bool(true));
            let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(true));
            let _ = engine.set_property(object, "responseVisible", QmlValue::Bool(true));
            let _ = engine.set_property(object, "message", QmlValue::String("Password: ".into()));
            let _ = engine.emit_signal_now(object, "pamMessage", vec![
                QmlValue::Number(1.0),
                QmlValue::String("Password: ".into()),
                QmlValue::Bool(false),
            ]);
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "authenticate", |engine, object, args| {
            if let Some(user) = args.first() {
                let _ = engine.set_property(object, "user", QmlValue::String(user.to_js_string()));
            }
            let _ = engine.set_property(object, "active", QmlValue::Bool(true));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "respond", |engine, object, _args| {
            let _ = engine.set_property(object, "active", QmlValue::Bool(false));
            let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(false));
            let _ = engine.emit_signal_now(object, "completed", vec![QmlValue::Number(0.0)]);
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "cancel", |engine, object, _args| {
            let _ = engine.set_property(object, "active", QmlValue::Bool(false));
            let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(false));
            let _ = engine.emit_signal_now(object, "completed", vec![QmlValue::Number(1.0)]);
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "abort", |engine, object, _args| {
            let _ = engine.set_property(object, "active", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        for m in ["onCompleted", "onError", "onMessage"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });

    mutate_type(engine, "AuthFlow", |meta| {
        for s in [
            "authenticationFailed", "authenticationRequestCancelled",
            "authenticationSucceeded", "failedChanged", "inputPromptChanged",
            "isCancelledChanged", "isCompletedChanged", "isResponseRequiredChanged",
            "isSuccessfulChanged", "responseVisibleChanged", "selectedIdentityChanged",
            "supplementaryIsErrorChanged", "supplementaryMessageChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["completed", "request", "showError", "showInfo"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "PolkitAgent", |meta| {
        add_prop(meta, "flow", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "isActive", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "path", PropertyKind::String, QmlValue::String(String::new()), true);
        for s in [
            "authenticationRequestStarted", "flowChanged", "isActiveChanged",
            "isRegisteredChanged",
        ] {
            ensure_signal(meta, s);
        }
    });
    engine.register_native_factory("AuthFlow", |engine, object| {
        engine.register_native_method(object, "request", |engine, object, _args| {
            let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(false));
            let _ = engine.set_property(object, "isResponseRequired", QmlValue::Bool(true));
            let _ = engine.set_property(object, "responseVisible", QmlValue::Bool(true));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "showError", |engine, object, args| {
            let _ = engine.set_property(object, "supplementaryIsError", QmlValue::Bool(true));
            let _ = engine.set_property(
                object,
                "supplementaryMessage",
                QmlValue::String(args.first().map(QmlValue::to_js_string).unwrap_or_default()),
            );
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "showInfo", |engine, object, args| {
            let _ = engine.set_property(object, "supplementaryIsError", QmlValue::Bool(false));
            let _ = engine.set_property(
                object,
                "supplementaryMessage",
                QmlValue::String(args.first().map(QmlValue::to_js_string).unwrap_or_default()),
            );
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "completed", |engine, object, _args| {
            let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(true));
            let _ = engine.emit_signal_now(object, "authenticationSucceeded", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "submit", |engine, object, _args| {
            let _ = engine.set_property(object, "isResponseRequired", QmlValue::Bool(false));
            let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(true));
            let _ = engine.set_property(object, "isSuccessful", QmlValue::Bool(true));
            let _ = engine.emit_signal_now(object, "authenticationSucceeded", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "cancelAuthenticationRequest", |engine, object, _args| {
            let _ = engine.set_property(object, "isCancelled", QmlValue::Bool(true));
            let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(true));
            let _ = engine.emit_signal_now(object, "authenticationRequestCancelled", Vec::new());
            Ok(QmlValue::Undefined)
        });
    });

    // --- DBusMenu / QsMenu gaps ------------------------------------------
    mutate_type(engine, "DBusMenuHandle", |meta| {
        ensure_signal(meta, "iconThemePathChanged");
        for m in ["onItemPropertiesUpdated", "onLayoutUpdated"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "DBusMenuItem", |meta| {
        add_prop(meta, "menuHandle", PropertyKind::Var, QmlValue::Null, true);
        ensure_signal(meta, "layoutUpdated");
        for m in ["sendClosed", "sendOpened"] {
            ensure_method(meta, m);
        }
    });
    engine.register_native_factory("DBusMenuItem", |engine, object| {
        for m in ["sendClosed", "sendOpened"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });

    // --- Bluetooth / Networking gaps -------------------------------------
    mutate_type(engine, "Bluetooth", |meta| ensure_signal(meta, "defaultAdapterChanged"));
    mutate_type(engine, "BluetoothAdapter", |meta| {
        for s in [
            "discoverableChanged", "discoverableTimeoutChanged", "discoveringChanged",
            "enabledChanged", "nameChanged", "pairableChanged",
            "pairableTimeoutChanged", "stateChanged",
        ] {
            ensure_signal(meta, s);
        }
    });
    mutate_type(engine, "BluetoothDevice", |meta| {
        for s in [
            "adapterChanged", "addressChanged", "batteryAvailableChanged",
            "batteryChanged", "blockedChanged", "bondedChanged", "connectedChanged",
            "deviceNameChanged", "iconChanged", "nameChanged", "pairedChanged",
            "pairingChanged", "stateChanged", "trustedChanged", "wakeAllowedChanged",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "cancelPair");
    });
    engine.register_native_factory("BluetoothDevice", |engine, object| {
        engine.register_native_method(object, "cancelPair", |engine, object, _args| {
            let _ = engine.set_property(object, "pairing", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
    });
    mutate_type(engine, "Network", |meta| {
        add_prop(meta, "connected", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "device", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "known", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "name", PropertyKind::String, QmlValue::String(String::new()), true);
        add_prop(meta, "nmSettings", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "state", PropertyKind::Int, QmlValue::Number(0.0), true);
        add_prop(meta, "stateChanging", PropertyKind::Bool, QmlValue::Bool(false), true);
        for s in [
            "connectedChanged", "connectionFailed", "knownChanged", "nameChanged",
            "nmSettingsChanged", "requestConnect", "requestDisconnect", "requestForget",
            "stateChanged", "stateChangingChanged",
        ] {
            ensure_signal(meta, s);
        }
    });
    mutate_type(engine, "NetworkDevice", |meta| {
        for s in [
            "addressChanged", "autoconnectChanged", "connectedChanged", "nameChanged",
            "nmManagedChanged", "requestDisconnect", "requestSetNmManaged", "stateChanged",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "requestDisconnect");
        ensure_method(meta, "requestSetNmManaged");
    });
    engine.register_native_factory("NetworkDevice", |engine, object| {
        for m in ["requestDisconnect", "requestSetNmManaged"] {
            let method_name = m.to_string();
            engine.register_native_method(object, m, move |engine, object, _args| {
                if method_name == "requestDisconnect" {
                    let _ = engine.set_property(object, "connected", QmlValue::Bool(false));
                }
                Ok(QmlValue::Undefined)
            });
        }
    });
    mutate_type(engine, "Networking", |meta| {
        add_prop(meta, "backend", PropertyKind::Int, QmlValue::Number(1.0), true);
        add_prop(meta, "canCheckConnectivity", PropertyKind::Bool, QmlValue::Bool(true), true);
        add_prop(meta, "connectivity", PropertyKind::Int, QmlValue::Number(4.0), true);
        add_prop(meta, "connectivityCheckEnabled", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "devices", PropertyKind::Var, model_value(Vec::new()), true);
        add_prop(meta, "wifiEnabled", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "wifiHardwareEnabled", PropertyKind::Bool, QmlValue::Bool(true), true);
        for s in [
            "canCheckConnectivityChanged", "connectivityChanged",
            "connectivityCheckEnabledChanged", "wifiEnabledChanged",
            "wifiHardwareEnabledChanged",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "checkConnectivity");
    });
    for name in ["Networking", "NetworkManager"] {
        if engine.global_value(name).is_some() {
            // install on singleton when hooks run
        }
    }
    mutate_type(engine, "WifiDevice", |meta| {
        add_prop(meta, "mode", PropertyKind::Int, QmlValue::Number(1.0), true);
        ensure_signal(meta, "modeChanged");
    });
    mutate_type(engine, "WifiNetwork", |meta| {
        add_prop(meta, "security", PropertyKind::Int, QmlValue::Number(10.0), true);
        add_prop(meta, "signalStrength", PropertyKind::Real, QmlValue::Number(0.0), true);
        for s in ["requestConnectWithPsk", "securityChanged", "signalStrengthChanged"] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "connectWithPsk");
    });
    mutate_type(engine, "WiredDevice", |meta| {
        add_prop(meta, "hasLink", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "linkSpeed", PropertyKind::Int, QmlValue::Number(0.0), true);
        add_prop(meta, "network", PropertyKind::Var, QmlValue::Null, true);
        for s in ["hasLinkChanged", "linkSpeedChanged", "networkChanged"] {
            ensure_signal(meta, s);
        }
    });

    // --- Misc service methods -------------------------------------------
    for name in ["Networking", "NetworkManager"] {
        if let Some(QmlValue::Object(network)) = engine.global_value(name) {
            engine.register_native_method(network, "checkConnectivity", |engine, object, _args| {
                let _ = set_if_changed(engine, object, "connectivity", QmlValue::Number(4.0));
                Ok(QmlValue::Number(4.0))
            });
        }
    }
    mutate_type(engine, "Networking", |meta| ensure_method(meta, "checkConnectivity"));
    engine.register_native_factory("WifiNetwork", |engine, object| {
        engine.register_native_method(object, "connectWithPsk", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "security", QmlValue::Number(10.0));
            Ok(QmlValue::Bool(true))
        });
    });
    engine.register_native_factory("PwNodePeakMonitor", |engine, object| {
        engine.register_native_method(object, "onNodeDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
    });
    engine.register_native_factory("Pipewire", |engine, object| {
        for m in [
            "onLinkAdded", "onLinkGroupAdded", "onLinkGroupRemoved", "onLinkRemoved",
            "onNodeAdded", "onNodeRemoved",
        ] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });
    if let Some(QmlValue::Object(pipewire)) = engine.global_value("Pipewire") {
        for m in [
            "onLinkAdded", "onLinkGroupAdded", "onLinkGroupRemoved", "onLinkRemoved",
            "onNodeAdded", "onNodeRemoved",
        ] {
            engine.register_native_method(pipewire, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    }
    engine.register_native_factory("UPowerDevice", |engine, object| {
        engine.register_native_method(object, "onGetAllFinished", |_e, _o, _a| Ok(QmlValue::Undefined));
    });
    engine.register_native_factory("DBusMenuHandle", |engine, object| {
        for m in ["onItemPropertiesUpdated", "onLayoutUpdated"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });
    engine.register_native_factory("Network", |engine, object| {
        for (method, connected) in [
            ("connect", true), ("connectWithPsk", true), ("disconnect", false), ("forget", false),
        ] {
            let method_name = method.to_string();
            engine.register_native_method(object, method, move |engine, object, _args| {
                let _ = set_if_changed(
                    engine,
                    object,
                    "connected",
                    QmlValue::Bool(connected),
                );
                let _ = method_name;
                Ok(QmlValue::Bool(connected))
            });
        }
    });
    engine.register_native_factory("BluetoothDevice", |engine, object| {
        for (method, connected) in [("connect", true), ("disconnect", false)] {
            engine.register_native_method(object, method, move |engine, object, _args| {
                let _ = set_if_changed(engine, object, "connected", QmlValue::Bool(connected));
                Ok(QmlValue::Undefined)
            });
        }
        engine.register_native_method(object, "forget", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "paired", QmlValue::Bool(false));
            let _ = set_if_changed(engine, object, "bonded", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "pair", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "paired", QmlValue::Bool(true));
            let _ = set_if_changed(engine, object, "bonded", QmlValue::Bool(true));
            Ok(QmlValue::Undefined)
        });
    });
    engine.register_native_factory("BluetoothAdapter", {
        let shared = shared.clone();
        move |engine, object| {
            {
                let shared = shared.clone();
                engine.register_native_method(object, "setEnabled", move |engine, object, args| {
                    let enabled = args.first().map(QmlValue::is_truthy).unwrap_or(false);
                    let path = engine
                        .get_property(object, "path")
                        .ok()
                        .map(|v| v.to_js_string())
                        .unwrap_or_default();
                    let sent = if !path.is_empty() {
                        send_live_command(
                            &shared,
                            kani_shell::services::LiveCommand::BluetoothSetPowered {
                                adapter: path,
                                powered: enabled,
                            },
                        )
                    } else {
                        false
                    };
                    if !sent {
                        let _ = set_if_changed(engine, object, "enabled", QmlValue::Bool(enabled));
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            for (method, discovering) in [("startDiscovery", true), ("stopDiscovery", false)] {
                let shared = shared.clone();
                engine.register_native_method(object, method, move |engine, object, _args| {
                    let path = engine
                        .get_property(object, "path")
                        .ok()
                        .map(|v| v.to_js_string())
                        .unwrap_or_default();
                    let sent = if !path.is_empty() {
                        let command = if discovering {
                            kani_shell::services::LiveCommand::BluetoothStartDiscovery { adapter: path }
                        } else {
                            kani_shell::services::LiveCommand::BluetoothStopDiscovery { adapter: path }
                        };
                        send_live_command(&shared, command)
                    } else {
                        false
                    };
                    if !sent {
                        let _ = set_if_changed(
                            engine,
                            object,
                            "discovering",
                            QmlValue::Bool(discovering),
                        );
                    }
                    Ok(QmlValue::Undefined)
                });
            }
        }
    });
    register_live_auth_hooks(engine, shared);
}


// ---------------------------------------------------------------------------
// Live Polkit / PAM bridge
// ---------------------------------------------------------------------------

fn pam_live_backend(shared: &SharedState) -> Option<(std::path::PathBuf, Vec<String>, String)> {
    let state = shared.borrow();
    let config = &state.config;
    let helper = config.pam_helper.clone().or_else(|| {
        if config.allow_real_processes && config.read_process_env {
            crate::parity::env_pam_helper()
        } else {
            None
        }
    })?;
    let args = if !config.pam_helper_args.is_empty() {
        config.pam_helper_args.clone()
    } else if config.read_process_env {
        kani_shell::services::pam_helper_args_from_env()
    } else {
        Vec::new()
    };
    let service = config
        .pam_service
        .clone()
        .unwrap_or_else(|| "login".into());
    Some((helper, args, service))
}

fn env_pam_helper() -> Option<std::path::PathBuf> {
    if std::env::var_os("KANI_PAM_HELPER").is_none() {
        return None;
    }
    kani_shell::services::resolve_pam_helper()
}

fn system_bus_address(shared: &SharedState) -> Option<String> {
    let state = shared.borrow();
    state
        .config
        .service_system_bus_address
        .clone()
        .or_else(|| state.config.service_bus_address.clone())
}

fn emit_sig(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    if engine.object(object).is_some() {
        let _ = engine.emit_signal_now(object, signal, args);
    }
}

fn set_prop_signal(
    engine: &mut Engine,
    object: ObjectId,
    name: &str,
    value: QmlValue,
    signal: &str,
) {
    if engine.object(object).is_none() {
        return;
    }
    let changed = engine
        .get_property(object, name)
        .map(|old| old != value)
        .unwrap_or(true);
    if changed {
        let _ = engine.set_property(object, name, value);
        if !signal.is_empty() {
            emit_sig(engine, object, signal, Vec::new());
        }
    }
}

fn flow_snapshot_qml(snapshot: &kani_shell::services::LiveAuthFlowSnapshot) -> (QmlValue, QmlValue) {
    let identities: Vec<QmlValue> = snapshot
        .identities
        .iter()
        .map(|identity| {
            let mut map = BTreeMap::new();
            map.insert("kind".into(), QmlValue::String(identity.kind.clone()));
            map.insert("id".into(), QmlValue::Number(identity.id as f64));
            map.insert("name".into(), QmlValue::String(identity.name.clone()));
            map.insert("displayName".into(), QmlValue::String(identity.name.clone()));
            map.insert("uid".into(), QmlValue::Number(identity.id as f64));
            QmlValue::Map(map)
        })
        .collect();
    let selected = snapshot
        .selected_identity
        .as_ref()
        .map(|identity| {
            let mut map = BTreeMap::new();
            map.insert("kind".into(), QmlValue::String(identity.kind.clone()));
            map.insert("id".into(), QmlValue::Number(identity.id as f64));
            map.insert("name".into(), QmlValue::String(identity.name.clone()));
            map.insert("displayName".into(), QmlValue::String(identity.name.clone()));
            map.insert("uid".into(), QmlValue::Number(identity.id as f64));
            QmlValue::Map(map)
        })
        .unwrap_or(QmlValue::Null);
    (QmlValue::Array(identities), selected)
}

fn apply_flow_snapshot(
    engine: &mut Engine,
    flow_object: ObjectId,
    snapshot: &kani_shell::services::LiveAuthFlowSnapshot,
) {
    if engine.object(flow_object).is_none() {
        return;
    }
    let (identities, selected) = flow_snapshot_qml(snapshot);
    set_prop_signal(engine, flow_object, "message", QmlValue::String(snapshot.message.clone()), "");
    set_prop_signal(engine, flow_object, "iconName", QmlValue::String(snapshot.icon_name.clone()), "");
    set_prop_signal(engine, flow_object, "actionId", QmlValue::String(snapshot.action_id.clone()), "");
    set_prop_signal(engine, flow_object, "cookie", QmlValue::String(snapshot.cookie.clone()), "");
    set_prop_signal(engine, flow_object, "identities", identities, "");
    set_prop_signal(engine, flow_object, "selectedIdentity", selected, "selectedIdentityChanged");
    set_prop_signal(engine, flow_object, "isResponseRequired", QmlValue::Bool(snapshot.is_response_required), "isResponseRequiredChanged");
    set_prop_signal(engine, flow_object, "inputPrompt", QmlValue::String(snapshot.input_prompt.clone()), "inputPromptChanged");
    set_prop_signal(engine, flow_object, "responseVisible", QmlValue::Bool(snapshot.response_visible), "responseVisibleChanged");
    set_prop_signal(engine, flow_object, "supplementaryMessage", QmlValue::String(snapshot.supplementary_message.clone()), "supplementaryMessageChanged");
    set_prop_signal(engine, flow_object, "supplementaryIsError", QmlValue::Bool(snapshot.supplementary_is_error), "supplementaryIsErrorChanged");
    set_prop_signal(engine, flow_object, "isCompleted", QmlValue::Bool(snapshot.is_completed), "isCompletedChanged");
    set_prop_signal(engine, flow_object, "isSuccessful", QmlValue::Bool(snapshot.is_successful), "isSuccessfulChanged");
    set_prop_signal(engine, flow_object, "isCancelled", QmlValue::Bool(snapshot.is_cancelled), "isCancelledChanged");
    set_prop_signal(engine, flow_object, "failed", QmlValue::Bool(snapshot.failed), "failedChanged");
}

fn ensure_agent_flow(
    engine: &mut Engine,
    shared: &SharedState,
    agent_object: ObjectId,
) -> ObjectId {
    if let Some(flow) = shared.borrow().services.polkit_agent_flows.get(&agent_object).copied() {
        if engine.object(flow).is_some() {
            return flow;
        }
    }
    let flow = engine.create_object("AuthFlow", None);
    {
        let mut state = shared.borrow_mut();
        state.services.polkit_agent_flows.insert(agent_object, flow);
        state.services.polkit_flow_agents.insert(flow, agent_object);
    }
    let _ = engine.set_property(agent_object, "flow", QmlValue::Object(flow));
    flow
}

fn start_live_pam(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    args: &[QmlValue],
) {
    let Some((helper, helper_args, default_service)) = pam_live_backend(shared) else {
        // Local in-memory fallback kept for isolated tests.
        let _ = engine.set_property(object, "active", QmlValue::Bool(true));
        let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(true));
        let _ = engine.set_property(object, "responseVisible", QmlValue::Bool(true));
        let _ = engine.set_property(object, "message", QmlValue::String("Password: ".into()));
        emit_sig(engine, object, "activeChanged", Vec::new());
        emit_sig(engine, object, "responseRequiredChanged", Vec::new());
        emit_sig(engine, object, "responseVisibleChanged", Vec::new());
        emit_sig(engine, object, "messageChanged", Vec::new());
        emit_sig(
            engine,
            object,
            "pamMessage",
            vec![
                QmlValue::Number(1.0),
                QmlValue::String("Password: ".into()),
                QmlValue::Bool(false),
            ],
        );
        return;
    };
    {
        let mut state = shared.borrow_mut();
        if let Some(mut previous) = state.services.pam_sessions.remove(&object) {
            previous.abort();
        }
    }
    let user = args
        .first()
        .map(QmlValue::to_js_string)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            engine
                .get_property(object, "user")
                .ok()
                .map(|value| value.to_js_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_default();
    let service = engine
        .get_property(object, "config")
        .ok()
        .map(|value| value.to_js_string())
        .filter(|value| !value.is_empty() && value != "login")
        .unwrap_or(default_service);
    let config_dir = engine
        .get_property(object, "configDirectory")
        .ok()
        .map(|value| value.to_js_string())
        .filter(|value| !value.is_empty());
    match kani_shell::services::LivePamSession::start(
        &helper,
        &helper_args,
        &user,
        &service,
        config_dir,
    ) {
        Ok(session) => {
            shared
                .borrow_mut()
                .services
                .pam_sessions
                .insert(object, session);
            let _ = engine.set_property(object, "user", QmlValue::String(user));
            let _ = engine.set_property(object, "message", QmlValue::String(String::new()));
            let _ = engine.set_property(object, "messageIsError", QmlValue::Bool(false));
            let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
            let _ = set_if_changed(engine, object, "responseRequired", QmlValue::Bool(false));
            let _ = set_if_changed(engine, object, "responseVisible", QmlValue::Bool(false));
            emit_sig(engine, object, "activeChanged", Vec::new());
            emit_sig(engine, object, "userChanged", Vec::new());
        }
        Err(err) => {
            let _ = set_if_changed(engine, object, "active", QmlValue::Bool(false));
            let _ = set_if_changed(engine, object, "message", QmlValue::String(err.clone()));
            let _ = set_if_changed(engine, object, "messageIsError", QmlValue::Bool(true));
            emit_sig(engine, object, "error", vec![QmlValue::String(err)]);
            emit_sig(engine, object, "completed", vec![QmlValue::Number(2.0)]);
        }
    }
}

fn register_live_auth_hooks(engine: &mut Engine, shared: SharedState) {
    // PamContext: live helper when configured, local scripted fallback otherwise.
    engine.register_native_factory("PamContext", {
        let shared = shared.clone();
        move |engine, object| {
            {
                let shared_cleanup = shared.clone();
                engine.register_native_destroy_hook(object, move |_engine, object| {
                    let mut state = shared_cleanup.borrow_mut();
                    if let Some(mut session) = state.services.pam_sessions.remove(&object) {
                        session.abort();
                    }
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "start", move |engine, object, args| {
                    start_live_pam(engine, object, &shared, args);
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "authenticate", move |engine, object, args| {
                    if let Some(user) = args.first() {
                        let user_text = user.to_js_string();
                        let _ = engine.set_property(object, "user", QmlValue::String(user_text));
                        emit_sig(engine, object, "userChanged", Vec::new());
                    }
                    if pam_live_backend(&shared).is_some() {
                        start_live_pam(engine, object, &shared, args);
                    } else {
                        let _ = engine.set_property(object, "active", QmlValue::Bool(true));
                        emit_sig(engine, object, "activeChanged", Vec::new());
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "respond", move |engine, object, args| {
                    let value = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                    let live = shared
                        .borrow()
                        .services
                        .pam_sessions
                        .contains_key(&object);
                    if live {
                        let result = {
                            let mut state = shared.borrow_mut();
                            match state.services.pam_sessions.get_mut(&object) {
                                Some(session) => session.respond(&value),
                                None => Err("PAM session not active".into()),
                            }
                        };
                        let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(false));
                        let _ = engine.set_property(object, "responseVisible", QmlValue::Bool(false));
                        emit_sig(engine, object, "responseRequiredChanged", Vec::new());
                        emit_sig(engine, object, "responseVisibleChanged", Vec::new());
                        if let Err(err) = result {
                            let _ = engine.set_property(object, "active", QmlValue::Bool(false));
                            let _ = engine.set_property(object, "messageIsError", QmlValue::Bool(true));
                            let _ = engine.set_property(object, "message", QmlValue::String(err.clone()));
                            emit_sig(engine, object, "error", vec![QmlValue::String(err)]);
                            emit_sig(engine, object, "completed", vec![QmlValue::Number(2.0)]);
                        }
                    } else {
                        let _ = engine.set_property(object, "active", QmlValue::Bool(false));
                        let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(false));
                        let _ = engine.set_property(object, "responseVisible", QmlValue::Bool(false));
                        emit_sig(engine, object, "activeChanged", Vec::new());
                        emit_sig(engine, object, "responseRequiredChanged", Vec::new());
                        emit_sig(engine, object, "responseVisibleChanged", Vec::new());
                        emit_sig(engine, object, "completed", vec![QmlValue::Number(0.0)]);
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "cancel", move |engine, object, _args| {
                    let removed = shared.borrow_mut().services.pam_sessions.remove(&object);
                    if let Some(mut session) = removed {
                        session.abort();
                    }
                    let _ = engine.set_property(object, "active", QmlValue::Bool(false));
                    let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(false));
                    let _ = engine.set_property(object, "responseVisible", QmlValue::Bool(false));
                    emit_sig(engine, object, "activeChanged", Vec::new());
                    emit_sig(engine, object, "responseRequiredChanged", Vec::new());
                    emit_sig(engine, object, "completed", vec![QmlValue::Number(1.0)]);
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "abort", move |engine, object, _args| {
                    let removed = shared.borrow_mut().services.pam_sessions.remove(&object);
                    if let Some(mut session) = removed {
                        session.abort();
                    }
                    let _ = engine.set_property(object, "active", QmlValue::Bool(false));
                    let _ = engine.set_property(object, "responseRequired", QmlValue::Bool(false));
                    emit_sig(engine, object, "activeChanged", Vec::new());
                    Ok(QmlValue::Undefined)
                });
            }
            for m in ["onCompleted", "onError", "onMessage"] {
                engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
            }
        }
    });

    // AuthFlow: routed to the owning live polkit agent when present, otherwise
    // keeps the deterministic local fallback.
    engine.register_native_factory("AuthFlow", {
        let shared = shared.clone();
        move |engine, object| {
            {
                let shared = shared.clone();
                engine.register_native_method(object, "request", move |engine, object, _args| {
                    let agent = shared.borrow().services.polkit_flow_agents.get(&object).copied();
                    if agent.is_none() {
                        let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(false));
                        let _ = engine.set_property(object, "isResponseRequired", QmlValue::Bool(true));
                        let _ = engine.set_property(object, "responseVisible", QmlValue::Bool(true));
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            {
                engine.register_native_method(object, "showError", |engine, object, args| {
                    let message = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                    let _ = engine.set_property(object, "supplementaryIsError", QmlValue::Bool(true));
                    let _ = engine.set_property(object, "supplementaryMessage", QmlValue::String(message));
                    Ok(QmlValue::Undefined)
                });
            }
            {
                engine.register_native_method(object, "showInfo", |engine, object, args| {
                    let message = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                    let _ = engine.set_property(object, "supplementaryIsError", QmlValue::Bool(false));
                    let _ = engine.set_property(object, "supplementaryMessage", QmlValue::String(message));
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "completed", move |engine, object, _args| {
                    let live = shared
                        .borrow()
                        .services
                        .polkit_flow_agents
                        .contains_key(&object);
                    if !live {
                        let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(true));
                        let _ = engine.emit_signal_now(object, "authenticationSucceeded", Vec::new());
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "submit", move |engine, object, args| {
                    let value = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                    let agent_object = shared
                        .borrow()
                        .services
                        .polkit_flow_agents
                        .get(&object)
                        .copied();
                    if let Some(agent_object) = agent_object {
                        let result = shared
                            .borrow()
                            .services
                            .polkit_agents
                            .get(&agent_object)
                            .ok_or_else(|| "polkit agent not active".to_string())
                            .and_then(|agent| agent.submit(value));
                        if let Err(err) = result {
                            let _ = engine.set_property(object, "supplementaryIsError", QmlValue::Bool(true));
                            let _ = engine.set_property(object, "supplementaryMessage", QmlValue::String(err.clone()));
                            emit_sig(engine, object, "supplementaryIsErrorChanged", Vec::new());
                            emit_sig(engine, object, "supplementaryMessageChanged", Vec::new());
                        }
                    } else {
                        let _ = engine.set_property(object, "isResponseRequired", QmlValue::Bool(false));
                        let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(true));
                        let _ = engine.set_property(object, "isSuccessful", QmlValue::Bool(true));
                        let _ = engine.emit_signal_now(object, "authenticationSucceeded", Vec::new());
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "cancelAuthenticationRequest", move |engine, object, _args| {
                    let agent_object = shared
                        .borrow()
                        .services
                        .polkit_flow_agents
                        .get(&object)
                        .copied();
                    if let Some(agent_object) = agent_object {
                        if let Some(agent) = shared.borrow().services.polkit_agents.get(&agent_object) {
                            let _ = agent.cancel();
                        }
                    } else {
                        let _ = engine.set_property(object, "isCancelled", QmlValue::Bool(true));
                        let _ = engine.set_property(object, "isCompleted", QmlValue::Bool(true));
                        let _ = engine.emit_signal_now(
                            object,
                            "authenticationRequestCancelled",
                            Vec::new(),
                        );
                    }
                    Ok(QmlValue::Undefined)
                });
            }
        }
    });

    // PolkitAgent: registers a live agent on the configured bus when enabled
    // and a PAM helper is available.
    engine.register_native_factory("PolkitAgent", {
        let shared = shared.clone();
        move |engine, object| {
            let _ = engine.set_property(object, "path", QmlValue::String(String::new()));
            let _ = engine.set_property(object, "isActive", QmlValue::Bool(false));
            let _ = engine.set_property(object, "flow", QmlValue::Null);
            let enabled = shared.borrow().config.polkit_agent_enabled;
            let address = system_bus_address(&shared);
            let backend = pam_live_backend(&shared);
            if enabled
                && let (Some(address), Some((helper, helper_args, _service))) = (address, backend)
            {
                let config = kani_shell::services::LivePolkitConfig {
                    object_path: format!("/org/kani/PolicyKit1/AuthenticationAgent{}", object.0),
                    ..kani_shell::services::LivePolkitConfig::default()
                };
                let pam_service = shared
                    .borrow()
                    .config
                    .pam_service
                    .clone()
                    .unwrap_or_else(|| "polkit-1".into());
                let start_result = kani_shell::services::LivePolkitAgent::start(
                    &address,
                    config,
                    helper,
                    helper_args,
                    pam_service,
                );
                match start_result {
                    Ok(agent) => {
                        let path = agent.path().to_string();
                        shared
                            .borrow_mut()
                            .services
                            .polkit_agents
                            .insert(object, agent);
                        let _ = engine.set_property(object, "path", QmlValue::String(path));
                    }
                    Err(err) => {
                        shared
                            .borrow_mut()
                            .services
                            .errors
                            .push(format!("polkit: {err}"));
                    }
                }
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "cancel", move |engine, object, _args| {
                    if let Some(agent) = shared.borrow().services.polkit_agents.get(&object) {
                        let _ = agent.cancel();
                    } else if let Some(flow) = engine
                        .get_property(object, "flow")
                        .ok()
                        .and_then(|value| match value {
                            QmlValue::Object(id) => Some(id),
                            _ => None,
                        })
                    {
                        let _ = engine.set_property(flow, "isCancelled", QmlValue::Bool(true));
                        let _ = engine.set_property(flow, "isCompleted", QmlValue::Bool(true));
                        emit_sig(engine, flow, "authenticationRequestCancelled", Vec::new());
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let shared = shared.clone();
                engine.register_native_method(object, "respond", move |engine, object, args| {
                    let value = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                    if let Some(agent) = shared.borrow().services.polkit_agents.get(&object) {
                        if let Err(err) = agent.submit(value) {
                            let _ = engine.set_property(object, "error", QmlValue::String(err));
                        }
                    }
                    Ok(QmlValue::Undefined)
                });
            }
            engine.register_native_method(object, "authorize", |_engine, _object, _args| {
                Ok(QmlValue::Undefined)
            });
            {
                let shared_cleanup = shared.clone();
                engine.register_native_destroy_hook(object, move |_engine, object| {
                    let mut state = shared_cleanup.borrow_mut();
                    state.services.polkit_agents.remove(&object);
                    if let Some(flow) = state.services.polkit_agent_flows.remove(&object) {
                        state.services.polkit_flow_agents.remove(&flow);
                    }
                });
            }
        }
    });
}

pub(crate) fn poll_live_auth(engine: &mut Engine, shared: &SharedState) {
    let pam_batches: Vec<(ObjectId, Vec<kani_shell::services::LivePamEvent>)> = {
        let mut state = shared.borrow_mut();
        let objects: Vec<ObjectId> = state.services.pam_sessions.keys().copied().collect();
        let mut batches = Vec::new();
        for object in objects {
            if let Some(session) = state.services.pam_sessions.get_mut(&object) {
                let events = session.poll();
                if !events.is_empty() {
                    batches.push((object, events));
                }
                if session.is_finished() && !batches.iter().any(|(id, _)| *id == object) {
                    // finished without events; drop below
                }
            }
        }
        for (object, events) in &batches {
            let finished = events.iter().any(|event| {
                matches!(
                    event,
                    kani_shell::services::LivePamEvent::Completed { .. }
                        | kani_shell::services::LivePamEvent::Error(_)
                )
            });
            if finished {
                state.services.pam_sessions.remove(object);
            }
        }
        batches
    };
    for (object, events) in pam_batches {
        if engine.object(object).is_none() {
            continue;
        }
        for event in events {
            match event {
                kani_shell::services::LivePamEvent::Prompt {
                    text,
                    is_error,
                    response_required,
                    response_visible,
                    ..
                } => {
                    set_prop_signal(engine, object, "message", QmlValue::String(text.clone()), "messageChanged");
                    set_prop_signal(engine, object, "messageIsError", QmlValue::Bool(is_error), "messageIsErrorChanged");
                    set_prop_signal(engine, object, "responseRequired", QmlValue::Bool(response_required), "responseRequiredChanged");
                    set_prop_signal(engine, object, "responseVisible", QmlValue::Bool(response_visible), "responseVisibleChanged");
                    emit_sig(
                        engine,
                        object,
                        "pamMessage",
                        vec![
                            QmlValue::Number(if is_error { 2.0 } else { 1.0 }),
                            QmlValue::String(text),
                            QmlValue::Bool(is_error),
                        ],
                    );
                }
                kani_shell::services::LivePamEvent::Completed { result } => {
                    set_prop_signal(engine, object, "active", QmlValue::Bool(false), "activeChanged");
                    set_prop_signal(engine, object, "responseRequired", QmlValue::Bool(false), "responseRequiredChanged");
                    set_prop_signal(engine, object, "responseVisible", QmlValue::Bool(false), "responseVisibleChanged");
                    emit_sig(engine, object, "completed", vec![QmlValue::Number(result as f64)]);
                }
                kani_shell::services::LivePamEvent::Error(message) => {
                    set_prop_signal(engine, object, "active", QmlValue::Bool(false), "activeChanged");
                    set_prop_signal(engine, object, "message", QmlValue::String(message.clone()), "messageChanged");
                    set_prop_signal(engine, object, "messageIsError", QmlValue::Bool(true), "messageIsErrorChanged");
                    set_prop_signal(engine, object, "responseRequired", QmlValue::Bool(false), "responseRequiredChanged");
                    set_prop_signal(engine, object, "responseVisible", QmlValue::Bool(false), "responseVisibleChanged");
                    emit_sig(engine, object, "error", vec![QmlValue::String(message)]);
                    emit_sig(engine, object, "completed", vec![QmlValue::Number(2.0)]);
                }
            }
        }
    }

    let polkit_batches: Vec<(ObjectId, Vec<kani_shell::services::LivePolkitEvent>)> = {
        let state = shared.borrow();
        state
            .services
            .polkit_agents
            .iter()
            .map(|(object, agent)| (*object, agent.drain_events()))
            .filter(|(_, events)| !events.is_empty())
            .collect()
    };
    for (agent_object, events) in polkit_batches {
        if engine.object(agent_object).is_none() {
            continue;
        }
        for event in events {
            use kani_shell::services::LivePolkitEvent as Ev;
            match event {
                Ev::RegistrationChanged { registered } => {
                    if !registered {
                        let _ = engine.set_property(agent_object, "path", QmlValue::String(String::new()));
                    }
                    emit_sig(engine, agent_object, "isRegisteredChanged", Vec::new());
                }
                Ev::RequestStarted { flow } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    apply_flow_snapshot(engine, flow_object, &flow);
                    let _ = engine.set_property(agent_object, "isActive", QmlValue::Bool(true));
                    emit_sig(
                        engine,
                        agent_object,
                        "authenticationRequestStarted",
                        vec![QmlValue::Object(flow_object)],
                    );
                    emit_sig(engine, agent_object, "flowChanged", Vec::new());
                    emit_sig(engine, agent_object, "isActiveChanged", Vec::new());
                }
                Ev::FlowChanged { flow } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    apply_flow_snapshot(engine, flow_object, &flow);
                    emit_sig(engine, agent_object, "flowChanged", Vec::new());
                }
                Ev::Prompt { cookie: _, message, echo } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    set_prop_signal(engine, flow_object, "isResponseRequired", QmlValue::Bool(true), "isResponseRequiredChanged");
                    set_prop_signal(engine, flow_object, "inputPrompt", QmlValue::String(message), "inputPromptChanged");
                    set_prop_signal(engine, flow_object, "responseVisible", QmlValue::Bool(echo), "responseVisibleChanged");
                }
                Ev::Supplementary { message, is_error, .. } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    set_prop_signal(engine, flow_object, "supplementaryMessage", QmlValue::String(message), "supplementaryMessageChanged");
                    set_prop_signal(engine, flow_object, "supplementaryIsError", QmlValue::Bool(is_error), "supplementaryIsErrorChanged");
                }
                Ev::AuthenticationFailed { flow } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    apply_flow_snapshot(engine, flow_object, &flow);
                    emit_sig(engine, flow_object, "authenticationFailed", Vec::new());
                }
                Ev::AuthenticationSucceeded { flow } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    apply_flow_snapshot(engine, flow_object, &flow);
                    emit_sig(engine, flow_object, "authenticationSucceeded", Vec::new());
                    let _ = engine.set_property(agent_object, "isActive", QmlValue::Bool(false));
                    emit_sig(engine, agent_object, "isActiveChanged", Vec::new());
                }
                Ev::AuthenticationCancelled { flow, .. } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    apply_flow_snapshot(engine, flow_object, &flow);
                    emit_sig(engine, flow_object, "authenticationRequestCancelled", Vec::new());
                    let _ = engine.set_property(agent_object, "isActive", QmlValue::Bool(false));
                    emit_sig(engine, agent_object, "isActiveChanged", Vec::new());
                }
                Ev::AuthenticationError { flow, message } => {
                    let flow_object = ensure_agent_flow(engine, shared, agent_object);
                    apply_flow_snapshot(engine, flow_object, &flow);
                    set_prop_signal(engine, flow_object, "supplementaryMessage", QmlValue::String(message), "supplementaryMessageChanged");
                    set_prop_signal(engine, flow_object, "supplementaryIsError", QmlValue::Bool(true), "supplementaryIsErrorChanged");
                    emit_sig(engine, agent_object, "authenticationFailed", Vec::new());
                    let _ = engine.set_property(agent_object, "isActive", QmlValue::Bool(false));
                    emit_sig(engine, agent_object, "isActiveChanged", Vec::new());
                }
            }
        }
    }
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    if let Ok(existing) = engine.get_property(object, name) {
        if existing == value {
            return false;
        }
    }
    engine.set_property(object, name, value).map(|_| true).unwrap_or(false)
}

fn parity_io_hooks(engine: &mut Engine, _shared: SharedState) {
    use crate::types::mutate_type;
    mutate_type(engine, "FileViewAdapter", |meta| {
        ensure_signal(meta, "adapterUpdated");
        ensure_method(meta, "onDataChanged");
    });
    mutate_type(engine, "FileViewInternal", |meta| {
        for (name, kind, default) in [
            ("__blockAllReads", PropertyKind::Bool, QmlValue::Bool(false)),
            ("__blockLoading", PropertyKind::Bool, QmlValue::Bool(false)),
            ("__data", PropertyKind::String, QmlValue::String(String::new())),
            ("__path", PropertyKind::String, QmlValue::String(String::new())),
            ("__preload", PropertyKind::Bool, QmlValue::Bool(false)),
            ("__printErrors", PropertyKind::Bool, QmlValue::Bool(false)),
            ("__text", PropertyKind::String, QmlValue::String(String::new())),
            ("adapter", PropertyKind::Var, QmlValue::Undefined),
            ("atomicWrites", PropertyKind::Bool, QmlValue::Bool(false)),
            ("blockWrites", PropertyKind::Bool, QmlValue::Bool(false)),
            ("loaded", PropertyKind::Bool, QmlValue::Bool(false)),
            ("watchChanges", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "adapterChanged", "adapterUpdated", "atomicWritesChanged",
            "blockAllReadsChanged", "blockLoadingChanged", "blockWritesChanged",
            "dataChanged", "fileChanged", "internalDataChanged", "internalTextChanged",
            "loaded", "loadedOrAsyncChanged", "pathChanged", "preloadChanged",
            "printErrorsChanged", "saved", "textChanged", "watchChangesChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "onAdapterDestroyed", "operationFinished", "reload", "setText",
            "waitForJob", "writeAdapter",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "FileViewError", |meta| ensure_method(meta, "toString"));
    mutate_type(engine, "JsonObject", |meta| {
        add_prop(meta, "objectName", PropertyKind::String, QmlValue::String(String::new()), false);
    });
    mutate_type(engine, "Socket", |meta| {
        add_prop(meta, "connected", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "path", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "host", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "port", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "connectionState", PropertyKind::Int, QmlValue::Number(0.0), true);
        add_prop(meta, "error", PropertyKind::String, QmlValue::String(String::new()), true);
        add_prop(meta, "errorCode", PropertyKind::Int, QmlValue::Number(-1.0), true);
        add_prop(meta, "parser", PropertyKind::Var, QmlValue::Undefined, false);
        for s in [
            "connectionStateChanged",
            "error",
            "pathChanged",
            "readerChanged",
            "socketConnected",
            "socketDisconnected",
        ] {
            ensure_signal(meta, s);
        }
        ensure_signal_param(meta, "error", "error");
        for m in [
            "flush",
            "onSocketConnected",
            "onSocketDisconnected",
            "onSocketError",
            "waitForConnected",
            "write",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "SocketServer", |meta| {
        add_prop(meta, "active", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "handler", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "path", PropertyKind::String, QmlValue::String(String::new()), false);
        for s in [
            "activeStatusChanged",
            "handlerChanged",
            "pathChanged",
            "newConnection",
        ] {
            ensure_signal(meta, s);
        }
        ensure_signal_param(meta, "newConnection", "socket");
        for m in ["listen", "onNewConnection"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "processContext", |meta| {
        add_prop(meta, "clearEnvironment", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "command", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "environment", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "workingDirectory", PropertyKind::String, QmlValue::String(String::new()), false);
    });
    mutate_type(engine, "Process", |meta| {
        for s in [
            "commandChanged", "environmentChanged", "environmentClearChanged",
            "processIdChanged", "runningChanged", "stderrParserChanged",
            "stdinEnabledChanged", "stdoutParserChanged", "workingDirectoryChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "onErrorOccurred", "onGlobalWorkingDirectoryChanged", "onStarted",
            "onStderrParserDestroyed", "onStderrReadyRead", "onStdoutParserDestroyed",
            "onStdoutReadyRead",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "DataStream", |meta| {
        ensure_signal(meta, "readerChanged");
        ensure_method(meta, "onBytesAvailable");
        ensure_method(meta, "onReaderDestroyed");
    });
    mutate_type(engine, "SplitParser", |meta| ensure_signal(meta, "splitMarkerChanged"));
    mutate_type(engine, "StdioCollector", |meta| {
        for s in ["dataChanged", "waitForEndChanged"] {
            ensure_signal(meta, s);
        }
    });
    mutate_type(engine, "IpcHandler", |meta| {
        for s in ["enabledChanged", "targetChanged"] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onSignalTriggered");
    });
    mutate_type(engine, "JsonAdapter", |meta| ensure_method(meta, "onPropertyChanged"));
    mutate_type(engine, "DataStreamParser", |meta| ensure_signal(meta, "read"));

    engine.register_native_factory("FileViewAdapter", |engine, object| {
        engine.register_native_method(object, "onDataChanged", |_e, _o, _a| Ok(QmlValue::Undefined));
    });
    engine.register_native_factory("JsonAdapter", |engine, object| {
        engine.register_native_method(object, "onPropertyChanged", |_e, _o, _a| Ok(QmlValue::Undefined));
    });
    engine.register_native_factory("FileViewInternal", |engine, object| {
        for m in [
            "onAdapterDestroyed", "operationFinished", "reload", "setText",
            "waitForJob", "writeAdapter",
        ] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });
}

fn refresh_peak_monitor(engine: &mut Engine, object: ObjectId) {
    let enabled = engine
        .get_property(object, "enabled")
        .ok()
        .map(|v| v.is_truthy())
        .unwrap_or(true);
    let channels = engine
        .get_property(object, "channels")
        .ok()
        .and_then(|v| v.as_array().map(|a| a.len()))
        .unwrap_or(0);
    let peaks = if enabled {
        vec![QmlValue::Number(0.0); channels.max(1)]
    } else {
        Vec::new()
    };
    let _ = engine.set_property(object, "peaks", QmlValue::Array(peaks.clone()));
    let _ = engine.set_property(
        object,
        "peak",
        if peaks.is_empty() {
            QmlValue::Number(0.0)
        } else {
            QmlValue::Number(0.0)
        },
    );
}

fn ensure_signal(meta: &mut qml_runtime::TypeMetadata, name: &str) {
    if !meta.signals.iter().any(|s| s.name == name) {
        meta.signals.push(qml_runtime::SignalMeta {
            name: name.to_string(),
            params: Vec::new(),
        });
    }
}

fn ensure_signal_param(meta: &mut qml_runtime::TypeMetadata, name: &str, param: &str) {
    if let Some(signal) = meta.signals.iter_mut().find(|s| s.name == name) {
        if signal.params.is_empty() {
            signal.params.push(param.to_string());
        }
    } else {
        meta.signals.push(qml_runtime::SignalMeta {
            name: name.to_string(),
            params: vec![param.to_string()],
        });
    }
}

fn ensure_method(meta: &mut qml_runtime::TypeMetadata, name: &str) {
    if !meta.methods.iter().any(|m| m.name == name) {
        meta.methods.push(qml_runtime::MethodMeta {
            name: name.to_string(),
            params: Vec::new(),
            description: String::new(),
        });
    }
}

fn model_value(values: Vec<QmlValue>) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("count".into(), QmlValue::Number(values.len() as f64));
    map.insert("values".into(), QmlValue::Array(values));
    QmlValue::Map(map)
}

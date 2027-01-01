// SPDX-License-Identifier: AGPL-3.0-only
//! Additional QtMultimedia adapters beyond the core media playback pipeline:
//! `AudioOutput`, `SoundEffect`, `MediaMetaData` and an explicitly unsupported
//! `AudioInput` that reports deterministic errors instead of silently acting.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use qml_runtime::{Engine, ObjectId, QmlValue, MethodMeta, SignalMeta};
use qml_syntax::PropertyKind;

use crate::types::{add_prop, install_enum, mutate_type};

fn ensure_prop(meta: &mut qml_runtime::TypeMetadata, name: &str, kind: PropertyKind, default: QmlValue, readonly: bool) {
    if let Some(prop) = meta.properties.iter_mut().find(|p| p.name == name) {
        prop.kind = kind;
        prop.default = default;
        prop.readonly = readonly;
    } else {
        add_prop(meta, name, kind, default, readonly);
    }
}

fn ensure_signal(meta: &mut qml_runtime::TypeMetadata, name: &str, params: &[&str]) {
    if !meta.signals.iter().any(|s| s.name == name) {
        meta.signals.push(SignalMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
        });
    }
}

fn ensure_method(meta: &mut qml_runtime::TypeMetadata, name: &str, params: &[&str]) {
    if !meta.methods.iter().any(|m| m.name == name) {
        meta.methods.push(MethodMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
            description: String::new(),
        });
    }
}

fn get_bool(engine: &Engine, object: ObjectId, name: &str, default: bool) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| match v {
            QmlValue::Bool(b) => b,
            QmlValue::Number(n) => n != 0.0,
            QmlValue::String(s) => !s.is_empty() && s != "false" && s != "0",
            _ => default,
        })
        .unwrap_or(default)
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) {
    let current = engine.get_property(object, name).ok();
    if current.as_ref() != Some(&value) {
        let _ = engine.set_property(object, name, value);
    }
}

fn emit(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    let _ = engine.emit_signal_now(object, signal, args);
}

pub fn install_multimedia_types(engine: &mut Engine) {
    // Extend MediaPlayer / Video / VideoOutput metadata.
    mutate_type(engine, "MediaPlayer", |meta| {
        for (prop, kind, value) in [
            ("seekable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("bufferProgress", PropertyKind::Real, QmlValue::Number(0.0)),
            ("mediaMetaData", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("videoTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("audioTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("subtitleTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("activeVideoTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
            ("activeAudioTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
            ("defaultVideoOutput", PropertyKind::Var, QmlValue::Undefined),
            ("playlist", PropertyKind::Var, QmlValue::Undefined),
            ("available", PropertyKind::Bool, QmlValue::Bool(true)),
            ("hasVideo", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hasAudio", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("seekableChanged", vec![]),
            ("bufferProgressChanged", vec![]),
            ("metaDataChanged", vec![]),
            ("tracksChanged", vec![]),
            ("activeTracksChanged", vec![]),
            ("audioOutputChanged", vec![]),
            ("playbackRateChanged", vec![]),
            ("loopsChanged", vec![]),
            ("autoPlayChanged", vec![]),
            ("hasVideoChanged", vec![]),
            ("hasAudioChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("setPlaybackRate", vec!["rate"]),
            ("setAudioOutput", vec!["output"]),
            ("setVideoOutput", vec!["output"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    mutate_type(engine, "Video", |meta| {
        for (prop, kind, value) in [
            ("seekable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("bufferProgress", PropertyKind::Real, QmlValue::Number(0.0)),
            ("audioOutput", PropertyKind::Var, QmlValue::Undefined),
            ("videoOutput", PropertyKind::Var, QmlValue::Undefined),
            ("defaultVideoOutput", PropertyKind::Var, QmlValue::Undefined),
            ("mediaMetaData", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("videoTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("audioTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("subtitleTracks", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("activeVideoTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
            ("activeAudioTrack", PropertyKind::Var, QmlValue::Number(-1.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for signal in [
            "seekableChanged",
            "bufferProgressChanged",
            "metaDataChanged",
            "tracksChanged",
            "activeTracksChanged",
            "audioOutputChanged",
        ] {
            ensure_signal(meta, signal, &[]);
        }
        for (method, params) in [
            ("setPlaybackRate", vec!["rate"]),
            ("setAudioOutput", vec!["output"]),
            ("setVideoOutput", vec!["output"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    mutate_type(engine, "VideoOutput", |meta| {
        for (prop, kind, value) in [
            ("mirror", PropertyKind::Bool, QmlValue::Bool(false)),
            ("autoOrientation", PropertyKind::Bool, QmlValue::Bool(false)),
            ("flushMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
    });

    // AudioOutput.
    mutate_type(engine, "AudioOutput", |meta| {
        for (prop, kind, value) in [
            ("volume", PropertyKind::Real, QmlValue::Number(1.0)),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("device", PropertyKind::Var, QmlValue::Undefined),
            ("deviceId", PropertyKind::String, QmlValue::String(String::new())),
            ("isDefault", PropertyKind::Bool, QmlValue::Bool(true)),
            ("hasAudio", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("volumeChanged", vec![]),
            ("mutedChanged", vec![]),
            ("deviceChanged", vec![]),
            ("deviceIdChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [("setVolume", vec!["volume"]), ("setMuted", vec!["muted"]), ("setDevice", vec!["device"])] {
            ensure_method(meta, method, &params);
        }
    });
    install_enum(engine, "AudioOutput", &[
        ("NoRole", 0.0), ("Accessibility", 1.0), ("Sonification", 2.0),
        ("Music", 3.0), ("Notification", 4.0), ("Alert", 5.0),
    ]);

    // SoundEffect.
    mutate_type(engine, "SoundEffect", |meta| {
        for (prop, kind, value, readonly) in [
            ("source", PropertyKind::String, QmlValue::String(String::new()), false),
            ("loops", PropertyKind::Int, QmlValue::Number(1.0), false),
            ("volume", PropertyKind::Real, QmlValue::Number(1.0), false),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("status", PropertyKind::Int, QmlValue::Number(0.0), true),
            ("playing", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("category", PropertyKind::String, QmlValue::String(String::new()), false),
            ("autoPlay", PropertyKind::Bool, QmlValue::Bool(false), false),
        ] {
            ensure_prop(meta, prop, kind, value, readonly);
        }
        for (signal, params) in [
            ("statusChanged", vec![]),
            ("playingChanged", vec![]),
            ("sourceChanged", vec![]),
            ("loopsChanged", vec![]),
            ("volumeChanged", vec![]),
            ("mutedChanged", vec![]),
            ("aboutToPlay", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for method in ["play", "stop", "pause"] {
            ensure_method(meta, method, &[]);
        }
    });
    install_enum(engine, "SoundEffect", &[
        ("Null", 0.0),
        ("Loading", 1.0),
        ("Ready", 2.0),
        ("Error", 3.0),
        ("Infinite", -1.0),
    ]);

    // AudioInput: explicitly unsupported (reports Error status/errorString).
    mutate_type(engine, "AudioInput", |meta| {
        for (prop, kind, value) in [
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("device", PropertyKind::Var, QmlValue::Undefined),
            ("deviceId", PropertyKind::String, QmlValue::String(String::new())),
            ("volume", PropertyKind::Real, QmlValue::Number(1.0)),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("state", PropertyKind::Int, QmlValue::Number(0.0)),
            ("error", PropertyKind::Int, QmlValue::Number(0.0)),
            ("errorString", PropertyKind::String, QmlValue::String(String::new())),
            ("duration", PropertyKind::Real, QmlValue::Number(0.0)),
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("activeChanged", vec![]),
            ("statusChanged", vec![]),
            ("stateChanged", vec![]),
            ("errorChanged", vec![]),
            ("errorOccurred", vec!["error", "errorString"]),
            ("sourceChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for method in ["start", "stop", "pause", "setDevice"] {
            ensure_method(meta, method, if method == "setDevice" { &["device"] } else { &[] });
        }
    });
    install_enum(engine, "AudioInput", &[
        ("NoError", 0.0),
        ("OpenError", 1.0),
        ("IOError", 2.0),
        ("UnderrunError", 3.0),
        ("FatalError", 4.0),
        ("Null", 0.0),
        ("Loading", 1.0),
        ("Ready", 2.0),
        ("Error", 3.0),
    ]);

    // MediaMetaData.
    mutate_type(engine, "MediaMetaData", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("artist", PropertyKind::String, QmlValue::String(String::new())),
            ("albumTitle", PropertyKind::String, QmlValue::String(String::new())),
            ("albumArtist", PropertyKind::String, QmlValue::String(String::new())),
            ("author", PropertyKind::String, QmlValue::String(String::new())),
            ("comment", PropertyKind::String, QmlValue::String(String::new())),
            ("date", PropertyKind::String, QmlValue::String(String::new())),
            ("genre", PropertyKind::String, QmlValue::String(String::new())),
            ("duration", PropertyKind::Int, QmlValue::Number(0.0)),
            ("mediaType", PropertyKind::Int, QmlValue::Number(0.0)),
            ("resolution", PropertyKind::Var, QmlValue::Undefined),
            ("videoFrameRate", PropertyKind::Real, QmlValue::Number(0.0)),
            ("videoCodec", PropertyKind::String, QmlValue::String(String::new())),
            ("audioCodec", PropertyKind::String, QmlValue::String(String::new())),
            ("audioBitRate", PropertyKind::Int, QmlValue::Number(0.0)),
            ("videoBitRate", PropertyKind::Int, QmlValue::Number(0.0)),
            ("pixelFormat", PropertyKind::String, QmlValue::String(String::new())),
            ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
            ("sampleRate", PropertyKind::Int, QmlValue::Number(0.0)),
            ("channelCount", PropertyKind::Int, QmlValue::Number(0.0)),
            ("url", PropertyKind::String, QmlValue::String(String::new())),
            ("coverArt", PropertyKind::Var, QmlValue::Undefined),
            ("albumCover", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("metaDataChanged", vec![]),
            ("titleChanged", vec![]),
            ("artistChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("value", vec!["key"]),
            ("stringValue", vec!["key"]),
            ("insert", vec!["key", "value"]),
            ("remove", vec!["key"]),
            ("clear", vec![]),
            ("keys", vec![]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    install_enum(engine, "MediaMetaData", &[
        ("Title", 0.0), ("Artist", 1.0), ("AlbumTitle", 2.0),
        ("AlbumArtist", 3.0), ("Author", 4.0), ("Comment", 5.0),
        ("Date", 6.0), ("Genre", 7.0), ("Duration", 8.0),
        ("MediaType", 9.0), ("Resolution", 10.0), ("VideoFrameRate", 11.0),
        ("VideoCodec", 12.0), ("AudioCodec", 13.0), ("AudioBitRate", 14.0),
        ("VideoBitRate", 15.0), ("PixelFormat", 16.0), ("Orientation", 17.0),
        ("SampleRate", 18.0), ("ChannelCount", 19.0), ("URL", 20.0),
        ("CoverArt", 21.0),
    ]);
}

fn install_media_extra_hooks(engine: &mut Engine) {
    for type_name in ["MediaPlayer", "Video"] {
        engine.register_native_factory(type_name, move |engine, object| {
            // Default metadata map so QML can read player.mediaMetaData.title.
            if matches!(engine.get_property(object, "mediaMetaData"), Ok(QmlValue::Undefined) | Ok(QmlValue::Null)) {
                let mut map = BTreeMap::new();
                for key in [
                    "title", "artist", "albumTitle", "albumArtist", "author", "comment",
                    "date", "genre", "videoCodec", "audioCodec", "pixelFormat", "url",
                ] {
                    map.insert(key.to_string(), QmlValue::String(String::new()));
                }
                map.insert("duration".into(), QmlValue::Number(0.0));
                map.insert("sampleRate".into(), QmlValue::Number(0.0));
                map.insert("channelCount".into(), QmlValue::Number(0.0));
                let _ = engine.set_property(object, "mediaMetaData", QmlValue::Map(map));
            }
            engine.register_native_property_listener(object, "audioOutput", |engine, object, _n, value| {
                if !matches!(engine.get_property(object, "audioOutput"), Ok(QmlValue::Undefined)) {
                    let _ = value;
                }
                emit(engine, object, "audioOutputChanged", Vec::new());
            });
            engine.register_native_method(object, "setPlaybackRate", |engine, object, args| {
                let rate = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0);
                let _ = engine.set_property(object, "playbackRate", QmlValue::Number(rate));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "setAudioOutput", |engine, object, args| {
                let value = args.first().cloned().unwrap_or(QmlValue::Null);
                let _ = engine.set_property(object, "audioOutput", value);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "setVideoOutput", |engine, object, args| {
                let value = args.first().cloned().unwrap_or(QmlValue::Null);
                let _ = engine.set_property(object, "videoOutput", value);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_property_listener(object, "source", |engine, object, _n, value| {
                let source = value.to_js_string();
                let loaded = !source.trim().is_empty();
                set_if_changed(engine, object, "available", QmlValue::Bool(true));
                if loaded {
                    let mut map = BTreeMap::new();
                    map.insert("url".into(), QmlValue::String(source));
                    if let Ok(QmlValue::Map(mut existing)) = engine.get_property(object, "mediaMetaData") {
                        for (k, v) in map {
                            existing.insert(k, v);
                        }
                        let _ = engine.set_property(object, "mediaMetaData", QmlValue::Map(existing));
                    }
                    emit(engine, object, "metaDataChanged", Vec::new());
                }
            });
        });
    }

    engine.register_native_factory("AudioOutput", |engine, object| {
        engine.register_native_property_listener(object, "volume", |engine, object, _n, value| {
            let volume = value.as_f64().unwrap_or(1.0).clamp(0.0, 1.0);
            set_if_changed(engine, object, "volume", QmlValue::Number(volume));
        });
        engine.register_native_method(object, "setVolume", |engine, object, args| {
            let volume = args.first().and_then(QmlValue::as_f64).unwrap_or(1.0).clamp(0.0, 1.0);
            let _ = engine.set_property(object, "volume", QmlValue::Number(volume));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setMuted", |engine, object, args| {
            let muted = args.first().map(|v| v.is_truthy()).unwrap_or(false);
            let _ = engine.set_property(object, "muted", QmlValue::Bool(muted));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setDevice", |engine, object, args| {
            let value = args.first().cloned().unwrap_or(QmlValue::Null);
            let _ = engine.set_property(object, "device", value);
            Ok(QmlValue::Undefined)
        });
    });

    engine.register_native_factory("SoundEffect", |engine, object| {
        let playing = Rc::new(RefCell::new(false));
        engine.register_native_property_listener(object, "source", |engine, object, _n, value| {
            let source = value.to_js_string();
            let status = if source.trim().is_empty() { 0.0 } else { 2.0 };
            set_if_changed(engine, object, "status", QmlValue::Number(status));
            if get_bool(engine, object, "autoPlay", false) && status > 0.0 {
                let _ = engine.invoke(object, "play", Vec::new());
            }
        });
        engine.register_native_property_listener(object, "volume", |engine, object, _n, value| {
            let volume = value.as_f64().unwrap_or(1.0).clamp(0.0, 1.0);
            set_if_changed(engine, object, "volume", QmlValue::Number(volume));
        });
        let play_state = playing.clone();
        engine.register_native_method(object, "play", move |engine, object, _args| {
            let source = engine
                .get_property(object, "source")
                .ok()
                .map(|v| v.to_js_string())
                .unwrap_or_default();
            if source.trim().is_empty() {
                set_if_changed(engine, object, "status", QmlValue::Number(0.0));
                return Ok(QmlValue::Undefined);
            }
            if !*play_state.borrow() {
                *play_state.borrow_mut() = true;
                set_if_changed(engine, object, "playing", QmlValue::Bool(true));
            }
            Ok(QmlValue::Undefined)
        });
        let stop_state = playing.clone();
        engine.register_native_method(object, "stop", move |engine, object, _args| {
            if *stop_state.borrow() {
                *stop_state.borrow_mut() = false;
                set_if_changed(engine, object, "playing", QmlValue::Bool(false));
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "pause", |_e, _o, _a| Ok(QmlValue::Undefined));
        engine.register_native_property_listener(object, "playing", {
            let state = playing.clone();
            move |engine, object, _n, value| {
                let want = value.is_truthy();
                if *state.borrow() != want {
                    *state.borrow_mut() = want;
                    if want {
                        emit(engine, object, "aboutToPlay", Vec::new());
                    }
                    emit(engine, object, "playingChanged", Vec::new());
                }
            }
        });
    });

    engine.register_native_factory("AudioInput", |engine, object| {
        engine.register_native_method(object, "start", |engine, object, _args| {
            let message = "AudioInput is not supported by the Kani headless runtime";
            set_if_changed(engine, object, "active", QmlValue::Bool(false));
            set_if_changed(engine, object, "status", QmlValue::Number(3.0));
            set_if_changed(engine, object, "state", QmlValue::Number(0.0));
            set_if_changed(engine, object, "error", QmlValue::Number(4.0));
            set_if_changed(engine, object, "errorString", QmlValue::String(message.into()));
            emit(engine, object, "errorChanged", Vec::new());
            emit(
                engine,
                object,
                "errorOccurred",
                vec![QmlValue::Number(4.0), QmlValue::String(message.into())],
            );
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "stop", |engine, object, _args| {
            set_if_changed(engine, object, "active", QmlValue::Bool(false));
            set_if_changed(engine, object, "state", QmlValue::Number(0.0));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "pause", |engine, object, _args| {
            set_if_changed(engine, object, "active", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setDevice", |engine, object, args| {
            let value = args.first().cloned().unwrap_or(QmlValue::Null);
            let _ = engine.set_property(object, "device", value);
            Ok(QmlValue::Undefined)
        });
    });

    engine.register_native_factory("MediaMetaData", |engine, object| {
        let fields = [
            "title", "artist", "albumTitle", "albumArtist", "author", "comment", "date",
            "genre", "duration", "mediaType", "resolution", "videoFrameRate", "videoCodec",
            "audioCodec", "audioBitRate", "videoBitRate", "pixelFormat", "orientation",
            "sampleRate", "channelCount", "url", "coverArt", "albumCover",
        ];
        engine.register_native_method(object, "value", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            Ok(engine.get_property(object, &key).unwrap_or(QmlValue::Undefined))
        });
        engine.register_native_method(object, "stringValue", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            Ok(QmlValue::String(
                engine.get_property(object, &key).map(|v| v.to_js_string()).unwrap_or_default(),
            ))
        });
        engine.register_native_method(object, "insert", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            if let Some(value) = args.get(1) {
                let _ = engine.set_property(object, &key, value.clone());
                emit(engine, object, "metaDataChanged", Vec::new());
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "remove", move |engine, object, args| {
            let key = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let key = normalize_meta_key(&key);
            let _ = engine.set_property(object, &key, QmlValue::String(String::new()));
            emit(engine, object, "metaDataChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "clear", move |engine, object, _args| {
            for field in fields {
                let _ = engine.set_property(object, field, QmlValue::String(String::new()));
            }
            emit(engine, object, "metaDataChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "keys", move |_engine, _object, _args| {
            let keys: Vec<QmlValue> = fields
                .iter()
                .map(|k| QmlValue::String((*k).to_string()))
                .collect();
            Ok(QmlValue::Array(keys))
        });
    });
}

fn normalize_meta_key(key: &str) -> String {
    match key {
        "Title" | "title" => "title".into(),
        "Artist" | "artist" => "artist".into(),
        "AlbumTitle" | "albumTitle" => "albumTitle".into(),
        "AlbumArtist" | "albumArtist" => "albumArtist".into(),
        "Author" | "author" => "author".into(),
        "Comment" | "comment" => "comment".into(),
        "Date" | "date" => "date".into(),
        "Genre" | "genre" => "genre".into(),
        "Duration" | "duration" => "duration".into(),
        "MediaType" | "mediaType" => "mediaType".into(),
        "Resolution" | "resolution" => "resolution".into(),
        "VideoFrameRate" | "videoFrameRate" => "videoFrameRate".into(),
        "VideoCodec" | "videoCodec" => "videoCodec".into(),
        "AudioCodec" | "audioCodec" => "audioCodec".into(),
        "AudioBitRate" | "audioBitRate" => "audioBitRate".into(),
        "VideoBitRate" | "videoBitRate" => "videoBitRate".into(),
        "PixelFormat" | "pixelFormat" => "pixelFormat".into(),
        "Orientation" | "orientation" => "orientation".into(),
        "SampleRate" | "sampleRate" => "sampleRate".into(),
        "ChannelCount" | "channelCount" => "channelCount".into(),
        "URL" | "url" => "url".into(),
        "CoverArt" | "coverArt" => "coverArt".into(),
        other => other.to_string(),
    }
}

pub fn install_multimedia(engine: &mut Engine) {
    install_multimedia_types(engine);
    install_media_extra_hooks(engine);
}

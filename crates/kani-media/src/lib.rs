// SPDX-License-Identifier: AGPL-3.0-only
//! Multimedia/frame layer for the pure-Rust Kani engine.
//!
//! `kani-media` implements the backend boundary declared by
//! `kani_shell::media` (`MediaBackend`, `VideoFrameSource`, `MediaFrame`,
//! `MediaInfo`, `PlaybackState`, `MediaError`, `MediaCommand`) without Qt,
//! wgpu or linking FFmpeg libraries:
//!
//! * [`ffmpeg::FfmpegCliBackend`] probes containers with `ffprobe` and extracts
//!   tightly packed RGBA8 frames with `ffmpeg` on a worker thread (bounded
//!   one-frame pipe, kill on cancel/drop, no shell). It handles local video
//!   files as well as static images; audio is probed but not decoded.
//! * [`image::AnimatedImageBackend`] is the pure-Rust fallback for PNG, JPEG,
//!   WebP, BMP and animated GIF/APNG/WebP frames using the `image`/`gif`
//!   stack. It needs no external binaries and supports duration-less static
//!   images.
//! * [`hub::MediaHub`] reference-counts consumers per source, reuses slots,
//!   validates/converts frame formats, keeps an optional bounded LRU frame
//!   cache, exposes statistics/error state and implements [`VideoFrameSource`]
//!   for the primary source.
//!
//! All decoding happens outside `kani-render`; a renderer only uploads the
//! returned [`MediaFrame`] RGBA8 pixels. The backend contract, architecture
//! and limitations are documented in `crates/kani-media/README.md`.

pub mod audio;
pub mod ffmpeg;
pub mod hub;
pub mod image;

mod transport;

pub use audio::{
    AUDIO_BACKEND_ENV, AUDIO_SINK_ENV, AudioBackendKind, AudioFormat, AudioMixer, AudioSink,
    AudioSinkStats, AudioVoice, CommandAudioSink, MemoryAudioSink, NullAudioSink, PcmClip,
    PlayerCommandKind, SoftwareAudioPlayer, audio_backend_from_environment,
    available_player_command, available_player_command_in_path, decode_audio_source,
    decode_audio_with_ffmpeg, decode_raw_pcm, decode_wav_bytes, decode_wav_file,
    resolve_audio_backend, resolve_audio_backend_with, synthesize_tone,
};
pub use ffmpeg::{FfmpegCliBackend, ffmpeg_tools_available, parse_ffprobe_flat, tools_available};
pub use hub::{
    BackendKind, CacheConfig, FrameFormat, HubStats, MediaHub, MediaSource, PixelFormat,
    RawPixelFormat, SourceId, convert_nv12_to_rgba, convert_to_rgba8, convert_yuv420p_to_rgba,
    frame_format, validate_frame,
};
pub use image::{
    AnimatedImageBackend, ImageFormatKind, is_supported_image_bytes, is_supported_image_path,
    sniff_image_format,
};

// Re-export the shared traits/types so consumers can depend only on
// `kani-media` when wiring video sources.
pub use kani_shell::media::{
    MediaBackend, MediaCommand, MediaError, MediaFrame, MediaInfo, MediaSnapshot, PlaybackState,
    TestMediaBackend, VideoFrameSource,
};

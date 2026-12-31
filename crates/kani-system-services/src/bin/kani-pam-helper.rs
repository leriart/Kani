// SPDX-License-Identifier: AGPL-3.0-only
//! Reference PAM protocol helper for development and headless tests.
//!
//! This binary NEVER loads libpam and never touches system PAM configuration.
//! It implements the framed JSON protocol from `kani_system_services::pam`
//! with scripted scenarios selected by `--mode` (or `KANI_PAM_HELPER_MODE`).
//! Production builds are expected to provide a real helper linked against
//! libpam that speaks the same wire protocol; see the crate README.
//!
//! Modes:
//! * `success` (default): prompt once for a secret and compare against
//!   `--password` / `KANI_PAM_HELPER_PASSWORD` (default `secret`).
//! * `echo`: prompt with an echoed response, then succeed.
//! * `info_then_success`: send an informational message, then a secret prompt.
//! * `max_tries`: prompt once, then complete with `MaxTries`.
//! * `start_failed` / `service_error`: fail immediately after `Start`.
//! * `hang`: accept `Start` then sleep forever (for timeout/abort tests).
//! * `malformed`: write a corrupt JSON frame after `Start`.
//! * `oversized`: write an oversized length prefix after `Start`.
//! * `partial`: write every frame byte-by-byte with small delays.
//! * `close`: close stdout immediately after `Start` without a result.

use std::io::{Read, Write};
use std::thread;
use std::time::Duration;

use kani_system_services::codec::{FrameDecoder, encode_frame};
use kani_system_services::pam::{
    HelperMessage, HostMessage, PamResult, PamWireError, PromptKind,
};

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}

fn write_frame(message: &HelperMessage, partial: bool) -> std::io::Result<()> {
    let frame = encode_frame(message).map_err(std::io::Error::other)?;
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    if partial {
        for byte in frame {
            lock.write_all(&[byte])?;
            lock.flush()?;
            thread::sleep(Duration::from_millis(1));
        }
    } else {
        lock.write_all(&frame)?;
        lock.flush()?;
    }
    Ok(())
}

fn completed(result: PamResult) -> HelperMessage {
    HelperMessage::Completed { result }
}

fn send(message: HelperMessage, partial: bool) -> ! {
    let _ = write_frame(&message, partial);
    std::process::exit(0);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = arg_value(&args, "--mode")
        .or_else(|| std::env::var("KANI_PAM_HELPER_MODE").ok())
        .unwrap_or_else(|| "success".into());
    let password = arg_value(&args, "--password")
        .or_else(|| std::env::var("KANI_PAM_HELPER_PASSWORD").ok())
        .unwrap_or_else(|| "secret".into());
    let partial = mode == "partial";

    let stdin = std::io::stdin();
    let mut lock = stdin.lock();
    let mut decoder = FrameDecoder::default();
    let mut chunk = [0u8; 4096];

    loop {
        let count = match lock.read(&mut chunk) {
            Ok(0) => return,
            Ok(count) => count,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        decoder.push(&chunk[..count]);
        loop {
            let message = match decoder.next_json::<HostMessage>() {
                Ok(Some(message)) => message,
                Ok(None) => break,
                Err(_) => return,
            };
            match message {
                HostMessage::Start { user, .. } => {
                    match mode.as_str() {
                        "hang" => loop {
                            thread::sleep(Duration::from_secs(60));
                        },
                        "malformed" => {
                            let payload = b"{not-json";
                            let stdout = std::io::stdout();
                            let mut out = stdout.lock();
                            let _ = out.write_all(&(payload.len() as u32).to_be_bytes());
                            let _ = out.write_all(payload);
                            let _ = out.flush();
                            std::process::exit(0);
                        }
                        "oversized" => {
                            let stdout = std::io::stdout();
                            let mut out = stdout.lock();
                            let _ = out.write_all(&u32::MAX.to_be_bytes());
                            let _ = out.flush();
                            std::process::exit(0);
                        }
                        "close" => std::process::exit(0),
                        "start_failed" => send(
                            HelperMessage::Error {
                                error: PamWireError::StartFailed {
                                    message: format!("no PAM service for {user}"),
                                },
                            },
                            partial,
                        ),
                        "service_error" => send(
                            HelperMessage::Error {
                                error: PamWireError::ServiceError {
                                    message: "PAM service error".into(),
                                },
                            },
                            partial,
                        ),
                        "info_then_success" => {
                            let _ = write_frame(
                                &HelperMessage::prompt(
                                    "Authenticating",
                                    PromptKind::EchoOff,
                                    false,
                                    false,
                                ),
                                partial,
                            );
                            let _ = write_frame(
                                &HelperMessage::prompt(
                                    format!("Password for {user}: "),
                                    PromptKind::Secret,
                                    false,
                                    true,
                                ),
                                partial,
                            );
                        }
                        "echo" => {
                            let _ = write_frame(
                                &HelperMessage::prompt(
                                    format!("Username for {user}: "),
                                    PromptKind::Echo,
                                    false,
                                    true,
                                ),
                                partial,
                            );
                        }
                        _ => {
                            let _ = write_frame(
                                &HelperMessage::prompt(
                                    format!("Password for {user}: "),
                                    PromptKind::Secret,
                                    false,
                                    true,
                                ),
                                partial,
                            );
                        }
                    }
                }
                HostMessage::Response { value } => match mode.as_str() {
                    "echo" | "info_then_success" => {
                        if mode == "info_then_success" && value != password {
                            send(
                                completed(PamResult::Failed),
                                partial,
                            );
                        }
                        send(completed(PamResult::Success), partial);
                    }
                    "max_tries" => {
                        send(completed(PamResult::MaxTries), partial);
                    }
                    _ => {
                        let result = if value == password {
                            PamResult::Success
                        } else {
                            PamResult::Failed
                        };
                        send(completed(result), partial);
                    }
                },
                HostMessage::Abort => {
                    send(
                        HelperMessage::Error {
                            error: PamWireError::Aborted,
                        },
                        partial,
                    );
                }
            }
        }
    }
}

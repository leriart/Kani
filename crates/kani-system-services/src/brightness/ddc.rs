// SPDX-License-Identifier: AGPL-3.0-only
//! External DDC/CI backend wrapping a `ddcutil`-compatible command.
//!
//! The executable path is always explicit ([`DdcBackend::new`]) and no command
//! runs during construction. Tests use a temporary fake script so no real
//! I2C/DDC monitor is ever touched. Argument construction and output parsing
//! are pure helper functions covered by unit tests.

use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{BrightnessBackend, BrightnessDevice, BrightnessError, BrightnessKind};

/// Default external command timeout.
pub const DEFAULT_DDC_TIMEOUT: Duration = Duration::from_secs(5);

/// Metadata parsed from one `Display N` block of `ddcutil detect --brief`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DdcDisplay {
    pub number: u32,
    pub bus: Option<String>,
    pub connector: Option<String>,
    pub monitor: Option<String>,
}

impl DdcDisplay {
    pub fn id(&self) -> String {
        format!("ddc-{}", self.number)
    }

    fn display_name(&self) -> String {
        self.monitor
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("DDC display {}", self.number))
    }
}

/// DDC/CI backend backed by an explicit external tool (normally `ddcutil`).
#[derive(Debug, Clone)]
pub struct DdcBackend {
    tool: std::path::PathBuf,
    timeout: Duration,
    displays: Vec<DdcDisplay>,
    values: std::collections::BTreeMap<u32, (u32, u32)>,
}

impl DdcBackend {
    /// Creates a backend for `tool`; nothing is executed until `list_devices`,
    /// `refresh_device` or `set_brightness` is called.
    pub fn new(tool: impl Into<std::path::PathBuf>) -> Self {
        Self {
            tool: tool.into(),
            timeout: DEFAULT_DDC_TIMEOUT,
            displays: Vec::new(),
            values: std::collections::BTreeMap::new(),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn tool(&self) -> &std::path::Path {
        &self.tool
    }

    fn query_brightness(&self, number: u32) -> Result<(u32, u32), BrightnessError> {
        let args = vec![
            "getvcp".to_string(),
            "10".to_string(),
            "--brief".to_string(),
            "--display".to_string(),
            number.to_string(),
        ];
        let output = self.run_tool(&args)?;
        parse_ddcutil_getvcp_brightness(&output)
    }

    fn find_display(&self, id: &str) -> Result<&DdcDisplay, BrightnessError> {
        self.displays
            .iter()
            .find(|display| display.id() == id)
            .ok_or_else(|| BrightnessError::NotFound(id.to_string()))
    }

    fn device_for(&self, display: &DdcDisplay, readable: bool, writable: bool) -> BrightnessDevice {
        let (current, max) = self.values.get(&display.number).copied().unwrap_or((0, 100));
        BrightnessDevice {
            id: display.id(),
            name: display.display_name(),
            kind: BrightnessKind::Ddc,
            current: if readable { current } else { 0 },
            max: if readable { max } else { 100 },
            actual: None,
            readable,
            writable,
        }
    }

    fn run_tool(&self, args: &[String]) -> Result<String, BrightnessError> {
        let command_text = format!("{} {}", self.tool.display(), args.join(" "));
        let mut command = Command::new(&self.tool);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|err| {
            BrightnessError::Backend(format!("failed to spawn {command_text}: {err}"))
        })?;
        let mut stdout = child.stdout.take().ok_or_else(|| {
            BrightnessError::Backend(format!("stdout unavailable for {command_text}"))
        })?;
        let mut stderr = child.stderr.take().ok_or_else(|| {
            BrightnessError::Backend(format!("stderr unavailable for {command_text}"))
        })?;
        let stdout_handle = thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stdout, &mut buffer);
            buffer
        });
        let stderr_handle = thread::spawn(move || {
            let mut buffer = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stderr, &mut buffer);
            buffer
        });

        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if start.elapsed() >= self.timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        // Do not join reader threads: a grandchild may still
                        // hold the pipes open. They exit when the pipes close.
                        drop(stdout_handle);
                        drop(stderr_handle);
                        return Err(BrightnessError::Timeout(command_text));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err(BrightnessError::Backend(format!(
                        "failed to wait for {command_text}: {err}"
                    )));
                }
            }
        };
        let stdout_bytes = stdout_handle.join().unwrap_or_default();
        let stderr_bytes = stderr_handle.join().unwrap_or_default();
        if !status.success() {
            let stderr_text = String::from_utf8_lossy(&stderr_bytes);
            let stderr_text: String = stderr_text.trim().chars().take(512).collect();
            return Err(BrightnessError::CommandFailed {
                command: command_text,
                status: status.code(),
                stderr: stderr_text,
            });
        }
        Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
    }
}

/// Parses `ddcutil detect --brief` output into display metadata blocks.
pub fn parse_ddcutil_detect(text: &str) -> Result<Vec<DdcDisplay>, BrightnessError> {
    let mut displays: Vec<DdcDisplay> = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Display ") {
            let number = rest
                .split_whitespace()
                .next()
                .and_then(|token| token.parse::<u32>().ok())
                .ok_or_else(|| {
                    BrightnessError::Parse(format!("invalid display header: {line:?}"))
                })?;
            if displays.iter().any(|display| display.number == number) {
                return Err(BrightnessError::Parse(format!(
                    "duplicate display number {number}"
                )));
            }
            displays.push(DdcDisplay {
                number,
                ..DdcDisplay::default()
            });
            continue;
        }
        let Some(display) = displays.last_mut() else {
            continue;
        };
        if let Some(value) = line.strip_prefix("I2C bus:") {
            let value = value.trim();
            if !value.is_empty() {
                display.bus = Some(value.to_string());
            }
        } else if let Some(value) = line.strip_prefix("DRM connector:") {
            let value = value.trim();
            if !value.is_empty() {
                display.connector = Some(value.to_string());
            }
        } else if let Some(value) = line.strip_prefix("Monitor:") {
            let value = value.trim();
            if !value.is_empty() {
                display.monitor = Some(value.to_string());
            }
        }
    }
    if displays.is_empty() {
        return Err(BrightnessError::Parse(
            "ddcutil detect produced no display blocks".into(),
        ));
    }
    Ok(displays)
}

/// Parses `VCP 10 C <current> <max>` output from `getvcp 10 --brief`.
pub fn parse_ddcutil_getvcp_brightness(text: &str) -> Result<(u32, u32), BrightnessError> {
    for raw_line in text.lines() {
        let tokens: Vec<&str> = raw_line.split_whitespace().collect();
        let Some(vcp_index) = tokens
            .windows(2)
            .position(|pair| pair[0] == "VCP" && pair[1] == "10")
        else {
            continue;
        };
        let mut numbers = Vec::new();
        for token in &tokens[vcp_index + 2..] {
            if let Ok(value) = token.parse::<u32>() {
                numbers.push(value);
            }
        }
        if numbers.len() < 2 {
            return Err(BrightnessError::Parse(format!(
                "missing brightness current/max in line: {raw_line:?}"
            )));
        }
        let current = numbers[numbers.len() - 2];
        let max = numbers[numbers.len() - 1];
        if max == 0 {
            return Err(BrightnessError::Parse("VCP 10 max value is zero".into()));
        }
        return Ok((current.min(max), max));
    }
    Err(BrightnessError::Parse(format!(
        "no VCP 10 brightness response in {text:?}"
    )))
}

impl BrightnessBackend for DdcBackend {
    fn list_devices(&mut self) -> Result<Vec<BrightnessDevice>, BrightnessError> {
        let output = self.run_tool(&["detect".to_string(), "--brief".to_string()])?;
        let displays = parse_ddcutil_detect(&output)?;
        self.displays = displays;
        self.values.clear();
        let mut devices = Vec::new();
        for index in 0..self.displays.len() {
            let display = self.displays[index].clone();
            match self.query_brightness(display.number) {
                Ok((current, max)) => {
                    self.values.insert(display.number, (current, max));
                    devices.push(self.device_for(&display, true, true));
                }
                Err(_) => {
                    devices.push(self.device_for(&display, false, false));
                }
            }
        }
        Ok(devices)
    }

    fn refresh_device(&mut self, id: &str) -> Result<BrightnessDevice, BrightnessError> {
        let display = self.find_display(id)?.clone();
        let (current, max) = self.query_brightness(display.number)?;
        self.values.insert(display.number, (current, max));
        Ok(self.device_for(&display, true, true))
    }

    fn set_brightness(
        &mut self,
        id: &str,
        value: u32,
    ) -> Result<BrightnessDevice, BrightnessError> {
        let display = self.find_display(id)?.clone();
        let max = self
            .values
            .get(&display.number)
            .map(|(_, max)| *max)
            .unwrap_or(100);
        if value > max {
            return Err(BrightnessError::InvalidValue(format!(
                "value {value} exceeds VCP 10 max {max}"
            )));
        }
        let args = vec![
            "setvcp".to_string(),
            "10".to_string(),
            value.to_string(),
            "--display".to_string(),
            display.number.to_string(),
        ];
        let output = self.run_tool(&args)?;
        if !output.trim().is_empty() {
            // Some ddcutil versions print a status line; it is harmless.
        }
        self.values.insert(display.number, (value, max));
        Ok(self.device_for(&display, true, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn detect_parser_reads_multiple_displays_and_rejects_bad_input() {
        let text = "\
Display 1
   I2C bus:  /dev/i2c-5
   DRM connector: card0-DP-1
   Monitor: DEL A0D1F1 - DELL U2410

Display 2
   I2C bus:  /dev/i2c-6
   Monitor: SAM 1234
";
        let displays = parse_ddcutil_detect(text).unwrap();
        assert_eq!(displays.len(), 2);
        assert_eq!(displays[0].number, 1);
        assert_eq!(displays[0].id(), "ddc-1");
        assert_eq!(displays[0].bus.as_deref(), Some("/dev/i2c-5"));
        assert_eq!(displays[0].connector.as_deref(), Some("card0-DP-1"));
        assert_eq!(displays[0].monitor.as_deref(), Some("DEL A0D1F1 - DELL U2410"));
        assert_eq!(displays[1].number, 2);
        assert_eq!(displays[1].monitor.as_deref(), Some("SAM 1234"));

        assert!(matches!(
            parse_ddcutil_detect(""),
            Err(BrightnessError::Parse(_))
        ));
        assert!(matches!(
            parse_ddcutil_detect("Display x\n"),
            Err(BrightnessError::Parse(_))
        ));
        assert!(matches!(
            parse_ddcutil_detect("Display 1\nDisplay 1\n"),
            Err(BrightnessError::Parse(_))
        ));
    }

    #[test]
    fn getvcp_parser_handles_variants_and_errors() {
        assert_eq!(
            parse_ddcutil_getvcp_brightness("VCP 10 C 50 100\n").unwrap(),
            (50, 100)
        );
        assert_eq!(
            parse_ddcutil_getvcp_brightness("something\nVCP 10 C 200 255\n").unwrap(),
            (200, 255)
        );
        assert_eq!(
            parse_ddcutil_getvcp_brightness("VCP 10 CNC 12 100\n").unwrap(),
            (12, 100)
        );
        // Current above max is clamped defensively.
        assert_eq!(
            parse_ddcutil_getvcp_brightness("VCP 10 C 150 100\n").unwrap(),
            (100, 100)
        );
        assert!(matches!(
            parse_ddcutil_getvcp_brightness("VCP 08 C 50 100\n"),
            Err(BrightnessError::Parse(_))
        ));
        assert!(matches!(
            parse_ddcutil_getvcp_brightness("VCP 10 C 50\n"),
            Err(BrightnessError::Parse(_))
        ));
        assert!(matches!(
            parse_ddcutil_getvcp_brightness("VCP 10 C 50 0\n"),
            Err(BrightnessError::Parse(_))
        ));
    }

    fn write_fake_ddcutil(dir: &std::path::Path, log: &std::path::Path) -> std::path::PathBuf {
        let script = dir.join("fake-ddcutil.sh");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{}'
case "$1" in
  detect)
    printf 'Display 1\n   I2C bus:  /dev/i2c-5\n   Monitor: DEL U2410\n'
    printf 'Display 2\n   I2C bus:  /dev/i2c-6\n   Monitor: SAM 1234\n'
    ;;
  getvcp)
    display="1"
    prev=""
    for arg in "$@"; do
      if [ "$prev" = "--display" ]; then display="$arg"; fi
      prev="$arg"
    done
    if [ "$display" = "2" ]; then
      printf 'VCP 10 C 80 100\n'
    else
      printf 'VCP 10 C 40 100\n'
    fi
    ;;
  setvcp)
    exit 0
    ;;
  *)
    echo "unexpected command $1" >&2
    exit 2
    ;;
esac
"#,
            log.display()
        );
        fs::write(&script, body).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[test]
    fn fake_ddcutil_lists_devices_and_constructs_commands() {
        if !std::path::Path::new("/bin/sh").exists() {
            eprintln!("skipping fake ddcutil test: /bin/sh missing");
            return;
        }
        let tmp = TempDir::new("ddc");
        let log = tmp.path().join("log");
        let script = write_fake_ddcutil(tmp.path(), &log);
        let mut backend = DdcBackend::new(script);

        let devices = backend.list_devices().unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id, "ddc-1");
        assert_eq!(devices[0].name, "DEL U2410");
        assert_eq!(devices[0].kind, BrightnessKind::Ddc);
        assert_eq!(devices[0].current, 40);
        assert_eq!(devices[0].max, 100);
        assert!(devices[0].readable);
        assert!(devices[0].writable);
        assert_eq!(devices[1].id, "ddc-2");
        assert_eq!(devices[1].name, "SAM 1234");
        assert_eq!(devices[1].current, 80);

        let refreshed = backend.refresh_device("ddc-1").unwrap();
        assert_eq!(refreshed.current, 40);

        let updated = backend.set_brightness("ddc-1", 70).unwrap();
        assert_eq!(updated.current, 70);
        assert_eq!(updated.max, 100);
        assert!(matches!(
            backend.set_brightness("ddc-1", 150),
            Err(BrightnessError::InvalidValue(_))
        ));
        assert!(matches!(
            backend.set_brightness("ddc-9", 10),
            Err(BrightnessError::NotFound(_))
        ));

        let logged = fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(lines[0], "detect --brief");
        assert!(lines.contains(&"getvcp 10 --brief --display 1"));
        assert!(lines.contains(&"getvcp 10 --brief --display 2"));
        assert!(lines.contains(&"setvcp 10 70 --display 1"));
    }

    #[test]
    fn fake_ddcutil_failure_maps_to_command_failed_and_missing_tool_is_backend_error() {
        if !std::path::Path::new("/bin/sh").exists() {
            eprintln!("skipping fake ddcutil failure test: /bin/sh missing");
            return;
        }
        let tmp = TempDir::new("ddc-fail");
        let script = tmp.path().join("fail.sh");
        fs::write(&script, "#!/bin/sh\necho 'access denied' >&2\nexit 3\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let mut backend = DdcBackend::new(script);
        let err = backend.list_devices().unwrap_err();
        match err {
            BrightnessError::CommandFailed { status, stderr, .. } => {
                assert_eq!(status, Some(3));
                assert!(stderr.contains("access denied"));
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let mut missing = DdcBackend::new(tmp.path().join("no-such-tool"));
        assert!(matches!(missing.list_devices(), Err(BrightnessError::Backend(_))));
    }

    #[test]
    fn timeout_kills_hanging_tool() {
        if !std::path::Path::new("/bin/sh").exists() {
            eprintln!("skipping fake ddcutil timeout test: /bin/sh missing");
            return;
        }
        let tmp = TempDir::new("ddc-timeout");
        let script = tmp.path().join("hang.sh");
        fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let mut backend = DdcBackend::new(script).with_timeout(Duration::from_millis(100));
        let err = backend.list_devices().unwrap_err();
        assert!(matches!(err, BrightnessError::Timeout(_)), "unexpected error: {err:?}");
    }
}

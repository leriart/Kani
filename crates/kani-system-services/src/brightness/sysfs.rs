// SPDX-License-Identifier: AGPL-3.0-only
//! Linux sysfs backlight backend (`/sys/class/backlight`).
//!
//! The root directory is injectable so tests can use temporary fixtures and
//! never touch real backlight devices. All file operations are fallible:
//! permission errors or malformed values degrade to `readable = false`
//! instead of panicking, and writes map errors to [`BrightnessError`].

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::{BrightnessBackend, BrightnessDevice, BrightnessError, BrightnessKind};

/// Sysfs backlight backend rooted at a configurable directory.
#[derive(Debug, Clone)]
pub struct SysfsBackend {
    root: PathBuf,
}

impl SysfsBackend {
    /// Backend rooted at the real `/sys/class/backlight`.
    pub fn system() -> Self {
        Self::new("/sys/class/backlight")
    }

    /// Backend rooted at an arbitrary directory (temporary fixtures in tests).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn list_entries(&self) -> Result<Vec<String>, BrightnessError> {
        let read_dir = match fs::read_dir(&self.root) {
            Ok(read_dir) => read_dir,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                return Err(BrightnessError::PermissionDenied(self.root.clone()))
            }
            Err(err) => {
                return Err(BrightnessError::Io {
                    path: self.root.clone(),
                    source: err,
                })
            }
        };
        let mut ids = Vec::new();
        for entry in read_dir {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if let Some(name) = entry.file_name().to_str() {
                if !name.is_empty() {
                    ids.push(name.to_string());
                }
            }
        }
        ids.sort();
        Ok(ids)
    }

    fn valid_id(id: &str) -> bool {
        !id.is_empty()
            && id != "."
            && id != ".."
            && !id.contains('/')
            && !id.contains('\\')
            && Path::new(id).components().count() == 1
    }

    fn read_device_dir(&self, id: &str) -> Result<BrightnessDevice, BrightnessError> {
        if !Self::valid_id(id) {
            return Err(BrightnessError::NotFound(id.to_string()));
        }
        let dir = self.root.join(id);
        if !dir.is_dir() {
            return Err(BrightnessError::NotFound(id.to_string()));
        }
        Ok(read_sysfs_device(&dir, id))
    }
}

fn read_trim(path: &Path) -> std::io::Result<String> {
    Ok(fs::read_to_string(path)?.trim().to_string())
}

fn read_u32(path: &Path) -> Option<u32> {
    read_trim(path).ok()?.parse::<u32>().ok()
}

fn is_writable_probe(path: &Path) -> bool {
    // Opening a sysfs attribute write-only without writing does not change the
    // value; it only checks permission. Never panic on failure.
    OpenOptions::new().write(true).open(path).is_ok()
}

fn read_sysfs_device(dir: &Path, id: &str) -> BrightnessDevice {
    let brightness_path = dir.join("brightness");
    let max_path = dir.join("max_brightness");
    let actual_path = dir.join("actual_brightness");

    let max = read_u32(&max_path).unwrap_or(0);
    let brightness = read_u32(&brightness_path);
    let actual = read_u32(&actual_path);
    let readable = brightness.is_some() && max > 0;
    let writable = brightness_path.is_file() && is_writable_probe(&brightness_path);
    let name = read_trim(&dir.join("device/name"))
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| id.to_string());

    BrightnessDevice {
        id: id.to_string(),
        name,
        kind: BrightnessKind::Backlight,
        current: brightness.unwrap_or(0),
        max,
        actual,
        readable,
        writable,
    }
}

fn map_write_error(path: &Path, id: &str, err: std::io::Error) -> BrightnessError {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => BrightnessError::PermissionDenied(path.to_path_buf()),
        std::io::ErrorKind::NotFound => BrightnessError::NotFound(id.to_string()),
        _ => BrightnessError::Io {
            path: path.to_path_buf(),
            source: err,
        },
    }
}

impl BrightnessBackend for SysfsBackend {
    fn list_devices(&mut self) -> Result<Vec<BrightnessDevice>, BrightnessError> {
        let mut devices = Vec::new();
        for id in self.list_entries()? {
            devices.push(self.read_device_dir(&id)?);
        }
        Ok(devices)
    }

    fn refresh_device(&mut self, id: &str) -> Result<BrightnessDevice, BrightnessError> {
        self.read_device_dir(id)
    }

    fn set_brightness(
        &mut self,
        id: &str,
        value: u32,
    ) -> Result<BrightnessDevice, BrightnessError> {
        if !Self::valid_id(id) {
            return Err(BrightnessError::NotFound(id.to_string()));
        }
        let dir = self.root.join(id);
        if !dir.is_dir() {
            return Err(BrightnessError::NotFound(id.to_string()));
        }
        let device = read_sysfs_device(&dir, id);
        if device.max == 0 {
            return Err(BrightnessError::InvalidValue(format!(
                "device {id} has no valid max_brightness"
            )));
        }
        if value > device.max {
            return Err(BrightnessError::InvalidValue(format!(
                "value {value} exceeds max_brightness {}",
                device.max
            )));
        }
        let brightness_path = dir.join("brightness");
        let mut file = OpenOptions::new()
            .write(true)
            .open(&brightness_path)
            .map_err(|err| map_write_error(&brightness_path, id, err))?;
        let payload = format!("{value}\n");
        if let Err(err) = file.write_all(payload.as_bytes()).and_then(|_| file.flush()) {
            return Err(map_write_error(&brightness_path, id, err));
        }
        drop(file);
        self.refresh_device(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    fn write_backlight(root: &Path, id: &str, max: &str, brightness: &str, actual: Option<&str>, name: Option<&str>) {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("max_brightness"), format!("{max}\n")).unwrap();
        fs::write(dir.join("brightness"), format!("{brightness}\n")).unwrap();
        if let Some(actual) = actual {
            fs::write(dir.join("actual_brightness"), format!("{actual}\n")).unwrap();
        }
        if let Some(name) = name {
            let device_dir = dir.join("device");
            fs::create_dir_all(&device_dir).unwrap();
            fs::write(device_dir.join("name"), format!("{name}\n")).unwrap();
        }
    }

    #[test]
    fn scans_temp_fixture_and_updates_brightness() {
        let tmp = TempDir::new("sysfs");
        let root = tmp.path().join("backlight");
        fs::create_dir_all(&root).unwrap();
        write_backlight(&root, "intel_backlight", "1000", "250", Some("240"), Some("intel_backlight"));
        write_backlight(&root, "acpi_video0", "10", "5", None, None);
        // Non-directory entries and malformed devices are tolerated.
        fs::write(root.join("README"), "not a device").unwrap();
        let broken = root.join("broken");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("max_brightness"), "not-a-number\n").unwrap();

        let mut backend = SysfsBackend::new(&root);
        let devices = backend.list_devices().unwrap();
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["acpi_video0", "broken", "intel_backlight"]);

        let intel = devices.iter().find(|d| d.id == "intel_backlight").unwrap();
        assert_eq!(intel.name, "intel_backlight");
        assert_eq!(intel.kind, BrightnessKind::Backlight);
        assert_eq!(intel.current, 250);
        assert_eq!(intel.max, 1000);
        assert_eq!(intel.actual, Some(240));
        assert_eq!(intel.percentage(), 25.0);
        assert!(intel.readable);
        assert!(intel.writable);

        let broken = devices.iter().find(|d| d.id == "broken").unwrap();
        assert_eq!(broken.max, 0);
        assert!(!broken.readable);
        assert!(!broken.writable);

        let updated = backend.set_brightness("intel_backlight", 500).unwrap();
        assert_eq!(updated.current, 500);
        assert_eq!(
            fs::read_to_string(root.join("intel_backlight/brightness"))
                .unwrap()
                .trim(),
            "500"
        );
        assert_eq!(backend.refresh_device("intel_backlight").unwrap().current, 500);
    }

    #[test]
    fn missing_root_and_invalid_ids_are_errors_or_empty() {
        let tmp = TempDir::new("sysfs-missing");
        let mut backend = SysfsBackend::new(tmp.path().join("does-not-exist"));
        assert!(backend.list_devices().unwrap().is_empty());
        assert!(matches!(
            backend.refresh_device("intel_backlight"),
            Err(BrightnessError::NotFound(_))
        ));
        assert!(matches!(
            backend.set_brightness("../escape", 10),
            Err(BrightnessError::NotFound(_))
        ));
        assert!(matches!(
            backend.refresh_device(""),
            Err(BrightnessError::NotFound(_))
        ));
    }

    #[test]
    fn invalid_values_and_missing_device_are_rejected() {
        let tmp = TempDir::new("sysfs-values");
        let root = tmp.path().join("backlight");
        fs::create_dir_all(&root).unwrap();
        write_backlight(&root, "panel", "100", "50", None, None);
        let mut backend = SysfsBackend::new(&root);
        assert!(matches!(
            backend.set_brightness("panel", 101),
            Err(BrightnessError::InvalidValue(_))
        ));
        assert!(matches!(
            backend.set_brightness("missing", 10),
            Err(BrightnessError::NotFound(_))
        ));
        // Unreadable directory entries do not abort the scan.
        let broken = root.join("no-max");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("brightness"), "5\n").unwrap();
        assert!(matches!(
            backend.set_brightness("no-max", 1),
            Err(BrightnessError::InvalidValue(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn permission_errors_are_reported_without_panicking() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = TempDir::new("sysfs-perm");
        let root = tmp.path().join("backlight");
        fs::create_dir_all(&root).unwrap();
        write_backlight(&root, "panel", "100", "50", None, None);
        let brightness = root.join("panel/brightness");
        fs::set_permissions(&brightness, fs::Permissions::from_mode(0o444)).unwrap();

        let mut backend = SysfsBackend::new(&root);
        let devices = backend.list_devices().unwrap();
        let device = &devices[0];
        assert!(!device.writable);
        // Reading still succeeds.
        assert!(device.readable);
        if fs::metadata("/proc/self/status")
            .ok()
            .and_then(|_| std::env::var("USER").ok())
            .is_some()
        {
            // On non-root test runners the write fails with PermissionDenied;
            // root can still write, so accept either outcome without panicking.
            match backend.set_brightness("panel", 10) {
                Err(BrightnessError::PermissionDenied(path)) => assert_eq!(path, brightness),
                Ok(device) => assert_eq!(device.current, 10),
                Err(other) => panic!("unexpected error: {other:?}"),
            }
        }

        // Unreadable max_brightness should degrade to readable = false, not panic.
        fs::set_permissions(root.join("panel/max_brightness"), fs::Permissions::from_mode(0o000)).unwrap();
        let device = backend.refresh_device("panel").unwrap();
        assert!(!device.readable);
    }
}

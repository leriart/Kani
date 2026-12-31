// SPDX-License-Identifier: AGPL-3.0-only
//! Shader registry with validation and hot-reload support.
//!
//! Validation is delegated to `kani-render`'s naga-based WGSL validator. A
//! failed reload keeps the last valid source in place so the shell never
//! loses a working shader because of a temporary syntax error.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kani_render::{validate_user_shader, ValidatedShader};

/// One registered user shader.
#[derive(Debug, Clone)]
pub struct ShaderEntry {
    pub name: String,
    pub source: String,
    pub path: Option<PathBuf>,
    pub validated: Option<ValidatedShader>,
}

/// Registry of named user shaders (WGSL `vs_main`/`fs_main` contracts).
#[derive(Debug, Default, Clone)]
pub struct ShaderRegistry {
    entries: BTreeMap<String, ShaderEntry>,
}

impl ShaderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_source(
        &mut self,
        name: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<(), String> {
        let name = name.into();
        let source = source.into();
        let validated = validate_user_shader(&source).map_err(|err| err.to_string())?;
        self.entries.insert(
            name.clone(),
            ShaderEntry {
                name,
                source,
                path: None,
                validated: Some(validated),
            },
        );
        Ok(())
    }

    /// Register a shader backed by a file so watcher reloads can map changes
    /// back to the entry.
    pub fn register_file(
        &mut self,
        name: impl Into<String>,
        path: impl AsRef<Path>,
    ) -> Result<(), String> {
        let name = name.into();
        let path = path.as_ref().to_path_buf();
        let source = std::fs::read_to_string(&path)
            .map_err(|err| format!("failed to read shader {}: {err}", path.display()))?;
        let validated = validate_user_shader(&source)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        self.entries.insert(
            name.clone(),
            ShaderEntry {
                name,
                source,
                path: Some(path),
                validated: Some(validated),
            },
        );
        Ok(())
    }

    pub fn names(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    pub fn entry(&self, name: &str) -> Option<&ShaderEntry> {
        self.entries.get(name)
    }

    pub fn source(&self, name: &str) -> Option<&str> {
        self.entries.get(name).map(|entry| entry.source.as_str())
    }

    pub fn validated(&self, name: &str) -> Option<&ValidatedShader> {
        self.entries
            .get(name)
            .and_then(|entry| entry.validated.as_ref())
    }

    /// Paths of file-backed shader entries, used to extend the watch set.
    pub fn paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self
            .entries
            .values()
            .filter_map(|entry| entry.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// Whether `path` backs at least one shader entry.
    pub fn knows_path(&self, path: &Path) -> bool {
        self.entries
            .values()
            .any(|entry| entry.path.as_deref() == Some(path))
    }

    /// Re-read and validate every shader entry backed by `path`.
    ///
    /// On validation failure the previous valid source remains registered and
    /// the error is returned.
    pub fn reload_path(&mut self, path: &Path) -> Result<Vec<String>, String> {
        let names: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.path.as_deref() == Some(path))
            .map(|(name, _)| name.clone())
            .collect();
        if names.is_empty() {
            return Ok(names);
        }
        let source = std::fs::read_to_string(path)
            .map_err(|err| format!("failed to read shader {}: {err}", path.display()))?;
        let validated = validate_user_shader(&source)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        for name in &names {
            if let Some(entry) = self.entries.get_mut(name) {
                entry.source = source.clone();
                entry.validated = Some(validated.clone());
            }
        }
        Ok(names)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Optional user hook invoked when watched shader files change.
pub trait ShaderHotReloadHook: Send {
    fn on_shader_change(
        &mut self,
        registry: &mut ShaderRegistry,
        changed: &[PathBuf],
    ) -> Result<(), String>;
}

impl<F> ShaderHotReloadHook for F
where
    F: FnMut(&mut ShaderRegistry, &[PathBuf]) -> Result<(), String> + Send,
{
    fn on_shader_change(
        &mut self,
        registry: &mut ShaderRegistry,
        changed: &[PathBuf],
    ) -> Result<(), String> {
        self(registry, changed)
    }
}

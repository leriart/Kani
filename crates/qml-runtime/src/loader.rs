//! Builds object trees and reactive bindings from the `qml-syntax` AST.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::path::{Path, PathBuf};

use qml_syntax::{
    Assignment, ComponentDeclaration, Document, FunctionDeclaration, Import, ObjectDecl,
    PropertyDeclaration, PropertyKind, ValueExpr,
};

use crate::engine::Engine;
use crate::fast_hash::FastMap;
use crate::error::{Diagnostic, LoadError, RuntimeError, Severity};
use crate::object::{
    BuiltinKind, FunctionDef, Handler, ObjectId, PropertyId, QmlObject, ScopeData, ScopeId,
    SignalDef, TypeMetadata,
};
use crate::value::QmlValue;

/// Import resolution context attached to every component instance scope.
#[derive(Debug, Clone, Default)]
pub(crate) struct ImportContext {
    /// Directory of the file declaring this component, if any.
    pub base_dir: Option<PathBuf>,
    /// Shell root used for `root:` imports and sources.
    pub shell_root: Option<PathBuf>,
    /// Directory imports with optional `as` qualifier.
    pub dirs: Rc<Vec<(Option<String>, PathBuf)>>,
    /// Imported single QML files keyed by type name.
    pub files: Rc<HashMap<String, PathBuf>>,
    /// Imported JavaScript libraries keyed by namespace alias.
    pub scripts: Rc<HashMap<String, PathBuf>>,
    /// Module URI imports keyed by qualifier (for qualified type names).
    pub modules: Rc<HashMap<String, String>>,
}

impl ImportContext {
    pub fn resolve_source(&self, source: &str) -> PathBuf {
        resolve_import_path(source, self.base_dir.as_deref(), self.shell_root.as_deref())
    }
}

/// Cached component lookup state for one imported directory. The qmldir file
/// is parsed once and both positive and negative type lookups are memoized so
/// instantiating a built-in child does not re-read every directory qmldir.
#[derive(Debug, Default)]
pub(crate) struct DirComponentCache {
    qmldir_loaded: bool,
    qmldir_paths: HashMap<String, PathBuf>,
    resolved: HashMap<String, Option<PathBuf>>,
}

fn script_is_pragma_library(source: &str) -> bool {
    let mut in_block_comment = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if in_block_comment {
            if let Some(rest) = trimmed.split_once("*/").map(|(_, rest)| rest) {
                in_block_comment = false;
                let rest = rest.trim();
                if !rest.is_empty() {
                    return rest == ".pragma library";
                }
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("/*") {
            if rest.contains("*/") {
                let after = rest.split_once("*/").map(|(_, after)| after.trim()).unwrap_or("");
                if after.is_empty() {
                    continue;
                }
                return after == ".pragma library";
            }
            in_block_comment = true;
            continue;
        }
        return trimmed == ".pragma library";
    }
    false
}

/// In-memory parsed-document cache entry keyed by canonical path. The
/// metadata fingerprint invalidates the entry if the file changes during the
/// engine's lifetime.
#[derive(Debug, Clone)]
pub(crate) struct ParsedDocumentCache {
    pub document: Rc<Document>,
    pub modified: Option<std::time::SystemTime>,
    pub len: u64,
}

/// Parsed pieces of an imported JavaScript module, cached by source path so
/// repeated QML imports only evaluate module state instead of re-scanning the
/// file every time.
#[derive(Debug, Clone)]
pub(crate) struct ScriptTemplate {
    pub pragma_library: bool,
    pub functions: Vec<FunctionDef>,
    pub constants: Vec<(String, String)>,
    pub iifes: Vec<String>,
}

/// Result of one incremental asynchronous instantiation step.
pub(crate) struct AsyncNode {
    /// Object created (or synchronously instantiated subtree root).
    pub object: ObjectId,
    /// Lexical scope owning the created object.
    pub scope: ScopeId,
    /// Child declarations still needing incremental instantiation.
    pub children: Vec<ObjectDecl>,
    /// True when a custom/dynamic root forced a synchronous subtree build.
    pub completed_subtree: bool,
}

/// How an asynchronous root declaration is being instantiated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsyncRootOrigin {
    /// Root of a file-based component (`Loader.source`).
    File,
    /// Root of a `Component` template (`sourceComponent`).
    Component,
}

fn resolve_import_path(uri: &str, base_dir: Option<&Path>, shell_root: Option<&Path>) -> PathBuf {
    let current = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if let Some(rest) = uri.strip_prefix("root:") {
        let rest = rest.trim_start_matches('/');
        let base = shell_root.or(base_dir).unwrap_or(&current);
        let path = base.join(rest);
        return std::fs::canonicalize(&path).unwrap_or(path);
    }
    let raw = Path::new(uri);
    let path = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        base_dir.or(shell_root).unwrap_or(&current).join(raw)
    };
    std::fs::canonicalize(&path).unwrap_or(path)
}

impl Engine {
    /// Resolve a custom QML component name against an import context using
    /// per-directory qmldir/lookup caches. Built-in types fall through in O(1)
    /// after one memoized negative lookup per directory.
    pub(crate) fn resolve_component_in_imports(
        &mut self,
        imports: &ImportContext,
        type_name: &str,
    ) -> Option<PathBuf> {
        if let Some((qualifier, name)) = type_name.rsplit_once('.') {
            if let Some(path) = imports.files.get(type_name) {
                return Some(path.clone());
            }
            for (qual, dir) in imports.dirs.iter() {
                if qual.as_deref() == Some(qualifier) {
                    if let Some(path) = self.find_component_cached(dir, name) {
                        return Some(path);
                    }
                }
            }
            return None;
        }
        if let Some(path) = imports.files.get(type_name) {
            return Some(path.clone());
        }
        for (qual, dir) in imports.dirs.iter() {
            if qual.is_none() {
                if let Some(path) = self.find_component_cached(dir, type_name) {
                    return Some(path);
                }
            }
        }
        // QML implicitly imports the directory of the declaring component;
        // resolve siblings on demand without eagerly loading every singleton.
        if let Some(base_dir) = &imports.base_dir {
            if let Some(path) = self.find_component_cached(base_dir, type_name) {
                return Some(path);
            }
        }
        None
    }

    fn find_component_cached(&mut self, dir: &Path, type_name: &str) -> Option<PathBuf> {
        let entry = self
            .dir_components
            .entry(dir.to_path_buf())
            .or_insert_with(DirComponentCache::default);
        if !entry.qmldir_loaded {
            entry.qmldir_loaded = true;
            let qmldir = dir.join("qmldir");
            if let Ok(contents) = std::fs::read_to_string(&qmldir) {
                for line in contents.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                        continue;
                    }
                    let tokens: Vec<&str> = line.split_whitespace().collect();
                    let (declared_name, file) = if tokens.first() == Some(&"singleton") {
                        if tokens.len() < 3 {
                            continue;
                        }
                        (tokens[1], tokens[tokens.len() - 1])
                    } else {
                        if tokens.len() < 2 {
                            continue;
                        }
                        (tokens[0], tokens[tokens.len() - 1])
                    };
                    if file.ends_with(".qml") {
                        entry
                            .qmldir_paths
                            .entry(declared_name.to_string())
                            .or_insert_with(|| dir.join(file));
                    }
                }
            }
        }
        if let Some(cached) = entry.resolved.get(type_name) {
            return cached.clone();
        }
        let found = entry
            .qmldir_paths
            .get(type_name)
            .filter(|candidate| candidate.is_file())
            .cloned()
            .or_else(|| {
                let candidate = dir.join(format!("{type_name}.qml"));
                candidate.is_file().then_some(candidate)
            })
            .map(|candidate| std::fs::canonicalize(&candidate).unwrap_or(candidate));
        entry.resolved.insert(type_name.to_string(), found.clone());
        found
    }
}

/// Discover singleton components declared in an unqualified import directory.
/// Results are cached per engine so each directory is scanned at most once per
/// load rather than for every instantiated object scope.
fn discover_singletons_in_dir(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    let qmldir = dir.join("qmldir");
    if let Ok(contents) = std::fs::read_to_string(&qmldir) {
        for line in contents.lines() {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.first() == Some(&"singleton") && tokens.len() >= 3 {
                let file = tokens[tokens.len() - 1];
                let path = dir.join(file);
                if path.is_file() {
                    candidates.push((
                        tokens[1].to_string(),
                        std::fs::canonicalize(&path).unwrap_or(path),
                    ));
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("qml") {
                continue;
            }
            let Ok(contents) = std::fs::read_to_string(&path) else {
                continue;
            };
            let is_singleton = contents.lines().any(|line| {
                line.trim_start().starts_with("pragma Singleton")
                    || line.trim_start().starts_with("//@ pragma Singleton")
            });
            if !is_singleton {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let name = stem.to_string();
            if candidates.iter().any(|(existing, _)| *existing == name) {
                continue;
            }
            let path = std::fs::canonicalize(&path).unwrap_or(path);
            candidates.push((name, path));
        }
    }
    candidates
}

pub(crate) fn build_import_context(
    imports: &[Import],
    base_dir: Option<PathBuf>,
    shell_root: Option<PathBuf>,
) -> ImportContext {
    let mut context = ImportContext {
        base_dir: base_dir.clone(),
        shell_root: shell_root.clone(),
        ..ImportContext::default()
    };
    for import in imports {
        if import.is_file {
            let path = resolve_import_path(&import.uri, base_dir.as_deref(), shell_root.as_deref());
            let is_script = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext, "js" | "mjs"));
            if is_script {
                if let Some(qualifier) = &import.qualifier {
                    Rc::make_mut(&mut context.scripts).insert(qualifier.clone(), path);
                }
            } else if path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext == "qml")
            {
                if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                    Rc::make_mut(&mut context.files).insert(stem.to_string(), path);
                }
            } else {
                Rc::make_mut(&mut context.dirs).push((import.qualifier.clone(), path));
            }
        } else if let Some(qualifier) = &import.qualifier {
            Rc::make_mut(&mut context.modules)
                .insert(qualifier.clone(), import.uri.clone());
        }
    }
    context
}

fn skip_js_quoted(bytes: &[u8], mut i: usize, quote: u8) -> (usize, usize) {
    let len = bytes.len();
    let mut newlines = 0usize;
    i += 1;
    while i < len {
        if bytes[i] == b'\\' {
            i = (i + 2).min(len);
            continue;
        }
        if bytes[i] == b'\n' {
            newlines += 1;
        }
        if bytes[i] == quote {
            i += 1;
            break;
        }
        i += 1;
    }
    (i, newlines)
}

fn regex_allowed_before(bytes: &[u8], slash: usize) -> bool {
    let mut j = slash;
    while j > 0 {
        let prev = bytes[j - 1];
        if prev == b' ' || prev == b'\t' || prev == b'\r' || prev == b'\n' {
            j -= 1;
            continue;
        }
        return matches!(
            prev,
            b'=' | b'(' | b',' | b':' | b'!' | b'&' | b'|' | b'?' | b'{' | b'}'
                | b';' | b'[' | b'+' | b'-' | b'*' | b'%' | b'<' | b'>' | b'~' | b'^'
        );
    }
    true
}

fn skip_js_regex(bytes: &[u8], mut i: usize) -> usize {
    let len = bytes.len();
    i += 1;
    let mut in_class = false;
    while i < len {
        match bytes[i] {
            b'\\' => {
                i = (i + 2).min(len);
                continue;
            }
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => {
                i += 1;
                while i < len && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                return i;
            }
            b'\n' => return i,
            _ => {}
        }
        i += 1;
    }
    i
}

fn skip_js_trivia(bytes: &[u8], i: &mut usize, line: &mut usize) -> bool {
    let len = bytes.len();
    if *i >= len {
        return false;
    }
    let b = bytes[*i];
    if b == b'\n' {
        *line += 1;
        *i += 1;
        return true;
    }
    if b.is_ascii_whitespace() {
        *i += 1;
        return true;
    }
    if b == b'/' && *i + 1 < len && bytes[*i + 1] == b'/' {
        while *i < len && bytes[*i] != b'\n' {
            *i += 1;
        }
        return true;
    }
    if b == b'/' && *i + 1 < len && bytes[*i + 1] == b'*' {
        *i += 2;
        while *i + 1 < len && !(bytes[*i] == b'*' && bytes[*i + 1] == b'/') {
            if bytes[*i] == b'\n' {
                *line += 1;
            }
            *i += 1;
        }
        *i = (*i + 2).min(len);
        return true;
    }
    if b == b'"' || b == b'\'' || b == b'`' {
        let (_next, newlines) = skip_js_quoted(bytes, *i, b);
        // recompute end robustly (skip_js_quoted only returns end/newlines)
        let mut j = *i + 1;
        while j < len {
            if bytes[j] == b'\\' {
                j = (j + 2).min(len);
                continue;
            }
            if bytes[j] == b {
                j += 1;
                break;
            }
            j += 1;
        }
        *i = j;
        *line += newlines;
        return true;
    }
    if b == b'/' && regex_allowed_before(bytes, *i) {
        *i = skip_js_regex(bytes, *i);
        return true;
    }
    false
}

fn parse_script_constants(source: &str) -> Vec<(String, String)> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    while i < len {
        if skip_js_trivia(bytes, &mut i, &mut line) {
            continue;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'{' {
            let mut depth = 0i32;
            while i < len {
                if bytes[i] == b'{' {
                    depth += 1;
                } else if bytes[i] == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        i += 1;
                        break;
                    }
                } else if bytes[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            continue;
        }
        let keyword = ["const", "let", "var"].iter().find(|kw| {
            source[i..].starts_with(**kw)
                && (i + kw.len() >= len
                    || !(bytes[i + kw.len()].is_ascii_alphanumeric()
                        || bytes[i + kw.len()] == b'_'
                        || bytes[i + kw.len()] == b'$'))
                && (i == 0
                    || !(bytes[i - 1].is_ascii_alphanumeric()
                        || bytes[i - 1] == b'_'
                        || bytes[i - 1] == b'$'))
        });
        let Some(keyword) = keyword else {
            i += 1;
            continue;
        };
        i += keyword.len();
        loop {
            while i < len && (bytes[i] as char).is_ascii_whitespace() {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            if i >= len || !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' || bytes[i] == b'$') {
                break;
            }
            let name_start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            let name = source[name_start..i].to_string();
            while i < len && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'\r') {
                i += 1;
            }
            if i < len && bytes[i] == b'=' && !(i + 1 < len && bytes[i + 1] == b'=') {
                i += 1;
                while i < len && bytes[i].is_ascii_whitespace() {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                let expr_start = i;
                let mut depth = 0i32;
                while i < len {
                    let b = bytes[i];
                    if b == b'\n' && depth == 0 {
                        break;
                    }
                    if b == b',' && depth == 0 {
                        break;
                    }
                    if b == b';' && depth == 0 {
                        break;
                    }
                    if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                        while i < len && bytes[i] != b'\n' {
                            i += 1;
                        }
                        continue;
                    }
                    if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                        i += 2;
                        while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                            if bytes[i] == b'\n' {
                                line += 1;
                            }
                            i += 1;
                        }
                        i = (i + 2).min(len);
                        continue;
                    }
                    if b == b'"' || b == b'\'' || b == b'`' {
                        let (next, newlines) = skip_js_quoted(bytes, i, b);
                        i = next;
                        line += newlines;
                        continue;
                    }
                    if b == b'/' && regex_allowed_before(bytes, i) {
                        i = skip_js_regex(bytes, i);
                        continue;
                    }
                    match b {
                        b'(' | b'[' | b'{' => depth += 1,
                        b')' | b']' | b'}' => depth -= 1,
                        _ => {}
                    }
                    if b == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
                let expr = source[expr_start..i].trim().trim_end_matches(';').trim().to_string();
                if !expr.is_empty() {
                    out.push((name, expr));
                }
            }
            if i < len && bytes[i] == b',' {
                i += 1;
                continue;
            }
            if i < len && bytes[i] == b';' {
                i += 1;
            }
            break;
        }
    }
    out
}

fn parse_script_iifes(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut depth = 0i32;
    let mut line = 1usize;
    while i < len {
        if skip_js_trivia(bytes, &mut i, &mut line) {
            continue;
        }
        if i >= len {
            break;
        }
        let b = bytes[i];
        if b == b'{' {
            depth += 1;
            i += 1;
            continue;
        }
        if b == b'}' {
            depth = (depth - 1).max(0);
            i += 1;
            continue;
        }
        if depth == 0 && b == b'(' {
            let start = i;
            // Check whether this starts an IIFE `(function ... )()`.
            let mut probe = i + 1;
            while probe < len && (bytes[probe] == b' ' || bytes[probe] == b'\t' || bytes[probe] == b'\n' || bytes[probe] == b'\r') {
                probe += 1;
            }
            let starts_fn = source[probe..].starts_with("function");
            if starts_fn {
                // Scan balanced outer parentheses.
                let mut paren_depth = 0i32;
                let mut j = i;
                let mut state_line = line;
                let mut found = false;
                while j < len {
                    let c = bytes[j];
                    if c == b'\n' {
                        state_line += 1;
                    }
                    if c == b'/' && j + 1 < len && bytes[j + 1] == b'/' {
                        while j < len && bytes[j] != b'\n' {
                            j += 1;
                        }
                        continue;
                    }
                    if c == b'/' && j + 1 < len && bytes[j + 1] == b'*' {
                        j += 2;
                        while j + 1 < len && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                            j += 1;
                        }
                        j = (j + 2).min(len);
                        continue;
                    }
                    if c == b'"' || c == b'\'' || c == b'`' {
                        let (next, nl) = skip_js_quoted(bytes, j, c);
                        j = next;
                        state_line += nl;
                        continue;
                    }
                    if c == b'/' && regex_allowed_before(bytes, j) {
                        j = skip_js_regex(bytes, j);
                        continue;
                    }
                    if c == b'(' {
                        paren_depth += 1;
                    } else if c == b')' {
                        paren_depth -= 1;
                        if paren_depth == 0 {
                            j += 1;
                            found = true;
                            break;
                        }
                    }
                    j += 1;
                }
                if found {
                    // Optional call `()` immediately after the IIFE body.
                    while j < len && bytes[j].is_ascii_whitespace() {
                        if bytes[j] == b'\n' {
                            state_line += 1;
                        }
                        j += 1;
                    }
                    if j < len && bytes[j] == b'(' {
                        let mut call_depth = 0i32;
                        while j < len {
                            let c = bytes[j];
                            if c == b'(' {
                                call_depth += 1;
                            } else if c == b')' {
                                call_depth -= 1;
                                if call_depth == 0 {
                                    j += 1;
                                    break;
                                }
                            } else if c == b'"' || c == b'\'' || c == b'`' {
                                let (next, nl) = skip_js_quoted(bytes, j, c);
                                j = next;
                                state_line += nl;
                                continue;
                            }
                            j += 1;
                        }
                        if j < len && bytes[j] == b';' {
                            j += 1;
                        }
                        out.push(source[start..j].to_string());
                        i = j;
                        line = state_line;
                        continue;
                    }
                }
            }
        }
        if b == b'\n' {
            line += 1;
        }
        i += 1;
    }
    out
}

fn parse_script_functions(source: &str) -> Vec<FunctionDef> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut functions = Vec::new();
    let mut index = 0usize;
    let mut depth = 0i32;
    let mut line = 1usize;

    let advance = |from: usize, to: usize, line: &mut usize| {
        *line += source[from..to].bytes().filter(|byte| *byte == b'\n').count();
    };

    while index < len {
        let byte = bytes[index];
        if byte == b'\n' {
            line += 1;
            index += 1;
            continue;
        }
        if byte == b'/' && index + 1 < len && bytes[index + 1] == b'/' {
            let start = index;
            while index < len && bytes[index] != b'\n' {
                index += 1;
            }
            advance(start, index, &mut line);
            continue;
        }
        if byte == b'/' && index + 1 < len && bytes[index + 1] == b'*' {
            let start = index;
            index += 2;
            while index + 1 < len && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(len);
            advance(start, index, &mut line);
            continue;
        }
        if byte == b'"' || byte == b'\'' || byte == b'`' {
            let quote = byte;
            index += 1;
            while index < len {
                if bytes[index] == b'\\' {
                    index = (index + 2).min(len);
                    continue;
                }
                if bytes[index] == quote {
                    index += 1;
                    break;
                }
                if bytes[index] == b'\n' {
                    line += 1;
                }
                index += 1;
            }
            continue;
        }
        if byte == b'{' {
            depth += 1;
            index += 1;
            continue;
        }
        if byte == b'}' {
            depth -= 1;
            index += 1;
            continue;
        }
        if depth == 0
            && source[index..].starts_with("function")
            && (index == 0
                || !(bytes[index - 1].is_ascii_alphanumeric()
                    || bytes[index - 1] == b'_' || bytes[index - 1] == b'$'))
            && (index + 8 >= len
                || !(bytes[index + 8].is_ascii_alphanumeric()
                    || bytes[index + 8] == b'_' || bytes[index + 8] == b'$'))
        {
            let declaration_line = line;
            let mut cursor = index + "function".len();
            while cursor < len && bytes[cursor].is_ascii_whitespace() {
                if bytes[cursor] == b'\n' {
                    line += 1;
                }
                cursor += 1;
            }
            let name_start = cursor;
            while cursor < len
                && (bytes[cursor].is_ascii_alphanumeric()
                    || bytes[cursor] == b'_' || bytes[cursor] == b'$')
            {
                cursor += 1;
            }
            if cursor == name_start {
                index = cursor;
                continue;
            }
            let name = source[name_start..cursor].to_string();
            while cursor < len && bytes[cursor].is_ascii_whitespace() {
                if bytes[cursor] == b'\n' {
                    line += 1;
                }
                cursor += 1;
            }
            if cursor >= len || bytes[cursor] != b'(' {
                index = cursor;
                continue;
            }
            cursor += 1;
            let params_start = cursor;
            let mut paren_depth = 1;
            while cursor < len && paren_depth > 0 {
                match bytes[cursor] {
                    b'(' => paren_depth += 1,
                    b')' => paren_depth -= 1,
                    b'"' | b'\'' => {
                        let quote = bytes[cursor];
                        cursor += 1;
                        while cursor < len && bytes[cursor] != quote {
                            if bytes[cursor] == b'\\' {
                                cursor += 1;
                            }
                            cursor += 1;
                        }
                    }
                    _ => {}
                }
                if bytes[cursor] == b'\n' {
                    line += 1;
                }
                cursor += 1;
            }
            let params_end = cursor.saturating_sub(1);
            let params_raw = &source[params_start.min(len)..params_end.min(len)];
            let params: Vec<String> = params_raw
                .split(',')
                .filter_map(|param| {
                    let param = param.trim();
                    let param = param.split('=').next().unwrap_or(param).trim();
                    if param.is_empty() {
                        None
                    } else {
                        Some(param.to_string())
                    }
                })
                .collect();
            while cursor < len && bytes[cursor].is_ascii_whitespace() {
                if bytes[cursor] == b'\n' {
                    line += 1;
                }
                cursor += 1;
            }
            if cursor >= len || bytes[cursor] != b'{' {
                index = cursor;
                continue;
            }
            let body_start = cursor;
            let mut brace_depth = 0i32;
            while cursor < len {
                match bytes[cursor] {
                    b'{' => brace_depth += 1,
                    b'}' => {
                        brace_depth -= 1;
                        if brace_depth == 0 {
                            cursor += 1;
                            break;
                        }
                    }
                    b'/' if cursor + 1 < len && bytes[cursor + 1] == b'/' => {
                        while cursor < len && bytes[cursor] != b'\n' {
                            cursor += 1;
                        }
                        continue;
                    }
                    b'/' if cursor + 1 < len && bytes[cursor + 1] == b'*' => {
                        cursor += 2;
                        while cursor + 1 < len
                            && !(bytes[cursor] == b'*' && bytes[cursor + 1] == b'/')
                        {
                            if bytes[cursor] == b'\n' {
                                line += 1;
                            }
                            cursor += 1;
                        }
                        cursor = (cursor + 2).min(len);
                        continue;
                    }
                    b'"' | b'\'' | b'`' => {
                        let quote = bytes[cursor];
                        cursor += 1;
                        while cursor < len {
                            if bytes[cursor] == b'\\' {
                                cursor = (cursor + 2).min(len);
                                continue;
                            }
                            if bytes[cursor] == quote {
                                cursor += 1;
                                break;
                            }
                            if bytes[cursor] == b'\n' {
                                line += 1;
                            }
                            cursor += 1;
                        }
                        continue;
                    }
                    b'\n' => line += 1,
                    _ => {}
                }
                cursor += 1;
            }
            let body = source[body_start..cursor.min(len)].to_string();
            functions.push(FunctionDef {
                name,
                params,
                body: Rc::from(body.as_str()),
                return_type: None,
                line: declaration_line,
            });
            index = cursor;
            continue;
        }
        index += 1;
    }
    functions
}

/// Objects/scopes/bindings created during a load so a failed strict load can
/// be rolled back cleanly.
#[derive(Debug, Default)]
pub(crate) struct LoadTxn {
    pub objects: Vec<ObjectId>,
    pub bindings: Vec<crate::binding::BindingId>,
    pub scopes: Vec<ScopeId>,
}

/// Map a handler assignment/function name to its signal key.
///
/// `onTriggered` -> `triggered`, `onAChanged` -> `aChanged`,
/// `Component.onCompleted` -> `completed`. Attached handlers such as
/// `Keys.onReturnPressed` are stored under their full name so they never
/// collide with regular signals.
pub(crate) fn handler_signal_name(name: &str) -> Option<String> {
    if name == "Component.onCompleted" {
        return Some("completed".to_string());
    }
    if name == "Component.onDestruction" {
        return Some("destruction".to_string());
    }
    if let Some(rest) = name.strip_prefix("on") {
        let mut chars = rest.chars();
        if let Some(first) = chars.next() {
            if first.is_ascii_uppercase() {
                return Some(format!(
                    "{}{}",
                    first.to_ascii_lowercase(),
                    chars.as_str()
                ));
            }
        }
    }
    if let Some((_prefix, rest)) = name.split_once('.') {
        if let Some(handler) = rest.strip_prefix("on") {
            if handler
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_uppercase())
            {
                return Some(name.to_string());
            }
        }
    }
    None
}

fn extract_arrow_handler(source: &str) -> Option<(Vec<String>, String)> {
    let trimmed = source.trim();
    let (params_raw, rest) = if let Some(rest) = trimmed.strip_prefix('(') {
        let mut depth = 1usize;
        let mut end = None;
        for (index, ch) in rest.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        let params = &rest[..end];
        let after = rest[end + 1..].trim_start();
        let after = after.strip_prefix("=>")?.trim_start();
        (params.to_string(), after.to_string())
    } else if let Some(rest) = trimmed.strip_prefix("function") {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('(')?;
        let end = rest.find(')')?;
        let params = &rest[..end];
        let after = rest[end + 1..].trim_start().strip_prefix('{')?;
        let body = after.strip_suffix('}').unwrap_or(after);
        let params: Vec<String> = params
            .split(',')
            .filter_map(|p| {
                let p = p.trim();
                if p.is_empty() { None } else { Some(p.to_string()) }
            })
            .collect();
        return Some((params, body.to_string()));
    } else {
        // Single identifier arrow: `x => ...`
        let ident_end = trimmed
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(trimmed.len());
        if ident_end > 0 {
            let after = trimmed[ident_end..].trim_start();
            let after = after.strip_prefix("=>")?.trim_start();
            (trimmed[..ident_end].to_string(), after.to_string())
        } else {
            return None;
        }
    };
    let params: Vec<String> = params_raw
        .split(',')
        .filter_map(|p| {
            let p = p.trim();
            if p.is_empty() { None } else { Some(p.to_string()) }
        })
        .collect();
    let body = if rest.starts_with('{') {
        rest.strip_prefix('{')
            .and_then(|inner| inner.strip_suffix('}'))
            .unwrap_or(&rest)
            .to_string()
    } else {
        format!("return {rest};")
    };
    Some((params, body))
}

fn is_grouped_block_type(name: &str) -> bool {
    matches!(
        name,
        "anchors"
            | "margins"
            | "font"
            | "border"
            | "easing"
            | "anchor"
            | "layer"
            | "sourceSize"
            | "Layout"
            | "Keys"
            | "Accessible"
            | "WlrLayershell"
            | "BackgroundEffect"
    ) || name.chars().next().is_some_and(|ch| ch.is_lowercase())
}

fn is_valid_id(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() || first == '_' || first == '$' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
}

impl Engine {
    pub(crate) fn load_document_with_dir(
        &mut self,
        document: &Document,
        base_dir: Option<PathBuf>,
    ) -> Result<ObjectId, LoadError> {
        let imports = build_import_context(&document.imports, base_dir, self.shell_root.clone());
        self.load_txn = Some(LoadTxn::default());
        let result =
            self.instantiate_component_with_imports(&document.root, None, None, imports);
        match result {
            Ok(root) => {
                self.root = Some(root);
                self.resolve_all_aliases();
                self.load_txn = None;
                Ok(root)
            }
            Err(error) => {
                self.rollback_load_txn();
                Err(error)
            }
        }
    }

    fn rollback_load_txn(&mut self) {
        let Some(transaction) = self.load_txn.take() else {
            return;
        };
        for bid in transaction.bindings.iter().rev() {
            self.remove_binding(*bid);
        }
        let removed: HashSet<ObjectId> = transaction.objects.iter().copied().collect();
        for object in transaction.objects.iter().rev() {
            self.objects.remove(object);
            self.timer_elapsed.remove(object);
            self.timer_on_start_fired.remove(object);
            self.script_sources.remove(object);
            self.frame_elapsed.remove(object);
            self.animations.remove(object);
            self.animation_groups.remove(object);
            self.text_input_internal.remove(object);
            self.text_input_focus_was_active.remove(object);
            self.owner_states.remove(object);
            self.state_reapply_needed.remove(object);
            if self.key_event_object == Some(*object) {
                self.key_event_object = None;
            }
        }
        self.active_state_transitions
            .retain(|transition| !removed.contains(&transition.owner));
        for scope in transaction.scopes.iter().rev() {
            self.scopes.remove(scope);
        }
        self.dirty.retain(|bid| self.bindings.contains_key(bid));
        self.dirty_set.retain(|bid| self.bindings.contains_key(bid));
        self.pending_signals
            .retain(|event| !removed.contains(&event.object));
        self.pending_completions
            .retain(|object| !removed.contains(object));
        self.reverse_deps
            .retain(|pid, _| !removed.contains(&pid.object));
        for scope in &transaction.scopes {
            self.scope_imports.remove(scope);
        }
        self.singletons
            .retain(|_, object| self.objects.contains_key(object));
        self.library_scripts
            .retain(|_, object| self.objects.contains_key(object));
    }

    fn resolve_type(
        &mut self,
        decl: &ObjectDecl,
        imports: &ImportContext,
    ) -> Result<Rc<TypeMetadata>, LoadError> {
        if let Some(metadata) = self.types.get_rc(&decl.type_name) {
            return Ok(metadata);
        }
        if let Some((qualifier, rest)) = decl.type_name.rsplit_once('.') {
            let module_matches = imports.modules.contains_key(qualifier);
            if module_matches || matches!(qualifier, "QtQuick" | "QtQml" | "Quickshell") {
                if let Some(metadata) = self.types.get_rc(rest) {
                    return Ok(metadata);
                }
            }
        }
        if self.config.strict {
            return Err(LoadError::UnknownType {
                type_name: decl.type_name.clone(),
                line: decl.line,
            });
        }
        self.diagnostics.push(
            Diagnostic::new(
                Severity::Warning,
                format!(
                    "unknown QML type '{}' instantiated as generic object",
                    decl.type_name
                ),
            )
            .with_line(decl.line),
        );
        Ok(Rc::new(TypeMetadata::new(decl.type_name.clone())))
    }

    fn initialize_object(
        &mut self,
        decl: &ObjectDecl,
        metadata: &TypeMetadata,
        parent: Option<ObjectId>,
        scope: ScopeId,
        scope_object: ObjectId,
    ) -> Result<ObjectId, LoadError> {
        let object_id = self.allocate_object_id();
        let mut object = QmlObject::new(
            object_id,
            decl.type_name.clone(),
            metadata.builtin,
            scope,
            scope_object,
        );
        object.default_property = metadata.default_property.clone();
        self.insert_object(object);
        self.attach_parent(object_id, parent);
        {
            let object = self.objects.get_mut(&object_id).expect("just inserted object");
            for meta in &metadata.properties {
                if !object.has_property(&meta.name) {
                    object.add_property(
                        meta.name.clone(),
                        meta.kind,
                        meta.default.clone(),
                        meta.readonly,
                        false,
                        None,
                    );
                }
            }
            for signal in &metadata.signals {
                object.signals.insert(
                    signal.name.clone(),
                    SignalDef {
                        name: signal.name.clone(),
                        params: signal.params.clone(),
                    },
                );
            }
        }
        self.run_native_factories(&metadata.name, object_id);
        Ok(object_id)
    }

    fn attach_parent(&mut self, child: ObjectId, parent: Option<ObjectId>) {
        if let Some(parent_id) = parent {
            if let Some(child_obj) = self.objects.get_mut(&child) {
                child_obj.parent = Some(parent_id);
            }
            if let Some(parent_obj) = self.objects.get_mut(&parent_id) {
                if !parent_obj.children.contains(&child) {
                    parent_obj.children.push(child);
                }
            }
        }
    }

    /// Create a new component instance (root of a document or an inline /
    /// dynamic component). Allocates a fresh lexical scope.
    pub(crate) fn instantiate_component(
        &mut self,
        decl: &ObjectDecl,
        parent: Option<ObjectId>,
        lexical_parent: Option<ScopeId>,
    ) -> Result<ObjectId, LoadError> {
        let imports = match lexical_parent {
            Some(scope) => self.scope_imports.get(&scope).cloned().unwrap_or_default(),
            None => ImportContext {
                base_dir: self.shell_root.clone(),
                shell_root: self.shell_root.clone(),
                ..ImportContext::default()
            },
        };
        self.instantiate_component_with_imports(decl, parent, lexical_parent, imports)
    }

    pub(crate) fn instantiate_component_with_imports(
        &mut self,
        decl: &ObjectDecl,
        parent: Option<ObjectId>,
        lexical_parent: Option<ScopeId>,
        imports: ImportContext,
    ) -> Result<ObjectId, LoadError> {
        self.instantiate_component_with_imports_inner(
            decl,
            parent,
            lexical_parent,
            imports,
            true,
        )
    }

    /// Instantiate the root declaration of a file component. When the root
    /// type is itself a custom file/inline component, the wrapper file's full
    /// declarations (properties, functions, signals, children) are applied on
    /// top of the base component instance with a lexical scope that chains to
    /// the base scope.
    fn instantiate_root_decl(
        &mut self,
        decl: &ObjectDecl,
        parent: Option<ObjectId>,
        lexical_parent: Option<ScopeId>,
        imports: ImportContext,
    ) -> Result<ObjectId, LoadError> {
        let mut base: Option<ObjectId> = None;
        if let Some(scope) = lexical_parent {
            if let Some(body) = self.lookup_inline_component(scope, &decl.type_name) {
                let child = self.instantiate_component_with_imports(
                    &body,
                    parent,
                    Some(scope),
                    imports.clone(),
                )?;
                base = Some(child);
            }
        }
        if base.is_none() {
            if let Some(path) = self.resolve_component_in_imports(&imports, &decl.type_name) {
                let child =
                    self.instantiate_file_component_with_scope(&path, parent, lexical_parent)?;
                let is_singleton = self.singletons.get(&path).copied() == Some(child)
                    && self.objects.get(&child).and_then(|o| o.parent).is_none();
                if !is_singleton {
                    base = Some(child);
                } else {
                    return Ok(child);
                }
            }
        }
        let Some(child) = base else {
            return self.instantiate_component_with_imports_inner(
                decl,
                parent,
                lexical_parent,
                imports,
                false,
            );
        };
        // Apply the wrapper file's declarations on the base instance.
        let existing_scope = self
            .objects
            .get(&child)
            .map(|obj| obj.scope)
            .unwrap_or(ScopeId(0));
        let scope_id = self.allocate_scope_id();
        let scope_parent = if existing_scope == ScopeId(0) {
            lexical_parent
        } else {
            Some(existing_scope)
        };
        self.insert_scope(ScopeData {
            id: scope_id,
            parent: scope_parent,
            scope_object: child,
            ids: FastMap::default(),
            components: FastMap::default(),
        });
        self.scope_imports.insert(scope_id, imports.clone());
        if let Some(obj) = self.objects.get_mut(&child) {
            obj.scope = scope_id;
        }
        self.install_script_imports(scope_id, child, &imports)?;
        self.install_import_singletons(scope_id, &imports)?;
        self.populate_object(child, decl, scope_id)?;
        self.resolve_all_aliases();
        Ok(child)
    }

    fn instantiate_component_with_imports_inner(
        &mut self,
        decl: &ObjectDecl,
        parent: Option<ObjectId>,
        lexical_parent: Option<ScopeId>,
        imports: ImportContext,
        allow_custom_root: bool,
    ) -> Result<ObjectId, LoadError> {
        // Component templates (`Component { ... }`, delegates, Loaders) may
        // have a custom inline/file component as their root declaration.
        if allow_custom_root {
            if let Some(scope) = lexical_parent {
                if let Some(body) = self.lookup_inline_component(scope, &decl.type_name) {
                    let child = self.instantiate_component_with_imports(
                        &body,
                        parent,
                        Some(scope),
                        imports.clone(),
                    )?;
                    if let Some(obj) = self.objects.get_mut(&child) {
                        obj.component_name = Some(decl.type_name.clone());
                    }
                    self.apply_usage_declarations(child, decl, scope)?;
                    return Ok(child);
                }
            }
            if let Some(path) = self.resolve_component_in_imports(&imports, &decl.type_name) {
                let child =
                    self.instantiate_file_component_with_scope(&path, parent, lexical_parent)?;
                if let Some(scope) = lexical_parent {
                    let is_singleton = self.singletons.get(&path).copied() == Some(child)
                        && self.objects.get(&child).and_then(|o| o.parent).is_none();
                    if !is_singleton {
                        self.apply_usage_declarations(child, decl, scope)?;
                    }
                }
                return Ok(child);
            }
        }
        let (object_id, scope_id) =
            self.instantiate_component_header(decl, parent, lexical_parent, &imports)?;
        self.populate_object(object_id, decl, scope_id)?;
        Ok(object_id)
    }

    /// Create a component instance with a fresh lexical scope, install imports
    /// and native factories, but defer populating `decl`'s body.
    fn instantiate_component_header(
        &mut self,
        decl: &ObjectDecl,
        parent: Option<ObjectId>,
        lexical_parent: Option<ScopeId>,
        imports: &ImportContext,
    ) -> Result<(ObjectId, ScopeId), LoadError> {
        let metadata = self.resolve_type(decl, imports)?;
        let scope_id = self.allocate_scope_id();
        let object_id = self.allocate_object_id();
        let mut object = QmlObject::new(
            object_id,
            decl.type_name.clone(),
            metadata.builtin,
            scope_id,
            object_id,
        );
        object.default_property = metadata.default_property.clone();
        self.insert_scope(ScopeData {
            id: scope_id,
            parent: lexical_parent,
            scope_object: object_id,
            ids: FastMap::default(),
            components: FastMap::default(),
        });
        self.scope_imports.insert(scope_id, imports.clone());
        self.insert_object(object);
        self.attach_parent(object_id, parent);
        {
            let object = self.objects.get_mut(&object_id).expect("just inserted object");
            for meta in &metadata.properties {
                if !object.has_property(&meta.name) {
                    object.add_property(
                        meta.name.clone(),
                        meta.kind,
                        meta.default.clone(),
                        meta.readonly,
                        false,
                        None,
                    );
                }
            }
            for signal in &metadata.signals {
                object.signals.insert(
                    signal.name.clone(),
                    SignalDef {
                        name: signal.name.clone(),
                        params: signal.params.clone(),
                    },
                );
            }
        }
        self.run_native_factories(&metadata.name, object_id);
        self.install_script_imports(scope_id, object_id, imports)?;
        self.install_import_singletons(scope_id, imports)?;
        Ok((object_id, scope_id))
    }

    /// Incrementally instantiate the root declaration of a Loader source.
    pub(crate) fn instantiate_async_root(
        &mut self,
        decl: &ObjectDecl,
        parent: Option<ObjectId>,
        lexical_parent: Option<ScopeId>,
        imports: ImportContext,
        origin: AsyncRootOrigin,
    ) -> Result<AsyncNode, LoadError> {
        let custom_inline = lexical_parent
            .and_then(|scope| self.lookup_inline_component(scope, &decl.type_name))
            .is_some();
        let custom_file = self
            .resolve_component_in_imports(&imports, &decl.type_name)
            .is_some();
        if custom_inline || custom_file {
            let object = match origin {
                AsyncRootOrigin::File => {
                    self.instantiate_root_decl(decl, parent, lexical_parent, imports)?
                }
                AsyncRootOrigin::Component => self.instantiate_component_with_imports(
                    decl,
                    parent,
                    lexical_parent,
                    imports,
                )?,
            };
            let scope = self.objects.get(&object).map(|obj| obj.scope).unwrap_or(ScopeId(0));
            return Ok(AsyncNode {
                object,
                scope,
                children: Vec::new(),
                completed_subtree: true,
            });
        }
        let (object, scope) =
            self.instantiate_component_header(decl, parent, lexical_parent, &imports)?;
        let mut children = Vec::new();
        self.populate_object_deferred(object, decl, scope, &mut children)?;
        Ok(AsyncNode {
            object,
            scope,
            children,
            completed_subtree: false,
        })
    }

    /// Incrementally instantiate one nested child object.
    pub(crate) fn instantiate_async_child(
        &mut self,
        decl: &ObjectDecl,
        parent: ObjectId,
        scope: ScopeId,
    ) -> Result<AsyncNode, LoadError> {
        let parent = self.default_attachment_target(parent);
        if self.lookup_inline_component(scope, &decl.type_name).is_some()
            || self.resolve_file_component(scope, &decl.type_name).is_some()
        {
            let object = self.instantiate_child(decl, parent, scope)?;
            let object_scope = self.objects.get(&object).map(|obj| obj.scope).unwrap_or(scope);
            return Ok(AsyncNode {
                object,
                scope: object_scope,
                children: Vec::new(),
                completed_subtree: true,
            });
        }
        let imports = self.scope_imports.get(&scope).cloned().unwrap_or_default();
        let metadata = self.resolve_type(decl, &imports)?;
        let scope_object = self
            .scopes
            .get(&scope)
            .map(|scope| scope.scope_object)
            .unwrap_or(parent);
        let object = self.initialize_object(decl, &metadata, Some(parent), scope, scope_object)?;
        let mut children = Vec::new();
        self.populate_object_deferred(object, decl, scope, &mut children)?;
        Ok(AsyncNode {
            object,
            scope,
            children,
            completed_subtree: false,
        })
    }

    /// Apply the parent-side post-instantiation rules for a child declaration
    /// (value-source animation target inference).
    pub(crate) fn apply_child_post_instantiation(
        &mut self,
        child_id: ObjectId,
        child: &ObjectDecl,
        parent: ObjectId,
    ) {
        let parent_builtin = self
            .objects
            .get(&parent)
            .map(|obj| obj.builtin)
            .unwrap_or(BuiltinKind::Generic);
        let parent_type = self
            .objects
            .get(&parent)
            .map(|obj| obj.type_name.clone())
            .unwrap_or_default();
        let child_builtin = self
            .objects
            .get(&child_id)
            .map(|obj| obj.builtin)
            .unwrap_or(BuiltinKind::Generic);
        if matches!(
            child_builtin,
            BuiltinKind::Animation | BuiltinKind::AnimationGroup
        )
            && !matches!(
                parent_builtin,
                BuiltinKind::Behavior | BuiltinKind::AnimationGroup
            )
            && parent_type != "Transition"
            && parent_type != "State"
            && child.assignment("property").is_some()
            && child.assignment("target").is_none()
        {
            if let Some(pid) = self.property_id(child_id, "target") {
                self.install_binding(pid, "parent".to_string(), Some(child.line));
            }
            if child.assignment("running").is_none() {
                if let Some(pid) = self.property_id(child_id, "running") {
                    self.install_binding(pid, "true".to_string(), Some(child.line));
                }
            }
        }
    }

    fn install_script_imports(
        &mut self,
        scope: ScopeId,
        scope_object: ObjectId,
        imports: &ImportContext,
    ) -> Result<(), LoadError> {
        for (alias, path) in imports.scripts.iter() {
            let canonical = self.canonical_path(path);
            let template = if let Some(template) = self.script_templates.get(&canonical) {
                Rc::clone(template)
            } else {
                let source = std::fs::read_to_string(path).map_err(|error| LoadError::Io {
                    path: path.display().to_string(),
                    message: error.to_string(),
                })?;
                let pragma_library = script_is_pragma_library(&source);
                let template = Rc::new(ScriptTemplate {
                    pragma_library,
                    functions: parse_script_functions(&source),
                    constants: parse_script_constants(&source),
                    iifes: parse_script_iifes(&source),
                });
                self.load_stats.script_templates_parsed += 1;
                self.script_templates
                    .insert(canonical.clone(), Rc::clone(&template));
                template
            };
            // `.pragma library` modules are process-wide singletons in QML:
            // install and initialize them once per engine instead of cloning
            // their constants for every importing component instance.
            if template.pragma_library {
                if let Some(existing) = self.library_scripts.get(&canonical).copied() {
                    if self.objects.contains_key(&existing) {
                        if let Some(scope_data) = self.scopes.get_mut(&scope) {
                            scope_data.ids.insert(alias.clone(), existing);
                        }
                        continue;
                    }
                }
            }
            let script_id = self.allocate_object_id();
            let (script_scope, script_scope_object) = if template.pragma_library {
                let script_scope = self.allocate_scope_id();
                self.insert_scope(ScopeData {
                    id: script_scope,
                    parent: None,
                    scope_object: script_id,
                    ids: FastMap::default(),
                    components: FastMap::default(),
                });
                (script_scope, script_id)
            } else {
                (scope, scope_object)
            };
            let mut object = QmlObject::new(
                script_id,
                "Script",
                BuiltinKind::Generic,
                script_scope,
                script_scope_object,
            );
            object.id_name = None;
            for function in &template.functions {
                object.functions.insert(function.name.clone(), function.clone());
            }
            self.insert_object(object);
            if let Some(scope_data) = self.scopes.get_mut(&scope) {
                scope_data.ids.insert(alias.clone(), script_id);
            }
            if template.pragma_library {
                self.library_scripts.insert(canonical, script_id);
            }
            // Export top-level constants as script-object values so functions
            // and `Namespace.NAME` references resolve them. Unsupported
            // initializers are skipped without breaking the import.
            for (name, expr) in &template.constants {
                let wrapped = format!("({expr})");
                let value = self
                    .eval_constant(script_id, &wrapped)
                    .unwrap_or(QmlValue::Undefined);
                if let Some(object) = self.objects.get_mut(&script_id) {
                    object.dynamic_properties.insert(name.clone(), value);
                }
            }
            for iife in &template.iifes {
                let _ = self.eval_constant(script_id, iife);
            }
        }
        Ok(())
    }

    fn install_import_singletons(
        &mut self,
        scope: ScopeId,
        imports: &ImportContext,
    ) -> Result<(), LoadError> {
        if !imports.dirs.iter().any(|(qualifier, _)| qualifier.is_none()) {
            return Ok(());
        }
        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        let dirs: Vec<PathBuf> = imports
            .dirs
            .iter()
            .filter(|(qualifier, _)| qualifier.is_none())
            .map(|(_, dir)| dir.clone())
            .collect();
        for dir in dirs {
            let found = if let Some(cached) = self.singleton_candidates.get(&dir) {
                Rc::clone(cached)
            } else {
                let discovered = Rc::new(discover_singletons_in_dir(&dir));
                self.load_stats.singleton_dir_scans += 1;
                self.load_stats.singleton_candidates += discovered.len() as u64;
                self.singleton_candidates
                    .insert(dir.clone(), Rc::clone(&discovered));
                discovered
            };
            candidates.extend(found.iter().cloned());
        }
        for (name, path) in candidates {
            // Once a singleton has been validated and instantiated, later
            // scopes only need to bind its identifier; avoid reparsing and
            // re-canonicalizing the same file for every object.
            if let Some(existing) = self.singletons.get(&path).copied() {
                if self.objects.contains_key(&existing) {
                    if let Some(scope_data) = self.scopes.get_mut(&scope) {
                        scope_data.ids.insert(name, existing);
                    }
                    continue;
                }
            }
            if self.loading_singletons.contains(&path) {
                continue;
            }
            let document = self.parse_qml_file(&path)?;
            if !document.is_singleton() {
                continue;
            }
            self.load_stats.singleton_instances += 1;
            let object = self.instantiate_file_component(&path, None)?;
            if let Some(scope_data) = self.scopes.get_mut(&scope) {
                scope_data.ids.insert(name, object);
            }
        }
        Ok(())
    }

    fn resolve_file_component(&mut self, scope: ScopeId, type_name: &str) -> Option<PathBuf> {
        let imports = self.scope_imports.get(&scope).cloned()?;
        self.resolve_component_in_imports(&imports, type_name)
    }

    pub(crate) fn instantiate_file_component(
        &mut self,
        path: &Path,
        parent: Option<ObjectId>,
    ) -> Result<ObjectId, LoadError> {
        self.instantiate_file_component_with_scope(path, parent, None)
    }

    pub(crate) fn instantiate_file_component_with_scope(
        &mut self,
        path: &Path,
        parent: Option<ObjectId>,
        lexical_parent: Option<ScopeId>,
    ) -> Result<ObjectId, LoadError> {
        let path = self.canonical_path(path);
        let document = self.parse_qml_file(&path)?;
        let singleton = document.is_singleton();
        if singleton {
            if let Some(existing) = self.singletons.get(&path).copied() {
                if self.objects.contains_key(&existing) {
                    return Ok(existing);
                }
            }
            if !self.loading_singletons.insert(path.clone()) {
                return Err(LoadError::Unsupported {
                    what: format!("cyclic singleton import '{}'", path.display()),
                    line: 0,
                });
            }
        }
        self.load_stats.component_instances += 1;
        let base_dir = path.parent().map(Path::to_path_buf);
        let imports = build_import_context(&document.imports, base_dir, self.shell_root.clone());
        let object = self.instantiate_root_decl(
            &document.root,
            if singleton { None } else { parent },
            if singleton { None } else { lexical_parent },
            imports,
        );
        if singleton {
            self.loading_singletons.remove(&path);
        }
        let object = object?;
        if let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) {
            if let Some(obj) = self.objects.get_mut(&object) {
                obj.component_name = Some(name.to_string());
            }
        }
        if singleton {
            self.singletons.insert(path, object);
        }
        self.resolve_all_aliases();
        Ok(object)
    }

    fn instantiate_nested(
        &mut self,
        decl: &ObjectDecl,
        parent: ObjectId,
        scope: ScopeId,
    ) -> Result<ObjectId, LoadError> {
        let imports = self.scope_imports.get(&scope).cloned().unwrap_or_default();
        let metadata = self.resolve_type(decl, &imports)?;
        let scope_object = self
            .scopes
            .get(&scope)
            .map(|scope| scope.scope_object)
            .unwrap_or(parent);
        let object_id =
            self.initialize_object(decl, &metadata, Some(parent), scope, scope_object)?;
        self.populate_object(object_id, decl, scope)?;
        Ok(object_id)
    }

    fn lookup_inline_component(&self, scope: ScopeId, name: &str) -> Option<ObjectDecl> {
        let mut cursor = Some(scope);
        while let Some(scope_id) = cursor {
            let scope_data = self.scopes.get(&scope_id)?;
            if let Some(body) = scope_data.components.get(name) {
                return Some(body.clone());
            }
            cursor = scope_data.parent;
        }
        None
    }

    fn instantiate_child(
        &mut self,
        decl: &ObjectDecl,
        parent: ObjectId,
        scope: ScopeId,
    ) -> Result<ObjectId, LoadError> {
        if let Some(body) = self.lookup_inline_component(scope, &decl.type_name) {
            let child = self.instantiate_component(&body, Some(parent), Some(scope))?;
            if let Some(obj) = self.objects.get_mut(&child) {
                obj.component_name = Some(decl.type_name.clone());
            }
            self.apply_usage_declarations(child, decl, scope)?;
            return Ok(child);
        }
        if let Some(path) = self.resolve_file_component(scope, &decl.type_name) {
            let child = self.instantiate_file_component_with_scope(&path, Some(parent), Some(scope))?;
            let is_singleton = self.singletons.get(&path).copied() == Some(child)
                && self.objects.get(&child).and_then(|object| object.parent).is_none();
            if !is_singleton {
                self.apply_usage_declarations(child, decl, scope)?;
            }
            return Ok(child);
        }
        self.instantiate_nested(decl, parent, scope)
    }

    /// Apply the assignments/handlers/children written at an inline component
    /// use site (`Badge { id: a; n: 2 }`) to the instance created from the
    /// inline component body.
    fn apply_usage_declarations(
        &mut self,
        object: ObjectId,
        decl: &ObjectDecl,
        scope: ScopeId,
    ) -> Result<(), LoadError> {
        let is_script_action = self
            .objects
            .get(&object)
            .is_some_and(|obj| obj.type_name == "ScriptAction");
        for assignment in &decl.assignments {
            if assignment.name == "id" {
                let id_name = match &assignment.value {
                    ValueExpr::Binding(source) => source.trim().to_string(),
                    _ => {
                        return Err(LoadError::InvalidId {
                            value: format!("{:?}", assignment.value),
                            line: assignment.line,
                        });
                    }
                };
                if !is_valid_id(&id_name) {
                    return Err(LoadError::InvalidId {
                        value: id_name,
                        line: assignment.line,
                    });
                }
                let duplicate = self
                    .scopes
                    .get(&scope)
                    .is_some_and(|data| data.ids.contains_key(&id_name));
                if duplicate {
                    if self.config.strict {
                        return Err(LoadError::DuplicateId {
                            id: id_name,
                            line: assignment.line,
                        });
                    }
                    self.diagnostics.push(
                        Diagnostic::new(
                            Severity::Warning,
                            format!("duplicate id '{id_name}' overwritten in lenient mode"),
                        )
                        .with_object(object)
                        .with_line(assignment.line),
                    );
                }
                if let Some(object_data) = self.objects.get_mut(&object) {
                    object_data.id_name = Some(id_name.clone());
                }
                if let Some(scope_data) = self.scopes.get_mut(&scope) {
                    scope_data.ids.insert(id_name, object);
                }
                continue;
            }
            if let Some(signal) = handler_signal_name(&assignment.name) {
                self.register_assignment_handler(object, assignment, signal)?;
                continue;
            }
            if is_script_action && assignment.name == "script" {
                if let ValueExpr::Binding(source) = &assignment.value {
                    self.script_sources.insert(object, source.clone());
                    continue;
                }
            }
            if assignment.name.contains('.') {
                let segments: Vec<&str> =
                    assignment.name.split('.').filter(|part| !part.is_empty()).collect();
                if segments.len() >= 2 {
                    let mut target = object;
                    for segment in &segments[..segments.len() - 1] {
                        target = self.ensure_group(target, segment);
                    }
                    let suffix = segments[segments.len() - 1];
                    let pid = self.ensure_assignment_property(target, suffix, assignment.line)?;
                    self.apply_value_expr_to_property(
                        target,
                        pid,
                        &assignment.value,
                        assignment.line,
                        scope,
                    )?;
                }
                continue;
            }
            let pid = self.ensure_assignment_property(object, &assignment.name, assignment.line)?;
            if let ValueExpr::Binding(source) = &assignment.value {
                self.install_binding_with_scope(
                    pid,
                    source.clone(),
                    Some(assignment.line),
                    Some(scope),
                );
            } else {
                self.apply_value_expr_to_property(
                    object,
                    pid,
                    &assignment.value,
                    assignment.line,
                    scope,
                )?;
            }
        }
        for child in &decl.children {
            if is_grouped_block_type(&child.type_name) {
                let group = self.ensure_group(object, &child.type_name);
                if let Some(pid) = self.property_id(object, &child.type_name) {
                    self.set_property_constant(object, pid, QmlValue::Object(group));
                }
                for assignment in &child.assignments {
                    if assignment.name == "id" {
                        continue;
                    }
                    if assignment.name.contains('.') {
                        let segments: Vec<&str> = assignment
                            .name
                            .split('.')
                            .filter(|part| !part.is_empty())
                            .collect();
                        if segments.len() >= 2 {
                            let mut target = group;
                            for segment in &segments[..segments.len() - 1] {
                                target = self.ensure_group(target, segment);
                            }
                            let suffix = segments[segments.len() - 1];
                            let pid = self.ensure_assignment_property(
                                target,
                                suffix,
                                assignment.line,
                            )?;
                            self.apply_value_expr_to_property(
                                target,
                                pid,
                                &assignment.value,
                                assignment.line,
                                scope,
                            )?;
                        }
                        continue;
                    }
                    let pid = self.ensure_assignment_property(
                        group,
                        &assignment.name,
                        assignment.line,
                    )?;
                    self.apply_value_expr_to_property(
                        group,
                        pid,
                        &assignment.value,
                        assignment.line,
                        scope,
                    )?;
                }
                continue;
            }
            let target = self.default_attachment_target(object);
            self.instantiate_child(child, target, scope)?;
        }
        Ok(())
    }

    fn create_component_wrapper(
        &mut self,
        template: &ObjectDecl,
        parent: Option<ObjectId>,
        scope: ScopeId,
    ) -> ObjectId {
        let scope_object = self
            .scopes
            .get(&scope)
            .map(|scope| scope.scope_object)
            .or(parent)
            .unwrap_or(ObjectId(0));
        let id = self.allocate_object_id();
        let mut object = QmlObject::new(
            id,
            "Component",
            BuiltinKind::Component,
            scope,
            scope_object,
        );
        object.component_template = Some(Box::new(template.clone()));
        self.insert_object(object);
        self.attach_parent(id, parent);
        id
    }

    fn populate_list_model(
        &mut self,
        object: ObjectId,
        decl: &ObjectDecl,
        scope: ScopeId,
    ) -> Result<(), LoadError> {
        let mut rows = Vec::new();
        for child in &decl.children {
            if child.type_name != "ListElement" {
                continue;
            }
            let mut row = BTreeMap::new();
            for assignment in &child.assignments {
                if assignment.name == "id" || assignment.name.contains('.') {
                    continue;
                }
                let value = match &assignment.value {
                    ValueExpr::Binding(source) => {
                        match self.eval_constant(object, source) {
                            Ok(value) => value,
                            Err(error) => {
                                if self.config.strict {
                                    return Err(match error {
                                        LoadError::Unsupported { what, .. } => {
                                            LoadError::Unsupported {
                                                what,
                                                line: assignment.line,
                                            }
                                        }
                                        other => other,
                                    });
                                }
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        Severity::Warning,
                                        format!(
                                            "ListElement value '{}' failed: {error}",
                                            assignment.name
                                        ),
                                    )
                                    .with_object(object)
                                    .with_line(assignment.line),
                                );
                                QmlValue::Undefined
                            }
                        }
                    }
                    ValueExpr::Object(decl) => {
                        let child = self.instantiate_child(decl, object, scope)?;
                        QmlValue::Object(child)
                    }
                    ValueExpr::Array(items) => {
                        self.build_value_array(items, object, scope, assignment.line)?
                    }
                };
                row.insert(assignment.name.clone(), value);
            }
            rows.push(row);
        }
        let count = rows.len();
        let mut roles = std::collections::BTreeSet::new();
        for row in &rows {
            for role in row.keys() {
                roles.insert(role.clone());
            }
        }
        self.model_rows.insert(object, rows);
        self.list_model_roles.insert(object, roles.into_iter().collect());
        if let Some(property) = self
            .objects
            .get_mut(&object)
            .and_then(|obj| obj.properties.iter_mut().find(|p| p.name == "count"))
        {
            property.value = QmlValue::Number(count as f64);
            property.default_value = QmlValue::Number(count as f64);
        }
        Ok(())
    }

    fn capture_delegate_child(
        &mut self,
        object: ObjectId,
        decl: &ObjectDecl,
        scope: ScopeId,
        property_name: &str,
    ) -> Result<bool, LoadError> {
        let existing = self
            .objects
            .get(&object)
            .and_then(|obj| obj.property(property_name))
            .map(|property| property.value.clone());
        if matches!(existing, Some(QmlValue::Object(_))) {
            return Ok(false);
        }
        let Some(first) = decl.children.first() else {
            return Ok(false);
        };
        if decl.children.len() > 1 {
            if self.config.strict {
                return Err(LoadError::Unsupported {
                    what: format!("{property_name} with more than one child"),
                    line: first.line,
                });
            }
            let _ = (property_name, first.line);
        }
        let component = self.create_component_wrapper(first, Some(object), scope);
        if let Some(pid) = self.property_id(object, property_name) {
            self.set_property_constant(object, pid, QmlValue::Object(component));
        }
        Ok(true)
    }

    fn populate_object(
        &mut self,
        object: ObjectId,
        decl: &ObjectDecl,
        scope: ScopeId,
    ) -> Result<(), LoadError> {
        self.populate_object_mode(object, decl, scope, None)
    }

    fn populate_object_deferred(
        &mut self,
        object: ObjectId,
        decl: &ObjectDecl,
        scope: ScopeId,
        deferred: &mut Vec<ObjectDecl>,
    ) -> Result<(), LoadError> {
        self.populate_object_mode(object, decl, scope, Some(deferred))
    }

    fn populate_object_mode(
        &mut self,
        object: ObjectId,
        decl: &ObjectDecl,
        scope: ScopeId,
        mut deferred: Option<&mut Vec<ObjectDecl>>,
    ) -> Result<(), LoadError> {
        let builtin = self
            .objects
            .get(&object)
            .map(|obj| obj.builtin)
            .unwrap_or(BuiltinKind::Generic);
        let is_script_action = self
            .objects
            .get(&object)
            .is_some_and(|obj| obj.type_name == "ScriptAction");

        // Inline components belong to the enclosing component scope.
        for component in &decl.components {
            self.register_inline_component(scope, component)?;
        }

        // `id:` assignment(s).
        for assignment in decl.assignments.iter().filter(|a| a.name == "id") {
            let id_name = match &assignment.value {
                ValueExpr::Binding(source) => source.trim().to_string(),
                _ => {
                    return Err(LoadError::InvalidId {
                        value: format!("{:?}", assignment.value),
                        line: assignment.line,
                    });
                }
            };
            if !is_valid_id(&id_name) {
                return Err(LoadError::InvalidId {
                    value: id_name,
                    line: assignment.line,
                });
            }
            let duplicate = self
                .scopes
                .get(&scope)
                .is_some_and(|data| data.ids.contains_key(&id_name));
            if duplicate {
                if self.config.strict {
                    return Err(LoadError::DuplicateId {
                        id: id_name,
                        line: assignment.line,
                    });
                }
                self.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        format!("duplicate id '{id_name}' overwritten in lenient mode"),
                    )
                    .with_object(object)
                    .with_line(assignment.line),
                );
            }
            if let Some(object_data) = self.objects.get_mut(&object) {
                object_data.id_name = Some(id_name.clone());
            }
            if let Some(scope_data) = self.scopes.get_mut(&scope) {
                scope_data.ids.insert(id_name, object);
            }
        }

        // Signals.
        for signal in &decl.signals {
            if let Some(object_data) = self.objects.get_mut(&object) {
                object_data.signals.insert(
                    signal.name.clone(),
                    SignalDef {
                        name: signal.name.clone(),
                        params: signal.parameters.clone(),
                    },
                );
            }
        }

        // Functions (and Connections handlers).
        for function in &decl.functions {
            self.register_function(object, builtin, function);
        }

        // Property declarations.
        for property in &decl.properties {
            self.declare_property(object, property, scope)?;
        }

        if builtin == BuiltinKind::ListModel {
            self.populate_list_model(object, decl, scope)?;
        }

        let capture_delegate = if matches!(
            builtin,
            BuiltinKind::Repeater | BuiltinKind::Instantiator
        ) {
            self.capture_delegate_child(object, decl, scope, "delegate")?
        } else if builtin == BuiltinKind::Loader {
            self.capture_delegate_child(object, decl, scope, "sourceComponent")?
        } else {
            false
        };

        // Assignments.
        for assignment in &decl.assignments {
            if assignment.name == "id" {
                continue;
            }
            if let Some(signal) = handler_signal_name(&assignment.name) {
                self.register_assignment_handler(object, assignment, signal)?;
                continue;
            }
            if is_script_action && assignment.name == "script" {
                if let ValueExpr::Binding(source) = &assignment.value {
                    self.script_sources.insert(object, source.clone());
                    continue;
                }
            }
            if matches!(
                builtin,
                BuiltinKind::Repeater
                    | BuiltinKind::Instantiator
                    | BuiltinKind::ListView
                    | BuiltinKind::GridView
            ) && assignment.name == "delegate"
            {
                if let ValueExpr::Object(child_decl) = &assignment.value {
                    if child_decl.type_name != "Component" {
                        let component = self.create_component_wrapper(
                            child_decl,
                            Some(object),
                            scope,
                        );
                        if let Some(pid) = self.property_id(object, "delegate") {
                            self.set_property_constant(
                                object,
                                pid,
                                QmlValue::Object(component),
                            );
                        }
                        continue;
                    }
                }
            }
            if builtin == BuiltinKind::Loader
                && assignment.name == "sourceComponent"
            {
                if let ValueExpr::Object(child_decl) = &assignment.value {
                    if child_decl.type_name != "Component" {
                        let component = self.create_component_wrapper(
                            child_decl,
                            Some(object),
                            scope,
                        );
                        if let Some(pid) = self.property_id(object, "sourceComponent") {
                            self.set_property_constant(
                                object,
                                pid,
                                QmlValue::Object(component),
                            );
                        }
                        continue;
                    }
                }
            }
            if assignment.name.contains('.') {
                let segments: Vec<&str> =
                    assignment.name.split('.').filter(|part| !part.is_empty()).collect();
                let known_group = segments.first().is_some_and(|prefix| {
                    matches!(
                        *prefix,
                        "anchors"
                            | "easing"
                            | "font"
                            | "border"
                            | "Layout"
                            | "Keys"
                            | "Accessible"
                            | "WlrLayershell"
                            | "BackgroundEffect"
                    ) || self.types.contains(prefix)
                        || prefix.chars().next().is_some_and(|ch| ch.is_lowercase())
                });
                if self.config.strict && !known_group {
                    return Err(LoadError::Unsupported {
                        what: format!("grouped assignment '{}'", assignment.name),
                        line: assignment.line,
                    });
                }
                if segments.len() >= 2 {
                    let mut target = object;
                    for segment in &segments[..segments.len() - 1] {
                        target = self.ensure_group(target, segment);
                        if let Some(pid) = self.property_id(target, segment) {
                            let _ = pid;
                        }
                    }
                    let suffix = segments[segments.len() - 1];
                    let pid = self.ensure_assignment_property(target, suffix, assignment.line)?;
                    self.apply_value_expr_to_property(
                        target,
                        pid,
                        &assignment.value,
                        assignment.line,
                        scope,
                    )?;
                    continue;
                }
            }
            let pid = self.ensure_assignment_property(object, &assignment.name, assignment.line)?;
            self.apply_value_expr_to_property(
                object,
                pid,
                &assignment.value,
                assignment.line,
                scope,
            )?;
        }

        // Children (or template capture for Component).
        if builtin == BuiltinKind::Component {
            if let Some(first) = decl.children.first() {
                if decl.children.len() > 1 {
                    if self.config.strict {
                        return Err(LoadError::Unsupported {
                            what: "Component with more than one child".to_string(),
                            line: first.line,
                        });
                    }
                    self.diagnostics.push(
                        Diagnostic::new(
                            Severity::Warning,
                            "Component declares multiple children; only the first is used",
                        )
                        .with_object(object)
                        .with_line(first.line),
                    );
                }
                if let Some(object_data) = self.objects.get_mut(&object) {
                    object_data.component_template = Some(Box::new(first.clone()));
                }
            }
        } else {
            for (child_index, child) in decl.children.iter().enumerate() {
                if capture_delegate && child_index == 0 {
                    continue;
                }
                if builtin == BuiltinKind::ListModel && child.type_name == "ListElement" {
                    continue;
                }
                if is_grouped_block_type(&child.type_name) {
                    let group = self.ensure_group(object, &child.type_name);
                    if let Some(pid) = self.property_id(object, &child.type_name) {
                        self.set_property_constant(object, pid, QmlValue::Object(group));
                    }
                    for assignment in &child.assignments {
                        if assignment.name == "id" {
                            continue;
                        }
                        if assignment.name.contains('.') {
                            let segments: Vec<&str> = assignment
                                .name
                                .split('.')
                                .filter(|part| !part.is_empty())
                                .collect();
                            if segments.len() >= 2 {
                                let mut target = group;
                                for segment in &segments[..segments.len() - 1] {
                                    target = self.ensure_group(target, segment);
                                }
                                let suffix = segments[segments.len() - 1];
                                let pid = self.ensure_assignment_property(
                                    target,
                                    suffix,
                                    assignment.line,
                                )?;
                                self.apply_value_expr_to_property(
                                    target,
                                    pid,
                                    &assignment.value,
                                    assignment.line,
                                    scope,
                                )?;
                            }
                            continue;
                        }
                        let pid = self.ensure_assignment_property(
                            group,
                            &assignment.name,
                            assignment.line,
                        )?;
                        self.apply_value_expr_to_property(
                            group,
                            pid,
                            &assignment.value,
                            assignment.line,
                            scope,
                        )?;
                    }
                    continue;
                }
                if let Some(children) = deferred.as_deref_mut() {
                    children.push(child.clone());
                    continue;
                }
                let target = self.default_attachment_target(object);
                let child_id = self.instantiate_child(child, target, scope)?;
                self.apply_child_post_instantiation(child_id, child, target);
            }
        }

        if builtin == BuiltinKind::Behavior {
            let owner = self.objects.get(&object).and_then(|obj| obj.parent);
            let target_name = decl.assignment("property").and_then(|assignment| {
                match &assignment.value {
                    ValueExpr::Binding(source) => {
                        let source = source.trim();
                        let trimmed = source
                            .strip_prefix('"')
                            .and_then(|text| text.strip_suffix('"'))
                            .or_else(|| {
                                source
                                    .strip_prefix('\'')
                                    .and_then(|text| text.strip_suffix('\''))
                            })
                            .unwrap_or(source);
                        Some(trimmed.to_string())
                    }
                    _ => None,
                }
            });
            if let (Some(owner), Some(target_name)) = (owner, target_name) {
                if let Some(pid) = self.property_id(owner, &target_name) {
                    self.behaviors.insert(pid, object);
                }
            }
        }
        if matches!(
            builtin,
            BuiltinKind::Loader
                | BuiltinKind::Repeater
                | BuiltinKind::Instantiator
                | BuiltinKind::ListView
                | BuiltinKind::GridView
                | BuiltinKind::Layout
                | BuiltinKind::AnimationGroup
        ) {
            self.enqueue_container(object);
        }
        let has_completed = self
            .objects
            .get(&object)
            .is_some_and(|obj| obj.handlers.contains_key("completed"));
        if has_completed {
            self.pending_completions.push_back(object);
        }
        Ok(())
    }

    fn register_inline_component(
        &mut self,
        scope: ScopeId,
        component: &ComponentDeclaration,
    ) -> Result<(), LoadError> {
        let exists = self
            .scopes
            .get(&scope)
            .is_some_and(|data| data.components.contains_key(&component.name));
        if exists {
            if self.config.strict {
                return Err(LoadError::DuplicateProperty {
                    type_name: "inline component".to_string(),
                    property: component.name.clone(),
                    line: component.line,
                });
            }
            self.diagnostics.push(
                Diagnostic::new(
                    Severity::Warning,
                    format!(
                        "inline component '{}' redefined in lenient mode",
                        component.name
                    ),
                )
                .with_line(component.line),
            );
        }
        if let Some(data) = self.scopes.get_mut(&scope) {
            data.components
                .insert(component.name.clone(), component.body.clone());
        }
        Ok(())
    }

    fn register_function(
        &mut self,
        object: ObjectId,
        builtin: BuiltinKind,
        function: &FunctionDeclaration,
    ) {
        let def = FunctionDef {
            name: function.name.clone(),
            params: function.parameters.clone(),
            body: Rc::from(function.body.as_str()),
            return_type: function.return_type.clone(),
            line: function.line,
        };
        if let Some(object_data) = self.objects.get_mut(&object) {
            object_data.functions.insert(function.name.clone(), def);
        }
        if builtin == BuiltinKind::Connections {
            if let Some(signal) = handler_signal_name(&function.name) {
                self.add_handler(
                    object,
                    Handler {
                        owner: object,
                        signal: Rc::from(signal.as_str()),
                        params: Rc::from(function.parameters.clone().into_boxed_slice()),
                        body: Rc::from(function.body.as_str()),
                        line: function.line,
                    },
                );
            }
        }
    }

    fn register_assignment_handler(
        &mut self,
        object: ObjectId,
        assignment: &Assignment,
        signal: String,
    ) -> Result<(), LoadError> {
        let body = match &assignment.value {
            ValueExpr::Binding(source) => source.clone(),
            _ => {
                if self.config.strict {
                    return Err(LoadError::Unsupported {
                        what: format!("non-script handler '{}'", assignment.name),
                        line: assignment.line,
                    });
                }
                self.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        format!("non-script handler '{}' ignored", assignment.name),
                    )
                    .with_object(object)
                    .with_line(assignment.line),
                );
                return Ok(());
            }
        };
        let mut params = self
            .objects
            .get(&object)
            .and_then(|obj| obj.signals.get(&signal))
            .map(|signal| signal.params.clone())
            .unwrap_or_default();
        if params.is_empty() && signal.starts_with("Keys.") {
            params.push("event".to_string());
        }
        let body = if let Some((arrow_params, arrow_body)) = extract_arrow_handler(&body) {
            if !arrow_params.is_empty() {
                params = arrow_params;
            }
            arrow_body
        } else {
            body
        };
        self.add_handler(
            object,
            Handler {
                owner: object,
                signal: Rc::from(signal.as_str()),
                params: Rc::from(params.into_boxed_slice()),
                body: Rc::from(body.as_str()),
                line: assignment.line,
            },
        );
        Ok(())
    }

    fn add_handler(&mut self, object: ObjectId, handler: Handler) {
        if let Some(object_data) = self.objects.get_mut(&object) {
            object_data
                .handlers
                .entry(handler.signal.to_string())
                .or_default()
                .push(handler);
        }
    }

    fn declare_property(
        &mut self,
        object: ObjectId,
        property: &PropertyDeclaration,
        scope: ScopeId,
    ) -> Result<(), LoadError> {
        let type_name = self
            .objects
            .get(&object)
            .map(|obj| obj.type_name.clone())
            .unwrap_or_default();
        let existing = self.property_id(object, &property.name);
        let pid = if let Some(pid) = existing {
            if self.config.strict {
                return Err(LoadError::DuplicateProperty {
                    type_name,
                    property: property.name.clone(),
                    line: property.line,
                });
            }
            let inherited_metadata = self
                .objects
                .get(&object)
                .and_then(|obj| obj.property(&property.name))
                .is_some_and(|existing_property| existing_property.line.is_none());
            if !inherited_metadata {
                self.diagnostics.push(
                    Diagnostic::new(
                        Severity::Warning,
                        format!(
                            "property '{}' already exists on '{}' and is kept",
                            property.name, type_name
                        ),
                    )
                    .with_object(object)
                    .with_line(property.line),
                );
            }
            pid
        } else {
            let default = QmlValue::default_for_kind(property.kind);
            let object_data = self.objects.get_mut(&object).expect("object exists");
            object_data.add_property(
                property.name.clone(),
                property.kind,
                default,
                property.readonly,
                property.required,
                Some(property.line),
            )
        };
        if property.is_default {
            if let Some(object_data) = self.objects.get_mut(&object) {
                object_data.default_property = Some(property.name.clone());
            }
        }
        if property.kind == PropertyKind::Alias {
            if let Some(ValueExpr::Binding(source)) = &property.default {
                self.aliases.insert(pid, source.clone());
            }
            return Ok(());
        }
        if let Some(default) = &property.default {
            self.apply_value_expr_to_property(object, pid, default, property.line, scope)?;
        }
        Ok(())
    }

    fn ensure_assignment_property(
        &mut self,
        object: ObjectId,
        name: &str,
        line: usize,
    ) -> Result<PropertyId, LoadError> {
        if let Some(pid) = self.property_id(object, name) {
            return Ok(pid);
        }
        let type_name = self
            .objects
            .get(&object)
            .map(|obj| obj.type_name.clone())
            .unwrap_or_default();
        if self.config.strict && type_name != "PropertyChanges" {
            return Err(LoadError::UnknownProperty {
                type_name,
                property: name.to_string(),
                line,
            });
        }
        if type_name != "PropertyChanges" {
            self.diagnostics.push(
                Diagnostic::new(
                    Severity::Warning,
                    format!(
                        "unknown property '{name}' on '{type_name}' created as dynamic property"
                    ),
                )
                .with_object(object)
                .with_line(line),
            );
        }
        let object_data = self.objects.get_mut(&object).expect("object exists");
        Ok(object_data.add_property(
            name.to_string(),
            PropertyKind::Var,
            QmlValue::Undefined,
            false,
            false,
            Some(line),
        ))
    }

    fn apply_value_expr_to_property(
        &mut self,
        object: ObjectId,
        pid: PropertyId,
        expr: &ValueExpr,
        line: usize,
        scope: ScopeId,
    ) -> Result<(), LoadError> {
        match expr {
            ValueExpr::Binding(source) => {
                self.install_binding(pid, source.clone(), Some(line));
                Ok(())
            }
            ValueExpr::Object(decl) => {
                let child = self.instantiate_child(decl, object, scope)?;
                self.set_property_constant(object, pid, QmlValue::Object(child));
                Ok(())
            }
            ValueExpr::Array(items) => {
                let value = self.build_value_array(items, object, scope, line)?;
                self.set_property_constant(object, pid, value);
                Ok(())
            }
        }
    }

    fn set_property_constant(&mut self, object: ObjectId, pid: PropertyId, value: QmlValue) {
        let kind = self
            .property_info(pid)
            .map(|(_, property)| property.kind);
        let Some(kind) = kind else { return };
        let coerced = value.coerce(kind);
        if let Some(property) = self
            .objects
            .get_mut(&object)
            .and_then(|obj| obj.properties.get_mut(pid.index as usize))
        {
            property.value = coerced.clone();
            property.default_value = coerced;
        }
    }

    fn build_value_array(
        &mut self,
        items: &[ValueExpr],
        owner: ObjectId,
        scope: ScopeId,
        line: usize,
    ) -> Result<QmlValue, LoadError> {
        let mut values = Vec::with_capacity(items.len());
        for item in items {
            let value = match item {
                ValueExpr::Binding(source) => match self
                    .eval_constant(owner, &format!("({source})"))
                {
                    Ok(value) => value,
                    Err(error) => {
                        if self.config.strict {
                            return Err(match error {
                                LoadError::Unsupported { what, .. } => {
                                    LoadError::Unsupported { what, line }
                                }
                                other => other,
                            });
                        }
                        // In lenient mode keep loading; the element becomes
                        // undefined instead of flooding diagnostics.
                        let _ = error;
                        QmlValue::Undefined
                    }
                },
                ValueExpr::Object(decl) => {
                    let child = self.instantiate_child(decl, owner, scope)?;
                    QmlValue::Object(child)
                }
                ValueExpr::Array(inner) => {
                    self.build_value_array(inner, owner, scope, line)?
                }
            };
            values.push(value);
        }
        Ok(QmlValue::Array(values))
    }

    /// Create an object from a `Component` template at runtime.
    pub fn create_object_from_component(
        &mut self,
        component: ObjectId,
        parent: Option<ObjectId>,
        properties: Option<BTreeMap<String, QmlValue>>,
    ) -> Result<ObjectId, RuntimeError> {
        let (template, scope) = {
            let object = self
                .objects
                .get(&component)
                .ok_or(RuntimeError::UnknownObject(component))?;
            if object.builtin != BuiltinKind::Component {
                return Err(RuntimeError::message(format!(
                    "object {component} is not a Component"
                )));
            }
            let template = object
                .component_template
                .as_ref()
                .ok_or_else(|| RuntimeError::message("Component has no template object"))?
                .as_ref()
                .clone();
            let scope = object.scope;
            (template, scope)
        };
        let child = self.instantiate_component(&template, parent, Some(scope))?;
        if let Some(properties) = properties {
            for (name, value) in properties {
                if let Some(pid) = self.property_id(child, &name) {
                    self.assign_property_id(pid, value, true, false)?;
                } else if self.config.strict {
                    self.destroy_object(child);
                    return Err(RuntimeError::UnknownProperty {
                        object: child,
                        property: name,
                    });
                } else if let Some(object) = self.objects.get_mut(&child) {
                    object.dynamic_properties.insert(name, value);
                }
            }
        }
        self.resolve_all_aliases();
        Ok(child)
    }
}

// SPDX-License-Identifier: AGPL-3.0-only
//! Time-sliced asynchronous `Loader` / `LazyLoader` instantiation.
//!
//! When a loader has `asynchronous: true` (or a `LazyLoader` has
//! `activeAsync: true`), starting/reloading it queues an incremental job
//! instead of instantiating the whole component tree inside one `flush()`.
//! Each `flush()`/`tick()` advances at most `Engine::async_budget()` work units
//! (one unit = compile/parse or one created object). Progress is reflected in
//! `status` (`Loading`), `progress`, and for `LazyLoader` `loading`.

use std::collections::HashSet;
use std::path::PathBuf;

use qml_syntax::ObjectDecl;

use crate::engine::Engine;
use crate::error::{Diagnostic, Severity};
use crate::loader::{AsyncRootOrigin, ImportContext, build_import_context};
use crate::object::{BuiltinKind, ObjectId, ScopeId};
use crate::value::QmlValue;

const STATUS_NULL: f64 = 0.0;
const STATUS_READY: f64 = 1.0;
const STATUS_LOADING: f64 = 2.0;
const STATUS_ERROR: f64 = 3.0;

pub(crate) enum AsyncLoaderSource {
    File {
        path: PathBuf,
        component_name: Option<String>,
    },
    Component {
        component: ObjectId,
    },
}

pub(crate) enum AsyncTask {
    Root {
        decl: ObjectDecl,
        parent: ObjectId,
        lexical_parent: Option<ScopeId>,
        imports: ImportContext,
        origin: AsyncRootOrigin,
    },
    Child {
        decl: ObjectDecl,
        parent: ObjectId,
        scope: ScopeId,
    },
}

pub(crate) struct AsyncLoaderJob {
    total_units: u64,
    done_units: u64,
    phase: Option<AsyncLoaderPhase>,
    base_children: HashSet<ObjectId>,
}

enum AsyncLoaderPhase {
    Compile {
        source: AsyncLoaderSource,
    },
    Instantiate {
        root: Option<ObjectId>,
        tasks: Vec<AsyncTask>,
        component_name: Option<String>,
    },
}

fn count_decl_units(decl: &ObjectDecl) -> u64 {
    let mut total = 1u64;
    if matches!(decl.type_name.as_str(), "Component" | "ListModel") {
        return total;
    }
    let skip_first = matches!(
        decl.type_name.as_str(),
        "Repeater" | "Instantiator" | "Loader" | "LazyLoader"
    ) && !decl.children.is_empty();
    for (index, child) in decl.children.iter().enumerate() {
        if skip_first && index == 0 {
            continue;
        }
        if child.type_name == "ListElement" || is_grouped_name(&child.type_name) {
            continue;
        }
        total += count_decl_units(child);
    }
    total
}

fn is_grouped_name(name: &str) -> bool {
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
            | "Accessible"
            | "WlrLayershell"
            | "BackgroundEffect"
    ) || name.chars().next().is_some_and(|ch| ch.is_lowercase())
}

impl Engine {
    fn set_loader_progress(&mut self, loader: ObjectId, progress: f64) {
        let clamped = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.set_container_property(loader, "progress", QmlValue::Number(clamped));
    }

    fn set_loader_loading(&mut self, loader: ObjectId, loading: bool) {
        if self.property_id(loader, "loading").is_some() {
            self.set_container_property(loader, "loading", QmlValue::Bool(loading));
        }
    }

    fn set_loader_state(
        &mut self,
        loader: ObjectId,
        item: Option<ObjectId>,
        status: f64,
        progress: f64,
        loading: bool,
    ) {
        self.set_container_property(
            loader,
            "item",
            item.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        self.set_container_property(loader, "status", QmlValue::Number(status));
        self.set_loader_progress(loader, progress);
        self.set_loader_loading(loader, loading);
        if self.objects.contains_key(&loader) {
            self.loader_items.insert(loader, item);
        }
    }

    fn update_loader_progress(&mut self, loader: ObjectId, job: &AsyncLoaderJob) {
        let mut progress = if job.total_units == 0 {
            0.0
        } else {
            job.done_units as f64 / job.total_units as f64
        };
        if progress < 0.0 {
            progress = 0.0;
        }
        if progress > 0.99 {
            progress = 0.99;
        }
        self.set_loader_progress(loader, progress);
    }

    fn loader_async_mode(&self, loader: ObjectId) -> bool {
        let Some(object) = self.objects.get(&loader) else {
            return false;
        };
        let asynchronous = object
            .property("asynchronous")
            .map(|property| property.value.is_truthy())
            .unwrap_or(false);
        let active_async = object
            .property("activeAsync")
            .map(|property| property.value.is_truthy())
            .unwrap_or(false);
        asynchronous || active_async
    }

    /// Entry point from `update_container`: choose the synchronous legacy path
    /// or queue a time-sliced asynchronous job.
    pub(crate) fn update_loader_container(&mut self, loader: ObjectId) {
        if self.loader_async_mode(loader) {
            self.start_async_loader(loader);
        } else {
            self.cancel_async_job(loader);
            self.set_loader_loading(loader, false);
            self.rebuild_loader(loader);
        }
    }

    /// Cancel any pending asynchronous work for `loader`, destroying partially
    /// instantiated objects. Loader properties are not touched.
    pub(crate) fn cancel_async_job(&mut self, loader: ObjectId) {
        self.async_order.retain(|id| *id != loader);
        self.async_queued.remove(&loader);
        if let Some(job) = self.async_jobs.remove(&loader) {
            if let Some(AsyncLoaderPhase::Instantiate { root: Some(root), .. }) = job.phase {
                if root != loader && self.objects.contains_key(&root) {
                    self.destroy_object(root);
                }
            }
        }
    }

    /// Begin (or restart) an asynchronous load for `loader`.
    pub(crate) fn start_async_loader(&mut self, loader: ObjectId) {
        self.cancel_async_job(loader);
        let Some(object) = self.objects.get(&loader) else {
            return;
        };
        let active = object
            .property("active")
            .map(|property| property.value.is_truthy())
            .unwrap_or(true);
        let source = object
            .property("source")
            .map(|property| property.value.to_js_string())
            .unwrap_or_default();
        let source_component = match object.property("sourceComponent").map(|p| p.value.clone()) {
            Some(QmlValue::Object(id)) => Some(id),
            _ => None,
        };
        let scope = object.scope;
        let scope_imports = self.scope_imports.get(&scope).cloned();

        // Destroy the previously loaded item, matching synchronous semantics.
        if let Some(Some(old)) = self.loader_items.remove(&loader) {
            if old != loader && self.objects.contains_key(&old) {
                self.destroy_object(old);
            }
        }
        if !active {
            self.set_loader_state(loader, None, STATUS_NULL, 0.0, false);
            return;
        }

        let source_trimmed = source.trim();
        let resolved = if let Some(component) = source_component {
            Some(AsyncLoaderSource::Component { component })
        } else if !source_trimmed.is_empty() {
            let path = scope_imports
                .as_ref()
                .map(|imports| imports.resolve_source(source_trimmed));
            match path {
                Some(path) if path.is_file() => {
                    let path = std::fs::canonicalize(&path).unwrap_or(path);
                    let component_name = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .map(str::to_string);
                    Some(AsyncLoaderSource::File {
                        path,
                        component_name,
                    })
                }
                Some(path) => {
                    self.diagnostics.push(
                        Diagnostic::new(
                            Severity::Error,
                            format!("Loader source '{}' does not exist", path.display()),
                        )
                        .with_object(loader),
                    );
                    self.set_loader_state(loader, None, STATUS_ERROR, 0.0, false);
                    return;
                }
                None => {
                    self.set_loader_state(loader, None, STATUS_ERROR, 0.0, false);
                    return;
                }
            }
        } else {
            None
        };
        let Some(source) = resolved else {
            self.set_loader_state(loader, None, STATUS_NULL, 0.0, false);
            return;
        };
        let base_children: HashSet<ObjectId> = self
            .objects
            .get(&loader)
            .map(|object| object.children.iter().copied().collect())
            .unwrap_or_default();
        let job = AsyncLoaderJob {
            total_units: 0,
            done_units: 0,
            phase: Some(AsyncLoaderPhase::Compile { source }),
            base_children,
        };
        self.async_jobs.insert(loader, job);
        if self.async_queued.insert(loader) {
            self.async_order.push_back(loader);
        }
        self.set_loader_state(loader, None, STATUS_LOADING, 0.0, true);
    }

    /// Advance one work unit of the loader at the front of the async queue.
    /// Returns true when a work unit was consumed.
    pub(crate) fn advance_async_scheduler(&mut self) -> bool {
        loop {
            let Some(loader) = self.async_order.front().copied() else {
                return false;
            };
            if !self.async_jobs.contains_key(&loader) {
                self.async_order.pop_front();
                self.async_queued.remove(&loader);
                continue;
            }
            let still_pending = self.advance_async_loader(loader);
            if !still_pending || !self.async_jobs.contains_key(&loader) {
                if self.async_order.front().copied() == Some(loader) {
                    self.async_order.pop_front();
                } else {
                    self.async_order.retain(|id| *id != loader);
                }
                self.async_queued.remove(&loader);
            }
            return true;
        }
    }

    /// Process exactly one work unit for `loader`. Returns true when the job
    /// remains pending (still present in `async_jobs`).
    fn advance_async_loader(&mut self, loader: ObjectId) -> bool {
        let Some(mut job) = self.async_jobs.remove(&loader) else {
            return false;
        };
        if !self.objects.contains_key(&loader) {
            self.cleanup_async_job_scene(loader, &job);
            return false;
        }
        let Some(phase) = job.phase.take() else {
            return false;
        };
        match phase {
            AsyncLoaderPhase::Compile { source } => {
                match self.compile_async_source(loader, source, &mut job) {
                    Ok(Some(completed_root)) => {
                        self.finish_async_success(loader, completed_root);
                        false
                    }
                    Ok(None) => {
                        self.update_loader_progress(loader, &job);
                        self.async_jobs.insert(loader, job);
                        true
                    }
                    Err(message) => {
                        self.fail_async_loader(loader, &job, message);
                        false
                    }
                }
            }
            AsyncLoaderPhase::Instantiate {
                mut root,
                mut tasks,
                component_name,
            } => {
                if tasks.is_empty() {
                    match root {
                        Some(root) => {
                            self.finish_async_success(loader, root);
                            false
                        }
                        None => {
                            let _ = (&tasks, &component_name);
                            self.fail_async_loader(
                                loader,
                                &job,
                                "Loader sourceComponent has no template object".to_string(),
                            );
                            false
                        }
                    }
                } else {
                    let task = tasks.pop().expect("tasks checked non-empty");
                    let outcome = match task {
                        AsyncTask::Root {
                            decl,
                            parent,
                            lexical_parent,
                            imports,
                            origin,
                        } => {
                            let decl_units = count_decl_units(&decl);
                            match self.instantiate_async_root(
                                &decl,
                                Some(parent),
                                lexical_parent,
                                imports,
                                origin,
                            ) {
                                Ok(node) => {
                                    job.done_units += if node.completed_subtree {
                                        decl_units
                                    } else {
                                        1
                                    };
                                    if let Some(name) = &component_name {
                                        if let Some(object) = self.objects.get_mut(&node.object) {
                                            object.component_name = Some(name.clone());
                                        }
                                    }
                                    root = Some(node.object);
                                    for child in node.children.into_iter().rev() {
                                        tasks.push(AsyncTask::Child {
                                            decl: child,
                                            parent: node.object,
                                            scope: node.scope,
                                        });
                                    }
                                    Ok(())
                                }
                                Err(error) => Err(error.to_string()),
                            }
                        }
                        AsyncTask::Child {
                            decl,
                            parent,
                            scope,
                        } => {
                            let decl_units = count_decl_units(&decl);
                            match self.instantiate_async_child(&decl, parent, scope) {
                                Ok(node) => {
                                    job.done_units += if node.completed_subtree {
                                        decl_units
                                    } else {
                                        1
                                    };
                                    self.apply_child_post_instantiation(node.object, &decl, parent);
                                    for child in node.children.into_iter().rev() {
                                        tasks.push(AsyncTask::Child {
                                            decl: child,
                                            parent: node.object,
                                            scope: node.scope,
                                        });
                                    }
                                    Ok(())
                                }
                                Err(error) => Err(error.to_string()),
                            }
                        }
                    };
                    match outcome {
                        Ok(()) => {
                            if tasks.is_empty() {
                                if let Some(root) = root {
                                    self.finish_async_success(loader, root);
                                } else {
                                    self.fail_async_loader(
                                        loader,
                                        &job,
                                        "Loader produced no root object".to_string(),
                                    );
                                }
                                false
                            } else {
                                job.phase = Some(AsyncLoaderPhase::Instantiate {
                                    root,
                                    tasks,
                                    component_name,
                                });
                                self.update_loader_progress(loader, &job);
                                self.async_jobs.insert(loader, job);
                                true
                            }
                        }
                        Err(message) => {
                            job.phase = Some(AsyncLoaderPhase::Instantiate {
                                root,
                                tasks,
                                component_name,
                            });
                            self.fail_async_loader(loader, &job, message);
                            false
                        }
                    }
                }
            }
        }
    }

    fn compile_async_source(
        &mut self,
        loader: ObjectId,
        source: AsyncLoaderSource,
        job: &mut AsyncLoaderJob,
    ) -> Result<Option<ObjectId>, String> {
        match source {
            AsyncLoaderSource::Component { component } => {
                let (template, scope) = {
                    let Some(object) = self.objects.get(&component) else {
                        return Err(format!(
                            "Loader failed to create sourceComponent: unknown component {component}"
                        ));
                    };
                    if object.builtin != BuiltinKind::Component {
                        return Err(format!(
                            "Loader failed to create sourceComponent: object {component} is not a Component"
                        ));
                    }
                    let Some(template) = object.component_template.as_ref() else {
                        return Err(
                            "Loader failed to create sourceComponent: Component has no template object"
                                .to_string(),
                        );
                    };
                    ((**template).clone(), object.scope)
                };
                let imports = self
                    .scope_imports
                    .get(&scope)
                    .cloned()
                    .unwrap_or_default();
                let total = 1 + count_decl_units(&template);
                job.total_units = total.max(1);
                job.done_units = 1;
                job.phase = Some(AsyncLoaderPhase::Instantiate {
                    root: None,
                    tasks: vec![AsyncTask::Root {
                        decl: template,
                        parent: loader,
                        lexical_parent: Some(scope),
                        imports,
                        origin: AsyncRootOrigin::Component,
                    }],
                    component_name: None,
                });
                Ok(None)
            }
            AsyncLoaderSource::File { path, component_name } => {
                let document = self.parse_qml_file(&path).map_err(|error| {
                    format!("Loader failed to load '{}': {error}", path.display())
                })?;
                if document.is_singleton() {
                    let root = self.instantiate_file_component(&path, Some(loader)).map_err(|error| {
                        format!("Loader failed to load '{}': {error}", path.display())
                    })?;
                    job.total_units = 1;
                    job.done_units = 1;
                    return Ok(Some(root));
                }
                let base_dir = path.parent().map(PathBuf::from);
                let imports = build_import_context(
                    &document.imports,
                    base_dir,
                    self.shell_root.clone(),
                );
                let total = 1 + count_decl_units(&document.root);
                job.total_units = total.max(1);
                job.done_units = 1;
                job.phase = Some(AsyncLoaderPhase::Instantiate {
                    root: None,
                    tasks: vec![AsyncTask::Root {
                        decl: document.root.clone(),
                        parent: loader,
                        lexical_parent: None,
                        imports,
                        origin: AsyncRootOrigin::File,
                    }],
                    component_name,
                });
                Ok(None)
            }
        }
    }

    fn finish_async_success(&mut self, loader: ObjectId, root: ObjectId) {
        if !self.objects.contains_key(&root) {
            self.fail_async_loader(
                loader,
                &AsyncLoaderJob {
                    total_units: 1,
                    done_units: 0,
                    phase: None,
                    base_children: HashSet::new(),
                },
                "Loader item was destroyed while loading".to_string(),
            );
            return;
        }
        self.resolve_all_aliases();
        self.set_loader_state(loader, Some(root), STATUS_READY, 1.0, false);
    }

    fn cleanup_async_job_scene(&mut self, loader: ObjectId, job: &AsyncLoaderJob) {
        let root = match &job.phase {
            Some(AsyncLoaderPhase::Instantiate { root, .. }) => *root,
            _ => None,
        };
        if let Some(root) = root {
            if root != loader && self.objects.contains_key(&root) {
                self.destroy_object(root);
            }
            return;
        }
        let extra: Vec<ObjectId> = self
            .objects
            .get(&loader)
            .map(|object| {
                object
                    .children
                    .iter()
                    .copied()
                    .filter(|child| !job.base_children.contains(child))
                    .collect()
            })
            .unwrap_or_default();
        for child in extra {
            if child != loader && self.objects.contains_key(&child) {
                self.destroy_object(child);
            }
        }
    }

    fn fail_async_loader(&mut self, loader: ObjectId, job: &AsyncLoaderJob, message: String) {
        self.cleanup_async_job_scene(loader, job);
        if self.objects.contains_key(&loader) {
            self.diagnostics.push(
                Diagnostic::new(Severity::Error, message).with_object(loader),
            );
            self.set_loader_state(loader, None, STATUS_ERROR, 0.0, false);
        }
    }
}

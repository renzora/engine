//! The components a template names with `template="..."`: where each one's
//! file is, and whether all of them have loaded, so a build never starts with
//! half of them missing.

use bevy::prelude::*;

use crate::markup::parse::{HtmlTemplate, XNode};

/// Persistent cache of every `template="..."` handle the loader has seen.
///
/// Without this resource, strong handles produced inside `template_deps_ready`
/// would drop at the end of the function call. Bevy's asset GC then unloads
/// the template, the next frame's call re-triggers the load, drops it again,
/// and we ping-pong forever, never reaching the "loaded" state. Stashing the
/// handle here keeps the asset alive while the template that needs it is
/// still being built (and beyond: they act as a hot-reload cache).
#[derive(Resource, Default)]
pub struct TemplateHandles {
    handles: bevy::platform::collections::HashMap<String, Handle<HtmlTemplate>>,
}

impl TemplateHandles {
    /// Stash a strong handle so its asset stays loaded for the lifetime of the
    /// editor. Sub-templates land here automatically via `template_deps_ready`,
    /// but a *root* template (the one a `HtmlTemplatePath` points at) otherwise
    /// has no long-lived owner once `PendingTemplate` is dropped post-build:
    /// the asset would be GC'd and `AssetEvent::Modified` would never fire for
    /// it, so hot-reload on save couldn't see the change. Idempotent.
    pub fn keep(&mut self, path: String, handle: Handle<HtmlTemplate>) {
        self.handles.entry(path).or_insert(handle);
    }
}

/// Walk a template's AST (and recursively, every template it references via
/// `template="path"`) to confirm all dependent assets are loaded. Used by
/// `finalize_pending_templates` before kicking off a build so the loader never
/// has to bail half-way through with "template not loaded yet."
pub fn template_deps_ready(
    template: &HtmlTemplate,
    base: Option<&str>,
    server: &AssetServer,
    templates: &Assets<HtmlTemplate>,
    keeper: &mut TemplateHandles,
) -> bool {
    /// `base` is the folder of the template `nodes` belong to.
    fn walk(
        nodes: &[XNode],
        base: Option<&str>,
        server: &AssetServer,
        templates: &Assets<HtmlTemplate>,
        keeper: &mut TemplateHandles,
        seen: &mut bevy::platform::collections::HashSet<String>,
    ) -> bool {
        for node in nodes {
            if let Some(written) = &node.template {
                let path = &component_path(base, written);
                // Cache the handle so the asset doesn't get dropped between
                // our load and the next frame's check. Idempotent: subsequent
                // visits reuse the same handle.
                let handle = keeper
                    .handles
                    .entry(path.clone())
                    .or_insert_with(|| server.load(path))
                    .clone();
                if !seen.insert(path.clone()) {
                    continue;
                }
                // A file that will never load must not hold the build back
                // for ever: that left the whole UI waiting with nothing said.
                // It is reported, and the element using it stays an empty box.
                if let bevy::asset::LoadState::Failed(err) = server.load_state(handle.id()) {
                    report_failed_component(path, &err.to_string());
                    continue;
                }
                let Some(sub) = templates.get(&handle) else {
                    return false;
                };
                let sub_dir = path.rsplit_once('/').map(|(dir, _)| dir.to_string());
                if !walk(&sub.root, sub_dir.as_deref(), server, templates, keeper, seen) {
                    return false;
                }
            }
            // A component's slot content is still the caller's markup, so its
            // paths count from the caller's folder.
            if !walk(&node.children, base, server, templates, keeper, seen) {
                return false;
            }
        }
        true
    }
    let mut seen = bevy::platform::collections::HashSet::default();
    walk(&template.root, base, server, templates, keeper, &mut seen)
}

/// The folder a template was loaded from, as an asset path (`ui/menus`), for
/// the `./` and `../` component paths in it. `None` for markup that has no file
/// (a scene element), whose relative paths count from the project.
pub(crate) fn template_dir(server: &AssetServer, handle: &Handle<HtmlTemplate>) -> Option<String> {
    if handle == &Handle::default() {
        return None;
    }
    let path = server.get_path(handle.id())?;
    let parent = path.path().parent()?;
    Some(parent.to_string_lossy().replace('\\', "/"))
}

/// A `template="..."` path as the asset server wants it. One starting `./` or
/// `../` counts from `base`, the folder of the template that uses it, so a set
/// of components can refer to each other wherever the set is kept. Anything
/// else is already a project path.
pub fn component_path(base: Option<&str>, path: &str) -> String {
    let path = path.trim();
    if !(path.starts_with("./") || path.starts_with("../")) {
        return path.to_string();
    }
    let mut parts: Vec<&str> = base.unwrap_or("").split('/').filter(|p| !p.is_empty()).collect();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            // Above the project root there is nothing to climb to.
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Tell the author a `template="..."` file could not be loaded, and why.
pub(super) fn report_failed_component(path: &str, why: &str) {
    crate::markup::report::warn_once(format!(
        "The UI component `{path}` could not be loaded, so the element using it is empty: {why}"
    ));
}

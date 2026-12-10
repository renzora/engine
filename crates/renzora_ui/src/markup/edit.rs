//! Editing a UI element's markup from the editor's tools: the Inspector, the
//! viewport toolbar, a drag in the canvas.
//!
//! A scene UI element keeps its markup on itself ([`UiMarkup`]); an edit goes
//! there, and the element rebuilds from it. That is the only kind of UI the
//! editor edits.
//!
//! The one other kind is a node built by a template that stays live (one
//! using a container the scene cannot hold yet, see `markup::template`).
//! Its `.html` file is its record, and the editor does not edit files behind
//! the user's back: an edit here used to find the attribute's bytes in the
//! file and rewrite them, which tied every tool to a second way of saving and
//! could leave a hand-written file mangled. Such a node is edited in its file;
//! a tool that tries to edit one is told so, once per template, rather than
//! appearing to work and losing the change at the next reload.

use std::collections::HashSet;

use bevy::prelude::*;

use crate::game_ui::components::UiMarkup;
use crate::markup::provenance::MarkupSource;

/// An attribute as the entity's markup has it written, `hover:` prefix and
/// all, for an Inspector field that shows the value the way it is edited.
/// `None` when it is not written or the entity is not a scene element.
pub fn read_attr_from_markup(world: &World, entity: Entity, attr: &str) -> Option<String> {
    world.get::<UiMarkup>(entity)?.get(attr).map(str::to_string)
}

/// Set an attribute on a scene element's markup. `attr_ident` is the key as
/// written (`"font_size"`, `"hover:background"`), `new_value` the unquoted
/// value. An unchanged value is left alone, so it does not rebuild the
/// element.
pub fn write_attr_to_markup(world: &mut World, entity: Entity, attr_ident: &str, new_value: &str) {
    if let Some(mut markup) = world.get_mut::<UiMarkup>(entity) {
        if markup.get(attr_ident) != Some(new_value) {
            markup.set(attr_ident, new_value);
        }
        return;
    }
    refuse_live_template_edit(world, entity);
}

/// Remove an attribute from a scene element's markup. A no-op when it was
/// never written, so a caller can remove unconditionally.
pub fn remove_attr_from_markup(world: &mut World, entity: Entity, attr_ident: &str) {
    if let Some(mut markup) = world.get_mut::<UiMarkup>(entity) {
        if markup.get(attr_ident).is_some() {
            markup.remove(attr_ident);
        }
        return;
    }
    refuse_live_template_edit(world, entity);
}

/// Replace a scene element's text content.
pub fn write_content_to_markup(world: &mut World, entity: Entity, new_text: &str) {
    if let Some(mut markup) = world.get_mut::<UiMarkup>(entity) {
        if markup.text != new_text {
            markup.text = new_text.to_string();
        }
        return;
    }
    refuse_live_template_edit(world, entity);
}

/// Whether `entity` was built by a live template, and so is edited in its
/// `.html` file rather than here.
pub fn is_live_template_node(world: &World, entity: Entity) -> bool {
    world.get::<UiMarkup>(entity).is_none() && world.get::<MarkupSource>(entity).is_some()
}

/// Templates whose "edit the file" notice has been shown this session.
#[derive(Resource, Default)]
struct LiveTemplateNoticed(HashSet<AssetId<crate::markup::parse::HtmlTemplate>>);

/// When `entity` belongs to a live template, tell the user (once per
/// template) that it is edited in its file, and return `true` so the caller
/// stops. `false` for anything else, which the caller handles as usual.
pub fn refuse_live_template_edit(world: &mut World, entity: Entity) -> bool {
    if !is_live_template_node(world, entity) {
        return false;
    }
    let Some(handle) = world.get::<MarkupSource>(entity).map(|s| s.template_handle.clone()) else {
        return false;
    };
    let first = world.get_resource_or_insert_with(LiveTemplateNoticed::default).0.insert(handle.id());
    if first {
        let path = world
            .resource::<AssetServer>()
            .get_path(&handle)
            .map(|p| p.to_string())
            .unwrap_or_else(|| "its template".into());
        renzora_log_api::console_warn(
            "UI",
            format!(
                "`{path}` is a live template (it uses a container UI elements do not hold yet), so its UI is edited in the file; this change is not saved"
            ),
        );
    }
    true
}

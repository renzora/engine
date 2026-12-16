//! Markup runtime: author UI as hot-reloadable `.html` compiled into a `bevy_ui`
//! entity tree. Ember is the single UI crate.
//!
//! [`parse`] reads `.html` into a typed tree; [`loader`] then walks it and spawns
//! one entity per node with standard bevy_ui components attached directly.

use bevy::prelude::*;

pub mod animate;
pub mod binding;
pub mod camera_view;
pub mod colour_filter;
/// The ember widget library as markup elements: `<dropdown>`, `<card>`, `<tabs>`.
pub mod elements;
pub mod cursor;
pub mod decor;
pub mod dnd;
pub mod drag;
pub mod foreach;
pub mod gamepad_nav;
pub mod image_attrs;
pub mod input_field;
pub mod interactions;
pub mod loader;
pub mod lua_bridge;
pub mod motion;
/// Reading `.html` markup into a typed tree.
pub mod parse;
pub mod provenance;
pub mod report;
pub mod scene_node;
pub mod shape;
pub mod template;
pub mod text_fx;
pub mod tokens;
pub mod transitions;
pub mod typography;
pub mod vector;
pub mod widgets;
pub mod edit;

pub use provenance::MarkupSource;
pub use template::{HtmlTemplatePath, TemplateReloadRequests};

/// Starter contents for a new `.html` UI template.
///
/// Owned by the crate that parses the format, so the three places that create
/// one — the Assets panel's New menu, the hierarchy's Attach menu, and the UI
/// Template slot's "+" — write the same file.
///
/// `boilerplate` off still writes the `<template>` root: markup without it does
/// not parse, so "minimal" is a skeleton rather than an empty file. On, it is a
/// laid-out panel with a heading and a button, because an empty `<node>` renders
/// as nothing at all and a canvas that shows nothing is indistinguishable from
/// one that is broken.
pub fn starter_template(boilerplate: bool) -> String {
    if !boilerplate {
        return "<template>\n    <node></node>\n</template>\n".to_string();
    }
    concat!(
        "<template>\n",
        "    <node\n",
        "        width=\"100%\"\n",
        "        height=\"100%\"\n",
        "        display=\"flex\"\n",
        "        flex_direction=\"column\"\n",
        "        align_items=\"center\"\n",
        "        justify_content=\"center\"\n",
        "        row_gap=\"12px\"\n",
        "    >\n",
        "        <text font_size=\"28\" font_color=\"#FFFFFF\">Your UI</text>\n",
        "\n",
        "        <button\n",
        "            padding=\"10px 22px\"\n",
        "            border_radius=\"6px\"\n",
        "            background=\"#5B9CF5\"\n",
        "            hover:background=\"#7BB0FF\"\n",
        "        >\n",
        "            <text font_size=\"14\" font_color=\"#FFFFFF\">Play</text>\n",
        "        </button>\n",
        "    </node>\n",
        "</template>\n",
    )
    .to_string()
}

/// The markup runtime plugin. Runtime scope, so it runs in both the editor
/// viewport and shipped games, anywhere markup UI is used. The lean export
/// strips this whole module (parser included) via the `game_ui` feature; the
/// foundational `cursor_icon`/`icons` systems it once installed now live in
/// `EmberPlugin` so they run with or without markup.
#[derive(Default)]
pub struct MarkupPlugin;

impl Plugin for MarkupPlugin {
    fn build(&self, app: &mut App) {
        // Registers `HtmlTemplate` as an asset and its `.html` loader.
        app.add_plugins(parse::LoaderPlugin);

        app.init_resource::<renzora_scripting_api::ScriptUiInbox>()
            .add_observer(lua_bridge::handle_ui_spawn)
            .add_observer(lua_bridge::handle_ui_despawn)
            .add_observer(lua_bridge::handle_ui_hide)
            .add_observer(lua_bridge::handle_ui_show)
            .add_observer(lua_bridge::handle_ui_toggle)
            .add_observer(lua_bridge::handle_ui_set_text)
            .add_observer(lua_bridge::warn_retired_names)
            .add_observer(lua_bridge::handle_quit);

        template::plugin(app);
        interactions::plugin(app);
        cursor::plugin(app);
        drag::plugin(app);
        dnd::plugin(app);
        binding::plugin(app);
        foreach::plugin(app);
        gamepad_nav::plugin(app);
        input_field::plugin(app);
        widgets::plugin(app);
        elements::plugin(app);
        transitions::plugin(app);
        vector::plugin(app);
        shape::plugin(app);
        scene_node::plugin(app);
        camera_view::plugin(app);
        tokens::plugin(app);
        // `cursor_icon` + `icons` are now installed by `EmberPlugin` (they're
        // foundational to all widgets, not just markup) — see ember/src/lib.rs.
    }
}

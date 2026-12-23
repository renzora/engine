//! The **Plugins** tab: how plugins reach the shipped game, and which of them go.

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_ui::font::{ui_font, EmberFonts};
use renzora_ui::interaction::{BLOCK, PASS_THROUGH};
use renzora_ui::reactive::tracked::{bind_2way, bind_display};
use renzora_ui::theme::*;
use renzora_ui::widgets::toggle_switch;

use crate::overlay::{ExportOverlayState, PackagingMode, PluginLinkMode};
use crate::templates::Platform;

use super::settings::{finish_tab, tab_panel};
use super::widgets::{card_row, choice_card, group, setting_row, switch_control, txt};
use super::{Choice, AMBER};

pub(super) fn build_plugins_tab(commands: &mut Commands, fonts: &EmberFonts, p: Platform, host: bool, tab_max: f32) -> Entity {
    let panel = tab_panel(commands);
    let mut secs = Vec::new();
    let web = matches!(p, Platform::WebWasm32);

    // How the plugins get there: files beside the binary, or compiled into it.
    // Offered wherever a lean build is possible, since that is the only mode
    // that compiles anything to link into.
    if host {
        let lbody = commands.spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(8.0), ..default() }).id();
        if web {
            // No radio, because there is no choice to offer. A browser has no
            // `dlopen`, so a `plugins/` folder beside the bundle is never read —
            // the export links them in regardless, and showing a two-way control
            // whose first option silently does nothing would be worse than
            // showing none. (`renzora_native_plugin`'s wasm shim is the other
            // end of the same fact: a wasm build gets its plugins linked in or
            // not at all.)
            let note = txt(commands, fonts, &renzora_lang_api::t("export.plugin_link.web_forced"), 11.0, text_muted());
            commands.entity(lbody).add_child(note);
            // …and linking in still needs the mode that compiles. On the web that
            // means the template mode ships no plugins at all, which is worth
            // saying where the plugin list is rather than only in the log.
            let warn = txt(commands, fonts, &renzora_lang_api::t("export.plugin_link.web_needs_lean"), 11.0, AMBER);
            bind_display(commands, warn, |w| {
                w.get_resource::<ExportOverlayState>()
                    .is_some_and(|s| s.packaging_mode != PackagingMode::LeanSingleBinary)
            });
            commands.entity(lbody).add_child(warn);
        } else {
            let files = choice_card(
                commands,
                fonts,
                &renzora_lang_api::t("export.plugin_link.files"),
                None,
                &renzora_lang_api::t("export.plugin_link.desc.files"),
                Choice::Link(PluginLinkMode::ShipFiles),
            );
            let linked = choice_card(
                commands,
                fonts,
                &renzora_lang_api::t("export.plugin_link.linked"),
                None,
                &renzora_lang_api::t("export.plugin_link.desc.linked"),
                Choice::Link(PluginLinkMode::LinkIn),
            );
            let cards = card_row(commands, &[files, linked]);
            commands.entity(lbody).add_child(cards);
            // Linking in needs something to compile into, and only the lean mode
            // compiles. Rather than disable the radio from the other tab (where
            // the reason would be invisible), say so — and only when it applies.
            let warn = txt(commands, fonts, &renzora_lang_api::t("export.plugin_link.needs_lean"), 11.0, AMBER);
            bind_display(commands, warn, |w| {
                w.get_resource::<ExportOverlayState>().is_some_and(|s| {
                    s.plugin_link_mode == PluginLinkMode::LinkIn
                        && s.packaging_mode != PackagingMode::LeanSingleBinary
                })
            });
            commands.entity(lbody).add_child(warn);
            // Lean shows "linked" whatever was picked; say why here, where the
            // choice is, rather than leave a radio that seems to ignore a click.
            let lean = txt(commands, fonts, &renzora_lang_api::t("export.plugin_link.lean_forced"), 11.0, text_muted());
            bind_display(commands, lean, |w| {
                w.get_resource::<ExportOverlayState>()
                    .is_some_and(|s| s.packaging_mode == PackagingMode::LeanSingleBinary)
            });
            commands.entity(lbody).add_child(lean);
        }
        secs.push(group(commands, fonts, &renzora_lang_api::t("export.section.plugin_link"), &[lbody]));
    }

    let body = commands.spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(8.0), ..default() }).id();

    // What is about to be shipped, and whether it is the newest of itself.
    //
    // This is the last screen before a build, which makes it the last chance to
    // notice: a plugin's directory is copied or compiled in exactly as it sits
    // on disk, so shipping a stale one bakes it into an artefact that goes out
    // to players. Nothing is blocked, because it is a legitimate thing to do and
    // the export is not the place to argue; it is only said out loud, rather
    // than discovered afterwards.
    let stale_note = txt(
        commands,
        fonts,
        &renzora_lang_api::t("export.plugins.updates_available"),
        11.0,
        AMBER,
    );
    bind_display(commands, stale_note, |w| {
        w.get_resource::<renzora_platform_api::PluginUpdates>().is_some_and(|u| !u.is_empty())
    });
    commands.entity(body).add_child(stale_note);
    // A wrapping grid of thumbnail cards, matching Settings → Plugins. This was
    // a zebra-striped list of checkboxes: seventy identical rows in which the
    // only way to tell one plugin from another was to read it. The artwork does
    // that work, and the two panels now answer "which plugins?" the same way.
    let list = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            // Percent, so it adds up with the cards' percentage basis below to
            // exactly four per row at every width. Same grid as Settings →
            // Plugins, same arithmetic.
            column_gap: Val::Percent(1.0),
            row_gap: Val::Px(8.0),
            ..default()
        })
        .id();
    commands.entity(body).add_child(list);

    // Said only when it applies, like the Plugin Linking warning above it. The
    // native plugins in this list are real choices in a host copy-based export
    // and silently ignored in any other, so the list would otherwise be quietly
    // lying in exactly the configurations where it matters most.
    let native_note = txt(
        commands,
        fonts,
        &renzora_lang_api::t("export.plugins.native_host_only"),
        11.0,
        AMBER,
    );
    bind_display(commands, native_note, |w| {
        w.get_resource::<ExportOverlayState>().is_some_and(|s| {
            !matches!(
                s.packaging_mode,
                PackagingMode::SeparateFiles | PackagingMode::SingleBinary
            ) || Platform::current() != Some(s.platform)
        })
    });
    commands.entity(body).add_child(native_note);

    // The same idea one step further: some plugins cannot be built for this
    // platform at all, and the grid below would otherwise let you tick one and
    // find out minutes into the compile. Named individually rather than left to
    // a general warning, because "audio is not coming" is the sentence someone
    // needs — a web game with no sound is a surprise worth having before the
    // build, not after it.
    //
    // Resolved once here rather than in a binding: it depends only on the
    // selected platform, and the tab is rebuilt when that changes.
    let blocked_note = txt(commands, fonts, "", 11.0, AMBER);
    commands.entity(body).add_child(blocked_note);
    commands.queue(move |world: &mut World| {
        let project = world.get_resource::<renzora_project_api::CurrentProject>().map(|p| p.path.clone());
        let blocked = crate::docker::rust_triple(p)
            .map(|triple| {
                let roots = crate::build::plugin_source_roots(project.as_deref());
                crate::build::unsupported_plugins_for(&roots, triple)
            })
            .unwrap_or_default();
        if blocked.is_empty() {
            world.entity_mut(blocked_note).despawn();
        } else if let Some(mut text) = world.get_mut::<Text>(blocked_note) {
            text.0 = format!("{} {}", renzora_lang_api::t("export.plugins.unsupported_target"), blocked.join(", "));
        }
    });

    // Ticked plugins that are installed for this user rather than kept in the
    // project. They ship fine from here; it is the next person to clone the
    // project who gets a game that is missing them, with nothing to say why.
    let not_in_project = |w: &renzora_ui::reactive::Rx| -> Vec<String> {
        let (Some(state), Some(project)) = (
            w.get_resource::<ExportOverlayState>(),
            w.get_resource::<renzora_project_api::CurrentProject>(),
        ) else {
            return Vec::new();
        };
        let own = renzora_platform_api::project_plugins_dir(&project.path);
        state
            .available_plugins
            .iter()
            .filter(|p| state.selected_plugins.contains(&p.id) && !own.join(&p.id).is_dir())
            .map(|p| p.id.clone())
            .collect()
    };
    let personal_note = txt(commands, fonts, "", 11.0, AMBER);
    bind_display(commands, personal_note, move |w| !not_in_project(w).is_empty());
    renzora_ui::reactive::tracked::bind_text(commands, personal_note, move |w| {
        renzora_lang_api::t_args("export.plugins.not_in_project", &[("names", &not_in_project(w).join(", "))])
    });
    commands.entity(body).add_child(personal_note);

    // Filled by a command that can read the world (the plugin list is stable
    // after the scan).
    commands.queue(move |world: &mut World| {
        // The stale flag travels with the card rather than being bound
        // reactively: this list is built once from a scan that has already
        // finished, and a per-card binding would be a subscription per plugin
        // for an answer that cannot change while the dialog is open.
        let stale: std::collections::HashSet<String> = world
            .get_resource::<renzora_platform_api::PluginUpdates>()
            .map(|u| u.entries.iter().map(|e| e.id.clone()).collect())
            .unwrap_or_default();
        let plugins: Vec<(String, String, bool)> = world
            .get_resource::<ExportOverlayState>()
            .map(|s| {
                s.available_plugins
                    .iter()
                    .map(|p| (p.id.clone(), format!("{:?}", p.scope), stale.contains(&p.id)))
                    .collect()
            })
            .unwrap_or_default();
        let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else { return };
        let mut queue = CommandQueue::default();
        {
            let mut c = Commands::new(&mut queue, world);
            if plugins.is_empty() {
                let note = c.spawn((Text::new(renzora_lang_api::t("export.plugins.none")), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_muted())))).id();
                c.entity(list).add_child(note);
            }
            for (id, scope, stale) in plugins.into_iter() {
                let card = c
                    .spawn((
                        Node {
                            // Four columns, expressed as a percentage basis
                            // rather than a pixel one: 24% × 4 = 96%, plus the
                            // three 1% gaps the row sets, plus 1% of slack for
                            // rounding. Four wrap onto a row and a fifth cannot,
                            // whatever the dialog is resized to. A pixel basis
                            // would give four columns at exactly one width.
                            //
                            // No `flex_grow`: it shares leftover space per
                            // *line*, so the last line — often one card — took
                            // the whole width and the grid ended in one card
                            // four times the size of the rest.
                            flex_basis: Val::Percent(24.0),
                            flex_grow: 0.0,
                            min_width: Val::Px(0.0),
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(6.0),
                            padding: UiRect::all(Val::Px(9.0)),
                            border_radius: BorderRadius::all(Val::Px(6.0)),
                            // The card is the clipping boundary for a long plugin
                            // name. Without it `chromatic_aberration` ran out
                            // past the card's edge and over its neighbour.
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(rgb(card_bg())),
                    ))
                    .id();

                let thumb = renzora_ui::widgets::file_image_tile(
                    &mut c,
                    &fonts,
                    renzora_platform_api::plugin_thumbnail_path(&id).unwrap_or_default(),
                    "puzzle-piece",
                    text_muted(),
                    10.0,
                );
                // The same amber disc the store card and the Settings grid draw,
                // in the same corner. Three panels showing the same plugin have
                // to mark it the same way or the mark has to be learned three
                // times.
                if stale {
                    let badge = c
                        .spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                top: Val::Px(5.0),
                                right: Val::Px(5.0),
                                width: Val::Px(17.0),
                                height: Val::Px(17.0),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(9.0)),
                                ..default()
                            },
                            BackgroundColor(rgb(renzora_platform_api::PLUGIN_UPDATE_AMBER)),
                            BorderColor::all(Color::srgba(0.06, 0.06, 0.08, 0.75)),
                            PASS_THROUGH,
                            renzora_ui::widgets::HoverTooltip::new(
                                renzora_lang_api::t("export.plugins.update_tooltip"),
                            ),
                        ))
                        .id();
                    let bic = renzora_ui::font::icon_text(
                        &mut c,
                        &fonts.phosphor,
                        "arrow-up",
                        (26, 22, 10),
                        10.0,
                    );
                    c.entity(bic).insert(PASS_THROUGH);
                    c.entity(badge).add_child(bic);
                    c.entity(thumb).add_child(badge);
                }

                // The name gets the card's full width on its own line. It used to
                // share a row with the switch, which left a narrow column for a
                // name like `chromatic_aberration` and pushed it off the card.
                // `width: 100%` matters as much as `no_wrap` here: a no-wrap text
                // node sizes itself to its content, so clipping it needs a width
                // to clip against.
                let name = c
                    .spawn((
                        Text::new(id.clone()),
                        ui_font(&fonts.ui, 11.5),
                        TextColor(rgb(text_primary())),
                        bevy::text::TextLayout::no_wrap(),
                        Node {
                            width: Val::Percent(100.0),
                            min_width: Val::Px(0.0),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                    ))
                    .id();

                // Footer: scope on the left, the switch pinned right. The switch
                // is a fixed 28px, so putting it at the end of a row the name no
                // longer competes for keeps every card's control in the same
                // place — a column of switches you can run your eye down.
                let foot = c
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    })
                    .id();
                let scope_t = c
                    .spawn((
                        Text::new(scope),
                        ui_font(&fonts.ui, 9.0),
                        TextColor(rgb(text_muted())),
                        bevy::text::TextLayout::no_wrap(),
                        Node { flex_grow: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() },
                    ))
                    .id();

                // A switch, not a checkbox: this is "ship it / don't", which is
                // an on-off state rather than an item ticked off a list, and it
                // matches the switch the Settings panel uses for the same
                // decision about the same plugins.
                let sw = toggle_switch(&mut c, true);
                // UI nodes pass the pointer through by default, so a switch that
                // does not block hands its press to everything behind it.
                c.entity(sw).insert(BLOCK);
                let id2 = id.clone();
                bind_2way(&mut c, sw, move |w| w.get_resource::<ExportOverlayState>().is_some_and(|s| s.selected_plugins.contains(&id2)), {
                    let id3 = id.clone();
                    move |w, v: &bool| {
                        if let Some(mut s) = w.get_resource_mut::<ExportOverlayState>() {
                            if *v { s.selected_plugins.insert(id3.clone()); } else { s.selected_plugins.remove(&id3); }
                        }
                    }
                });
                c.entity(foot).add_children(&[scope_t, sw]);

                c.entity(card).add_children(&[thumb, name, foot]);
                c.entity(list).add_child(card);
            }
        }
        queue.apply(world);
    });
    secs.push(group(commands, fonts, &renzora_lang_api::t("export.section.plugins"), &[body]));

    // Switches the plugins themselves declared (`PluginExportOption`), one
    // group per plugin, shown while that plugin is ticked. The engine draws
    // them and keeps their values; what they mean is the plugin's business,
    // which is why their text is the plugin's own rather than a translation.
    for export in renzora_project_api::plugin_exports() {
        if export.options.is_empty() {
            continue;
        }
        let plugin = export.plugin.clone();
        let mut rows = Vec::new();
        for option in &export.options {
            let key = renzora_project_api::plugin_option_key(&plugin, &option.id);
            let default = option.default;
            let sw = switch_control(commands, default);
            let get_key = key.clone();
            bind_2way(
                commands,
                sw,
                move |w| {
                    w.get_resource::<ExportOverlayState>()
                        .and_then(|s| s.plugin_options.get(&get_key).copied())
                        .unwrap_or(default)
                },
                move |w, v: &bool| {
                    if let Some(mut s) = w.get_resource_mut::<ExportOverlayState>() {
                        s.plugin_options.insert(key.clone(), *v);
                    }
                },
            );
            rows.push(setting_row(commands, fonts, &option.label, Some(&option.help), sw));
        }
        // Titled with the plugin's id, as its card is.
        let sec = group(commands, fonts, &plugin, &rows);
        // Matched on the id or its `lib`-less name, the way the stage call is.
        bind_display(commands, sec, move |w| {
            w.get_resource::<ExportOverlayState>().is_some_and(|s| {
                s.selected_plugins.iter().any(|id| id == &plugin || id.strip_prefix("lib") == Some(plugin.as_str()))
            })
        });
        secs.push(sec);
    }
    finish_tab(commands, panel, &secs, tab_max);
    panel
}

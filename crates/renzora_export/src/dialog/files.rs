//! The **Files** tab: every file in the project as a folder tree, ticked.
//!
//! The archive holds exactly what is ticked, and everything starts ticked. The
//! automatic crawl used to pick the starting ticks, and it cannot be complete: it
//! follows quoted asset paths and guesses at one a script fills in as it runs,
//! but a path built with no fixed folder in it is out of its reach. A file it
//! misses is a game that runs and logs `Path not found`, where a file too many
//! only costs space, so the crawl is now a button ("Only detected") for whoever
//! wants the smaller game.
//!
//! Rust source is not listed; see `lifecycle::is_game_content`.

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_ui::font::EmberFonts;
use renzora_ui::interaction::BLOCK;
use renzora_ui::reactive::tracked::{bind_2way, bind_text, bind_with};
use renzora_ui::theme::*;
use renzora_ui::widgets::{tree_node_with, CheckboxPartial};

use crate::overlay::ExportOverlayState;

use super::settings::{finish_tab, tab_panel};
use super::widgets::{group, hairline, pill_button, txt};
use super::{FilesAction, FilesBulk};

/// A checkbox sized for a tree row.
///
/// A checkbox rather than the toggle switch the Features tab uses: a file tree
/// is dense and long, and a row of switches reads as a control panel where what
/// is wanted is a list of ticks. `BLOCK` so a click lands on the
/// box instead of falling through to the tree row and folding the folder.
fn file_check(commands: &mut Commands) -> Entity {
    let cb = renzora_ui::widgets::checkbox(commands, false);
    commands.entity(cb).insert(BLOCK);
    cb
}

/// One level of the file tree: the folders at `prefix`, then the files.
///
/// Recursive over path segments rather than over the filesystem — the input is
/// already the flat, sorted list of keys the scan collected, so this never
/// touches the disk. Folders come first at each level and both halves stay in
/// the sorted order they arrived in, which is what makes the tree stable between
/// openings.
///
/// A folder's tick is not stored anywhere: it reads as on when every file under
/// it is on, and toggling it writes that answer down to each of them. A folder
/// that ships only some of its files shows a dash. It used to show plain off,
/// and a project whose every folder shipped in part looked like an export that
/// had picked nothing.
fn file_tree_rows(
    commands: &mut Commands,
    fonts: &EmberFonts,
    files: &[String],
    prefix: &str,
    depth: usize,
) -> Vec<Entity> {
    let mut folders: Vec<String> = Vec::new();
    let mut leaves: Vec<&String> = Vec::new();
    for key in files {
        let Some(rest) = key.strip_prefix(prefix) else { continue };
        match rest.split_once('/') {
            Some((dir, _)) => {
                if !folders.iter().any(|f| f == dir) {
                    folders.push(dir.to_string());
                }
            }
            None => leaves.push(key),
        }
    }

    let mut out = Vec::new();
    for dir in folders {
        let sub_prefix = format!("{prefix}{dir}/");
        let children = file_tree_rows(commands, fonts, files, &sub_prefix, depth + 1);
        // The keys this folder governs, captured for its own tick.
        let owned: Vec<String> = files
            .iter()
            .filter(|k| k.starts_with(&sub_prefix))
            .cloned()
            .collect();
        let cb = file_check(commands);
        let get_keys = owned.clone();
        let set_keys = owned;
        bind_2way(
            commands,
            cb,
            move |w| {
                w.get_resource::<ExportOverlayState>()
                    .and_then(|s| s.included_files.as_ref().map(|inc| {
                        !get_keys.is_empty() && get_keys.iter().all(|k| inc.contains(k))
                    }))
                    .unwrap_or(false)
            },
            move |w, v: &bool| {
                if let Some(mut s) = w.get_resource_mut::<ExportOverlayState>() {
                    if let Some(inc) = s.included_files.as_mut() {
                        for k in &set_keys {
                            if *v {
                                inc.insert(k.clone());
                            } else {
                                inc.remove(k);
                            }
                        }
                    }
                }
            },
        );
        let partial_keys = get_keys_for_count(files, &sub_prefix);
        bind_with(
            commands,
            cb,
            move |w| {
                let on = w
                    .get_resource::<ExportOverlayState>()
                    .and_then(|s| s.included_files.as_ref().map(|inc| partial_keys.iter().filter(|k| inc.contains(*k)).count()))
                    .unwrap_or(0);
                on > 0 && on < partial_keys.len()
            },
            |w, entity, partial: &bool| {
                if let Ok(mut e) = w.get_entity_mut(entity) {
                    e.insert(CheckboxPartial(*partial));
                }
            },
        );
        // "n / m" beside each folder, so the dash says how much of it ships.
        let count = txt(commands, fonts, "", 11.0, text_muted());
        let count_keys = get_keys_for_count(files, &sub_prefix);
        bind_text(commands, count, move |w| {
            let Some(s) = w.get_resource::<ExportOverlayState>() else { return String::new() };
            match &s.included_files {
                Some(inc) => format!("{} / {}", count_keys.iter().filter(|k| inc.contains(*k)).count(), count_keys.len()),
                None => count_keys.len().to_string(),
            }
        });
        out.push(tree_node_with(commands, fonts, &dir, depth, children, false, vec![count, cb], None));
    }
    for key in leaves {
        let name = key.rsplit_once('/').map_or(key.as_str(), |(_, n)| n).to_string();
        let cb = file_check(commands);
        let get_key = key.clone();
        let set_key = key.clone();
        bind_2way(
            commands,
            cb,
            move |w| {
                w.get_resource::<ExportOverlayState>()
                    .and_then(|s| s.included_files.as_ref().map(|inc| inc.contains(&get_key)))
                    .unwrap_or(false)
            },
            move |w, v: &bool| {
                if let Some(mut s) = w.get_resource_mut::<ExportOverlayState>() {
                    if let Some(inc) = s.included_files.as_mut() {
                        if *v {
                            inc.insert(set_key.clone());
                        } else {
                            inc.remove(&set_key);
                        }
                    }
                }
            },
        );
        // The same icon table the asset browser draws from, so a `.bsn` here is
        // the same film slate it is over there.
        let p = std::path::Path::new(key.as_str());
        let icon = renzora_ui::file_kind::icon_for(p, false);
        let colour = renzora_ui::file_kind::color_for(p);
        out.push(tree_node_with(
            commands,
            fonts,
            &name,
            depth,
            Vec::new(),
            false,
            vec![cb],
            Some((icon, colour)),
        ));
    }
    out
}

fn get_keys_for_count(files: &[String], prefix: &str) -> Vec<String> {
    files.iter().filter(|k| k.starts_with(prefix)).cloned().collect()
}

/// The tree is built once, when the modal spawns, from the file list the project
/// scan already collected. The ticks are reactive, so the bulk buttons only have
/// to change the selection.
pub(super) fn build_files_tab(commands: &mut Commands, fonts: &EmberFonts, tab_max: f32) -> Entity {
    let panel = tab_panel(commands);
    let body = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), ..default() })
        .id();

    // The headline: how many files ship. It was a muted line under the bulk
    // buttons; it is the one number this tab exists to decide.
    let card = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(rgb(card_bg())),
            BorderColor::all(hairline()),
        ))
        .id();
    let text = commands
        .spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(3.0), ..default() })
        .id();
    let headline = txt(commands, fonts, "", 13.5, text_primary());
    let note = txt(commands, fonts, &renzora_lang_api::t("export.files.about"), 11.0, text_muted());
    commands.entity(text).add_children(&[headline, note]);
    commands.entity(card).add_child(text);
    commands.entity(body).add_child(card);

    // Bulk actions. "Select all" is also the way back from a mistake.
    let actions = commands.spawn(Node { flex_direction: FlexDirection::Row, flex_shrink: 0.0, column_gap: Val::Px(6.0), ..default() }).id();
    let all = pill_button(commands, fonts, "check-square", &renzora_lang_api::t("export.files.all"));
    commands.entity(all).insert(FilesBulk(FilesAction::All));
    let none = pill_button(commands, fonts, "square", &renzora_lang_api::t("export.files.none"));
    commands.entity(none).insert(FilesBulk(FilesAction::None));
    let detected = pill_button(commands, fonts, "magnifying-glass", &renzora_lang_api::t("export.files.detected"));
    commands.entity(detected).insert(FilesBulk(FilesAction::Detected));
    commands.entity(actions).add_children(&[all, none, detected]);
    commands.entity(card).add_child(actions);

    bind_text(commands, headline, |w| {
        let Some(s) = w.get_resource::<ExportOverlayState>() else {
            return String::new();
        };
        match &s.included_files {
            None => renzora_lang_api::t("export.files.auto"),
            Some(set) => renzora_lang_api::t("export.files.will_ship")
                .replace("{n}", &set.len().to_string())
                .replace("{total}", &s.project_files.len().to_string()),
        }
    });

    // The tree, added straight into the section body. `finish_tab` puts ONE
    // scroll area around the whole panel, exactly as the other four tabs do —
    // an inner scroll area here nested a `tab_max`-tall viewport inside a panel
    // nothing capped, so the tree ran off the bottom of the dialog.
    //
    // Filled by a command that can read the world, the same way the plugin cards
    // are: the file list is settled by the scan that ran a moment ago, but this
    // builder only has `Commands`.
    let tree = commands.spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, ..default() }).id();
    commands.entity(body).add_child(tree);
    commands.queue(move |world: &mut World| {
        let files: Vec<String> = world
            .get_resource::<ExportOverlayState>()
            .map(|s| s.project_files.clone())
            .unwrap_or_default();
        let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else { return };
        let mut queue = CommandQueue::default();
        {
            let mut c = Commands::new(&mut queue, world);
            let rows = file_tree_rows(&mut c, &fonts, &files, "", 0);
            c.entity(tree).add_children(&rows);
        }
        queue.apply(world);
    });

    let sec = group(commands, fonts, &renzora_lang_api::t("export.section.files"), &[body]);
    finish_tab(commands, panel, &[sec], tab_max);
    panel
}

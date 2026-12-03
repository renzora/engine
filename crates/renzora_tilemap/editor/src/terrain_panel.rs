//! The Tilemap panel's **Terrains** section, and terrain editing on the palette.
//!
//! A row of chips lists the active tilemap's terrains; picking one arms the
//! Terrain tool. Under it, the picked terrain's name and mode, and three
//! actions:
//!
//! - **Edit tiles**: palette clicks stop picking a brush and set the terrain
//!   instead. Each atlas cell reads as a 3x3 grid: its middle adds or removes
//!   the tile, and each edge or corner toggles whether the tile joins that
//!   neighbour. The marks are drawn over the palette.
//! - **Assign from block**: give every cell of the selected rectangle the mask
//!   its place in the block implies, which sets up the usual 3x3 layout (outer
//!   corners, edges, fill) in one click.
//! - **Delete** the terrain.
//!
//! Every change is an undo step on the tilemap's `TilemapLayer`.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use bevy::prelude::*;

use renzora_ember::font::{icon_text, ui_font, EmberFonts};
use renzora_ember::reactive::tracked::{bind_2way, keyed_list};
use renzora_ember::reactive::{KeyedSnapshot, Rx};
use renzora_ember::theme::{accent, rgb, tab_active, text_muted, text_primary};
use renzora_ember::widgets::{bind_text_input, dropdown, icon_button, text_input, HoverTooltip, ScrollThumb, ScrollbarBusy};
use renzora_ember::{UiCursor, UiInteraction};
use renzora_project_api::SplashState;
use renzora_tilemap::terrain::{block_mask, DIRECTIONS};
use renzora_tilemap::{TerrainMode, TileTerrain, TilemapLayer, TilesetHandle};
use renzora_viewport_api::{ViewportMode, ViewportSettings};

use crate::panel::{edit_undoable, TilesetImageNode};
use crate::terrain::{ActiveTerrain, TerrainEditing};
use crate::{ActiveTilemap, TilemapBrush, TilemapTool};

/// A terrain chip; holds its index.
#[derive(Component)]
struct TerrainChip(usize);

/// The "+" chip that adds a terrain.
#[derive(Component)]
struct AddTerrainChip;

/// The row of controls for the picked terrain, hidden while none is picked.
#[derive(Component)]
struct TerrainControls;

/// The hint shown while editing.
#[derive(Component)]
struct TerrainEditHint;

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum TerrainAction {
    Edit,
    FromBlock,
    Delete,
}

/// One neighbour-bit mark over the palette.
#[derive(Component)]
struct TerrainMark;

const MODE_LABELS: [&str; 2] = ["Corners and sides", "Sides only"];

/// The colour of terrain marks on the palette, apart from the orange selection
/// and the red collision tint.
const MARK_TINT: Color = Color::srgb(0.3, 0.85, 1.0);

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        (
            chip_clicks,
            add_terrain_click,
            action_clicks,
            sync_controls,
            update_terrain_marks,
            edit_terrain_on_palette,
        )
            .run_if(in_state(SplashState::Editor))
            // Every one of these reads or redraws the section inside the
            // Tilemap panel (its chips, controls, and the marks on its
            // palette), so a hidden panel has nothing for them to do. The two
            // sync systems recompute from state, and the marks keep a content
            // key, so both catch up on the first frame the panel shows again.
            .run_if(renzora_ember::dock::panel_active(crate::panel::PANEL)),
    );
}

/// The active tilemap and the picked terrain, when both exist.
fn picked(world: &World) -> Option<(Entity, usize)> {
    let tilemap = world.get_resource::<ActiveTilemap>()?.0?;
    let active = world.get_resource::<ActiveTerrain>()?;
    let index = active.index.filter(|_| active.tilemap == Some(tilemap))?;
    world.get::<TilemapLayer>(tilemap)?.terrains.get(index)?;
    Some((tilemap, index))
}

/// [`picked`] for a reactive read, which tracks what it looks at.
fn picked_rx(world: &Rx) -> Option<(Entity, usize)> {
    let tilemap = world.get_resource::<ActiveTilemap>()?.0?;
    let active = world.get_resource::<ActiveTerrain>()?;
    let index = active.index.filter(|_| active.tilemap == Some(tilemap))?;
    world.get::<TilemapLayer>(tilemap)?.terrains.get(index)?;
    Some((tilemap, index))
}

fn picked_terrain(world: &Rx) -> Option<TileTerrain> {
    let (tilemap, index) = picked_rx(world)?;
    world.get::<TilemapLayer>(tilemap)?.terrains.get(index).cloned()
}

/// Build the section; `panel::build` places it under the tool row.
pub(crate) fn build_section(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let section = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(4.0),
            ..default()
        })
        .id();

    let chips = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::Center,
            column_gap: Val::Px(4.0),
            row_gap: Val::Px(4.0),
            ..default()
        })
        .id();
    keyed_list(commands, chips, chips_snapshot);

    let controls = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                // Wraps in a narrow panel: on one line the name field pushed
                // the mode and the three buttons off the edge, out of reach.
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                row_gap: Val::Px(4.0),
                display: Display::None,
                ..default()
            },
            TerrainControls,
        ))
        .id();
    let name = text_input(commands, &fonts.ui, "Terrain name", "");
    commands.entity(name).entry::<Node>().and_modify(|mut n| {
        n.min_width = Val::Px(80.0);
        n.flex_grow = 1.0;
    });
    bind_text_input(
        commands,
        name,
        |w| picked_terrain(w).map(|t| t.name).unwrap_or_default(),
        |w, v| {
            let Some((tilemap, index)) = picked(w) else { return };
            let before = w.get::<TilemapLayer>(tilemap).cloned();
            if let Some(mut layer) = w.get_mut::<TilemapLayer>(tilemap) {
                layer.terrains[index].name = v;
            }
            renzora_undo::record_component_scrub(w, tilemap, before, "Rename terrain");
        },
    );
    let mode = dropdown(commands, fonts, &MODE_LABELS, 0);
    bind_2way(
        commands,
        mode,
        |w: &Rx| picked_terrain(w).map_or(0, |t| usize::from(t.mode == TerrainMode::Sides)),
        |w: &mut World, i: &usize| {
            let Some((tilemap, index)) = picked(w) else { return };
            let mode = if *i == 1 { TerrainMode::Sides } else { TerrainMode::CornersAndSides };
            if w.get::<TilemapLayer>(tilemap).is_some_and(|l| l.terrains[index].mode != mode) {
                edit_undoable::<TilemapLayer>(w, tilemap, "Terrain mode", |l| l.terrains[index].mode = mode);
            }
        },
    );
    let actions: [(&str, TerrainAction, &str); 3] = [
        ("pencil-simple", TerrainAction::Edit, "Edit tiles: click a tile's middle to add it, its edges and corners for the neighbours it joins"),
        ("squares-four", TerrainAction::FromBlock, "Assign from block: set up every tile of the selected rectangle as one terrain block"),
        ("trash", TerrainAction::Delete, "Delete this terrain"),
    ];
    commands.entity(controls).add_children(&[name, mode]);
    for (icon, action, tip) in actions {
        let b = icon_button(commands, fonts, icon);
        commands.entity(b).insert((action, HoverTooltip::new(tip)));
        commands.entity(controls).add_child(b);
    }

    let hint = commands
        .spawn((
            Text::new("Click a tile's middle to add or remove it; its edges and corners mark the neighbours it joins."),
            ui_font(&fonts.ui, 11.0),
            TextColor(rgb(text_muted())),
            Node { display: Display::None, ..default() },
            Visibility::Hidden,
            TerrainEditHint,
            bevy::picking::Pickable::IGNORE,
        ))
        .id();

    commands.entity(section).add_children(&[chips, controls, hint]);
    section
}

/// One chip per terrain of the active tilemap, then "+ Terrain".
fn chips_snapshot(world: &Rx) -> KeyedSnapshot {
    let tilemap = world.get_resource::<ActiveTilemap>().and_then(|a| a.0);
    let names: Vec<String> = tilemap
        .and_then(|e| world.get::<TilemapLayer>(e))
        .map(|l| l.terrains.iter().map(|t| t.name.clone()).collect())
        .unwrap_or_default();
    let selected = picked_rx(world).map(|(_, i)| i);
    let mut items: Vec<(u64, u64)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let mut h = DefaultHasher::new();
            (n, selected == Some(i)).hash(&mut h);
            (i as u64, h.finish())
        })
        .collect();
    if tilemap.is_some() {
        items.push((u64::MAX, 0));
    }
    KeyedSnapshot {
        items,
        build: Box::new(move |c: &mut Commands, fonts: &EmberFonts, i: usize| {
            let chip = |c: &mut Commands, active: bool| {
                c.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(4.0),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        ..default()
                    },
                    BackgroundColor(if active { rgb(tab_active()) } else { Color::NONE }),
                    UiInteraction::default(),
                ))
                .id()
            };
            if i == names.len() {
                let e = chip(c, false);
                c.entity(e).insert((AddTerrainChip, HoverTooltip::new("Add a terrain")));
                let plus = icon_text(c, &fonts.phosphor, "plus", text_muted(), 12.0);
                let text = c
                    .spawn((
                        Text::new("Terrain"),
                        ui_font(&fonts.ui, 11.0),
                        TextColor(rgb(text_muted())),
                        bevy::picking::Pickable::IGNORE,
                    ))
                    .id();
                c.entity(e).add_children(&[plus, text]);
                return e;
            }
            let active = selected == Some(i);
            let e = chip(c, active);
            c.entity(e).insert(TerrainChip(i));
            let glyph = icon_text(c, &fonts.phosphor, "mountains", if active { accent() } else { text_muted() }, 12.0);
            let text = c
                .spawn((
                    Text::new(names[i].clone()),
                    ui_font(&fonts.ui, 12.0),
                    TextColor(rgb(if active { text_primary() } else { text_muted() })),
                    bevy::picking::Pickable::IGNORE,
                ))
                .id();
            c.entity(e).add_children(&[glyph, text]);
            e
        }),
    }
}

/// Arm the Terrain tool with this terrain. Clicking the picked chip again puts
/// it down.
fn arm(active: &mut ActiveTerrain, tilemap: Entity, index: usize, tool: &mut TilemapTool, settings: Option<&mut ViewportSettings>) {
    active.tilemap = Some(tilemap);
    active.index = Some(index);
    *tool = TilemapTool::Terrain;
    if let Some(s) = settings {
        if s.viewport_mode != ViewportMode::Paint {
            s.viewport_mode = ViewportMode::Paint;
        }
    }
}

fn chip_clicks(
    chips: Query<(&UiInteraction, &TerrainChip), Changed<UiInteraction>>,
    tilemap: Res<ActiveTilemap>,
    mut active: ResMut<ActiveTerrain>,
    mut tool: ResMut<TilemapTool>,
    mut settings: Option<ResMut<ViewportSettings>>,
) {
    let Some(tm) = tilemap.0 else { return };
    for (interaction, chip) in &chips {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        if active.index == Some(chip.0) && active.tilemap == Some(tm) {
            active.index = None;
            if *tool == TilemapTool::Terrain {
                *tool = TilemapTool::Brush;
            }
        } else {
            arm(&mut active, tm, chip.0, &mut tool, settings.as_deref_mut());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_terrain_click(
    buttons: Query<&UiInteraction, (With<AddTerrainChip>, Changed<UiInteraction>)>,
    tilemap: Res<ActiveTilemap>,
    mut layers: Query<&mut TilemapLayer>,
    mut active: ResMut<ActiveTerrain>,
    mut editing: ResMut<TerrainEditing>,
    mut tool: ResMut<TilemapTool>,
    mut settings: Option<ResMut<ViewportSettings>>,
    mut commands: Commands,
) {
    if !buttons.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    let Some(tm) = tilemap.0 else { return };
    let Ok(mut layer) = layers.get_mut(tm) else { return };
    // Pushed here rather than in a queued command, so the new index is valid
    // the moment it is picked; a deferred push let the check that drops a
    // stale pick see the old length and unpick it.
    let before = layer.clone();
    let index = layer.terrains.len();
    layer.terrains.push(TileTerrain { name: format!("Terrain {}", index + 1), ..default() });
    commands.queue(move |w: &mut World| {
        renzora_undo::record_component_change(w, tm, Some(before), "Add terrain", None);
    });
    arm(&mut active, tm, index, &mut tool, settings.as_deref_mut());
    // A new terrain has no tiles, so the next thing to do is add some.
    editing.0 = true;
}

fn action_clicks(
    buttons: Query<(&UiInteraction, &TerrainAction), Changed<UiInteraction>>,
    mut editing: ResMut<TerrainEditing>,
    mut active: ResMut<ActiveTerrain>,
    mut commands: Commands,
) {
    for (interaction, action) in &buttons {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        match action {
            TerrainAction::Edit => editing.0 = !editing.0,
            TerrainAction::FromBlock => commands.queue(assign_from_block),
            TerrainAction::Delete => {
                let Some(index) = active.index else { continue };
                active.index = None;
                editing.0 = false;
                commands.queue(move |w: &mut World| {
                    let Some(tm) = w.resource::<ActiveTilemap>().0 else { return };
                    edit_undoable::<TilemapLayer>(w, tm, "Delete terrain", |l| {
                        if index < l.terrains.len() {
                            l.terrains.remove(index);
                        }
                    });
                });
            }
        }
    }
}

/// Give the picked terrain every cell of the brush's rectangle, each with the
/// mask its place in the block implies.
fn assign_from_block(world: &mut World) {
    let Some((tilemap, index)) = picked(world) else { return };
    let brush = world.resource::<TilemapBrush>();
    if !brush.is_solid_rect() || brush.w < 2 || brush.h < 2 {
        renzora_log_api::console_warn(
            "Tilemap",
            "Assign from block needs a rectangle of tiles at least 2 by 2 selected in the palette, such as a 3 by 3 terrain block.",
        );
        return;
    }
    let (col, row, w, h, cols) = (brush.col, brush.row, brush.w, brush.h, brush.atlas_cols.max(1));
    edit_undoable::<TilemapLayer>(world, tilemap, "Assign terrain block", |l| {
        let terrain = &mut l.terrains[index];
        for dy in 0..h {
            for dx in 0..w {
                terrain.set_mask((row + dy) * cols + col + dx, block_mask(dx, dy, w, h));
            }
        }
    });
}

/// Show the controls while a terrain is picked, the hint while editing, and
/// light the edit button while it is on.
#[allow(clippy::type_complexity)]
fn sync_controls(
    world_picked: Res<ActiveTerrain>,
    tilemap: Res<ActiveTilemap>,
    editing: Res<TerrainEditing>,
    mut rows: Query<&mut Node, (With<TerrainControls>, Without<TerrainEditHint>)>,
    mut hints: Query<(&mut Node, &mut Visibility), (With<TerrainEditHint>, Without<TerrainControls>)>,
    buttons: Query<(&TerrainAction, &Children)>,
    mut icons: Query<&mut TextColor>,
) {
    let shown = world_picked.index.is_some() && world_picked.tilemap == tilemap.0 && tilemap.0.is_some();
    let display = |on: bool| if on { Display::Flex } else { Display::None };
    for mut node in &mut rows {
        if node.display != display(shown) {
            node.display = display(shown);
        }
    }
    // The hint keeps its line whenever a terrain is picked and only its text
    // comes and goes: laying it out only while editing pushed the palette down
    // under the pointer the moment editing was turned on, so the next click
    // landed a third of a tile off.
    for (mut node, mut vis) in &mut hints {
        if node.display != display(shown) {
            node.display = display(shown);
        }
        let want = if editing.0 { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
    }
    for (action, children) in &buttons {
        let on = *action == TerrainAction::Edit && editing.0;
        let want = TextColor(rgb(if on { accent() } else { text_muted() }));
        for child in children.iter() {
            if let Ok(mut color) = icons.get_mut(child) {
                if *color != want {
                    *color = want;
                }
            }
        }
    }
}

/// The palette's atlas grid for the active tilemap.
fn atlas_grid(layer: &TilemapLayer, tileset: &TilesetHandle, images: &Assets<Image>) -> Option<(u32, u32)> {
    let s = images.get(&tileset.image)?.size_f32();
    let cols = layer.effective_columns(s.x).max(1);
    let rows = ((s.y / layer.atlas_tile_px.max(1) as f32).floor() as u32).max(1);
    Some((cols, rows))
}

/// Which of a cell's nine parts a point in it falls on: `None` for the middle,
/// else the neighbour bit. `u`, `v` are 0..1 across the cell, `v` down.
fn part_at(u: f32, v: f32) -> Option<u8> {
    let third = |t: f32| if t < 1.0 / 3.0 { -1 } else if t > 2.0 / 3.0 { 1 } else { 0 };
    let offset = IVec2::new(third(u), -third(v));
    DIRECTIONS.iter().find(|(_, o)| *o == offset).map(|(bit, _)| *bit)
}

/// While editing, a palette click toggles the clicked part of the clicked tile.
#[allow(clippy::too_many_arguments)]
fn edit_terrain_on_palette(
    mouse: Res<ButtonInput<MouseButton>>,
    editing: Res<TerrainEditing>,
    active: Res<ActiveTerrain>,
    tilemap: Res<ActiveTilemap>,
    images: Res<Assets<Image>>,
    layers: Query<(&TilemapLayer, &TilesetHandle)>,
    atlas: Query<&UiCursor, With<TilesetImageNode>>,
    (thumbs, scrollbar): (Query<&UiInteraction, With<ScrollThumb>>, Res<ScrollbarBusy>),
    mut commands: Commands,
) {
    if !editing.0 || !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    if scrollbar.active() || thumbs.iter().any(|i| matches!(i, UiInteraction::Pressed | UiInteraction::Hovered)) {
        return;
    }
    let (Some(tm), Some(index)) = (tilemap.0, active.index) else { return };
    let Some(n) = atlas.iter().find(|r| r.cursor_over).and_then(|r| r.normalized) else { return };
    let Ok((layer, tileset)) = layers.get(tm) else { return };
    let Some((cols, rows)) = atlas_grid(layer, tileset, &images) else { return };
    let (x, y) = ((n.x + 0.5).clamp(0.0, 0.9999) * cols as f32, (n.y + 0.5).clamp(0.0, 0.9999) * rows as f32);
    let cell = y.floor() as u32 * cols + x.floor() as u32;
    let part = part_at(x.fract(), y.fract());
    commands.queue(move |w: &mut World| {
        edit_undoable::<TilemapLayer>(w, tm, "Edit terrain", |l| {
            let Some(t) = l.terrains.get_mut(index) else { return };
            match (part, t.mask_of(cell)) {
                (None, Some(_)) => t.remove(cell),
                (None, None) => t.set_mask(cell, 0),
                (Some(bit), mask) => t.set_mask(cell, mask.unwrap_or(0) ^ bit),
            }
        });
    });
}

/// Draw the picked terrain's tiles on the palette: a dot in the middle of each
/// member tile and a bar on each edge or corner it joins. Rebuilt only when the
/// terrain, the grid or the atlas node changes.
#[allow(clippy::too_many_arguments)]
fn update_terrain_marks(
    active: Res<ActiveTerrain>,
    tilemap: Res<ActiveTilemap>,
    images: Res<Assets<Image>>,
    layers: Query<(&TilemapLayer, &TilesetHandle)>,
    atlas_node: Query<Entity, With<TilesetImageNode>>,
    marks: Query<Entity, With<TerrainMark>>,
    mut commands: Commands,
    mut built: Local<u64>,
) {
    let data = tilemap.0.filter(|_| active.tilemap == tilemap.0).and_then(|tm| {
        let (layer, tileset) = layers.get(tm).ok()?;
        let terrain = layer.terrains.get(active.index?)?.clone();
        Some((terrain, atlas_grid(layer, tileset, &images)?))
    });
    let atlas = atlas_node.single().ok();
    let key = {
        let mut h = DefaultHasher::new();
        atlas.map(|e| e.to_bits()).hash(&mut h);
        if let Some((terrain, grid)) = &data {
            grid.hash(&mut h);
            for t in &terrain.tiles {
                (t.cell, t.mask).hash(&mut h);
            }
        }
        h.finish()
    };
    if *built == key {
        return;
    }
    *built = key;
    for m in &marks {
        commands.entity(m).try_despawn();
    }
    let (Some((terrain, (cols, rows))), Some(atlas)) = (data, atlas) else { return };
    let (cw, ch) = (100.0 / cols as f32, 100.0 / rows as f32);
    for t in &terrain.tiles {
        let (cx, cy) = ((t.cell % cols) as f32, (t.cell / cols) as f32);
        if cy as u32 >= rows {
            continue;
        }
        // The middle plus every set neighbour, each a third of the cell.
        let mut parts = vec![IVec2::ZERO];
        parts.extend(DIRECTIONS.iter().filter(|(bit, _)| t.mask & bit != 0).map(|(_, o)| *o));
        for o in parts {
            // World y is up, the palette's is down.
            let (px, py) = ((o.x + 1) as f32, (1 - o.y) as f32);
            let inset = 0.2;
            commands.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent((cx + (px + inset) / 3.0) * cw),
                    top: Val::Percent((cy + (py + inset) / 3.0) * ch),
                    width: Val::Percent((1.0 - 2.0 * inset) / 3.0 * cw),
                    height: Val::Percent((1.0 - 2.0 * inset) / 3.0 * ch),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(MARK_TINT.with_alpha(if o == IVec2::ZERO { 0.85 } else { 0.55 })),
                TerrainMark,
                bevy::picking::Pickable::IGNORE,
                ChildOf(atlas),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_tilemap::terrain::{N, NE, SW, W};

    #[test]
    fn a_cell_splits_into_nine_parts() {
        assert_eq!(part_at(0.5, 0.5), None);
        assert_eq!(part_at(0.5, 0.1), Some(N), "the top third is north");
        assert_eq!(part_at(0.9, 0.1), Some(NE));
        assert_eq!(part_at(0.1, 0.5), Some(W));
        assert_eq!(part_at(0.1, 0.9), Some(SW), "the bottom-left is south-west");
    }
}

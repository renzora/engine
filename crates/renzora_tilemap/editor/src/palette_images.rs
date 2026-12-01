//! The palette of an **image-folder** tilemap: a grid of thumbnails, one per
//! image, in place of the atlas view.
//!
//! Packs that ship every tile as its own file (most isometric packs do) cannot
//! be sliced like an atlas, and packing them into one by hand is a step that
//! has to be redone every time the pack grows. So a folder dropped on the
//! Tilemap panel becomes a palette of its images (see
//! [`TilemapLayer::tileset_images`]). A click on a thumbnail makes that image
//! the brush; **Refresh** picks up files added to the folder since, keeping
//! every existing image's index.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::{ComputedNode, ScrollPosition};

use renzora_ember::font::EmberFonts;
use renzora_ember::reactive::tracked::bind_2way;
use renzora_ember::reactive::{KeyedSnapshot, Rx};
use renzora_ember::theme::{accent, card_bg, rgb};
use renzora_ember::widgets::{drag_value, icon_button, label, DragSnap, EmberScroll, HoverTooltip};
use renzora_ember::{UiCursor, UiInteraction};
use renzora_project_api::CurrentProject;
use renzora_tilemap::{TilemapLayer, TilesetImages};
use renzora_viewport_api::{ViewportMode, ViewportSettings};

use crate::{ActiveTilemap, TilemapBrush, TilemapTool};

/// Thumbnail edge in the palette grid, in pixels.
const THUMB_PX: f32 = 52.0;
/// Space between thumbnails, both ways.
const GRID_GAP: f32 = 4.0;
/// Room kept clear on the right for the scroll view's vertical scrollbar, so
/// it never lands on top of the last column.
const SCROLLBAR_ROOM: f32 = 14.0;
/// Thumbnails per row before the panel's width is known.
const GRID_COLUMNS: u16 = 4;

/// The thumbnail grid, whose column count [`fit_palette_columns`] keeps to the
/// panel's width.
#[derive(Component)]
pub(crate) struct FolderPaletteGrid;

/// A thumbnail's fill: one step lighter than the panel behind it, from the
/// theme's card surface, so light and dark themes both read it as a tile
/// without a flat grey slab behind every image.
fn thumb_fill() -> Color {
    rgb(card_bg())
}

/// A thumbnail in the folder palette; holds its palette index.
#[derive(Component)]
pub(crate) struct PaletteImageTile(pub u32);

/// The folder palette's outermost node, which [`scroll_folder_palette`] walks
/// up from to find the scroll viewport it sits in.
#[derive(Component)]
pub(crate) struct FolderPaletteRoot;

/// The palette's Refresh button.
#[derive(Component)]
pub(crate) struct PaletteRefreshBtn;

/// The button that gives the picked image's offset to its whole family.
#[derive(Component)]
pub(crate) struct PaletteFamilyOffsetBtn;

/// The active tilemap and the folder image the brush holds, when it holds
/// exactly one.
fn picked_image(world: &World) -> Option<(Entity, u32)> {
    let tilemap = world.get_resource::<ActiveTilemap>()?.0?;
    let brush = world.get_resource::<TilemapBrush>()?;
    let layer = world.get::<TilemapLayer>(tilemap)?;
    (layer.is_image_folder() && brush.selected.len() == 1 && (brush.col as usize) < layer.tileset_images.len())
        .then_some((tilemap, brush.col))
}

/// [`picked_image`] for a reactive read, which tracks what it looks at.
fn picked_image_rx(world: &Rx) -> Option<(Entity, u32)> {
    let tilemap = world.get_resource::<ActiveTilemap>()?.0?;
    let brush = world.get_resource::<TilemapBrush>()?;
    let layer = world.get::<TilemapLayer>(tilemap)?;
    (layer.is_image_folder() && brush.selected.len() == 1 && (brush.col as usize) < layer.tileset_images.len())
        .then_some((tilemap, brush.col))
}

/// Write one axis of the picked image's offset, merged into one undo step per
/// drag.
fn set_picked_offset(world: &mut World, axis: usize, value: f32) {
    let Some((tilemap, index)) = picked_image(world) else { return };
    let before = world.get::<TilemapLayer>(tilemap).cloned();
    let Some(mut layer) = world.get_mut::<TilemapLayer>(tilemap) else { return };
    let mut offset = layer.image_offset(index);
    if offset[axis] == value {
        return;
    }
    offset[axis] = value;
    layer.set_image_offset(index, offset);
    renzora_undo::record_component_scrub(world, tilemap, before, "Tile image offset");
}

/// The "Offset X Y" row under the palette's bar: where the picked image sits
/// relative to its cell.
fn offset_row(c: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = c
        .spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(4.0), ..default() })
        .id();
    let title = label(c, &fonts.ui, "Offset");
    c.entity(title).insert(HoverTooltip::new(
        "Moves the picked image from where its cell puts it, for every tile painted with it. \
         Use it for packs that draw some tiles lower or to one side in their frame, such as walls.",
    ));
    let x = drag_value(c, &fonts.ui, "X", (230, 90, 90), 0.0, 0.5);
    let y = drag_value(c, &fonts.ui, "Y", (110, 200, 110), 0.0, 0.5);
    for (field, axis) in [(x, 0usize), (y, 1usize)] {
        c.entity(field).insert(DragSnap(0.5));
        bind_2way(
            c,
            field,
            move |w: &Rx| {
                picked_image_rx(w)
                    .and_then(|(e, i)| w.get::<TilemapLayer>(e).map(|l| l.image_offset(i)[axis]))
                    .unwrap_or(0.0)
            },
            move |w: &mut World, v: &f32| set_picked_offset(w, axis, *v),
        );
    }
    let family = icon_button(c, fonts, "copy");
    c.entity(family).insert((
        PaletteFamilyOffsetBtn,
        HoverTooltip::new("Give this offset to every image named like this one (Wall_L_32_* for Wall_L_32_Brick)"),
    ));
    c.entity(row).add_children(&[title, x, y, family]);
    row
}

/// Family button: copy the picked image's offset to every image in its
/// family, as one undo step.
pub(crate) fn family_offset_clicked(
    buttons: Query<&UiInteraction, (With<PaletteFamilyOffsetBtn>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    if !buttons.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    commands.queue(|world: &mut World| {
        let Some((tilemap, index)) = picked_image(world) else { return };
        let Some(layer) = world.get::<TilemapLayer>(tilemap) else { return };
        let offset = layer.image_offset(index);
        let family = layer.image_family(index);
        let count = family.len();
        crate::panel::edit_undoable::<TilemapLayer>(world, tilemap, "Tile image offset (family)", |l| {
            for i in family {
                l.set_image_offset(i, offset);
            }
        });
        renzora_log_api::console_info("Tilemap", format!("Offset ({}, {}) given to {count} image(s).", offset.x, offset.y));
    });
}

/// Every image under `folder`, recursively, as project-relative paths, sorted
/// by path so a pack's own naming groups its tiles. Hidden files (a Mac
/// pack's `.DS_Store`) and non-images are left out.
pub(crate) fn list_folder_images(folder: &Path, project: Option<&CurrentProject>) -> Vec<String> {
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else if crate::is_tileset(&path) {
                out.push(path);
            }
        }
    }
    let mut rel: Vec<String> = out
        .iter()
        .map(|p| match project {
            Some(project) => project.make_asset_relative(p),
            None => p.to_string_lossy().replace('\\', "/"),
        })
        .collect();
    rel.sort_by_key(|p| p.to_lowercase());
    rel
}

/// The folder palette's content for the panel's palette slot, or `None` when
/// the active tilemap uses an atlas.
pub(crate) fn snapshot(world: &renzora_ember::reactive::Rx, entity: Entity) -> Option<KeyedSnapshot> {
    let layer = world.get::<TilemapLayer>(entity)?;
    if !layer.is_image_folder() {
        return None;
    }
    let handles = world.get::<TilesetImages>(entity).map(|t| t.handles.clone()).unwrap_or_default();
    let names: Vec<String> = layer
        .tileset_images
        .iter()
        .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
        .collect();
    let mut hasher = DefaultHasher::new();
    layer.tileset_images.hash(&mut hasher);
    handles.len().hash(&mut hasher);
    let key = hasher.finish();
    Some(KeyedSnapshot {
        items: vec![(3u64, key)],
        build: Box::new(move |c: &mut Commands, fonts: &EmberFonts, _i: usize| {
            let column = c
                .spawn((
                    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), ..default() },
                    FolderPaletteRoot,
                ))
                .id();
            let bar = c
                .spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(6.0), ..default() })
                .id();
            let refresh = icon_button(c, fonts, "arrows-clockwise");
            c.entity(refresh).insert((
                PaletteRefreshBtn,
                HoverTooltip::new("Refresh: add images put in the folder since (existing tiles keep their place)"),
            ));
            let count = label(c, &fonts.ui, &format!("{} images", names.len()));
            c.entity(bar).add_children(&[refresh, count]);
            let offsets = offset_row(c, fonts);

            let grid = c
                .spawn((
                    Node {
                        display: Display::Grid,
                        grid_template_columns: vec![RepeatedGridTrack::px(GRID_COLUMNS, THUMB_PX)],
                        column_gap: Val::Px(GRID_GAP),
                        row_gap: Val::Px(GRID_GAP),
                        ..default()
                    },
                    FolderPaletteGrid,
                ))
                .id();
            for (i, name) in names.iter().enumerate() {
                let tile = c
                    .spawn((
                        Node {
                            width: Val::Px(THUMB_PX),
                            height: Val::Px(THUMB_PX),
                            border: UiRect::all(Val::Px(2.0)),
                            border_radius: BorderRadius::all(Val::Px(3.0)),
                            padding: UiRect::all(Val::Px(2.0)),
                            ..default()
                        },
                        BackgroundColor(thumb_fill()),
                        BorderColor::all(Color::NONE),
                        UiInteraction::default(),
                        PaletteImageTile(i as u32),
                        HoverTooltip::new(name.clone()),
                        ChildOf(grid),
                    ))
                    .id();
                if let Some(handle) = handles.get(i) {
                    c.spawn((
                        ImageNode::new(handle.clone()),
                        Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
                        bevy::picking::Pickable::IGNORE,
                        ChildOf(tile),
                    ));
                }
            }
            c.entity(column).add_children(&[bar, offsets, grid]);
            column
        }),
    })
}

/// A click on a thumbnail makes that image the brush and arms Paint mode,
/// exactly as picking a cell on an atlas does.
pub(crate) fn pick_image(
    tiles: Query<(&UiInteraction, &PaletteImageTile), Changed<UiInteraction>>,
    active: Res<ActiveTilemap>,
    layers: Query<&TilemapLayer>,
    mut brush: ResMut<TilemapBrush>,
    mut tool: ResMut<TilemapTool>,
    mut settings: Option<ResMut<ViewportSettings>>,
) {
    for (interaction, tile) in &tiles {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        let Some(layer) = active.0.and_then(|e| layers.get(e).ok()) else { continue };
        // A folder is one long row: index `i` is column `i`.
        let cols = (layer.tileset_images.len() as u32).max(1);
        brush.set_rect(tile.0, 0, tile.0, 0, cols);
        if matches!(*tool, TilemapTool::Terrain | TilemapTool::Select) {
            *tool = TilemapTool::Brush;
        }
        if let Some(s) = settings.as_deref_mut() {
            if s.viewport_mode != ViewportMode::Paint {
                s.viewport_mode = ViewportMode::Paint;
            }
        }
    }
}

/// Outline the thumbnail the brush paints with, and tint the ones marked
/// solid red, as the atlas palette marks its solid cells.
pub(crate) fn highlight_picked(
    brush: Res<TilemapBrush>,
    active: Res<ActiveTilemap>,
    layers: Query<&TilemapLayer>,
    mut tiles: Query<(&PaletteImageTile, &mut BorderColor, &mut BackgroundColor)>,
) {
    let picked = (brush.selected.len() == 1).then_some(brush.col);
    let solid = active.0.and_then(|e| layers.get(e).ok()).map(|l| l.solid_tiles.as_slice()).unwrap_or(&[]);
    for (tile, mut border, mut bg) in &mut tiles {
        let want = if picked == Some(tile.0) { BorderColor::all(rgb(accent())) } else { BorderColor::all(Color::NONE) };
        if *border != want {
            *border = want;
        }
        let fill = if solid.contains(&tile.0) {
            BackgroundColor(Color::srgba(1.0, 0.3, 0.3, 0.3))
        } else {
            BackgroundColor(thumb_fill())
        };
        if *bg != fill {
            *bg = fill;
        }
    }
}

/// Fit the thumbnail grid's columns to the panel: as many whole thumbnails as
/// the scroll view is wide, at least one.
///
/// The palette sits in the atlas's two-axis scroll view, whose content has no
/// width of its own to wrap against, so a grid cannot fit itself; it was fixed
/// at four columns, leaving a wide Tilemap panel mostly empty and a narrow one
/// scrolling sideways. The view's own width is known, so the count is worked
/// out from that. Compared first, so a panel that is not being resized costs
/// nothing.
pub(crate) fn fit_palette_columns(
    mut grids: Query<(Entity, &mut Node), With<FolderPaletteGrid>>,
    parents: Query<&ChildOf>,
    viewports: Query<&ComputedNode, With<EmberScroll>>,
) {
    for (grid, mut node) in &mut grids {
        let mut at = grid;
        let mut width = None;
        for _ in 0..6 {
            let Ok(parent) = parents.get(at).map(|c| c.parent()) else { break };
            at = parent;
            if let Ok(cn) = viewports.get(at) {
                width = Some(cn.size().x * cn.inverse_scale_factor());
                break;
            }
        }
        let Some(width) = width.filter(|w| *w > 0.0) else { continue };
        let usable = width - SCROLLBAR_ROOM;
        let cols = (((usable + GRID_GAP) / (THUMB_PX + GRID_GAP)).floor() as u16).max(1);
        let want = vec![RepeatedGridTrack::px(cols, THUMB_PX)];
        if node.grid_template_columns != want {
            node.grid_template_columns = want;
        }
    }
}

/// The wheel scrolls the folder palette up and down.
///
/// The palette shares the atlas's both-axis scroll view, and such a view
/// gives the wheel away to zoom (an atlas zooms toward the cursor). A folder
/// palette has nothing to zoom, so without this the wheel did nothing and
/// every image below the first screenful could only be reached by dragging
/// the scrollbar.
pub(crate) fn scroll_folder_palette(
    mut wheel: MessageReader<MouseWheel>,
    roots: Query<Entity, With<FolderPaletteRoot>>,
    parents: Query<&ChildOf>,
    nodes: Query<&ComputedNode>,
    mut viewports: Query<(&mut EmberScroll, &mut ScrollPosition, &ComputedNode, &UiCursor, &Children)>,
) {
    let lines: f32 = wheel
        .read()
        .map(|e| match e.unit {
            MouseScrollUnit::Line => e.y * THUMB_PX,
            MouseScrollUnit::Pixel => e.y,
        })
        .sum();
    if lines == 0.0 {
        return;
    }
    let Ok(root) = roots.single() else { return };
    // root -> keyed list content -> viewport; walk a few levels rather than
    // a fixed two so a wrapper added around the palette does not break it.
    let mut at = root;
    for _ in 0..4 {
        let Ok(parent) = parents.get(at).map(|c| c.parent()) else { return };
        at = parent;
        let Ok((mut es, mut sp, cn, cursor, kids)) = viewports.get_mut(at) else { continue };
        if !cursor.cursor_over {
            return;
        }
        let inv = cn.inverse_scale_factor();
        let content_h = kids.iter().next().and_then(|c| nodes.get(c).ok()).map_or(0.0, |n| n.size().y * inv);
        let max = (content_h - cn.size().y * inv).max(0.0);
        let y = (sp.y - lines).clamp(0.0, max);
        if y != sp.y {
            sp.y = y;
            let x = sp.x;
            es.set_offset_xy(x, y);
        }
        return;
    }
}

/// Refresh: fold the folder's current images into the palette, as one undo
/// step.
pub(crate) fn refresh_clicked(
    buttons: Query<&UiInteraction, (With<PaletteRefreshBtn>, Changed<UiInteraction>)>,
    active: Res<ActiveTilemap>,
    mut commands: Commands,
) {
    if !buttons.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    let Some(entity) = active.0 else { return };
    commands.queue(move |world: &mut World| {
        let Some(layer) = world.get::<TilemapLayer>(entity) else { return };
        let project = world.get_resource::<CurrentProject>();
        let folder = match project {
            Some(p) => p.resolve_path(&layer.tileset_path),
            None => std::path::PathBuf::from(&layer.tileset_path),
        };
        let listing = list_folder_images(&folder, project);
        let before = layer.tileset_images.len();
        crate::panel::edit_undoable::<TilemapLayer>(world, entity, "Refresh tile images", |l| l.merge_images(listing));
        let added = world.get::<TilemapLayer>(entity).map_or(0, |l| l.tileset_images.len()) - before;
        renzora_log_api::console_info("Tilemap", format!("Refreshed: {added} new image(s)."));
    });
}

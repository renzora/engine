//! A particle effect dragged from the Assets panel onto game UI becomes an
//! element of that UI: a small box with `particles="..."`, placed where it was
//! dropped, inside the element it was dropped on.
//!
//! **Which drops are the UI's.** The same rule as a click: a drop over UI that
//! paints something lands in the UI, and a drop anywhere else lands in the
//! scene, as it always did. In a 2D game the UI covers the very rectangle the
//! scene is in, so "anywhere inside the game window" would have taken every
//! effect dropped into the level. The decision is published every frame of
//! the drag as [`AssetDropClaimedByUi`], which the viewport's own drop reads
//! and stands back for.
//!
//! **Where it goes.** Into the element under the pointer, so it moves, fades
//! and hides with it: sparks dropped on a button belong to the button. A
//! text, image, icon or field holds no children, so its parent takes the
//! effect instead. Only UI that lives in the scene takes one; a template
//! still read from its `.html` is left to the scene drop.
//!
//! **How it is placed.** Pinned by coordinates (`position="absolute"`), its
//! left and top as a share of the parent, the way a dragged element is
//! written, so it stays where it was dropped as the layout resizes.

use std::path::PathBuf;

use bevy::prelude::*;
use bevy::ui::ComputedNode;

use renzora_editor_api::AssetDragPayload;
use renzora_ember::game_ui::components::UiMarkup;
use renzora_ember::UiCursor;
use renzora_project_api::{CurrentProject, SplashState};
use renzora_viewport_api::AssetDropClaimedByUi;

use crate::game_ui::overlay::CanvasHitLayer;
use crate::game_ui::NativeCanvasState;

/// The files that drop as an effect: the same as the viewport's own particle
/// drop.
const EXTENSIONS: &[&str] = &["vfx", "particle"];

/// A dropped effect's box, in UI pixels. The box positions the effect and is
/// what is grabbed to move it; the effect plays at its own size whatever the
/// box's.
const BOX: f32 = 64.0;

/// What a release would do now: the file, the element it lands in and the
/// pointer in design space. Kept from the last hovered frame, because the
/// Assets panel takes the drag away on the very frame it is released.
#[derive(Resource, Default)]
pub(crate) struct ArmedUiDrop(Option<(PathBuf, Entity, Vec2)>);

pub(crate) fn register(app: &mut App) {
    // panel-systems-ungated: a drag can reach the viewport whatever panel it started in
    app.init_resource::<ArmedUiDrop>().init_resource::<AssetDropClaimedByUi>().add_systems(
        Update,
        (arm, commit)
            .chain()
            .after(crate::game_ui::geometry::track_hover)
            .run_if(in_state(SplashState::Editor))
            .run_if(any_with_component::<CanvasHitLayer>),
    );
}

/// Every frame of a drag: decide whether a release would drop into the UI.
fn arm(
    payload: Option<Res<AssetDragPayload>>,
    state: Res<NativeCanvasState>,
    hit: Query<&UiCursor, With<CanvasHitLayer>>,
    scene_nodes: Query<(), With<UiMarkup>>,
    mut armed: ResMut<ArmedUiDrop>,
    mut claimed: ResMut<AssetDropClaimedByUi>,
) {
    // No drag: leave both as the last hovered frame left them, for the
    // release frame (see `ArmedUiDrop`).
    let Some(payload) = payload else { return };
    let cursor = hit
        .iter()
        .next()
        .filter(|r| r.cursor_over)
        .and_then(|r| r.normalized)
        .map(|n| Vec2::new((n.x + 0.5) * state.canvas_width, (n.y + 0.5) * state.canvas_height));
    let target = state.hovered.filter(|e| scene_nodes.contains(*e));
    let wanted = match (payload.is_detached && payload.matches_extensions(EXTENSIONS), target, cursor) {
        (true, Some(target), Some(cursor)) => Some((payload.path.clone(), target, cursor)),
        _ => None,
    };
    claimed.set_if_neq(AssetDropClaimedByUi(wanted.is_some()));
    armed.0 = wanted;
}

/// On release, put the armed effect into the UI.
fn commit(
    mouse: Res<ButtonInput<MouseButton>>,
    mut armed: ResMut<ArmedUiDrop>,
    state: Res<NativeCanvasState>,
    mut commands: Commands,
) {
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some((path, target, cursor)) = armed.0.take() else { return };
    // Measured now, from this frame's snapshot, in design space.
    let boxes: Vec<(Entity, (f32, f32, f32, f32))> = state
        .widgets
        .iter()
        .map(|g| (g.entity, (g.x, g.y, g.width, g.height)))
        .chain(state.canvas_boxes.iter().copied())
        .collect();
    commands.queue(move |world: &mut World| drop_effect(world, &path, target, cursor, &boxes));
}

/// Add an element playing `path` inside `target` (or beside it, for a leaf),
/// centred on `cursor`. One undo step, selected afterwards.
fn drop_effect(
    world: &mut World,
    path: &std::path::Path,
    target: Entity,
    cursor: Vec2,
    boxes: &[(Entity, (f32, f32, f32, f32))],
) {
    let holds_children = world
        .get::<UiMarkup>(target)
        .is_some_and(|m| !matches!(m.tag.as_str(), "text" | "image" | "icon" | "input"));
    let parent = if holds_children {
        target
    } else {
        match world.get::<ChildOf>(target) {
            Some(c) => c.parent(),
            None => return,
        }
    };
    let Some(&(_, (px, py, pw, ph))) = boxes.iter().find(|(e, _)| *e == parent) else {
        warn!("ui particles: the element dropped on has no place on screen yet");
        return;
    };
    // Design pixels per UI pixel, from the parent's own two sizes, so the box
    // comes out centred on the pointer whatever the canvas's scale.
    let per_px = world
        .get::<ComputedNode>(parent)
        .map(|cn| cn.size.x * cn.inverse_scale_factor())
        .filter(|w| *w > 0.0)
        .map_or(1.0, |logical| pw / logical);
    let half = BOX * 0.5 * per_px;
    let pct = |v: f32, of: f32| {
        let s = format!("{:.2}", v / of.max(1.0) * 100.0);
        format!("{}%", s.trim_end_matches('0').trim_end_matches('.'))
    };
    let left = pct(cursor.x - half - px, pw);
    let top = pct(cursor.y - half - py, ph);

    let rel = world
        .get_resource::<CurrentProject>()
        .and_then(|p| p.make_relative(path))
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
        .replace('\\', "/");
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("particles");
    let html = format!(
        "<node name=\"{}\" position=\"absolute\" left=\"{left}\" top=\"{top}\" width=\"{BOX}px\" height=\"{BOX}px\" particles=\"{}\" />",
        attr_escape(name),
        attr_escape(&rel),
    );
    crate::game_ui::scene_ui::insert(world, parent, None, &html);
}

/// A value made safe inside a double-quoted attribute.
fn attr_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_cannot_break_out_of_its_attribute() {
        assert_eq!(attr_escape("a \"b\" <c> & d"), "a &quot;b&quot; &lt;c> &amp; d");
    }
}

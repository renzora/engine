//! Bevy-native (ember) viewport panel.
//!
//! The 3D display + interaction are decoupled from the viewport's egui chrome:
//! the editor camera renders to an off-screen image (`Viewports.slots[i].image`)
//! and every interactive system (gizmo, drop, navigation) acts through screen
//! geometry published in [`ViewportResizeRequest`]. So the native panel only has
//! to (1) show that image via an `ImageNode`, and (2) report its on-screen rect +
//! hover — exactly what the egui `ViewportPanel::ui` did. The header bar / mode
//! switch / overlays are a later increment; this is the display + interaction
//! core (which is what makes the scene visible and drag-to-viewport work).

use std::sync::atomic::Ordering;

use bevy::prelude::*;
use bevy::ui::ComputedNode;
use renzora_ember::UiCursor;

use renzora_viewport_api::Viewports;
use renzora_ember::font::EmberFonts;
use renzora_ember::panel::RegisterPanelContent;
use renzora_ember::reactive::tracked::bind_with;
use renzora_ember::UiInteraction;

use crate::ViewportResizeRequest;

/// Dock panel id per viewport slot (slot 0 keeps the historical `"viewport"`).
pub(crate) const PANEL_IDS: [&str; 4] = ["viewport", "viewport-2", "viewport-3", "viewport-4"];

#[derive(Component)]
pub(crate) struct NativeViewport(pub(crate) usize);

/// The `ImageNode` showing the slot's rendered scene. Marked so
/// [`round_scene_corners`] can round it: it covers the content area exactly, and
/// its corners are the leaf's bottom corners.
#[derive(Component)]
struct ViewportImage;

pub fn register(app: &mut App) {
    use renzora_editor_framework::SplashState;
    for (i, id) in PANEL_IDS.iter().enumerate() {
        // `scroll = false`: the camera image fills the panel.
        app.register_panel_content(id, false, move |commands, fonts| build_viewport(commands, fonts, i));
    }
    // panel-systems-ungated: the 3D viewport itself; camera lifetime is managed by sync_viewport_camera_activation
    app.add_systems(
        Update,
        (
            // Never gated: it clears every slot's hover flag each frame.
            report_viewport_geometry,
            // Acts on the edges of Simulate, which only a write to the state makes.
            // The state test shares the condition so a change made on the splash
            // screen (a project switch) is still seen once the editor is back.
            simulate_border.run_if(
                in_state(SplashState::Editor)
                    .and_then(resource_exists_and_changed::<renzora_project_api::PlayModeState>),
            ),
            // The radius comes from the theme; a node built or rewritten since
            // is the other way it can be wrong. Its own write is a change, so
            // that costs one extra run that writes nothing. State test first,
            // as above.
            round_scene_corners.run_if(
                in_state(SplashState::Editor).and_then(
                    resource_changed::<renzora_ember::style::Theme>
                        .or_eager(any_match_filter::<(SceneAreaNodes, Changed<Node>)>),
                ),
            ),
            crop_held_images,
        )
            .run_if(in_state(SplashState::Editor)),
    );
    crate::toolbar::register(app);
    crate::nav::register(app);
    crate::shading::register(app);
    crate::height_ruler::register(app);
    crate::axis_gizmo::register(app);
}

/// A viewport's scene image or its overlay image.
type ViewportImages = Or<(With<ViewportImage>, With<crate::overlay::ViewportOverlayImage>)>;

/// Show each viewport image cropped to its panel's shape when the two differ,
/// a zoom-to-fill: the middle of the picture, at its own proportions, filling
/// the panel.
///
/// They differ while a divider or window edge is dragged, when the 3D view
/// keeps rendering at its old size (see `resolve_viewport_slots`: a new size
/// makes DLSS start over, which ran the drag at 15 fps). Stretching that held
/// picture over the reshaped panel distorted it, and fitting it left gaps at
/// the sides; cropping only trims the edges until the button comes up and the
/// view renders at its new size. When the shapes match there is no crop.
fn crop_held_images(
    viewports: Res<Viewports>,
    images: Res<Assets<Image>>,
    panels: Query<&NativeViewport>,
    mut nodes: Query<(&ChildOf, &mut ImageNode), ViewportImages>,
) {
    for (parent, mut node) in &mut nodes {
        let Ok(panel) = panels.get(parent.parent()) else { continue };
        let Some(slot) = viewports.slots.get(panel.0) else { continue };
        let crop = images
            .get(&node.image)
            .and_then(|image| renzora_viewport_api::cover_crop(image.size_f32(), slot.screen_size));
        if node.rect != crop {
            node.rect = crop;
        }
    }
}

/// Paint the viewport panel border green while Simulate mode runs, and clear it
/// when it stops — the in-editor "simulation is live" indicator. Writes only on
/// the edit↔simulate transition (tracked in a `Local`), so it costs nothing per
/// frame while the state is steady.
fn simulate_border(
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut viewports: Query<(&mut Node, &mut BorderColor), With<NativeViewport>>,
    mut was_simulating: Local<bool>,
) {
    let simulating = play_mode.as_ref().is_some_and(|p| p.is_simulating());
    if simulating == *was_simulating {
        return;
    }
    *was_simulating = simulating;

    let (width, color) = if simulating {
        (Val::Px(2.0), Color::srgb(0.16, 0.80, 0.36))
    } else {
        (Val::Px(0.0), Color::NONE)
    };
    for (mut node, mut border) in &mut viewports {
        node.border = UiRect::all(width);
        *border = BorderColor::all(color);
    }
}

/// The panel's fill before its slot has a scene image to show.
const VIEWPORT_FILL: Color = Color::srgb(0.08, 0.08, 0.10);

fn build_viewport(commands: &mut Commands, fonts: &EmberFonts, index: usize) -> Entity {
    // Persistent content area — carries the `NativeViewport` marker (so the
    // reported viewport rect for gizmos/drops stays valid in every view mode)
    // and hosts the 3D image plus, on the primary slot in UI view, the embedded
    // UI editor.
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                position_type: PositionType::Relative,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(VIEWPORT_FILL),
            // Transparent border by default; `simulate_border` paints it green
            // while Simulate mode runs as the in-editor "this is live" indicator.
            BorderColor::all(Color::NONE),
            UiCursor::default(),
            UiInteraction::default(),
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Crosshair),
            NativeViewport(index),
            Name::new("native-viewport"),
        ))
        .id();

    // Stretched to the panel, never fitted. The render target keeps its size
    // while a divider is dragged (see `resolve_viewport_slots`), and the
    // default image mode kept that stale image's aspect, centring it with
    // gaps at the sides until the button came up; every pointer and overlay
    // mapping (cursor picking, drops, the 2D selection frame) assumes the
    // image fills the panel, so the selection frame slid off the object too.
    let img = commands
        .spawn((
            ImageNode { image_mode: bevy::ui::widget::NodeImageMode::Stretch, ..default() },
            Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: Val::Percent(0.0), width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            ViewportImage,
            Name::new("native-viewport-image"),
        ))
        .id();
    bind_with(
        commands,
        img,
        move |w| {
            // Edit and play share this panel and this camera: the panel always
            // shows the slot's editor-camera image. In play mode `renzora_camera`
            // drives that same camera to the game camera's pose, so the panel shows
            // the game without any image/camera swap.
            w.get_resource::<Viewports>()
                .and_then(|v| v.slots.get(index))
                .and_then(|s| s.image.clone())
        },
        move |w, e, handle: &Option<Handle<Image>>| {
            if let (Some(handle), Some(mut node)) = (handle, w.get_mut::<ImageNode>(e)) {
                node.image = handle.clone();
            }
            // The scene image is opaque and fills the panel, so the dark
            // fill beneath it was a full panel of fragments nobody saw: an
            // eighth of the UI pass on the Bistro bench. It is kept only for
            // the moments before the slot has an image.
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(content) {
                let want = if handle.is_some() { Color::NONE } else { VIEWPORT_FILL };
                if bg.0 != want {
                    bg.0 = want;
                }
            }
        },
    );
    commands.entity(content).add_child(img);

    // The slot's overlay image (gizmos, labels, the on-top selection box),
    // drawn by its own camera and laid over the scene image; see `overlay`.
    // `sync_overlay_nodes` gives it its image and shows it while the 3D view
    // owns this slot. Hidden until then: an `ImageNode` with no image draws a
    // white square.
    let overlay_img = commands
        .spawn((
            // Stretched like the scene image beneath it, so the two stay registered.
            ImageNode { image_mode: bevy::ui::widget::NodeImageMode::Stretch, ..default() },
            Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: Val::Percent(0.0), width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            Visibility::Hidden,
            crate::overlay::ViewportOverlayImage(index),
            Name::new("native-viewport-overlay"),
        ))
        .id();
    commands.entity(content).add_child(overlay_img);

    // Game UI editing: selection boxes and handles over the UI the camera
    // draws. Primary slot only, which is the one the UI is drawn into. Above
    // the pictures and below the nav buttons, so those still win a click.
    if index == 0 {
        let ui_layer = renzora_ember_editor::game_ui::build_viewport_ui_layer(commands, fonts);
        commands.entity(content).add_child(ui_layer);
    }

    // Nav overlay (pan/zoom drag + grid/scene-icon toggles), right edge.
    let nav = crate::nav::build(commands, fonts);
    commands.entity(content).add_child(nav);

    // Axis-orientation gizmo, top-right — projected from this slot's own camera.
    let gizmo = crate::axis_gizmo::build(commands, fonts, index);
    commands.entity(content).add_child(gizmo);

    // Height ruler, left edge — slides in while the Zoom button is being
    // dragged. Primary slot only: it reads the shared `EditorCamera`'s
    // altitude, which is the camera the Zoom drag actually moves.
    if index == 0 {
        let ruler = crate::height_ruler::build(commands, fonts);
        commands.entity(content).add_child(ruler);

        // Statistics readout, bottom-left. Primary slot only: the counts
        // describe the scene rather than the view, so four of them would say
        // the same thing four times.
        let stats = crate::stats_overlay::build(commands, fonts);
        commands.entity(content).add_child(stats);

        // Loading card, centred, while a dropped model is still loading.
        let loading = crate::load_overlay::build(commands, fonts);
        commands.entity(content).add_child(loading);

        // Progress card, top centre, while the scene fills in (a new
        // terrain being shaped and built).
        let work = crate::work_card::build(commands, fonts);
        commands.entity(content).add_child(work);

        // Blank cover with a centred message while the viewport is paused for
        // a running game. Last, so it sits over the cards.
        let paused = crate::play_pause::build(commands, fonts);
        commands.entity(content).add_child(paused);
    }

    // The primary viewport (slot 0) owns the shared header; the extra slots are
    // bare camera-angle views.
    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Name::new("native-viewport-root"),
        ))
        .id();
    // The UI canvas editor used to be mounted here, slot 0, revealed by
    // `ViewportView::Ui` — and the shared image hidden underneath it. It is the
    // `ui_canvas` dock panel now (`renzora_ember_editor::game_ui`), so the
    // viewport is 3D-or-2D and nothing else, and the image no longer has a third
    // reason to disappear.
    //
    // This viewport's toolbar — on EVERY viewport, so each view has its own
    // controls. It sits **above** the rendered scene rather than overlaid on it:
    // the bar wraps to a second line when it runs out of width, and a line of
    // controls floating over the render would eat the view. The scene (and every
    // overlay inside it — axis gizmo, nav buttons, 2D rulers) starts below the
    // bar and moves down as the bar grows, which is why none of them offset for
    // it any more. The driver systems in `toolbar::register` locate every
    // widget by component and iterate all instances, and `populate_tools` fills
    // each `ToolContainer` in turn, so N bars all behave.
    let side_toolbar = crate::toolbar::build_side_toolbar(commands, fonts, index);
    // Full-width bars registered by other crates — the editor shell's document
    // tabs. Currently mounted *below* the tool strip, directly above the scene;
    // moving them either side of `side_toolbar` in this vector is the whole
    // change. Primary slot only: they're global to the editor, not per-view, so
    // the extra camera-angle slots would each show a second copy of the same
    // thing.
    let mut stack = vec![side_toolbar];
    if index == 0 {
        stack.extend(renzora_ember::toolbar::build_viewport_top_strip(commands, fonts));
    }
    stack.push(content);
    commands.entity(root).add_children(&stack);
    root
}

/// The scene area and the two images covering it, which all need the rounded
/// corners of [`round_scene_corners`].
type SceneAreaNodes = Or<(
    With<NativeViewport>,
    With<ViewportImage>,
    With<crate::overlay::ViewportOverlayImage>,
)>;

/// Round the scene area's bottom corners to match the dock's `leaf_radius`.
///
/// The viewport is the one panel whose content is a different colour from the
/// leaf it sits in, so it's the one place where square content over a rounded
/// leaf actually shows: everything else paints `panel_bg` on `panel_bg` and the
/// mismatch is invisible. Both the content node and the image on top of it need
/// it — bevy_ui clips to a `Rect`, so a rounded ancestor rounds nothing for you.
///
/// Bottom corners only: the top of this area butts against the viewport's own
/// toolbar, which is square, and mid-panel curves would look like a mistake.
fn round_scene_corners(
    theme: Res<renzora_ember::style::Theme>,
    mut q: Query<&mut Node, SceneAreaNodes>,
) {
    let r = Val::Px(theme.dock.leaf_radius);
    let want = BorderRadius {
        top_left: Val::Px(0.0).into(),
        top_right: Val::Px(0.0).into(),
        bottom_left: r.into(),
        bottom_right: r.into(),
    };
    for mut node in &mut q {
        if node.border_radius != want {
            node.border_radius = want;
        }
    }
}

/// Publish each native viewport's on-screen rect + hover to
/// [`ViewportResizeRequest`] (logical px, matching the egui panel) so the
/// resolver resizes the render image and the gizmo/drop/nav systems can map the
/// cursor into the scene.
fn report_viewport_geometry(
    viewports: Query<(&ComputedNode, &UiCursor, &NativeViewport, &bevy::ui::UiGlobalTransform)>,
    req: Option<Res<ViewportResizeRequest>>,
    overlays: Query<(), With<renzora_ember::widgets::Overlay>>,
) {
    let Some(req) = req else {
        return;
    };
    // A modal swallows pointer input wherever the cursor is, so nothing reaches
    // the scene behind it.
    //
    // **A floating overlay is not asked about here**, and this is the trap
    // `PointerOverOverlay`'s own doc warns of: that resource says "the cursor is
    // over *some* overlay surface", and the global bottom panel is itself an
    // overlay surface. A viewport docked into the bottom panel therefore
    // reported itself un-hovered whenever the cursor was inside it — so focus
    // never moved to that slot and every camera gesture kept driving the
    // workspace's viewport instead. The same viewport in the workspace dock
    // worked fine, which is exactly the shape of the bug that was reported.
    //
    // Nothing is lost by dropping it: `correct_pointer_state` already clears
    // `cursor_over` on any node the topmost overlay *covers*, so a dropdown open
    // over the viewport still suppresses the hover — while a widget living
    // *inside* an overlay surface keeps its own pointer state, which is the case
    // the resource cannot distinguish and this one needs.
    let modal_open = !overlays.is_empty();
    // Every slot starts the frame un-hovered, and only a node that is actually
    // on screen puts its own flag back up.
    //
    // Nothing else clears these. A slot whose panel has been closed, or is a
    // background tab, or is inside the collapsed bottom panel, has no node here
    // to report for it, and Bevy's old focus pass wrote the cursor component
    // only for nodes it hit-tested, so a node that went hidden *while
    // hovered* kept `cursor_over` set for as long as it stayed hidden. Either
    // way the stale `true` made `resolve_viewport_slots` focus a viewport that
    // is not on screen, and every camera gesture then drove that one: the
    // symptom is a viewport you can see and cannot control.
    for slot in &req.slots {
        slot.hovered.store(false, Ordering::Relaxed);
    }
    for (cn, rcp, vp, ugt) in &viewports {
        let Some(slot) = req.slots.get(vp.0) else {
            continue;
        };
        let inv = cn.inverse_scale_factor();
        let size = cn.size() * inv; // logical
        // A hidden node is laid out to nothing, which is the cheapest honest
        // test for "is this panel on screen" available here.
        let on_screen = size.x >= 1.0 && size.y >= 1.0;
        slot.width.store(size.x.max(1.0) as u32, Ordering::Relaxed);
        slot.height.store(size.y.max(1.0) as u32, Ordering::Relaxed);
        slot.hovered
            .store(on_screen && rcp.cursor_over && !modal_open, Ordering::Relaxed);
        // The node's screen top-left, from its laid-out centre (physical px,
        // window space) scaled to logical px. It used to be worked out from the
        // cursor and its position inside the node, which only updates while the
        // pointer moves over the window: resizing the main window (the cursor is
        // on the window frame, outside it) moved the viewport down when the
        // toolbar wrapped, and the rulers stayed at the old top until the mouse
        // came back. Layout is right every frame. Drives cursor-to-scene picking.
        let top_left = ugt.translation * inv - size * 0.5;
        slot.screen_x.store(top_left.x.to_bits(), Ordering::Relaxed);
        slot.screen_y.store(top_left.y.to_bits(), Ordering::Relaxed);
    }
}


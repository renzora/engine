//! Shared ECS components & entity-tag markers.
//!
//! Split out of `core/mod.rs` to keep it manageable. Holds the boundary-crossing
//! components and marker types — entity tags, the editor/viewport/scene camera
//! markers + camera presets/exposure, render-phase routing, hierarchy/selection
//! flags, the extracted-PBR material mirror (`PbrAdvanced` et al.), mesh
//! primitives and `MeshInstanceData`. Re-exported from `core`
//! (`pub use components::*`) so every `renzora::Foo` path is unchanged.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};


/// A shared **group / class** label for an entity — the CSS-`class` analogue,
/// deliberately NOT an identity.
///
/// Many entities can carry the same group (e.g. `"inventory"`), which is exactly
/// how the `<for group="…">` markup repeat-list finds every member to render one
/// row each. This is separate from an entity's unique **id** (its [`Name`], see
/// [`crate::entity_id`]) — ids are one-per-entity, groups are many-to-one.
#[derive(Component, Default, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct EntityGroup {
    pub group: String,
}

/// Marker component for the editor's scene-navigation camera.
///
/// This camera is used for orbit/pan/zoom during editing and renders to the
/// viewport texture. It is hidden from the hierarchy and cannot be deleted.
/// User-created scene cameras are separate entities.
#[derive(Component)]
pub struct EditorCamera;

/// Marker component for the editor's 2D scene-navigation camera.
///
/// Sibling of [`EditorCamera`]: orthographic, attached to the same viewport
/// render target, but only active when `ViewportSettings.viewport_view` is
/// [`ViewportView::Two`]. Pan with middle-mouse, zoom with scroll.
#[derive(Component)]
pub struct EditorCamera2d;

/// Identifies which of the multi-viewport slots a 3D editor camera belongs to.
///
/// There are `VIEWPORT_COUNT` (in `renzora`'s `viewport_types`) of these cameras, one per
/// viewport panel (`viewport`, `viewport-2`, …). Each renders the same scene
/// from its own angle into its own render-target image. The *focused* slot's
/// camera additionally carries the [`EditorCamera`] marker so the existing
/// single-camera gizmo / picking / overlay systems all operate on whichever
/// viewport the user is interacting with — see `Viewports` in
/// [`viewport_types`].
#[derive(Component, Clone, Copy, Debug)]
pub struct ViewportCamera(pub usize);

/// Identifies which multi-viewport slot a *2D* editor camera belongs to.
///
/// The 2D sibling of [`ViewportCamera`]: there is one orthographic `Camera2d`
/// per viewport slot, each rendering the same 2D scene into its own slot image
/// with its own independent pan/zoom. Only active while the global
/// `ViewportView` is `Two`. The *focused* slot's 2D camera
/// additionally carries the [`EditorCamera2d`] marker so the 2D picker / grid /
/// overlays all operate on whichever viewport the user is interacting with —
/// the same focused-mirror trick [`ViewportCamera`] uses for 3D.
#[derive(Component, Clone, Copy, Debug)]
pub struct ViewportCamera2d(pub usize);

/// The camera that draws one 3D viewport slot's overlay: the transform gizmo,
/// the light, collider and skeleton gizmos, the on-top selection box and
/// labels (render layer 1 and the slot's own gizmo layer).
///
/// Split off the slot's [`ViewportCamera`], which draws the scene alone, so a
/// handle lighting up under the cursor redraws a few lines into a transparent
/// image over the last scene frame instead of the whole scene. It is a plain
/// LDR camera with no prepass of its own; anything that equips every
/// `Camera3d` for the scene (a deferred prepass, contact shadows, ray tracing)
/// should leave it alone.
#[derive(Component, Clone, Copy, Debug)]
pub struct ViewportOverlayCamera(pub usize);

/// Marker for viewport slot 0's camera specifically. Unlike [`EditorCamera`]
/// (which follows focus), this never moves off slot 0 — used as the stable
/// "default focus" view.
#[derive(Component, Clone, Copy, Debug)]
pub struct PrimaryViewportCamera;

/// On a viewport camera that is switched off only because nothing in the scene
/// changed (`renzora_viewport::redraw`), not because its panel closed.
///
/// Anything that treats a camera turning active as "something may have changed
/// while it was off" should ignore this case: the redraw gate only idles a
/// camera while nothing changes, and wakes it the moment something does. The
/// environment-map filter gate is the reader; without the marker it re-filtered
/// the sky every time the viewport woke up.
#[derive(Component, Clone, Copy, Debug)]
pub struct ViewportRedrawIdle;

/// More rendering than the viewport's redraw gate (`renzora_viewport::redraw`)
/// gives on its own, which is a short burst of frames after each change.
///
/// Written by a renderer feature that needs it, read by the gate. Ray-traced
/// lighting is the case it exists for: Solari's built-in denoiser averages up
/// to 32 frames, so a gate that stops sooner freezes a picture that is still
/// visibly grainy; and the ray tracing diagnostics measure and accumulate a
/// reference only while frames are being rendered.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct ViewportRedrawDemand {
    /// Render every frame while set; the text is what the gate reports as the
    /// reason the viewport never idles.
    pub continuous: Option<&'static str>,
    /// Render at least this many frames after each change.
    pub settle_frames: u32,
}

/// On a scene entity whose changes do not wake the viewport's redraw gate
/// (`renzora_viewport::redraw`).
///
/// For things that animate on their own every frame, which the gate promises to
/// hold still while the viewport is idle: the cloud dome's material moves with
/// the wind every frame, and without this it kept the viewport rendering the
/// whole scene forever. What drives them (the World Environment's settings)
/// still wakes it, since that is a separate entity.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct ViewportRedrawExempt;

/// Marker component tagging an entity as a 2D scene node.
///
/// Currently semantically equivalent to a plain `Transform` parent, but
/// distinguished so the editor can: (a) auto-switch the viewport to 2D
/// view when one is selected, and (b) show a 2D-specific hierarchy icon
/// instead of the generic folder/circle.
#[derive(Component, Reflect, Default, Clone, Copy, Debug)]
#[reflect(Component)]
#[type_path = "renzora::core::components"]
pub struct Node2d;

/// Editor pick/selection half-extents for a spriteless 2D entity.
///
/// Spriteless 2D nodes normally pick against a small fixed marker box, which
/// is fine for point-like things (lights, occluders) but useless for entities
/// with real spatial extent and no sprite — a particle emitter spanning
/// hundreds of pixels would only be grabbable in a 20px square at its origin.
/// A system that knows the entity's true footprint (e.g. from an effect's
/// emitter shape) inserts this, and the 2D picker/overlay use it
/// in place of the marker box. Derived data — deliberately NOT reflected, so
/// scene save never serializes it.
#[derive(Component, Clone, Copy, Debug)]
pub struct PickBounds2d {
    /// Half-extents of the pick box, in world units.
    pub half_extents: Vec2,
    /// Centre of the pick box in the entity's LOCAL frame. Non-zero when the
    /// footprint is asymmetric around the origin — a snow emitter's particles
    /// all travel below it, a fire plume rises above it — so the box tracks
    /// where the effect actually is instead of ballooning symmetrically.
    pub offset: Vec2,
}

/// The filled outline a spriteless 2D entity draws, in its LOCAL frame, so the
/// 2D picker can hit it the way it hits a sprite's visible pixels.
///
/// [`PickBounds2d`] is an envelope: a particle column covers a lot of screen
/// and must not steal clicks from the sprites inside it, so it loses to them
/// and is hit by its box. A 2D shape (a ground polygon, a filled circle) is
/// solid art. A click on it should pick it, ordered against sprites by
/// [`DrawOrder2d`] like any other drawn thing, and a click in the empty corner
/// of its box should fall through to what is behind. An entity with this is
/// hit by point-in-polygon on the outline and sorted as a drawable; its
/// `PickBounds2d` still sizes the selection frame and the box select.
///
/// Derived from whatever draws the entity and rebuilt with it, so never saved.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct PickOutline2d(pub Vec<Vec2>);

/// Asset-relative path of the image bound to a `Sprite`.
///
/// Mirror of `UiImagePath` for sprites. Bevy's `Sprite.image` holds a
/// `Handle<Image>`, which doesn't survive scene save/load — handle IDs
/// are runtime-only and don't remap. This component stores the path so
/// a rehydration system can re-load the image and assign the handle on
/// scene load (or whenever the path changes via the inspector / a
/// drag-drop).
#[derive(Component, Reflect, Default, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct SpriteImagePath(pub String);

/// Persisted mirror of `Sprite.custom_size` for a user-resized sprite.
///
/// Bevy's `Sprite` isn't `#[reflect(Serialize, Deserialize)]`, so scene save
/// drops the whole component — including the size set by the 2D resize
/// handles — and the rehydration path rebuilds a fresh `Sprite` at the
/// image's native dimensions. This component IS serializable; an editor-side
/// system keeps it in sync with `Sprite.custom_size` (present only while a
/// custom size is set), and the load path applies it back so a resized
/// sprite reopens at the size it was saved with.
#[derive(Component, Reflect, Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct SpriteCustomSize(pub Vec2);

/// How a sprite is drawn into its size: the saved side of `Sprite::flip_x` /
/// `flip_y`, `Sprite::color` and `Sprite::image_mode`.
///
/// Like [`SpriteCustomSize`], it exists because Bevy's `Sprite` is not saved:
/// the inspector's Flip X / Flip Y wrote `Sprite` directly, so a flipped
/// sprite came back unflipped after a save and reload. An engine system copies
/// this onto `Sprite` every frame (compare-first), in the editor and in a
/// shipped game alike. Absent means a plain sprite, which is every sprite saved
/// before this existed.
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[serde(default)]
#[type_path = "renzora::core::components"]
pub struct SpriteLook {
    pub flip_x: bool,
    pub flip_y: bool,
    /// Multiplies the image, alpha included. sRGB, 0..1.
    pub tint: [f32; 4],
    pub mode: SpriteDrawMode,
    /// Nine-slice inset from each edge of the image, in image pixels. The
    /// corners keep their size while the sprite is resized; the edges and
    /// centre stretch. Used by [`SpriteDrawMode::NineSlice`].
    pub slice_border: f32,
    /// How many times the image's own size it is drawn before it repeats, for
    /// [`SpriteDrawMode::Tile`]: 1 repeats at the image's size.
    pub tile_scale: f32,
}

impl Default for SpriteLook {
    fn default() -> Self {
        Self {
            flip_x: false,
            flip_y: false,
            tint: [1.0, 1.0, 1.0, 1.0],
            mode: SpriteDrawMode::Stretch,
            slice_border: 4.0,
            tile_scale: 1.0,
        }
    }
}

/// How a sprite fills its size when that differs from its image's.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub enum SpriteDrawMode {
    /// The image is stretched to fit.
    #[default]
    Stretch,
    /// Nine-slice: corners stay put, edges and centre stretch. For panels,
    /// frames and platforms that resize without smearing their borders.
    NineSlice,
    /// The image repeats to fill, for floors, walls and backgrounds.
    Tile,
}

/// Where a scene entity draws in 2D, from back (low) to front (high). Worked
/// out every frame from the hierarchy: the top of the Hierarchy panel draws in
/// front, a group's contents draw together at the group's place, and within a
/// group the entities with [`YSort`] are ordered by height on screen. The 2D
/// renderer sorts by this instead of `Transform` Z, and the 2D picker picks the
/// frontmost by it. Derived, so never saved; editor chrome has none and keeps
/// sorting by its Z.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct DrawOrder2d(pub f32);

/// Y-sort: order this 2D entity among its siblings by height on screen, so
/// sprites lower on screen draw in front, the top-down "walk behind the tree"
/// ordering. Applied by the hierarchy draw order (see [`DrawOrder2d`]): the
/// y-sorted children of one parent draw as a block, sorted by height, at the
/// place of the topmost of them.
///
/// `offset` moves the sort point away from the sprite's center: sprites pivot
/// at their middle, but a tall tree should sort by its trunk base, so a tree
/// sprite uses a negative offset of roughly half its height. `z_base` is kept
/// so older scenes load; 2D draw order no longer reads Z, so it decides
/// nothing now (a system still writes a Z from it, which nothing draws by).
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct YSort {
    /// Center of the Z band this entity sorts within.
    pub z_base: f32,
    /// World units added to the entity's Y before sorting (negative = sort
    /// point below the sprite center, e.g. at a character's feet).
    pub offset: f32,
}

impl Default for YSort {
    fn default() -> Self {
        Self { z_base: 1.0, offset: 0.0 }
    }
}

/// Grid-based sprite-sheet cropping: slice a `Sprite`'s texture into
/// `hframes` columns × `vframes` rows and show one cell at a time.
///
/// This is the persistent, animatable side of frame cropping. Bevy's
/// `Sprite.rect` is the runtime truth, but it's pixel coordinates tied to
/// one specific image and (like the rest of `Sprite`) doesn't survive scene
/// save/load — so this component stores the *grid*, and an engine system
/// derives the rect from it plus the loaded image's dimensions every frame.
/// Deriving late also covers async image loads and texture swaps, where a
/// rect computed at insert time would be stale or unavailable.
///
/// `frame` is a row-major cell index (`frame = row * hframes + column`) and
/// wraps modulo the cell count, so a property-animation track can sweep
/// `0 → hframes*vframes` linearly for a looping flipbook. It lives here —
/// not in a separate component — so the animation panel's reflection picker
/// offers `SpriteSheet.frame` as an animatable field on any sprite that has
/// the component.
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct SpriteSheet {
    /// Number of columns the texture is sliced into (min 1).
    pub hframes: u32,
    /// Number of rows the texture is sliced into (min 1).
    pub vframes: u32,
    /// Row-major cell index to display; wraps modulo `hframes * vframes`.
    pub frame: u32,
}

impl Default for SpriteSheet {
    fn default() -> Self {
        Self { hframes: 1, vframes: 1, frame: 0 }
    }
}

/// Marks a sprite the tilemap painter owns: a painted tile or a stamped
/// multi-tile object.
///
/// Runtime-only and never saved: the tilemap's own saved components require
/// it, so it is back on every tile the moment a scene loads. It exists so
/// crates that cannot see the tilemap still know a tile from a hand-placed
/// sprite. The viewport's image drop is the case that needed it: dropping a
/// sprite sheet onto a painted level hit the floor tile under the pointer and
/// swapped that one tile's image, instead of placing a new sprite there.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct PaintedTile;

/// A rectangular sub-region of an atlas image, in atlas cells — the persistent
/// crop for a multi-tile "object" drawn as a **single** sprite (e.g. a tree
/// stamped from a 3×3 tilemap-palette block is one entity, not nine tiles).
///
/// Sibling of [`SpriteSheet`]: where that picks *one* cell of a grid, this
/// selects a `w × h` block starting at cell `(col, row)`. Like `SpriteSheet`
/// it's the saved, image-independent description — Bevy's `Sprite.rect` is
/// runtime-only and dropped by scene save — and an engine system derives the
/// pixel rect from it every frame. The rect is pure arithmetic on the stored
/// `tile_px`, so (unlike `SpriteSheet`) it needs no loaded image: cell `c`
/// maps to pixel `c * tile_px`.
///
/// An entity has at most one of `SpriteSheet` / `SpriteAtlasRegion`; the two
/// derive systems key off their own component, so they never fight over
/// `Sprite.rect`.
#[derive(Component, Reflect, Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct SpriteAtlasRegion {
    /// Top-left atlas cell column of the block.
    pub col: u32,
    /// Top-left atlas cell row of the block.
    pub row: u32,
    /// Block width in atlas cells (min 1).
    pub w: u32,
    /// Block height in atlas cells (min 1).
    pub h: u32,
    /// Pixel size of one atlas cell (square). Converts cells → pixels for the
    /// derived rect.
    pub tile_px: u32,
}

/// A reflection probe's authored environment source — the *persistent* side of a
/// parallax-corrected cubemap probe.
///
/// Bevy's `GeneratedEnvironmentMapLight` is the runtime GPU side: its filter
/// **runs the moment that component exists** and demands a **power-of-two cube**
/// texture, so attaching it with an unset (1×1 default) or equirectangular
/// handle spams GPU validation errors. To avoid that, a probe carries *this*
/// component instead, and `renzora_environment_map` only inserts
/// `GeneratedEnvironmentMapLight` **once a valid cube is ready** — loading the
/// `path`, reprojecting an equirect `.exr`/`.hdr` into a POT cube (or using a
/// `.ktx2`/`.dds` cube directly), and applying `intensity`. Only this component
/// persists in the scene; the cube is regenerated on load.
#[derive(Component, Reflect, Clone, Debug, serde::Serialize, serde::Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct ReflectionProbeSource {
    /// Project-relative path to the source image (equirect HDR or cube container).
    pub path: String,
    /// Strength multiplier applied to the probe's reflections (cd/m²).
    pub intensity: f32,
}

impl Default for ReflectionProbeSource {
    fn default() -> Self {
        Self { path: String::new(), intensity: 1.0 }
    }
}

/// Marker component to hide an entity (and its children) from the hierarchy panel.
///
/// It also keeps them out of every scene save (`saveable_entities` skips the
/// entity and anything under it), which is what makes it the mark of editor
/// chrome. `Default` so a component can `#[require]` it: ember's overlay and
/// modal markers do, so a dialog is never written into the scene it sits over.
#[derive(Component, Default)]
pub struct HideInHierarchy;

/// The name an entity had before the editor made it unique, kept for binding
/// animation to it.
///
/// Every entity name in the editor is unique, so the second copy of a rigged
/// model gets `mixamorig_hips_1` where its clips say `mixamorig:Hips`, and
/// a clip binds bones by name. Without this, every bone of the second copy
/// that collided stayed in its bind pose (and on a model whose own bone names
/// collide, some of the first copy's too). Animation binds through this when
/// it is present and through the `Name` otherwise. Never saved: it is
/// recomputed from the names whenever they change.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct BindName(pub String);

impl BindName {
    /// The name to bind `entity`'s animation by.
    pub fn of<'a>(name: &'a Name, bind: Option<&'a BindName>) -> &'a str {
        bind.map(|b| b.0.as_str()).unwrap_or(name.as_str())
    }
}

/// Keeps this entity's mesh out of the editor's selection bounds: the orange
/// box, the transform pivot and hover outline.
///
/// For meshes whose bounds are not the object's shape. A particle renderer's
/// mesh is rebuilt every frame around wherever the particles happen to be, so
/// a selection box taken from it jumped about with the effect.
#[derive(Component, Default)]
pub struct NoSelectionBounds;

/// Makes an entity clickable in the viewport when it has no mesh a ray could
/// hit: a sphere of `radius` (world units) at the entity's position stands in
/// for it. Lights and particle systems are the cases; a particle mesh's
/// vertices all sit on the particle centres (the shader spreads the quads), so
/// the mesh raycast never hits it.
#[derive(Component, Clone, Copy, Debug)]
pub struct PickProxy {
    pub radius: f32,
}

/// Set on an entity while a sound it owns is actually sounding.
///
/// Maintained by `renzora_audio` from its live-voice bookkeeping, and read by the
/// hierarchy panel to show a playing indicator. It lives here, in the contract
/// crate, precisely so the hierarchy does not have to link the audio crate to ask
/// a one-bit question — the pattern the plugin split exists to encourage.
///
/// Deliberately *not* serialized: it describes this instant, not the scene.
#[derive(Component)]
pub struct AudioEmitting;

/// Canonical render-pass ordering phases for the Bevy 0.19 `Core3d` schedule —
/// the centralized "render composition" pipeline (see `renzora::postprocess`).
/// Bevy deleted the render graph in 0.19 and moved
/// to system ordering; this enum is the single shared vocabulary so renzora's
/// many view-target passes (GI, reflections, post-process, …) slot into a known
/// order instead of each hardcoding `.before(some_other_system)`.
///
/// Phases are interleaved with bevy's own post-process systems, which act as
/// fixed anchors (the render-composition framework places these phases around
/// them in ONE place):
///
/// ```text
/// MainPass ─ Gi ─ [bevy TAA] ─ HdrPost ─ [bevy tonemapping] ─ LdrPost ─ [fxaa/smaa] ─ Overlay
/// ```
///
/// A render pass joins a phase with `.in_set(renzora::RenderPhase::Gi)` (for a
/// system pass) or by registering a handler in that phase (data-driven, for the
/// future node-graph pipeline editor) — and never references another pass.
#[derive(
    bevy::ecs::schedule::SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub enum RenderPhase {
    /// HDR/linear, after the main 3D pass and BEFORE temporal AA: global
    /// illumination composite, screen-space reflections. Running before TAA is
    /// what puts GI in the temporal history (otherwise: SSGI flicker / SDF grey).
    Gi,
    /// HDR, after temporal AA: bloom, depth-of-field, motion blur.
    HdrPost,
    /// LDR, after tonemapping: color grading, vignette, and the rest of the
    /// unified post-process effects.
    LdrPost,
    /// Final overlays (debug visualizations, gizmo composites) — after AA.
    Overlay,
}

/// Marker component — entity persists across scene loads (e.g. loader UI root).
/// `process_pending_scene_loads` and similar despawn-the-world logic must skip these.
///
/// Auto-applied to every entity spawned from an autoload scene (see
/// `renzora_engine::autoload`). The component is also reflected so users can
/// hand-tag arbitrary entities from the inspector if they ever need to.
#[derive(Component, Reflect, Default, Clone, Copy, Debug)]
#[reflect(Component)]
#[type_path = "renzora::core::components"]
pub struct Persistent;

/// A scene entity's identity across processes and across loads.
///
/// An `Entity` is an index into one world and means nothing in another, and a
/// `Name` is not unique: duplicating an entity copies it. Something that must
/// find "the same entity" in a different world needs a handle of its own, and
/// the first such thing is the live link, which applies an edit made in the
/// editor to the matching entity in the game that Play is running.
///
/// Assigned when the scene is saved (`renzora_engine::scene_io`), to every
/// saved entity that lacks one or shares one with another, and saved with it.
/// Play saves before it launches the game, so both processes load the same
/// ids. Zero is never assigned; it is the value an entity has between being
/// given the component by reflection and being given an id.
#[derive(Component, Reflect, Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[reflect(Component, Default)]
#[type_path = "renzora::core::components"]
pub struct SceneEntityId(pub u64);

impl SceneEntityId {
    /// A fresh id, unique in practice: 64 random bits from the process's
    /// hasher seed mixed with a counter and the clock. Not cryptographic and
    /// not meant to be; it only has to avoid colliding within one project.
    pub fn new_random() -> Self {
        use std::hash::{BuildHasher, Hasher};
        use std::sync::atomic::{AtomicU64, Ordering};
        // The browser's clock on the web: std's panics there, and the hasher
        // seed is a constant, so the clock is the only part that differs
        // between sessions.
        #[cfg(not(target_arch = "wasm32"))]
        use std::time::{SystemTime, UNIX_EPOCH};
        #[cfg(target_arch = "wasm32")]
        use web_time::{SystemTime, UNIX_EPOCH};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        h.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        Self(h.finish().max(1))
    }
}

/// Marker component — entity is locked from editing in the hierarchy.
#[derive(Component)]
pub struct EditorLocked;

/// Hidden with the hierarchy's eye: hidden while editing, and in the game
/// only when the project asks for that
/// (`ProjectConfig::editor_hidden_in_game`).
///
/// The eye used to write `Visibility::Hidden` itself, which made one component
/// mean two things: "out of my way while I edit" and "not drawn in the game".
/// Everything else that owns `Visibility` then overwrote the author's choice:
/// a UI canvas's visibility mode turned a hidden canvas visible again on every
/// load and every undo (issue #75). A separate marker leaves `Visibility` to
/// the inspector and to scripts, and the runtime applies this one on top
/// (`renzora_runtime::editor_hidden`).
///
/// Saved with the scene, not kept in editor state, because the game has to
/// see it to follow the project setting.
#[derive(Component, Reflect, Default, Clone, Copy, Debug, PartialEq, Eq)]
#[reflect(Component, Default)]
#[type_path = "renzora::core::components"]
pub struct EditorHidden;

/// Author-chosen icon for an entity, overriding the one derived from its
/// components.
///
/// Normally the hierarchy row and the inspector's entity header get their icon
/// from `ComponentIconRegistry`, which reads the archetype: a `Mesh3d` is a
/// cube, a `PointLight` a bulb. That is right nearly always, and blind to the
/// one thing it cannot see — a hundred sibling empties that mean quite
/// different things to whoever built the scene. Holding a Phosphor icon name
/// here lets them say which is which. An empty string means "no override";
/// so does an unknown name, which falls back rather than drawing a blank.
///
/// Lives in the contract crate, not the editor SDK, because a saved scene
/// carries it into the runtime — a type the runtime cannot resolve fails the
/// whole file's load, not just this component's.
#[derive(Component, Reflect, Default, Clone, Debug)]
#[reflect(Component)]
#[type_path = "renzora::core::components"]
pub struct EntityIcon(pub String);

/// Author-chosen colour for an entity's label in the hierarchy, as `[r, g, b]`
/// bytes. Absent means the theme's default label colour.
///
/// Here rather than in `renzora_editor_framework` for the same reason as
/// [`EntityIcon`]: it is authored data that rides along in the scene file, so
/// the runtime has to be able to resolve it. It also had to become `Reflect` to
/// get there at all — before that, picking a label colour looked like it worked
/// and was gone the next time the scene loaded.
#[derive(Component, Reflect, Clone, Copy, Debug)]
#[reflect(Component)]
#[type_path = "renzora::core::components"]
pub struct EntityLabelColor(pub [u8; 3]);

/// Sort order for root-level entities in the hierarchy panel. Lower values
/// appear first.
///
/// Saved with the scene, which is why it is here and `Reflect`. It used to be
/// an editor-only type that never reached the file, and the hierarchy fell
/// back to the order it first saw each root in, which it took from the
/// entity's index. A scene load recycles indices in no particular order, so
/// the same scene came back in a different order every time it was opened,
/// and an order made by dragging was lost on reload. The hierarchy now gives
/// every root one as it appears, so the order on screen is the order saved.
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[reflect(Component, Default)]
#[type_path = "renzora::core::components"]
pub struct HierarchyOrder(pub u32);

/// A child's place among its parent's children, as saved in a scene file.
///
/// The child order is the draw order in 2D (the first child draws in front)
/// and the order a person arranged in the Hierarchy, but a scene file does
/// not keep `Children`: a load rebuilds it from each child's `ChildOf`, in
/// whatever order the loader happens to meet them, which was hash order. A
/// tilemap's wall layer came back behind its floor that way. The saver writes
/// this into the file for every child (never onto the live entity), and the
/// loader sorts each parent's children by it and then removes it, so it never
/// outlives the load.
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[reflect(Component, Default)]
#[type_path = "renzora::core::components"]
pub struct SiblingIndex(pub u32);

/// Marker component: an entity whose children are its own machinery, so a
/// viewport click on any of them selects this entity. Put there by the code
/// that builds the entity (a terrain and its chunks), never chosen by the user,
/// and not saved; the user's version of the same thing is [`PickAsUnit`].
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct SelectionStop;

/// The user's choice that a viewport click anywhere on this entity or its
/// children selects this entity, so the model or group picks as one object.
///
/// A click selects the mesh it hits by default; this is the opt-in, set from
/// the hierarchy's right-click menu. The outermost such ancestor wins, so a
/// group of grouped models picks as the whole group. The parts stay reachable
/// from the hierarchy and from the viewport's right-click list of everything
/// under the cursor. Saved with the scene.
#[derive(Component, Reflect, Default, Clone, Copy, Debug)]
#[reflect(Component, Default)]
#[type_path = "renzora::core::components"]
pub struct PickAsUnit;

/// Marker component — camera should be excluded from scene-wide effects (skybox, post-processing).
#[derive(Component)]
pub struct IsolatedCamera;

/// Marker on a camera that renders a *reflection* of the scene on behalf of
/// another camera: the mirror cameras `renzora_planar_reflection` spawns, one
/// per visible mirror per viewing camera.
///
/// Such a camera also carries [`IsolatedCamera`], which already keeps the
/// routed effects off it. This marker is for the narrower question "is this a
/// view of the scene the user is looking at, or a capture feeding one?", which
/// matters to editor chrome that does draw into isolated previews but must
/// never appear *inside* the scene's own reflections. The infinite grid is the
/// case in point: it sits on layer 0 with the scene, so a floor mirror would
/// otherwise show the editor grid reflected under everything.
///
/// Here rather than in the reflection crate so a consumer can test for it
/// without linking that crate.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct ReflectionCamera;

/// Marks an entity as the root of a nested-scene instance.
///
/// The `source` field is an asset-relative path to the `.ron` scene file that
/// provides the instance's contents. In the host scene file, only this root
/// entity (with its transform + any host-level overrides) is serialized; the
/// instance's child entity tree lives in the referenced source file and is
/// expanded on load.
///
/// Edits to entities *inside* an instance tree autosave back to the source
/// file. Edits to the instance root's transform persist in the host scene as
/// per-instance placement overrides.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct SceneInstance {
    /// Asset-relative path to the source `.ron` scene file.
    pub source: String,
    /// When `true`, the instance participates in world streaming: in a
    /// running game (and editor play/simulate) its contents expand only while
    /// the camera is within `load_radius` of the instance root, and collapse
    /// again beyond `unload_radius`. In editor *edit* mode streamed instances
    /// stay fully expanded so designers can see and edit them. All streaming
    /// fields are `#[reflect(default)]`/`#[serde(default)]` so scenes saved
    /// before they existed still deserialize.
    #[serde(default)]
    #[reflect(default)]
    pub streamed: bool,
    /// Camera distance (world units) at which a streamed instance loads.
    #[serde(default = "default_instance_load_radius")]
    #[reflect(default = "default_instance_load_radius")]
    pub load_radius: f32,
    /// Camera distance at which a streamed instance unloads. Kept above
    /// `load_radius` at evaluation time (hysteresis) so an instance sitting
    /// on the boundary doesn't thrash load/unload every frame.
    #[serde(default = "default_instance_unload_radius")]
    #[reflect(default = "default_instance_unload_radius")]
    pub unload_radius: f32,
}

fn default_instance_load_radius() -> f32 {
    150.0
}
fn default_instance_unload_radius() -> f32 {
    200.0
}

impl Default for SceneInstance {
    fn default() -> Self {
        Self {
            source: String::new(),
            streamed: false,
            load_radius: default_instance_load_radius(),
            unload_radius: default_instance_unload_radius(),
        }
    }
}

/// Splits a scene into a grid of square cells that load and unload around the
/// camera, so a world far larger than memory can be built and played.
///
/// One per scene: the first found is the one that applies. Each cell is a
/// streamed [`SceneInstance`] carrying a [`PartitionCell`], whose contents live
/// in their own `.bsn` beside the scene (`scenes/main.cells/x_z.bsn`), so the
/// host scene holds only the cell roots and opens in a moment however big the
/// world grows.
///
/// Unlike a plain streamed instance, a partition cell also streams in editor
/// *edit* mode when `stream_in_editor` is on, measured from the viewport
/// camera. That is the point of a partition: an editor holding every cell of
/// a city resident runs out of video memory long before a game would.
// `Default` reflected so anything that adds a component by type name (the
// inspector's Add Component search, an agent's add_component) can make one.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct WorldPartition {
    /// Width of one square cell on the ground plane, in world units.
    #[serde(default = "default_partition_cell_size")]
    #[reflect(default = "default_partition_cell_size")]
    pub cell_size: f32,
    /// Ground distance from the camera to a cell's centre at which it loads.
    #[serde(default = "default_partition_load_radius")]
    #[reflect(default = "default_partition_load_radius")]
    pub load_radius: f32,
    /// Ground distance at which a loaded cell unloads. Kept above
    /// `load_radius` when evaluated, so a cell on the boundary cannot thrash.
    #[serde(default = "default_partition_unload_radius")]
    #[reflect(default = "default_partition_unload_radius")]
    pub unload_radius: f32,
    /// Stream cells around the viewport camera while editing. Off keeps every
    /// cell resident in the editor, like ordinary scene instances.
    #[serde(default = "default_true")]
    #[reflect(default = "default_true")]
    pub stream_in_editor: bool,
    /// Editor override: load every cell regardless of distance, for the times
    /// the whole map has to be on screen at once. Ignored by a running game.
    #[serde(default)]
    #[reflect(default)]
    pub editor_load_all: bool,
}

fn default_partition_cell_size() -> f32 {
    1000.0
}
fn default_partition_load_radius() -> f32 {
    1500.0
}
fn default_partition_unload_radius() -> f32 {
    2000.0
}

impl Default for WorldPartition {
    fn default() -> Self {
        Self {
            cell_size: default_partition_cell_size(),
            load_radius: default_partition_load_radius(),
            unload_radius: default_partition_unload_radius(),
            stream_in_editor: true,
            editor_load_all: false,
        }
    }
}

impl WorldPartition {
    /// The cell a world position falls in. Cells are measured on the ground
    /// plane (X and Z), and the grid's origin is the world origin, so a cell's
    /// coordinate never depends on what else is in the scene.
    pub fn cell_of(&self, position: Vec3) -> IVec2 {
        let size = self.cell_size.max(1.0);
        IVec2::new(
            (position.x / size).floor() as i32,
            (position.z / size).floor() as i32,
        )
    }

    /// The centre of a cell on the ground plane, where its root is placed.
    pub fn cell_center(&self, cell: IVec2) -> Vec3 {
        let size = self.cell_size.max(1.0);
        Vec3::new(
            (cell.x as f32 + 0.5) * size,
            0.0,
            (cell.y as f32 + 0.5) * size,
        )
    }

    /// The unload radius with the hysteresis gap enforced, the value every
    /// streamer must compare against rather than the authored field.
    pub fn effective_unload_radius(&self) -> f32 {
        let load = self.load_radius.max(0.0);
        self.unload_radius.max(load + self.cell_size.max(1.0) * 0.25)
    }
}

/// Marks a streamed [`SceneInstance`] as one cell of the scene's
/// [`WorldPartition`] grid. `x` and `z` are the cell's grid coordinate.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct PartitionCell {
    pub x: i32,
    pub z: i32,
    /// A distant stand-in (HLOD) has been built for this cell, beside its
    /// file as `x_z.hlod.glb`. Recorded here rather than looked up on disk so
    /// a packed game, which has no directory to look in, knows it too.
    #[serde(default)]
    #[reflect(default)]
    pub has_hlod: bool,
}

impl PartitionCell {
    pub fn new(x: i32, z: i32) -> Self {
        Self { x, z, has_hlod: false }
    }

    pub fn coord(&self) -> IVec2 {
        IVec2::new(self.x, self.z)
    }

    /// Where a cell's stand-in lives, given its contents' file:
    /// `scenes/main.cells/3_-2.bsn` keeps it at `scenes/main.cells/3_-2.hlod.glb`.
    pub fn hlod_path(cell_source: &str) -> String {
        let stem = cell_source.strip_suffix(".bsn").unwrap_or(cell_source);
        format!("{stem}.hlod.glb")
    }
}

/// Keeps a partition cell loaded in the editor however far the camera is.
/// Editor state, not scene state: deliberately not reflected, so it is never
/// saved and a pinned cell does not stay pinned for the next person.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct PartitionCellPinned;

/// On every entity a scene-instance stream spawns (the contents of a streamed
/// instance or partition cell). Not reflected, so it is never saved.
///
/// It is how caches that pin assets for the session tell streamed content
/// apart from the scene's own: content that streams out has to be free to
/// release its meshes and textures, or unloading it frees nothing. The marker
/// is inserted when the stream allocates its entities, before any component
/// lands, so an `Added<…>` observer of the content already sees it.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct StreamedContent;

/// On a scripted entity whose scene is still arriving. Its scripts wait until
/// this is gone. Not reflected, so it is never saved.
///
/// A stream writes a scene over several frames, parents first, so a script
/// could otherwise start before the children it looks for exist: a menu that
/// hid its panel in `Ready` found nothing to hide, and the panel stayed open.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct SceneArriving;

/// The systems in `Update` that bring a requested or streamed scene into the
/// world. What a scene's own data is built into, such as its UI, is built after
/// this and before scripts run, so a script finds its scene whole on its first
/// frame.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SceneArrivalSet;

/// A 3D Gaussian-splat cloud instance (`.ply` / `.gcloud`).
///
/// Stores the project-relative *path* to the cloud file rather than an asset
/// `Handle` — the same path-in-component / handle-at-runtime split models,
/// audio, and particles use — so the component survives the reflection-driven
/// scene serializer. A splat renderer (a native plugin) watches for
/// added/changed components and resolves `source` into its live cloud; with no
/// renderer installed the component is inert data, and still saves.
///
/// Lives in the contract crate (not the plugin) so a scene keeps its splats
/// while no renderer is installed, and so a renderer and any editor tooling
/// built separately agree on one `TypeId`.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct GaussianSplat {
    /// Project-relative path to the `.ply` / `.gcloud` cloud file.
    pub source: String,
    /// Uniform opacity multiplier applied to every splat (0–1).
    #[serde(default = "default_splat_multiplier")]
    #[reflect(default = "default_splat_multiplier")]
    pub opacity: f32,
    /// Uniform size multiplier applied to every splat. This scales the
    /// individual gaussians, not the entity transform — use it to fatten or
    /// thin the splats without moving them.
    #[serde(default = "default_splat_multiplier")]
    #[reflect(default = "default_splat_multiplier")]
    pub splat_scale: f32,
}

fn default_splat_multiplier() -> f32 {
    1.0
}

impl Default for GaussianSplat {
    fn default() -> Self {
        Self {
            source: String::new(),
            opacity: default_splat_multiplier(),
            splat_scale: default_splat_multiplier(),
        }
    }
}

/// Contract between the editor and the XR layer for in-editor VR play.
///
/// Lives in the contract crate because the two sides never link each other:
/// the editor (viewport play-mode code) flips `requested` when the "VR
/// Headset" play target starts/stops, and the statically-linked `renzora_xr`
/// session controller — present only when the engine booted XR-capable —
/// creates/ends the OpenXR session to match and reports back through
/// `active`. Booting XR-capable requires an OpenXR runtime at launch; when
/// none was found this resource simply never gets inserted, which is how the
/// editor knows to tell the user VR is unavailable.
#[derive(Resource, Default, Debug)]
pub struct VrPlayState {
    /// Editor wants the headset session up (set on VR play, cleared on stop).
    pub requested: bool,
    /// The OpenXR session is running and rendering to the headset.
    pub active: bool,
}

/// One device's pointing ray at a world-space UI panel this frame.
///
/// `id` names the producer and must be unique across them — see
/// [`WorldUiPointers`] for the assignments. It also seeds the `bevy_picking`
/// pointer id the panel system spawns, so it has to stay stable frame to
/// frame or the pointer would be torn down and rebuilt every tick.
///
/// `trigger` is an analog 0..1 press (a VR trigger's pull, or 0/1 for a mouse
/// button) rather than a bool, because the panel system applies press/release
/// hysteresis to it — a trigger resting near its threshold would otherwise
/// chatter clicks.
#[derive(Clone, Copy, Debug)]
pub struct WorldUiPointerRay {
    /// Producer id — unique per source, stable across frames.
    pub id: u8,
    /// Where the device is pointing, in world space.
    pub ray: bevy::shape::Ray3d,
    /// Analog press, 0..1.
    pub trigger: f32,
}

/// Ordering for the [`WorldUiPointers`] producers and their consumer.
///
/// The producers live in crates that never link the consumer, so nothing else
/// can order them: without this, whether a click reached a panel on the frame
/// it happened or the frame after would depend on system-insertion order. The
/// consumer configures `Publish` before `Consume`; producers only declare
/// which side they're on.
#[derive(
    bevy::ecs::schedule::SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
pub enum WorldUiPointerSet {
    /// Refill this frame's rays (wands, mouse).
    Publish,
    /// Turn them into `bevy_picking` pointers.
    Consume,
}

/// Every device currently pointing into the world, refilled each frame.
///
/// The contract behind world-space game UI: several crates that never link
/// each other produce rays, and one consumer (ember's world-panel system)
/// turns them into `bevy_picking` pointers. Producers can't just clear the
/// list — they'd delete each other's entries depending on system order — so
/// each owns fixed ids and retains away only its own before pushing:
///
/// | id | Producer |
/// |----|----------|
/// | 0, 1 | `renzora_xr` — left / right wand |
/// | 2 | the mouse: `renzora_viewport` in an editor session, ember's own publisher in the shipped game (each gates itself off in the other case, so only one writes) |
///
/// A producer that has nothing to publish (cursor left the viewport, VR play
/// stopped) simply retains its ids away and pushes nothing. The consumer
/// treats an absent id as "this device is gone" and releases whatever its
/// pointer was holding, so a button can't be left stuck down.
#[derive(Resource, Default, Debug)]
pub struct WorldUiPointers(pub Vec<WorldUiPointerRay>);

/// Serializable marker for a scene camera entity.
///
/// Stored alongside `Camera3d` so the camera can be recreated on scene load
/// (since `Camera3d` itself is not serializable).
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct SceneCamera;

/// Marks a camera as the default game camera for preview and play mode.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct DefaultCamera;

/// A scene camera that draws into the UI (a `<camera_view>`) rather than
/// being the game's view: a character turning beside a menu.
///
/// The engine keeps one scene camera active and switches the rest off every
/// frame, and in the editor switches them all off. A camera feeding the UI is
/// not competing for the screen, so it is left out of both, and it is never
/// picked as the game camera. The UI puts this on the camera it binds; it is
/// not saved, since the binding is made again when the UI is built.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct UiViewCamera;

/// The editor viewport's orbit (what it looks at, from where), saved on the
/// scene camera so a scene reopens on the view it was saved with.
///
/// Its own component because the live orbit, `renzora_camera::OrbitCameraState`,
/// is a resource, and since Bevy 0.19 a resource is a component on an entity of
/// its own: inserting it onto the camera was refused with a warning on every
/// save ("Tried inserting the resource ... while one already exists"), and no
/// scene kept its view. Here, not in the editor's camera crate, so a game
/// loading the same scene knows the type and reads past it quietly.
#[derive(Component, Clone, Debug, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct SceneCameraOrbit {
    /// The point the camera orbits around.
    pub focus: Vec3,
    /// Distance from the focus point.
    pub distance: f32,
    /// Horizontal angle, radians.
    pub yaw: f32,
    /// Vertical angle, radians.
    pub pitch: f32,
    /// Orthographic rather than perspective.
    #[serde(default)]
    #[reflect(default)]
    pub orthographic: bool,
}

impl Default for SceneCameraOrbit {
    fn default() -> Self {
        Self { focus: Vec3::ZERO, distance: 4.5, yaw: 0.3, pitch: 0.4, orthographic: false }
    }
}

/// One-shot marker: this scene camera has had its default image-quality effects
/// (the "camera bucket": bloom, ...) seeded by the editor's level presets.
/// Serialized so a *reloaded* scene isn't re-seeded (its saved effects load
/// instead) while a fresh camera, or a pre-migration scene that kept these on
/// the environment, gets seeded once. After seeding they're normal removable
/// components.
///
/// Here, not in `renzora_level_presets` where it is used: that crate is the
/// editor's, and every camera the editor touched saved this marker into the
/// scene, so a game loading the scene met a type it had never registered and
/// warned about it on every load. The type path is the one it had there, which
/// is what saved scenes carry.
#[derive(Component, Clone, Copy, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora_level_presets"]
pub struct CameraEffectsSeeded;

/// The editor's stand-in for a scene camera's picture settings (exposure,
/// tonemapping, bloom, anti-aliasing), on one hidden entity.
///
/// Those settings live on the scene camera, so a scene with no 3D camera had
/// none, and the viewport drew a daylight sun at Bevy's indoor exposure: almost
/// white. The editor's routing lists this entity as the last source while the
/// scene has no 3D camera, so the viewport looks as it will once one is added.
/// Never saved: the entity has no `Name`.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct FallbackCameraLook;

/// Keeps this entity on a named node somewhere else in the scene.
///
/// Made for the camera of an imported fly-through. An FBX camera arrives as an
/// animated node inside the model, and a node is not a camera the engine can
/// render from, so a scene camera follows it instead. The import writes a
/// `<camera>_view` child that faces the way a Bevy camera looks, and that is
/// the node to name here.
///
/// Position and rotation are copied; scale is not. A model's top node often
/// carries the file's unit conversion (0.01 for centimetres), and a camera
/// scaled by it would scale its view along with it.
#[derive(Component, Clone, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct FollowNode {
    /// `Name` of the node to follow. Compared after [`crate::sanitize_id`], so
    /// the spelling in the source file and the engine's renamed one both match.
    pub target: String,
}

/// Key of the glTF node `extras` object that marks a node as an imported
/// camera's view: `{"renzora_camera": {"name": "...", "yfov": <radians>}}`.
///
/// The importer writes it on each `<camera>_view` node, and dropping the model
/// into a scene reads it back to add a camera already following that node.
/// It is node extras rather than a glTF `camera` because Bevy spawns a live,
/// active camera for every glTF camera it loads, which in the editor would
/// render the whole scene a second time straight to the window.
pub const IMPORTED_CAMERA_EXTRAS_KEY: &str = "renzora_camera";

/// Per-camera render-resolution scale (Full / Half / Quarter).
///
/// Sizes this camera's render target at a fraction of the display size and
/// upscales it. In the editor, the viewport reflects the resolution of the
/// relevant scene camera (selected → default → first); in play mode the active
/// camera's resolution drives the game render target. Absent ⇒ Full.
#[derive(Component, Clone, Copy, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct CameraRenderResolution(pub crate::RenderResolution);

/// One named camera angle — a captured world-space pose.
///
/// Stored in a [`CameraPresets`] list on a camera entity so the angle persists
/// in the scene RON and can be jumped to from scripting (`goto_camera_preset`)
/// or the inspector's "Camera Presets" section.
#[derive(Clone, Debug, Reflect, Serialize, Deserialize, PartialEq)]
#[type_path = "renzora::core::components"]
pub struct CameraPreset {
    /// Lookup key used by scripting (`goto_camera_preset("name")`) and shown in
    /// the inspector list. Not required to be unique, but `goto` matches the
    /// first by name.
    pub name: String,
    /// World-space translation of the camera at capture time.
    pub translation: Vec3,
    /// World-space orientation of the camera at capture time.
    pub rotation: Quat,
}

impl CameraPreset {
    /// Build a preset from a name and a world-space transform.
    pub fn from_transform(name: impl Into<String>, transform: &Transform) -> Self {
        Self {
            name: name.into(),
            translation: transform.translation,
            rotation: transform.rotation,
        }
    }

    /// The pose as a [`Transform`] (scale left at one — camera scale is ignored).
    pub fn to_transform(&self) -> Transform {
        Transform {
            translation: self.translation,
            rotation: self.rotation,
            scale: Vec3::ONE,
        }
    }
}

/// A list of named camera angles attached to a camera entity.
///
/// Authored in the inspector ("Camera Presets" section → *Capture current
/// view*) and serialized into the scene. A script on the same entity can jump
/// the camera to any preset by name with `goto_camera_preset("name")`, or query
/// the list with `camera_preset_count()` / `camera_preset_name(i)`.
#[derive(Component, Clone, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct CameraPresets {
    pub presets: Vec<CameraPreset>,
}

impl CameraPresets {
    /// Find a preset by name (first match).
    pub fn get(&self, name: &str) -> Option<&CameraPreset> {
        self.presets.iter().find(|p| p.name == name)
    }
}

/// Live scene EV-100, written each frame by `renzora_auto_exposure`'s
/// GPU luminance readback system. `0.0` until the first readback completes
/// (or if auto-exposure isn't enabled). Read by scripting / debug HUDs.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct CameraExposureState {
    pub ev100: f32,
}

/// Maps each rendering camera to its effect source entities.
///
/// Each route is `(target_camera, [source_entities])`. For a given Settings
/// type the **first** source entity that has it wins.
///
/// Updated each frame by the routing system (editor: viewport crate,
/// runtime: renzora_engine). Read by per-crate sync systems.
#[derive(Resource, Default, Debug)]
pub struct EffectRouting {
    pub routes: Vec<(Entity, Vec<Entity>)>,
}

impl EffectRouting {
    /// Iterate all routes.
    pub fn iter(&self) -> impl Iterator<Item = &(Entity, Vec<Entity>)> {
        self.routes.iter()
    }
}

/// Serializable shape ID — stored alongside `Mesh3d` so the shape can be recreated on scene load.
///
/// The string must match a shape registered in the [`ShapeRegistry`].
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize, PartialEq)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct MeshPrimitive(pub String);

/// Serialized geometry override written by the mesh editor (Edit / Sculpt
/// modes) whenever an entity's mesh is modified.
///
/// `MeshPrimitive` / `MeshInstanceData` rehydrate their meshes from the
/// shape registry / source glTF on scene load, which would silently discard
/// user edits — this component persists the edited geometry in the scene and
/// wins over both (its rehydrate system runs after `rehydrate_meshes` and
/// replaces the `Mesh3d` handle). Arrays are flat (`xyzxyz…`) because
/// scene reflection round-trips flat `Vec<f32>` reliably.
#[derive(Component, Clone, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct EditedMesh {
    /// Vertex positions, 3 floats per vertex.
    pub positions: Vec<f32>,
    /// Vertex normals, 3 floats per vertex.
    pub normals: Vec<f32>,
    /// UV coordinates, 2 floats per vertex.
    pub uvs: Vec<f32>,
    /// Triangle list indices.
    pub indices: Vec<u32>,
}

impl EditedMesh {
    /// Snapshot a triangle-list `Mesh`'s geometry. Returns `None` when the
    /// mesh is missing positions or indices.
    pub fn from_mesh(mesh: &Mesh) -> Option<Self> {
        use bevy::mesh::VertexAttributeValues;
        let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION)? {
            VertexAttributeValues::Float32x3(v) => v.iter().flatten().copied().collect(),
            _ => return None,
        };
        let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(v)) => v.iter().flatten().copied().collect(),
            _ => Vec::new(),
        };
        let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(v)) => v.iter().flatten().copied().collect(),
            _ => Vec::new(),
        };
        let indices = match mesh.indices()? {
            bevy::mesh::Indices::U16(v) => v.iter().map(|&i| i as u32).collect(),
            bevy::mesh::Indices::U32(v) => v.clone(),
        };
        Some(Self {
            positions,
            normals,
            uvs,
            indices,
        })
    }

    /// Rebuild a renderable `Mesh` from the stored geometry.
    pub fn to_mesh(&self) -> Mesh {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};
        let n = self.positions.len() / 3;
        let positions: Vec<[f32; 3]> = self
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect();
        let normals: Vec<[f32; 3]> = if self.normals.len() == self.positions.len() {
            self.normals
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| [c[0], c[1], c[2]])
                .collect()
        } else {
            vec![[0.0, 1.0, 0.0]; n]
        };
        let uvs: Vec<[f32; 2]> = if self.uvs.len() == n * 2 {
            self.uvs.as_chunks::<2>().0.iter().map(|c| [c[0], c[1]]).collect()
        } else {
            vec![[0.0, 0.0]; n]
        };
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_indices(Indices::U32(self.indices.clone()));
        mesh
    }
}

/// Non-serialized marker: this entity's `Mesh3d` already reflects its
/// [`EditedMesh`]. The editor inserts it when writing `EditedMesh`; the
/// scene-load rehydrator only applies `EditedMesh` where it's absent, so
/// live editor baking isn't redone (or worse, re-allocated) every frame.
#[derive(Component)]
pub struct EditedMeshApplied;

/// Recompile the shader at `path` and re-resolve everything using it.
///
/// Sent by the code editor's **Compile** button and observed in
/// `renzora_shader_editor::hot_reload`, which already does this work when a
/// `.wgsl` changes on disk. The button exists because the watcher answers "the
/// file changed" and not "I am ready to see it": an editor buffer becomes a
/// saved file on every keystroke's autosave, and recompiling a shader mid-word
/// spends a pipeline rebuild on source the author has not finished typing.
///
/// Both sides communicate only through this type — no sibling crate deps.
#[derive(Event, Debug, Clone)]
pub struct ShaderCompileRequested {
    /// Absolute path to the `.wgsl`. Made project-relative by the observer,
    /// which is the form the material cache keys on.
    pub path: std::path::PathBuf,
}

/// Event fired when a model importer has pulled PBR material data out of a
/// source file and needs somewhere to persist it as a `.material` graph.
/// Importers (the import dialog and the viewport drop pipeline) trigger this
/// per extracted material; an observer in `renzora_shader::material` writes
/// a node-graph `.material` file. Both sides communicate only through this
/// type — no sibling crate deps.
#[derive(Event, Debug, Clone)]
pub struct PbrMaterialExtracted {
    /// Human-friendly name for the material; becomes the `.material` filename.
    pub name: String,
    /// Absolute path of the directory to write the `.material` file into.
    pub output_dir: std::path::PathBuf,
    /// Absolute path of the project root. Subscribers compute the
    /// project-relative `wgsl_path` link saved into the `.material` from
    /// this; left empty when there's no project context.
    pub project_root: std::path::PathBuf,
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// glTF emissive factor (RGB linear). Multiplied with `emissive_texture`
    /// when present; used as a constant when not.
    pub emissive: [f32; 3],
    /// Asset-relative URIs to the corresponding textures, e.g.
    /// `"models/car/textures/body_albedo.png"`. `None` if absent.
    pub base_color_texture: Option<String>,
    pub normal_texture: Option<String>,
    /// glTF metallic-roughness map. Channels: G = roughness, B = metallic.
    pub metallic_roughness_texture: Option<String>,
    /// Standalone roughness map (`r` → roughness) for sources that don't pack
    /// metallic-roughness into one image (OBJ `map_Pr`, USD).
    pub roughness_texture: Option<String>,
    /// Standalone metallic map (`r` → metallic).
    pub metallic_texture: Option<String>,
    pub emissive_texture: Option<String>,
    /// Ambient occlusion map (R channel only).
    pub occlusion_texture: Option<String>,
    /// glTF spec-gloss `specularGlossinessTexture` (RGB = specular color,
    /// A = glossiness). The material observer routes its inverted alpha
    /// channel into the `roughness` pin so per-pixel glossiness survives
    /// the spec-gloss → metal-rough conversion. `None` for metal-rough
    /// materials.
    pub specular_glossiness_texture: Option<String>,
    /// Standalone opacity/alpha map with no glTF metal-rough equivalent
    /// (legacy FBX `TransparentColor` / `TransparencyFactor`). The material
    /// observer samples its `r` channel into the `alpha` pin so cloud shells
    /// and cutouts that drive transparency through a dedicated grayscale mask
    /// punch through.
    pub opacity_texture: Option<String>,
    /// Standalone specular/reflectivity mask (legacy FBX `SpecularColor` /
    /// `ReflectionColor`). Routed into `metallic` (and its inverse into
    /// `roughness`) to approximate a pre-PBR specular map.
    pub specular_texture: Option<String>,
    /// Extended PBR channels (clearcoat, transmission, anisotropy, ior, …)
    /// from glTF `KHR_materials_*` / modern FBX / USD. Default for sources that
    /// only author base metallic-roughness.
    pub advanced: PbrAdvanced,
    /// glTF alpha behavior. The graph resolver maps this onto Bevy's
    /// `AlphaMode` so transparency renders correctly.
    pub alpha_mode: PbrAlphaMode,
    /// Alpha discard threshold for `Mask` mode. Ignored otherwise.
    pub alpha_cutoff: f32,
    /// `doubleSided` flag — render both faces (glass, foliage, fabric).
    pub double_sided: bool,
}

/// Mirrors glTF 2.0 `alphaMode`. Lives in core so the import event and the
/// material graph use a single shared enum without crate-cycle gymnastics.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[derive(Default)]
pub enum PbrAlphaMode {
    #[default]
    Opaque,
    Mask,
    Blend,
}

/// Extended/advanced PBR channels beyond the base metallic-roughness model —
/// the union of what Bevy's `StandardMaterial` can shade and what glTF
/// `KHR_materials_*` extensions (and modern FBX/USD) author. Importers fill in
/// whatever the source provides; the graph builder seeds the matching
/// `output/surface` pins and samples any textures into them.
///
/// Defaults mirror the glTF 2.0 spec so a material that omits a channel renders
/// identically to one that never had it (e.g. `ior = 1.5`, no clearcoat).
///
/// Serializable because an import converted in the companion process sends
/// its materials back to the editor as JSON.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PbrAdvanced {
    /// `KHR_materials_clearcoat` clearcoatFactor — strength of the lacquer layer.
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub clearcoat_texture: Option<String>,
    pub clearcoat_roughness_texture: Option<String>,
    pub clearcoat_normal_texture: Option<String>,
    /// `KHR_materials_transmission` transmissionFactor → `specular_transmission`.
    pub specular_transmission: f32,
    pub transmission_texture: Option<String>,
    /// Bevy diffuse transmission (translucent thin surfaces — leaves, paper).
    pub diffuse_transmission: f32,
    /// `KHR_materials_volume` — thickness of the refractive volume + textures.
    pub thickness: f32,
    pub thickness_texture: Option<String>,
    /// `KHR_materials_ior` — index of refraction (glass ≈ 1.5, water ≈ 1.33).
    pub ior: f32,
    /// `KHR_materials_volume` attenuation: how far light travels before being
    /// tinted by `attenuation_color`.
    pub attenuation_distance: f32,
    pub attenuation_color: [f32; 3],
    /// `KHR_materials_anisotropy` — brushed-metal directional highlight.
    pub anisotropy_strength: f32,
    pub anisotropy_rotation: f32,
    pub anisotropy_texture: Option<String>,
    /// `KHR_materials_specular` specularFactor → dielectric `reflectance`.
    pub reflectance: f32,
    /// `KHR_materials_unlit` — bypass lighting entirely (emissive-style flat
    /// shading). The graph builder switches to the unlit output when set.
    pub unlit: bool,
}

impl Default for PbrAdvanced {
    fn default() -> Self {
        Self {
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            clearcoat_texture: None,
            clearcoat_roughness_texture: None,
            clearcoat_normal_texture: None,
            specular_transmission: 0.0,
            transmission_texture: None,
            diffuse_transmission: 0.0,
            thickness: 0.0,
            thickness_texture: None,
            ior: 1.5,
            // Large finite sentinel rather than f32::INFINITY: the graph
            // serializes to JSON, which has no infinity literal and would
            // emit `null` — corrupting the value on reload. 1e37 is
            // effectively "no attenuation" for any real scene.
            attenuation_distance: 1.0e37,
            attenuation_color: [1.0, 1.0, 1.0],
            anisotropy_strength: 0.0,
            anisotropy_rotation: 0.0,
            anisotropy_texture: None,
            reflectance: 0.5,
            unlit: false,
        }
    }
}

impl PbrAdvanced {
    /// Returns `true` when no extended channel deviates from its default, so
    /// callers can skip emitting advanced nodes for plain metal-rough materials.
    pub fn is_default(&self) -> bool {
        self.clearcoat == 0.0
            && self.clearcoat_texture.is_none()
            && self.clearcoat_roughness_texture.is_none()
            && self.clearcoat_normal_texture.is_none()
            && self.specular_transmission == 0.0
            && self.transmission_texture.is_none()
            && self.diffuse_transmission == 0.0
            && self.thickness == 0.0
            && self.thickness_texture.is_none()
            && self.ior == 1.5
            && self.anisotropy_strength == 0.0
            && self.anisotropy_texture.is_none()
            && self.reflectance == 0.5
            && !self.unlit
    }

    /// Produce a copy with every texture path mapped through `f` — used by the
    /// import bridges to rewrite model-relative URIs to project-relative ones.
    pub fn rewrite_textures(&self, f: impl Fn(&Option<String>) -> Option<String>) -> Self {
        Self {
            clearcoat_texture: f(&self.clearcoat_texture),
            clearcoat_roughness_texture: f(&self.clearcoat_roughness_texture),
            clearcoat_normal_texture: f(&self.clearcoat_normal_texture),
            transmission_texture: f(&self.transmission_texture),
            thickness_texture: f(&self.thickness_texture),
            anisotropy_texture: f(&self.anisotropy_texture),
            attenuation_color: self.attenuation_color,
            ..self.clone()
        }
    }
}


/// Event fired when a file or folder is renamed/moved inside the project's
/// asset tree. Subscribers should patch any stored asset-relative references
/// from `old` to `new` (and, when `old` is a folder, any paths prefixed by it).
/// Paths are asset-relative (no leading project root, forward slashes).
#[derive(Event, Debug, Clone)]
pub struct AssetPathChanged {
    pub old: String,
    pub new: String,
    /// `true` when the moved item was a directory — consumers should perform
    /// prefix matching on stored paths. `false` matches the exact path.
    pub is_dir: bool,
}

impl AssetPathChanged {
    /// If `path` references the moved asset (or something under it when
    /// `is_dir`), return the rewritten path. Otherwise `None`.
    pub fn rewrite(&self, path: &str) -> Option<String> {
        if self.is_dir {
            if let Some(rest) = path.strip_prefix(&self.old) {
                let sep = rest.starts_with('/') || rest.is_empty();
                if sep {
                    return Some(format!("{}{}", self.new, rest));
                }
            }
            None
        } else if path == self.old {
            Some(self.new.clone())
        } else {
            None
        }
    }

    /// Rewrite every quoted reference to the moved asset inside a text file's
    /// contents, or `None` when there is nothing to change.
    ///
    /// For the files that store paths on disk rather than in a live component:
    /// a `.material` names its textures, a `.bsn` its models, a `.html` its
    /// images. Importing a model into the wrong folder and dragging it out used
    /// to leave every one of its materials pointing at textures in the folder it
    /// had just left.
    ///
    /// Only a path that fills a whole string literal, or for a folder begins
    /// one, is touched. A bare substring match would rewrite `props/rock` inside
    /// `props/rock_large/...` and inside prose that merely mentions the path.
    pub fn rewrite_text(&self, text: &str) -> Option<String> {
        if self.old.is_empty() || !text.contains(self.old.as_str()) {
            return None;
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        let mut changed = false;
        while let Some(at) = rest.find(self.old.as_str()) {
            let end = at + self.old.len();
            let quoted = rest[..at].ends_with(['"', '\'']);
            let closes = match rest[end..].chars().next() {
                Some('"' | '\'') => true,
                Some('/') => self.is_dir,
                _ => false,
            };
            out.push_str(&rest[..at]);
            if quoted && closes {
                out.push_str(&self.new);
                changed = true;
            } else {
                out.push_str(&self.old);
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        changed.then_some(out)
    }
}

#[cfg(test)]
mod asset_path_changed_tests {
    use super::AssetPathChanged;

    fn file(old: &str, new: &str) -> AssetPathChanged {
        AssetPathChanged { old: old.into(), new: new.into(), is_dir: false }
    }
    fn dir(old: &str, new: &str) -> AssetPathChanged {
        AssetPathChanged { old: old.into(), new: new.into(), is_dir: true }
    }

    #[test]
    fn file_rename_is_exact_match_only() {
        let ev = file("scenes/main.bsn", "scenes/level1.bsn");
        assert_eq!(ev.rewrite("scenes/main.bsn").as_deref(), Some("scenes/level1.bsn"));
        assert_eq!(ev.rewrite("scenes/other.bsn"), None);
    }

    /// A file rename must not act as a prefix match, or renaming `main.bsn`
    /// would also rewrite `main.bsn.bak` — and these paths are written straight
    /// back into `project.toml`.
    #[test]
    fn file_rename_does_not_match_by_prefix() {
        let ev = file("scenes/main", "scenes/level1");
        assert_eq!(ev.rewrite("scenes/main.bsn"), None);
    }

    #[test]
    fn dir_rename_rewrites_contents() {
        let ev = dir("scenes", "levels");
        assert_eq!(ev.rewrite("scenes/main.bsn").as_deref(), Some("levels/main.bsn"));
        assert_eq!(ev.rewrite("scenes").as_deref(), Some("levels"));
    }

    /// `scenes2/` is not inside `scenes/`, so a folder rename must leave it be.
    #[test]
    fn dir_rename_respects_path_boundaries() {
        let ev = dir("scenes", "levels");
        assert_eq!(ev.rewrite("scenes2/main.bsn"), None);
    }

    /// The case that motivated `rewrite_text`: a model folder dragged out of
    /// the folder it was imported into, with its materials naming textures by
    /// their full project path.
    #[test]
    fn text_rewrite_follows_a_moved_folder() {
        let ev = dir("models/Running/Bistro", "models/Bistro");
        let text = r#"{"TexturePath": "models/Running/Bistro/textures/a.rmip"}"#;
        assert_eq!(
            ev.rewrite_text(text).as_deref(),
            Some(r#"{"TexturePath": "models/Bistro/textures/a.rmip"}"#)
        );
    }

    #[test]
    fn text_rewrite_handles_bsn_and_html_quoting() {
        let ev = file("models/a.glb", "props/a.glb");
        assert_eq!(
            ev.rewrite_text(r#"(model_path:Some("models/a.glb"))"#).as_deref(),
            Some(r#"(model_path:Some("props/a.glb"))"#)
        );
        assert_eq!(
            ev.rewrite_text("<img src='models/a.glb'>").as_deref(),
            Some("<img src='props/a.glb'>")
        );
    }

    /// Neither a sibling with a longer name nor an unquoted mention is a
    /// reference to the moved asset.
    #[test]
    fn text_rewrite_only_touches_whole_quoted_paths() {
        let ev = dir("props/rock", "props/stone");
        assert_eq!(ev.rewrite_text(r#""props/rock_large/a.rmip""#), None);
        assert_eq!(ev.rewrite_text("see props/rock/a.rmip for details"), None);
        let ev = file("models/a.glb", "props/a.glb");
        assert_eq!(ev.rewrite_text(r#""models/a.glb.bak""#), None);
        assert_eq!(ev.rewrite_text(r#""models/a.glb/x""#), None);
    }

    #[test]
    fn text_rewrite_replaces_every_occurrence() {
        let ev = dir("old", "new");
        let text = r#"["old/a.png", "keep/old/b.png", "old/c.png"]"#;
        assert_eq!(
            ev.rewrite_text(text).as_deref(),
            Some(r#"["new/a.png", "keep/old/b.png", "new/c.png"]"#)
        );
    }
}

#[cfg(test)]
mod default_tests {
    use super::{EntityGroup, PbrAlphaMode};

    #[test]
    fn entity_group_default_is_empty_string() {
        // The `<for>` matcher short-circuits on empty groups; keep the default
        // empty so an ungrouped entity is never accidentally a member.
        let g = EntityGroup::default();
        assert!(g.group.is_empty());
    }

    #[test]
    fn pbr_alpha_mode_default_is_opaque() {
        assert_eq!(PbrAlphaMode::default(), PbrAlphaMode::Opaque);
    }
}

/// Serializable marker for an imported 3D model (GLTF/GLB).
///
/// Stored on the parent entity; the actual `SceneRoot` is a child.
/// On scene load, the runtime rehydrates by re-loading the model from `model_path`.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct MeshInstanceData {
    /// Asset-relative path to the GLB/GLTF file (e.g. `models/chair.glb`).
    pub model_path: Option<String>,
}

/// Distance-LOD configuration for a [`MeshInstanceData`] model.
///
/// The exporter bakes simplified variants beside each model
/// (`models/chair_lod1.glb`, `_lod2`, …). When variants exist for a model —
/// packed in the rpak or loose on disk — the runtime spawns them as sibling
/// subtrees and tags every mesh with a `VisibilityRange` band, so Bevy
/// crossfades between detail levels by camera distance. This component tunes
/// the bands; models without it use the defaults below. Every field is
/// `#[reflect(default)]` so scenes saved before a field existed still load.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct MeshLod {
    /// Master switch — `false` renders only the base model, full detail at any
    /// distance, even when LOD files exist.
    #[serde(default = "default_true")]
    #[reflect(default = "default_true")]
    pub enabled: bool,
    /// Outer edge of each detail band in world units: the base mesh shows up
    /// to `distances[0]`, LOD1 up to `distances[1]`, and so on. When more LOD
    /// files exist than entries here, extra bands extend geometrically past
    /// the last entry.
    #[serde(default = "default_lod_distances")]
    #[reflect(default = "default_lod_distances")]
    pub distances: Vec<f32>,
    /// Width of the dithered crossfade between adjacent bands, in world
    /// units. `0` switches levels abruptly — one atomic swap, computed
    /// CPU-side. (A flash once blamed on this dither turned out to be the
    /// texture tier streamer writing not-yet-loaded images into materials;
    /// with those swaps load-gated, the crossfade default is back.)
    #[serde(default = "default_lod_crossfade")]
    #[reflect(default = "default_lod_crossfade")]
    pub crossfade: f32,
    /// Distance beyond which the model vanishes entirely. `0` = never cull —
    /// the lowest LOD stays visible to the horizon.
    #[serde(default)]
    #[reflect(default)]
    pub cull_distance: f32,
}

/// Keep a model as ordinary geometry: put on a model (or any entity above one)
/// and nothing under it renders as virtual geometry, whatever `.rvg` files
/// exist. See `renzora_virtual_geometry`.
///
/// Here rather than in that crate so a scene carrying it still loads in a game
/// exported without the virtual geometry renderer.
#[derive(Component, Clone, Copy, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::core::components"]
pub struct StandardGeometry;

fn default_true() -> bool {
    true
}
fn default_lod_distances() -> Vec<f32> {
    vec![40.0, 100.0, 220.0]
}
fn default_lod_crossfade() -> f32 {
    5.0
}

impl Default for MeshLod {
    fn default() -> Self {
        Self {
            enabled: true,
            distances: default_lod_distances(),
            crossfade: default_lod_crossfade(),
            cull_distance: 0.0,
        }
    }
}


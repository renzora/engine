# UI API

The UI layer holds what a UI is, as data: the canvas a UI is laid out on, each UI element as the markup that describes it, and filled 2D shapes. Shapes are part of it because a 2D level piece and a UI element are drawn as the same thing: a script can spawn a health ring, a slanted banner or a glowing pickup marker, and read or change any of it. The UI framework that lays these out, builds widgets and draws them is beside it under the same name, `renzora::ui`, when the UI is compiled in. Game UI is made in the editor; see [Game UI](/docs/r1-alpha8/gameplay/game-ui). Shapes are made and edited there too; see [2D](/docs/r1-alpha8/world/2d).

**Crate:** `renzora_ui_api` · **Plugins and scripts:** `renzora::ui`

## Canvases

| Name | Kind | What it is |
|---|---|---|
| `renzora::ui::UiCanvas` | component | The root of a UI: its reference resolution (`reference_width`, `reference_height`), draw order (`sort_order`), when it shows (`visibility_mode`: `always`, `play_only`, `editor_only`), whether it is on the screen or on a plane in the world (`render_space`), how a world one is drawn (`render_mode`: `texture` or `mesh`) and whether the scene's lights shade it (`lit`), and how it scales to the window (`scale_mode`). Saved in scenes |
| `renzora::ui::CanvasScaleMode` | enum | `Fit` (the design box scales as one piece, the default), `Expand` (layout re-flows to the window), `Constant` (one authored pixel is one screen pixel) |
| `UiCanvas::scale_mode` | method | The canvas's mode, parsed from the stored text. A world canvas is always `Constant` |
| `UiCanvas::is_world` | method | Whether the canvas is drawn on a plane in the world |
| `CanvasScaleMode::scale_for` | method | The factor a canvas's authored pixels are drawn at for a given target size |

## Elements

A UI element in a scene is saved as the markup that describes it, and nothing else: its layout, colours, text, hover styles and events are built from that markup whenever it changes. Its children are the entity's children.

| Name | Kind | What it is |
|---|---|---|
| `renzora::ui::UiMarkup` | component | One element: its `tag` (`node`, `text`, `button`, `image`, or a widget such as `dropdown`), its `attrs` in the order written, and its `text`. Saved in scenes |
| `renzora::ui::UiAttr` | struct | One `key="value"` attribute. A `hover:` or `pressed:` prefix stays part of the key |
| `UiMarkup::new`, `get`, `set` | methods | Make an element, read an attribute, or set one (in place if it is already there, so the order is kept) |

```rust
use bevy::prelude::*;
use renzora::ui::UiMarkup;

fn warning_label(commands: &mut Commands, canvas: Entity) {
    let mut label = UiMarkup::new("text");
    label.set("font_color", "#F59E0B");
    label.text = "Low fuel".into();
    commands.spawn((Name::new("warning"), label, ChildOf(canvas)));
}
```

## Shapes

| Name | Kind | What it is |
|---|---|---|
| `renzora::ui::shape::Shape2d` | component | A filled 2D shape. Brings `Transform` and `Visibility` with it. Saved in scenes |
| `renzora::ui::shape::Shape2dKind` | enum | `Rectangle`, `Ellipse`, `RegularPolygon`, `Star`, `Skew`, `Chamfer` (cut corners), `Arc` (a pie slice or a band of a ring) and `Polygon` (free points) |

| Name | Kind | What it is |
|---|---|---|
| `renzora::ui::shape::Shape2d` | component | A filled 2D shape. Brings `Transform` and `Visibility` with it. Saved in scenes |
| `renzora::ui::shape::Shape2dKind` | enum | `Rectangle`, `Ellipse`, `RegularPolygon`, `Star`, `Skew`, `Chamfer` (cut corners), `Arc` (a pie slice or a band of a ring) and `Polygon` (free points) |

Every kind but `Polygon` is sized by `size`, in world units. The kind's own settings are fields on `Shape2d`:

| Field | Used by | What it does |
|---|---|---|
| `sides` | `RegularPolygon`, `Star` | Corners, or star points |
| `star_depth` | `Star` | How far in the notches go, 0 to 1 |
| `skew` | `Skew` | How far the sides lean, in degrees |
| `chamfer` | `Chamfer` | How much each corner is cut: top-left, top-right, bottom-right, bottom-left |
| `arc_start` | `Arc` | Where the slice starts, in degrees from the top, clockwise |
| `arc_sweep` | `Arc` | How far round it goes, in degrees |
| `arc_inner` | `Arc` | How far it is hollowed out, as a share of the radius: 0 is a pie slice. A band stops just short of a whole turn; a whole ring is an `Ellipse` with only a stroke |
| `angle` | `RegularPolygon`, `Star` | Turns the outline inside its size: 30 lays a hexagon flat |
| `corner_radius` | all but `Ellipse`, `Arc` and `Polygon` | Rounds every corner |
| `corners` | `Rectangle` | `Some(Vec4)` rounds each corner its own way, top left, top right, bottom right, bottom left, in place of `corner_radius`: a card rounded only along its top, a tab |
| `points`, `curves` | `Polygon` | The outline, and how it bends at each point |

`Shape2d::rect(size)` and `Shape2d::polygon(points)` build the two commonest shapes, and `Shape2d::default()` is a 100 by 100 white square.

```rust
use bevy::prelude::*;
use renzora::ui::shape::{Shape2d, Shape2dKind};
use renzora::ScriptCtx;

fn spawn_banner(ctx: &mut ScriptCtx, position: Vec3) {
    let mut banner = Shape2d { kind: Shape2dKind::Skew, size: Vec2::new(220.0, 64.0), skew: 14.0, ..default() };
    banner.color = [0.49, 0.23, 0.93, 1.0];
    ctx.world().spawn((Name::new("banner"), Transform::from_translation(position), banner));
}
```

## Shape paint

| Name | Kind | What it is |
|---|---|---|
| `renzora::ui::shape::ShapeGradient` | struct | The fill's gradient: `kind`, `angle` (degrees, counter-clockwise from pointing right), and either `end_color` (from the fill colour to it) or `stops` |
| `renzora::ui::shape::GradientKind` | enum | `None`, `Linear`, `Radial`, `Conic` |
| `renzora::ui::shape::GradientStop` | struct | One colour of a gradient and its `position`, 0 to 1 |
| `renzora::ui::shape::ShapeStroke` | struct | An outline of `width`, `Inside`, `Center` or `Outside` the edge, in a colour or its own `gradient`. A `gap` above 0 breaks it into dashes `dash` long; `round_dashes` rounds their ends, and with a `dash` of 0 makes dots |
| `renzora::ui::shape::StrokeAlign` | enum | Which side of the edge a stroke sits on |
| `renzora::ui::shape::ShapeGlow` | struct | A soft light round the shape: `size`, `color` |
| `renzora::ui::shape::ShapeShadow` | struct | A drop shadow: `offset`, `blur`, `color`, and `inset` to cast it inside the shape instead (a well, a pressed button). `Shape2d::shadow` is the first; `more_shadows` adds more, up to `MAX_SHADOWS` in all |
| `renzora::ui::shape::MAX_GRADIENT_STOPS` | constant | The most stops a gradient draws, 8 |
| `renzora::ui::shape::MAX_SHADOWS` | constant | The most shadows a shape draws, 4 |

Colours are sRGB with straight alpha, as `[r, g, b, a]`. Each effect has an `enabled` switch and is off by default. `opacity` fades the whole shape with its effects.

```rust
use bevy::prelude::*;
use renzora::ui::shape::{GradientKind, GradientStop, Shape2d};

fn glowing_button() -> Shape2d {
    let mut shape = Shape2d::rect(Vec2::new(270.0, 70.0));
    shape.corner_radius = 12.0;
    shape.gradient.kind = GradientKind::Linear;
    shape.gradient.angle = 0.0;
    shape.gradient.stops = vec![
        GradientStop::new([0.49, 0.23, 0.93, 1.0], 0.0),
        GradientStop::new([0.75, 0.15, 0.83, 1.0], 0.55),
        GradientStop::new([0.86, 0.15, 0.47, 1.0], 1.0),
    ];
    shape.glow.enabled = true;
    shape.glow.size = 22.0;
    shape.glow.color = [0.66, 0.33, 0.97, 0.55];
    shape
}
```

## Outline geometry

| Name | Kind | What it is |
|---|---|---|
| `Shape2d::outline` | method | The outline as points in the entity's frame, counter-clockwise, rounded corners and curves included |
| `Shape2d::bounds` | method | The outline's bounding box |
| `Shape2d::reach` | method | How far past the outline the glow, stroke and shadows draw |
| `Shape2d::to_polygon` | method | The same shape as free points, ready to edit one by one |
| `renzora::ui::shape::outline::contains` | function | Whether a point is inside an outline |

## Drawing shapes

| Name | Kind | What it is |
|---|---|---|
| `renzora::ui::shape::ShapeTexture` | component | An image to fill the shape with, given as a loaded handle. Wins over the `texture` path on `Shape2d`. Not saved: it is for images made or loaded at run time |
| `renzora::ui::shape::ShapeTexturePremultiplied` | component | The `ShapeTexture`'s colours are premultiplied by its alpha, as a camera drawing over a clear picture leaves them, so soft edges are not darkened. In the 3D scene (`ShapeIn3d`) the shape is blended premultiplied, which keeps additive light drawn into the picture (sparks, glows) that has colour but no coverage. Insert it with the texture. Not saved |
| `renzora::ui::shape::ShapeClip` | component | A world-space rectangle the shape is cut to, edges smoothed (in the shape's own frame when it has `ShapeIn3d`). Not saved |
| `renzora::ui::shape::ShapeClipRadius` | component | Rounds a `ShapeClip`'s corners by this radius, in the clip's units. Game UI sets it on whatever a rounded box clips, so a picture in a rounded card follows the card's corners. Not saved |
| `renzora::ui::shape::ShapeClipOutline` | component | A mask: an outline, in the `ShapeClip`'s units and frame, the shape is cut to the inside of as well (up to 256 points). Game UI sets it on whatever a shaped box (hexagon, star, polygon) clips. Not saved |
| `renzora::ui::shape::ShapeFilter` | component | A colour filter over everything the shape draws: `saturation` (0 grey, 1 unchanged) and `brightness` (a multiplier). `then` stacks two, `apply` filters a linear colour the same way the shader does. Game UI sets it from a box's `filter`. Not saved |
| `renzora::ui::shape::ShapeBackdrop` | component | Frosted glass: the shape's fill is laid over `image`, a copy of what is behind, blurred by `blur` camera pixels (0 is sharp) and coloured by `filter`. The shape's `blend` mixes it with that picture. 2D shapes only. Game UI sets it from a box's `backdrop_filter`, and from a `mix_blend_mode` ending in `game`. Not saved |
| `renzora::ui::shape::BackdropCapture` | component | On a 2D camera: before it draws, keep a copy of what the `source` camera drew this frame in `image`, full size with blurred mips below it (made and sized by the shape renderer). The source must draw first, as a camera ordered after it on the same target does. Not saved |
| `renzora::ui::shape::ShapeBlend` | enum | How a shape mixes with what is under it (`Shape2d::blend`): `Normal`, `Add`, `Multiply`, `Screen`, `Darken`, `Lighten`, `Overlay`, `Difference`. The GPU blends it into what is already drawn; `Overlay` and `Difference` need a `ShapeBackdrop` and draw normally without one, and with one every mode mixes with the backdrop instead. A shape in 3D draws normally. `parse` takes CSS names |
| `renzora::ui::shape::ShapeIn3d` | component | Draw the shape in the 3D scene, with the same material and shader. `sort_point` (in the shape's own frame) is where its distance from the camera is measured, and `sort_bias` is added to it, larger drawing on top: shapes lying in one plane give the same point and stack by bias. `lit` shades it by the scene's lights as a matte card. Drawn only in a build with 3D rendering. Not saved |
| `renzora::ui::shape::centre_mesh_on` | function | Make a point the centre of a mesh's bounds without changing what it draws (two unused vertices), which is where a 3D camera sorts a blended mesh from. How the glyph meshes on a sign sort from the sign's centre like its shapes |
| `renzora::ui::shape::ShapeTextureRegion` | component | The part of the texture each repeat shows (`uv_start` to `uv_end`, 0 to 1; a start past the end flips that axis), and an optional `ShapeSlice`. How a sprite-sheet frame or a cropped image is drawn. Not saved |
| `renzora::ui::shape::ShapeSlice` | struct | A nine-slice for `ShapeTextureRegion`: border widths in world units (`border`) and as a share of the region (`border_uv`), each left, top, right, bottom, and how long one copy of the edges and the middle is (`sides_repeat`, `center_repeat`; 0 stretches) |
| `renzora::ui::shape::ShapeBuildSet` | system set | Where shapes are turned into meshes and materials, in `PostUpdate` before transforms propagate. Change a `Shape2d` before it to see the change the same frame |
| `renzora::ui::shape::ShapeLateBuildSet` | system set | A second build pass late in `PostUpdate`, before asset events go out. A system that can only change a `Shape2d` after transforms propagate (for example from a UI layout) orders itself before this one to still see the change the same frame. A shape is built at most once a frame |
| `renzora::ui::shape::ShapeOutlineOnly` | component | The shape is only an outline its owner draws (a game UI element's box is painted in it). The renderer builds nothing for it, and the Shape 2D card shows only its kind, corners and points. Not saved |
| `renzora::ui::shape::ShapeFrame` | component | `to_world`: where a shape whose entity has no `Transform` sits in the 2D view, used by the point editor. `drawn_on`: the render layers and world scale of the camera that draws its owner, so the handles are drawn over it. Not saved |
| `renzora::ui::shape::ShapePointsEditing` | component | On an outline-only shape while its points are being edited (Edit Points on the Shape 2D card). Its points show only then; removing it ends the editing, which is when game UI fits the element's box to the outline. Editor state, not saved |
| `renzora::ui::shape::ShapeRenderer` | resource | Present when the shape renderer is installed. Game UI is drawn with shapes only when it is |

```rust
use bevy::prelude::*;
use renzora::ui::shape::{Shape2d, ShapeClip, ShapeTexture};

fn portrait(commands: &mut Commands, picture: Handle<Image>, window: Rect) {
    let mut frame = Shape2d::rect(Vec2::new(128.0, 128.0));
    frame.corner_radius = 16.0;
    frame.texture_size = Vec2::new(128.0, 128.0);
    frame.texture_offset = Vec2::new(64.0, -64.0);
    commands.spawn((frame, ShapeTexture(picture), ShapeClip(window)));
}
```

# Shapes API

The shapes layer holds filled 2D shapes as data: what outline a shape has, how it is filled, and the stroke, glow and shadows round it. The same component paints 2D level art and game UI, so a script can spawn a health ring, a slanted banner or a glowing pickup marker, and read or change any of it. The shapes themselves are made and edited in the editor; see [2D](/docs/r1-alpha8/world/2d).

**Crate:** `renzora_shape_api` · **Plugins and scripts:** `renzora::shape`

## The shape

| Name | Kind | What it is |
|---|---|---|
| `renzora::shape::Shape2d` | component | A filled 2D shape. Brings `Transform` and `Visibility` with it. Saved in scenes |
| `renzora::shape::Shape2dKind` | enum | `Rectangle`, `Ellipse`, `RegularPolygon`, `Star`, `Skew`, `Chamfer` (cut corners) and `Polygon` (free points) |

Every kind but `Polygon` is sized by `size`, in world units. The kind's own settings are fields on `Shape2d`:

| Field | Used by | What it does |
|---|---|---|
| `sides` | `RegularPolygon`, `Star` | Corners, or star points |
| `star_depth` | `Star` | How far in the notches go, 0 to 1 |
| `skew` | `Skew` | How far the sides lean, in degrees |
| `chamfer` | `Chamfer` | How much each corner is cut: top-left, top-right, bottom-right, bottom-left |
| `angle` | `RegularPolygon`, `Star` | Turns the outline inside its size: 30 lays a hexagon flat |
| `corner_radius` | all but `Ellipse` and `Polygon` | Rounds every corner |
| `points`, `curves` | `Polygon` | The outline, and how it bends at each point |

`Shape2d::rect(size)` and `Shape2d::polygon(points)` build the two commonest shapes, and `Shape2d::default()` is a 100 by 100 white square.

```rust
use bevy::prelude::*;
use renzora::shape::{Shape2d, Shape2dKind};
use renzora::ScriptCtx;

fn spawn_banner(ctx: &mut ScriptCtx, position: Vec3) {
    let mut banner = Shape2d { kind: Shape2dKind::Skew, size: Vec2::new(220.0, 64.0), skew: 14.0, ..default() };
    banner.color = [0.49, 0.23, 0.93, 1.0];
    ctx.world().spawn((Name::new("banner"), Transform::from_translation(position), banner));
}
```

## Paint

| Name | Kind | What it is |
|---|---|---|
| `renzora::shape::ShapeGradient` | struct | The fill's gradient: `kind`, `angle` (degrees, counter-clockwise from pointing right), and either `end_color` (from the fill colour to it) or `stops` |
| `renzora::shape::GradientKind` | enum | `None`, `Linear`, `Radial`, `Conic` |
| `renzora::shape::GradientStop` | struct | One colour of a gradient and its `position`, 0 to 1 |
| `renzora::shape::ShapeStroke` | struct | An outline of `width`, `Inside`, `Center` or `Outside` the edge, in a colour or its own `gradient` |
| `renzora::shape::StrokeAlign` | enum | Which side of the edge a stroke sits on |
| `renzora::shape::ShapeGlow` | struct | A soft light round the shape: `size`, `color` |
| `renzora::shape::ShapeShadow` | struct | A drop shadow: `offset`, `blur`, `color`. `Shape2d::shadow` is the first; `more_shadows` adds more, up to `MAX_SHADOWS` in all |
| `renzora::shape::MAX_GRADIENT_STOPS` | constant | The most stops a gradient draws, 8 |
| `renzora::shape::MAX_SHADOWS` | constant | The most shadows a shape draws, 4 |

Colours are sRGB with straight alpha, as `[r, g, b, a]`. Each effect has an `enabled` switch and is off by default. `opacity` fades the whole shape with its effects.

```rust
use bevy::prelude::*;
use renzora::shape::{GradientKind, GradientStop, Shape2d};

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
| `renzora::shape::outline::contains` | function | Whether a point is inside an outline |

## Drawing

| Name | Kind | What it is |
|---|---|---|
| `renzora::shape::ShapeTexture` | component | An image to fill the shape with, given as a loaded handle. Wins over the `texture` path on `Shape2d`. Not saved: it is for images made or loaded at run time |
| `renzora::shape::ShapeClip` | component | A world-space rectangle the shape is cut to, edges smoothed. Not saved |
| `renzora::shape::ShapeBuildSet` | system set | Where shapes are turned into meshes and materials, in `PostUpdate` before transforms propagate. Change a `Shape2d` before it to see the change the same frame |
| `renzora::shape::ShapeLateBuildSet` | system set | A second build pass late in `PostUpdate`, before asset events go out. A system that can only change a `Shape2d` after transforms propagate (for example from a UI layout) orders itself before this one to still see the change the same frame. A shape is built at most once a frame |
| `renzora::shape::ShapeOutlineOnly` | component | The shape is only an outline its owner draws (a game UI element's box is painted in it). The renderer builds nothing for it, and the Shape 2D card shows only its kind, corners and points. Not saved |
| `renzora::shape::ShapeFrame` | component | `to_world`: where a shape whose entity has no `Transform` sits in the 2D view, used by the point editor. `drawn_on`: the render layers and world scale of the camera that draws its owner, so the handles are drawn over it. Not saved |
| `renzora::shape::ShapePointsEditing` | component | On an outline-only shape while its points are being edited (Edit Points on the Shape 2D card). Its points show only then; removing it ends the editing, which is when game UI fits the element's box to the outline. Editor state, not saved |
| `renzora::shape::ShapeRenderer` | resource | Present when the shape renderer is installed. Game UI is drawn with shapes only when it is |

```rust
use bevy::prelude::*;
use renzora::shape::{Shape2d, ShapeClip, ShapeTexture};

fn portrait(commands: &mut Commands, picture: Handle<Image>, window: Rect) {
    let mut frame = Shape2d::rect(Vec2::new(128.0, 128.0));
    frame.corner_radius = 16.0;
    frame.texture_size = Vec2::new(128.0, 128.0);
    frame.texture_offset = Vec2::new(64.0, -64.0);
    commands.spawn((frame, ShapeTexture(picture), ShapeClip(window)));
}
```

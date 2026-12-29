# Game UI

Game UI is everything your players see on top of the game: health bars, score counters, menus, buttons and pop-ups. In Renzora you write it as small `.html` **UI templates**, put each one on a **UI Canvas**, and bring it to life from a script.

If you have ever written a web page this will feel familiar. If you haven't, the examples are short enough to copy and change.

## Your first UI

1. Right-click in the **Assets** panel and choose **New > UI Template**. Name it, for example `hud.html`. The new file already holds a starter `<template>` to build on.
2. In the **Hierarchy**, click **Add Entity** and pick **UI Canvas**.
3. With the canvas selected, find **UI Template** in the Inspector and pick your file in the **Import HTML** slot. (Or press **+** in the empty slot to create a new template named after the canvas, in your project's `ui/` folder.)

The UI appears in the viewport, and its elements appear under the canvas in the **Hierarchy**. Importing copies the file into the scene: from then on you change the UI there (select an element, or press **Edit as HTML**), and editing the `.html` file does not change the canvas. **Ctrl+Z** takes an import back.

![A selected UI Canvas in the Inspector, with a template in the UI Template slot](/docs/r1-alpha9/images/ui-canvas-inspector.png)

You lay UI out in the **Scene** workspace, in the same viewport as the rest of the scene: the UI is drawn over it exactly as the game draws it. Click an element to select it, then drag it, pull its handles to resize it or the round handle above it to turn it. A click where the UI paints nothing goes through to the scene behind. The **UI Widgets** palette is the tab behind the **Hierarchy**. The **Game UI** button on the viewport's toolbar (`Ctrl+U`) hides the UI while you work on the scene. It is one switch for the 2D and 3D views.

## What a template looks like

A template is one `<template>` holding a tree of tags. Each tag becomes one box on screen. This is a small HUD with a title and a red health bar:

```html
<template>
    <node
        position="absolute" top="24px" left="24px"
        flex_direction="column" row_gap="8px"
        padding="16px" width="280px"
        background="#11151C" border_radius="12px"
    >
        <text font_size="18" font_color="#FFFFFF">Vitals</text>
        <node width="100%" height="14px" background="#1B2233" border_radius="999px">
            <node name="health_fill" width="72%" height="100%" background="#E74C3C" border_radius="999px" />
        </node>
        <text name="score" font_size="14" font_color="#FFFFFF">Score: 0</text>
    </node>
</template>
```

The tags you will use most:

| Tag | What it is |
|---|---|
| `<node>` | A box. Your main building block for layout and backgrounds. |
| `<text>` | Words on screen. |
| `<image src="...">` | A picture from your project. It sits inside the box's border and padding, fitted without stretching and centred; `image_mode="stretch"` fills the space instead. |
| `<button>` | Something the player can click. |
| `<input>` | A text field the player can type into. |
| `<icon name="...">` | A small icon. |

Layout attributes work like CSS flexbox: `flex_direction`, `align_items`, `justify_content`, `row_gap`, `padding`, `margin`, `width`, `height`, `position`, `top`, `left` and so on. Sizes take `px`, `%` or `auto`. Every attribute needs a value in quotes (`key="value"`).

Give a tag a `name="..."` and the box gets that name, which is how a script finds it later.

Text takes the usual HTML character references: `Click &amp; drag`, `&lt;`, `&gt;`, `&quot;`, `&nbsp;`, or a number such as `&#9829;`. A plain `&` works too.

`padding`, `margin`, `border` and `border_radius` take one, two or four values, as in CSS: `padding="4px 12px"` is 4px top and bottom and 12px left and right, and four values go `top right bottom left`. For `border_radius` the four are corners, `top-left top-right bottom-right bottom-left`, so `border_radius="12px 12px 0px 0px"` rounds only the top of a card; its children are clipped to the same corners.

### Hover and press styles

Prefix an attribute with `hover:` or `pressed:` to change it while the pointer is over the box or pressing it:

```html
<button padding="10px 22px" border_radius="6px"
        background="#5B9CF5" hover:background="#7BB0FF" pressed:background="#2E9E5B">
    <text font_size="14" font_color="#FFFFFF">Play</text>
</button>
```

### Shapes, gradients and glow

Every box is a rectangle unless you give it a `shape`. A shaped box keeps its size, padding and children, and draws its `background`, `gradient`, `border`, `border_color`, `border_radius` and `shadow` as that shape instead:

| `shape="..."` | What you get |
|---|---|
| `hexagon` / `hexagon flat` | A hexagon with a point on top, or a flat edge on top |
| `diamond` | A diamond touching the middle of each side |
| `octagon` | A box with all four corners cut evenly |
| `chamfer 12px` | Every corner cut by 12px |
| `chamfer 16px 0 16px 0` | Cuts per corner: top-left, top-right, bottom-right, bottom-left |
| `skew 14deg` | A slanted tab or banner; a negative angle leans the other way |
| `polygon 5` | A regular polygon with that many sides (3 to 16) |
| `star 5` / `star 5 40%` | A star with that many points (3 to 8), and how deep its notches go |
| `ellipse` | The oval that fills the box (a circle when the box is square) |
| `polygon(50% 0%, 100% 100%, 0% 100%)` | Any outline, written as in CSS `clip-path`: each point as percentages of the box across and down from its top-left corner |
| `rect` | A plain box, useful for the glow and gradient frame below |

`border_radius` rounds a shape's corners. Hover and press colours work on shapes too.

#### Editing a shape's points

A UI element with a `shape` has a **Shape 2D** card in the Inspector. The card holds the element's outline: its kind, its corner rounding and cuts, and its points. The element's own colours, border, glow and shadow still paint it, so the card shows no paint settings. You can also add a Shape 2D card to any UI element that has no `shape`.

To bend an outline into something of your own, select the element in the 2D view, press **Edit Points** on its Shape 2D card or pick one of the point tools on the viewport toolbar (Edit, Add Point, Curve, Delete Point), then drag the points as you would on any 2D shape. Until then the point tools show but none is lit, and the element moves and resizes as a box. You can add points on an edge, curve them, or remove them. While you edit, the element's selection box, its handles and the hover outlines are hidden, and a click inside the box that misses every point does nothing, so a near miss never drags the element away. A small bar above the outline has a ✓, which keeps your edits, and a ✕, which puts the outline back as it was when you pressed Edit Points (as one undo step). Its size still comes from the layout: the points stretch with the box, so a button whose label grows keeps its outline.

Editing ends when you press ✓ or ✕, **Done Editing Points** on the card, `Esc` or `Enter`, or select something else. The element's box is then fitted to the outline: a point dragged outside the box grows it, so the new part can be clicked and the layout makes room for it, and the outline stays exactly where you left it. The fit is its own undo step. Only an element placed by coordinates (`position="absolute"` with `left` and `top` in pixels, not rotated or scaled) is fitted; one laid out by its parent keeps its box.

The HTML view writes an edited outline back as `polygon(...)`. A curved point is followed by how it bends: `auto`, or `smooth`/`corner` and its two handles as percentages (`in x, in y, out x, out y`):

```html
<button width="200px" height="60px" background="#2563EB"
        shape="polygon(0% 0%, 100% 0%, 90% 100% auto, 10% 100% auto)">
    <text>Play</text>
</button>
```

A few attributes work on any box, shaped or not:

| Attribute | Example | What it does |
|---|---|---|
| `gradient` | `"linear 135deg #7C3AED #EC4899"` / `"radial #FFF #000"` | A gradient fill. Angles follow CSS: 0deg points up, 90deg right. |
| `border_gradient` | `"linear 90deg #F5D27A #8B5A1C"` | A gradient frame, as wide as `border`. |
| `border_style` | `"dashed"` | `dashed` or `dotted` breaks the border into dashes or round dots, sized from its width, on plain and shaped boxes alike. `border_dash="12px 6px"` gives the dash and the gap yourself. Every sharp corner gets a dash centred on it and each edge a whole number of them, as in CSS; a rounded or curved outline is dashed evenly all the way round. Needs one width and colour on every side. |
| `glow` | `"18px #8B5CF6"` | A soft coloured light around the box. |
| `shadow` | `"0px 6px 16px #00000088"` | A drop shadow: x, y, blur, then colour. Several are separated by commas, and one starting `inset` (`"inset 0px 3px 10px #000000AA"`) is cast inside the box instead, for a well, a slot or a pressed button. Four shadows at most in all. |
| `rotate` | `"45deg"` | Turns the box and everything in it. |
| `scale` | `"1.2"` | Grows or shrinks the box and everything in it. |
| `text_shadow` | `"(2,3) #000000AA"` | A shadow behind a `<text>`. |
| `text_outline` | `"2px #1A0B2E"` | A stroke round every letter, behind the text and in front of its shadow. Clean up to about 4px. |
| `text_gradient` | `"linear 180deg #FFF1C2 #E9B949 55% #8A5A12"` | Fills the letters with a gradient laid across the whole block of text, in place of `font_color`: written like `gradient`, so `180deg` runs top to bottom. On a world sign in mesh mode each letter takes the colour at its centre. |
| `font` | `"Rajdhani"` / `"fonts/Rajdhani-Bold.ttf"` | A `<text>` in its own typeface: a family name, picked by `font_weight` from the fonts your project has, or one `.ttf` / `.otf` file. Without it, text uses the project's Game UI Font. |
| `opacity` | `"0.6"` / `"60%"` | Fades the box and everything inside it. |
| `filter` | `"grayscale(1) brightness(0.6)"` | A colour filter over the box and everything inside it (pictures, frames, glows and text): `grayscale`, `saturate` and `brightness`, each a number or a percentage, in any order. A filter inside a filtered box adds to its parent's. The way to show a locked card or a spent ability. |
| `backdrop_filter` | `"blur(16px) saturate(1.4) brightness(0.9)"` | Frosted glass: the box's fill is laid over a blurred picture of the game behind the canvas, coloured by the same functions as `filter`. A translucent `background` such as `#FFFFFF14` tints the glass. It blurs what the camera drew, not other UI in the same canvas, so it suits a HUD or pause menu over gameplay; on a world sign the glass is a plain fill. |
| `mix_blend_mode` | `"multiply"`, `"overlay game"` | How the box's fill, picture and border mix with what is under them: `normal`, `add`, `multiply`, `screen`, `darken`, `lighten`, `overlay` or `difference`. Plain, it blends with the UI drawn under it in the same canvas; over the game it can only add light, so `multiply` over a bare patch of the canvas does nothing and `overlay` and `difference` draw normally. Add `game` and it mixes with the game picture under it instead, every mode included, and like `backdrop_filter` it then covers UI under it in the same canvas. The box's children and text are drawn normally. |
| `outline` | `"2px 3px #FFFFFF"` | A line drawn outside the box: width, gap, colour. |
| `overflow` | `"clip clip"` | Cut off children that spill out (x, then y). Clipped both ways, a box with rounded corners cuts its children to those corners too, and a box with a `shape` masks them to that shape: a portrait and its overlays inside a `shape="hexagon"` frame show only inside the hexagon. |
| `zindex` | `"5"` | Draw above siblings with a lower number. |

An `<image>` with a `shape` is cropped to it, which is how you make a hexagon avatar:

```html
<node width="96px" height="104px" shape="hexagon" background="#1E1B4B"
      border="4px" border_gradient="linear 180deg #F5D27A #B7791F" glow="16px #F59E0BAA">
    <image src="textures/avatar.png" shape="hexagon" width="100%" height="100%" />
</node>

<button width="220px" height="56px" shape="skew 12deg"
        gradient="linear 90deg #22C55E #16A34A" hover:background="#4ADE80"
        shadow="0px 6px 0px #14532D">
    <text font_size="26" font_color="#FFFFFF" text_shadow="(0,3) #14532DCC">GO!</text>
</button>
```

More gradient and shadow forms:

- A colour can carry its own position: `"linear 90deg #7C3AED #C026D3 55% #DB2777"`.
- `"conic #F00 #0F0 #00F #F00"` sweeps the colours around the centre.
- `shadow` takes several shadows separated by commas, drawn together: `"0px 2px 4px #00000066, 0px 14px 30px #00000088"`.

### Typography

| Attribute | Example | What it does |
|---|---|---|
| `font_weight` | `"700"` / `"bold"` / `"semibold"` | How heavy the letters are, 1 to 1000. Picks the matching file of a `font` family. |
| `font_style` | `"italic"` | `normal`, `italic` or `oblique`. |
| `font_width` | `"condensed"` / `"80%"` | Narrower or wider letters, when the font has them. |
| `letter_spacing` | `"2px"` / `"0.1em"` | Space added between letters. `em` is a share of the font size. |
| `line_height` | `"1.4"` / `"28px"` / `"120%"` | The height of a line; a bare number is a multiple of the font size. |
| `text_transform` | `"uppercase"` | `uppercase`, `lowercase` or `capitalize`. `{{ }}` values are left as they are. |
| `text_wrap` | `"nowrap"` | `wrap` (the default) breaks at words, `nowrap` keeps one line, `anywhere` breaks inside words. |

```html
<text font="Rajdhani" font_weight="700" font_size="104" line_height="0.86"
      letter_spacing="2px" font_color="#FFFFFF">NEON</text>
```

### Hover and press movement

Besides colours, `hover:` and `pressed:` move the box smoothly:

| Attribute | Example | What it does |
|---|---|---|
| `hover:scale` | `"1.05"` | Grows the box. |
| `hover:lift` | `"3px"` | Raises it; `hover:translate="4px -2px"` moves it on both axes. |
| `hover:rotate` | `"4deg"` | Turns it. |
| `hover:opacity` | `"1"` | Fades it. |
| `hover:glow` | `"30px #E879F9CC"` | A stronger or different glow. |
| `hover:font_color` | `"#FFFFFF"` | Text colour, on a `<text>` inside a button too. |
| `duration` | `"0.2s"` | How long the change takes. 0.14 s if not given. |

Every `hover:` also has a `pressed:` form. A text or icon inside a `<button>` follows the button's hover, so hovering anywhere on the button lights its label.

### Animation

`animate` plays one or more named animations, separated by commas:

```html
<button animate="pop_in 0.5s 0.8s, glow_pulse 1.8s 1.3s 50%" ...>
<node animate="twinkle 2s 0.4s, float 7s 40px" ...>
<icon name="gear-six" hover:animate="spin 1.6s" />
```

After the name, in any order:

- The first time is how long one run takes; the second is a delay before the first run.
- `infinite`, or a number of runs.
- `alternate` to play back and forth, `normal` to always play forwards.
- An ease: `linear`, `ease`, `ease_in`, `ease_out`, `ease_in_out`, `back_out`, `elastic_out`, `bounce_out`, and the other Bevy ease names.
- How much: `30px`, `12deg`, `1.2x` or `50%`, depending on the animation.

| Kind | Animations |
|---|---|
| Entrances (once) | `fade_in`, `fade_out`, `slide_in_left`, `slide_in_right`, `slide_in_up`, `slide_in_down`, `pop_in`, `zoom_in` |
| Loops | `pulse`, `heartbeat`, `breathe`, `blink`, `twinkle`, `float`, `bounce`, `sway`, `drift`, `drift_y`, `spin`, `wiggle`, `shake` |
| Light | `glow_pulse` (needs a `glow`), `gradient_spin` (turns a linear gradient) |

`hover:animate` plays only while the pointer is over the box, and `pressed:animate` while it is held. Several animations on one box add together, and they add to its hover movement. Staggering the delays of a row of cards makes them arrive one after another.

### Opening a camera's view in the UI

`<camera_view camera="lobby_cam" width="420px" height="640px" />` shows what a scene camera sees, live, inside the UI: a character standing beside the lobby menu, or a weapon turning on a stand. The camera is found by its name and draws into the box instead of the screen, at the box's own resolution.

The background is clear, so the model stands over whatever the UI draws behind it. Write `transparent="false"` to keep the camera's own background. The camera keeps drawing beside the game's own camera, in the editor as well as the game, and is never used as the game's view; it does not need to be the default camera. Inside a box with rounded corners and `overflow="clip clip"`, the view is cut to those corners. The camera still draws everything it can see, so put the model on a small stage away from the rest of the level, or give the camera and the model their own render layer.

### Video

`<video src="videos/menu_loop.mp4" width="640px" height="360px" />` plays a video file in a box. It fits the box like an `<image>`, letterboxed inside its border and padding: rounded corners, `overflow="clip clip"` on a parent and blend modes all apply. The path is relative to the project.

| Attribute | Default | What it does |
|---|---|---|
| `src` | | The video file |
| `loop` | `true` | Start again at the end. `loop="false"` stops on the last frame |
| `autoplay` | `true` | `autoplay="false"` shows the first frame and waits |
| `paused` | `false` | The same as `autoplay="false"` |
| `speed` | `1` | Playback speed |
| `bus` | `Master` | The mixer bus its sound plays on. `bus=""` plays no sound |
| `volume` | `1` | How loud its sound is |
| `muted` | `false` | Silence its sound |

Video plays on Windows for now, MP4 (H.264) always and other formats where Windows has their decoders. On other platforms the box stays empty, and the Console says why. Its sound plays on a mixer bus in step with the picture. A script or plugin controls a playing video through its `VideoPlayer` component; see the [Video API](/docs/r1-alpha9/api/video).

The Inspector shows these attributes under **Typography** (on text) and **Effects** (on every element).

### Particle effects

`particles="vfx/sparks.vfx"` plays a [particle effect](/docs/r1-alpha9/world/particles) on a box, pinned to its centre. It moves, turns and hides with the box (resizing the box does not resize the effect; `particle_scale` does), and draws over the box's own paint and text and under anything stacked above it. `particle_scale="1.5"` plays it larger (the default is 1):

```html
<button width="220px" height="56px" shape="skew 12deg" background="#7C3AED"
        particles="vfx/sparkles.vfx" particle_scale="0.6">
    <text font_size="22" font_color="#FFFFFF">PLAY</text>
</button>
```

The easiest way to add one is to drag a `.vfx` or `.particle` file from the Assets panel onto the UI in the viewport. It lands where you let go, as a small element inside the element you dropped it on, so sparks dropped on a button belong to that button. Move it like any other element. A drop over a part of the screen where the UI draws nothing still lands in the scene, as before. The Inspector's **Particles** section holds the effect and its scale, and Add Component offers it for any element.

An effect made for a 2D scene plays at its own size in UI pixels. One made for 3D plays too, through the 2D renderer: its particles are flat quads in their own colours and texture, a metre comes out as 64 pixels, and a mesh or a project material it names is not drawn. Particles show on a canvas drawn as 2D (see [How a canvas is drawn](#how-a-canvas-is-drawn)) and on a world canvas in either mode, and an element's `opacity` does not fade them yet.

## Design tokens

Keep your UI's colours, sizes and spacing in one file, `ui/tokens.toml`, and use them in any attribute by name with a `$`. Change the file and save, and every UI using it updates.

```toml
accent = "#7C3AED"
surface = "#11151C"
radius = "12px"

[space]
sm = "8px"
md = "16px"
```

```html
<node background="$surface" border_radius="$radius" padding="$space.sm $space.md">
    <button background="$accent" hover:background="$accent">...</button>
</node>
```

A name inside a table is written with a dot: `$space.md`. A token can use other tokens (`border = "$accent"`). A name the file does not have is reported in the Console, with the closest one it does have.

### Classes and text styles

A table of attributes is a named set you can apply in one go. `class="..."` applies `[class.<name>]` sets (several names, separated by spaces), and `text_style="$..."` applies the table it names:

```toml
[class.card]
padding = "$space.md"
background = "$surface"
border_radius = "$radius"

[type.h1]
font_size = "32"
font_weight = "700"
```

```html
<node class="card">
    <text text_style="$type.h1">Settings</text>
</node>
```

An element's own attributes always win over its class and text style, and a text style wins over a class. A set can carry prefixed attributes too (`"hover:background" = "#7BB0FF"`).

### Per-theme tokens

A `[theme.<Name>]` table overrides tokens while the game's UI theme (the project's `ui_theme`) is that theme. It changes only what it names:

```toml
[theme.Light]
surface = "#FFFFFF"

[theme.Light.class.card]
border_color = "#D0D7E2"
```

An exported game carries `ui/tokens.toml` with it.

## Components

A template can use another template as a part, which is how you write a card, a stat bar or a menu button once and use it everywhere. Put `template="..."` on an element and the file it names is built there. Every other attribute you write on that element is a property the component reads as `{name}`, and what you write inside the element goes where the component has its `<slot/>`:

```html
<!-- ui/components/card.html -->
<template>
    <property name="title">Card</property>
    <node padding="16px" background="#1B2233" border_radius="10px" flex_direction="column" row_gap="8px">
        <text font_size="18" font_color="#FFFFFF">{title}</text>
        <slot/>
    </node>
</template>
```

```html
<node template="ui/components/card.html" title="Inventory">
    <text font_color="#C7D0DC">12 items</text>
</node>
```

A path starting with `./` or `../` counts from the folder of the template that uses it, so a set of components can refer to each other wherever you keep the set: inside `ui/menus/main.html`, `template="./card.html"` is `ui/menus/card.html` and `template="../parts/bar.html"` is `ui/parts/bar.html`. Any other path counts from the project folder. When a template becomes scene entities, its relative paths are written in as the project paths they mean.

The text inside is built once, at the slot, with the properties of the template it was written in. When the template becomes scene entities, the component element keeps what is written inside it, so the card still shows it.

If the file cannot be loaded (a wrong path, or markup that does not parse), the Console says which file and why, and the element that uses it stays empty.

### Widget elements

Besides the tags above, every widget in the **UI Widgets** palette can be written as a tag: `<dropdown>`, `<slider>`, `<switch>`, `<checkbox>`, `<toggle>`, `<tabs>`, `<progress>` and so on. A switch, checkbox or toggle starts on with `on="true"`, `checked="true"` or `value="true"`.

Text written inside a widget tag is its text, so `<badge>New</badge>`, `<chip>Fire</chip>` and `<card>Twelve items</card>` work as they read. `<markdown>` and `<code_block>` take several lines this way, and the indent the lines share is removed. A `text="..."` attribute does the same and wins when both are written.

The choice widgets (`<dropdown>`, `<segmented>`, `<radio>`) and the list widgets (`<list_group>`, `<multi_select>`, `<breadcrumb>`, `<hamburger>`) all take their entries as a comma-separated list in `options="..."`. The list widgets also read `items="..."`.

The number widgets (`<slider>`, `<knob>`, `<fader>`, `<range>`) read their value in `min` and `max`, which default to 0 and 1. `<range>` has two thumbs, `low` and `high`, so `<range min="0" max="100" low="20" high="70" />` selects 20 to 70.

## Showing live values

Put a value inside double braces and the text re-reads it every frame:

```html
<text>Height: {{ Transform.translation.y }}</text>
<text>Player X: {{ Player.Transform.translation.x }}</text>
```

- `{{ Transform.translation.y }}` reads a component on the canvas itself.
- `{{ Player.Transform.translation.x }}` reads a component on the entity named `Player`.

The `show` attribute hides a box unless its condition is true:

```html
<node show="{{ Player.Transform.translation.y < 0 }}" background="#E74C3C">
    <text>You fell!</text>
</node>
```

Conditions understand comparisons (`<`, `>`, `<=`, `>=`, `==`, `!=`), `and`, `or` and `not`.

## Changing the UI from a Rust script

Your script can change any box directly, because every tag is an ordinary entity. Find it by its `name` and write to it. New to scripts? Read [Rust scripts](/docs/r1-alpha9/gameplay/rust-scripts) first.

```rust
use bevy::prelude::*;

/// Set the text of the `<text name="...">` box called `name`.
fn set_text(world: &mut World, name: &str, value: &str) {
    let mut texts = world.query::<(&Name, &mut Text)>();
    for (n, mut text) in texts.iter_mut(world) {
        if n.as_str() == name {
            text.0 = value.to_string();
        }
    }
}
```

Then, in your script's `update`:

```rust
let score = 120;
set_text(ctx.world(), "score", &format!("Score: {score}"));
```

## Buttons that do something

Give a button an `on_press` name. `on_enter` and `on_exit` fire when the pointer moves onto and off it.

```html
<button name="btn_play" on_press="press_play" on_enter="hover_play">
    <text>Play</text>
</button>
<button name="btn_quit" on_press="press_quit">
    <text>Quit</text>
</button>
```

Your script hears these in its hooks function, as `ScriptHook::Ui`. Every script with a hooks function hears every UI event, so match on the name:

```rust
use bevy::prelude::*;
use renzora::{ScriptAction, ScriptCtx, ScriptHook};

fn update(_ctx: &mut ScriptCtx) {}

fn hooks(ctx: &mut ScriptCtx, hook: &ScriptHook) {
    match hook {
        ScriptHook::Ui { name, .. } => match *name {
            "press_play" => info!("Play pressed"),
            "press_quit" => {
                let me = ctx.entity();
                ScriptAction::new("quit", me).send(ctx.world());
            }
            _ => {}
        },
        _ => {}
    }
}

renzora::script!(update, hooks = hooks);
```

### Driving an animation with no script

A button can poke an [Animator](/docs/r1-alpha9/animation/animator) directly. Instead of a callback name, write `anim:` followed by the animated entity's name and one of its parameters:

```html
<button on_press="anim:hero.cheer">Cheer</button>
<button on_enter="anim:door.open=true" on_exit="anim:door.open=false">Open</button>
```

`anim:hero.cheer` fires the `cheer` trigger on the entity named `hero`. `=true`, `=false` or a number sets a parameter instead. Several names can share one event, separated by commas.

## Showing and hiding whole screens

A script opens and closes whole screens with a few actions. A screen built in the scene is reused as a prefab: right-click its canvas in the Hierarchy, choose **Prefab > Create Prefab**, and open the `.bsn` it writes to `prefabs/`. A `.html` template still works too, and opens on a new UI Canvas.

| Action | Arguments | What it does |
|---|---|---|
| `ui_spawn` | `template` | Opens a prefab (`.bsn`) or a template (`.html`). |
| `ui_despawn` | `template` or `name` | Closes everything opened from that prefab or template, or the box with that name. |
| `ui_hide` | `name` | Hides the named box (and everything inside it). |
| `ui_show` | `name` | Shows it again. |
| `ui_toggle` | `name` | Hides the named box if it is showing, shows it if it is hidden. |
| `ui_set_text` | `name`, `text` | Rewrites the named label. On a box without text of its own, such as a `<button>`, it rewrites the first text inside it. |
| `quit` | | Closes the game. |

These were called `hui_spawn`, `hui_despawn`, `hui_hide` and `hui_show` before `r1-alpha9`. The old names no longer do anything; the Console warns once with the new name when a script sends one.

```rust
let me = ctx.entity();

// Open the pause menu.
ScriptAction::new("ui_spawn", me)
    .arg("template", "prefabs/pause_menu.bsn")
    .send(ctx.world());

// Hide the HUD while it is open.
ScriptAction::new("ui_hide", me)
    .arg("name", "hud_root")
    .send(ctx.world());

// Update a label.
ScriptAction::new("ui_set_text", me)
    .arg("name", "score")
    .arg("text", format!("Score: {}", 12))
    .send(ctx.world());
```

Hiding keeps the UI around, so showing it again is instant. Despawning removes it.

## Canvas settings

Select a UI Canvas to see its settings:

| Field | What it does |
|---|---|
| **Sort Order** | Which canvas draws on top. Higher numbers draw over lower ones. |
| **Visibility** | `always`, `play_only` (hidden while editing) or `editor_only`. |
| **Ref Width** / **Ref Height** | The screen size you design for. Default `1280 x 720`. |
| **Scale Mode** | How the design fits the real window (below). |
| **Render Space** | `screen` for normal UI on top of the game, or `world` to show it on a flat panel in the 3D scene, placed by the canvas's transform. |
| **Render Mode** | World canvases only: `texture` draws the UI onto the panel as an image of the canvas's reference size, `mesh` draws every box as a shape lying on the panel in the scene, sharp at any distance. |
| **Lit** | World canvases only: the panel is shaded by the scene's lights like a matte card, so it darkens with the room it is in. Off (the default), it shows its own colours whatever the lighting, as a screen does. |

![The UI Canvas component's fields in the Inspector](/docs/r1-alpha9/images/ui-canvas-inspector.png)

### Scale modes

Players won't all have a 1280 x 720 window. **Scale Mode** decides what happens:

| Mode | What it does | Good for |
|---|---|---|
| `fit` (default) | Scales your whole design to fit the window, centred, with empty bars on the spare sides. What you laid out is exactly what ships. | Menus, dialogue, anything laid out by eye. |
| `expand` | Scales text and spacing, but lets the layout stretch to fill the window. | A HUD whose corners should hug the screen edges. |
| `constant` | No scaling: one design pixel is one screen pixel. | Pixel art that must stay crisp. |

### How a canvas is drawn

Game UI is drawn by the same renderer as [2D shapes](/docs/r1-alpha9/world/2d): every box becomes a smooth-edged shape, with its fill, gradient, border, shadows, glow and picture, and its text is drawn from the same glyphs. That is what lets UI and 2D art share shapes, and hover and press styles and fades work as they always have. Pictures can be stretched, repeated, nine-sliced, cropped, flipped or one frame of a sprite sheet. The same renderer draws the palette's shape widgets (circle, rectangle, polygon, triangle, arc, wedge, line, radial progress), a script `canvas`, the widgets that draw their own picture (`<gauge>`, `<knob>`, `<line_chart>`, `<sparkline>`, `<waveform>`, `<hsv_picker>`, `<curve>`), text fields with their selection and caret, and a `<viewport>`'s camera view. Lines in a chart or curve have square ends rather than round ones.

A `world` canvas in texture mode is drawn the same way, into the picture on its quad, so a sign on a wall has every shape a screen menu has. It shows the UI elements under it in the hierarchy, exactly as a screen canvas does: switch a canvas you built to `world` and the same UI moves onto the panel, and an edit to an element shows on the panel straight away. A saved scene whose world canvas still points at a `.html` template is converted to elements when it opens, as a screen canvas is. A `world` canvas in mesh mode draws its boxes with the same shapes, placed on the panel in the 3D scene rather than into a picture, so they stay sharp however close the camera comes: corners, borders, gradients, glows, shadows, pictures, clipping and what a script draws on a `<canvas>` all carry over. The boxes lie flat on the panel: a box stands a fraction of a pixel in front of the boxes it covers and no further, so a long list or a big grid stays in the panel's plane. Its text is the same glyphs a screen canvas draws, in the same places, so weight, letter spacing, wrapping, alignment and text shadows carry over, and it stacks like the boxes: over its own box, and hidden by a box laid over it (an open dropdown above a label). Text is as sharp as it is in texture mode, since both draw the glyphs at the canvas's reference size. UI particle effects play on a mesh-mode panel too, flat on its surface just above their own element exactly as they would on the screen, and hidden by a box laid over it, but at the canvas's reference size rather than sharp at any distance. An effect is cut off once it spreads further from its element than the element's own larger side (128 pixels round a small one). Up to 16 elements on mesh-mode canvases can show particle effects at once.

An export that has game UI always keeps 2D rendering, since that is what draws it. If you turn 2D rendering off by hand on the export's Features tab, the UI is drawn with plain rectangles, pictures and text and loses its shapes, gradient frames, glows and widgets.

In the editor's 2D view, screen UI sits inside the game window's outline and pans and zooms with the scene, laid out at the game window's resolution exactly as the game lays it out. In the 3D view the UI stays fixed over the viewport, as the game shows it. Underline and strikethrough are not drawn on a shape-drawn canvas yet, and a box with different radii on its corners uses the largest one for all four.

## Building UI by dragging

Prefer clicking to typing? The **UI Widgets** palette has ready-made widgets (buttons, sliders, checkboxes, dropdowns, text inputs, progress bars, tooltips, pop-ups, shapes and more) that you drag onto a canvas in the viewport. Each one is an entity in your scene, edited in the Inspector, and saved with the scene.

Widgets always live under a UI Canvas. Drag one out of its canvas and the editor gives it a new canvas of its own rather than letting it escape. You can mix dragged widgets and templates freely, and have several canvases (a HUD and a pause menu, say).

![The UI Widgets palette](/docs/r1-alpha9/images/ui-widgets.png)

## UI in the scene

UI does not have to live in a template file. Each element can be an entity in your scene, under its canvas: it shows in the **Hierarchy**, you select it, rename it and reorder it there, and it is saved with the scene like everything else.

Such an element still speaks markup. It keeps its own tag, attributes and text (the same ones a template uses), and everything a template can do works on it: `{{ }}` values, `on_press`, `hover:` colours, shapes, glow, gauges. Change an attribute in the Inspector and the element rebuilds from it. A text element's words are in its **Text** section, shown as written, so a `{{ Name }}` stays a `{{ Name }}` there.

There are four ways to get UI into the scene:

- **Add from the palette.** With nothing selected, or a scene element selected, clicking or dragging a widget from **UI Widgets** adds it to the scene. With a template's element selected it still goes into that template's file.
- **Import a template.** Pick a `.html` in a canvas's **Import HTML** slot, or drop one on the viewport. Its elements are added to the canvas, with its `<property>` defaults filled in.
- **Open an older scene.** A canvas saved with a template becomes elements in the scene when the scene opens, in the editor and in a game alike. The file itself is left alone, and the scene file only changes when you save it.
- **Open one from a script.** `ui_spawn` with a `.html` opens a new canvas and imports the template into it.

A template that uses something scene UI cannot do yet (see below) is not imported: the canvas shows it as a live template, read from the file, and the Console says why. A live template is edited in its `.html` file (double-click it in the Assets panel to open it in the Code Editor), and saving the file updates the canvas. The Inspector, the viewport and the Hierarchy leave its nodes alone: a move, a delete or a new element aimed at one says in the Console that it belongs to the file, and changes nothing.

Moving, resizing or turning an element in the viewport writes `left`, `top`, `width`, `height` or `rotate` into it when you let go, and **Ctrl+Z** undoes it. Dragging an element that sits in a row or column moves it to a new place among its siblings, the same as reordering it in the Hierarchy.

### Editing it as HTML

Select a canvas whose UI is in the scene and press **Edit as HTML** in its **UI Template** section. The code editor opens the canvas's UI written out as a template. Change it and save, and the canvas's UI becomes what the text says, as one step **Ctrl+Z** takes back. Markup that does not parse changes nothing; fix it and save again.

The HTML is written out fresh each time you open it, so your own formatting and comments are not kept. A renamed element keeps its name through a `name="..."`. Components you added to an element yourself (a script, say) do not survive a save of the HTML, because the elements are made again from the text.

**Export HTML** writes the same text to `ui/<canvas name>.html`, a template you can put on another canvas or share.

`{{ Component.field }}` looks for the component on the element and then on each entity above it, so a value on the canvas, or on the player the canvas hangs from, is found.

A `<for group="enemy">` in the scene works as it does in a template. In the editor its elements are shown once, as the design you edit. In the game they are hidden and copied once per entity in the group, each copy reading its own entity's `{{ }}` values.

A few things still need a template:

- Containers that hold their children in a widget of their own (`<scroll>`, `<tabs>`, `<tree>`, `<accordion>`, `<popover>`). Added to the scene they show as a plain box.
- An element with `template="..."` shows that file inside it; the file's own elements are not scene entities.

## Playing with a gamepad

Menus work with a controller with nothing to set up. The d-pad moves between buttons and the **South** button (A on Xbox, Cross on PlayStation) presses the focused one. Moving the mouse hands control back to the pointer. The focused button shows its `hover:` style, and while a gamepad is in use no other button does, wherever the mouse was left. This keeps working while the game is paused.

For a screen that reads the gamepad itself, such as a gameplay HUD, turn this off so one press doesn't do two things:

```rust
if let Some(mut nav) = ctx.get_resource_mut::<renzora::ui::markup::gamepad_nav::UiGamepadNav>() {
    nav.enabled = false;
}
```

## When the UI does not do what you wrote

The **Console** tells you about mistakes in UI markup, each one once:

- A tag that does not exist, with the one you most likely meant: `<buton> is not a UI tag. Did you mean <button>?`
- A component file that cannot be loaded, and why.
- A template that stays a template instead of becoming scene entities, and why.

An attribute behind a prefix the UI does not know, such as `focsu:background`, does nothing; it is never applied as if the prefix were not there.

## Exporting

When a game uses templates, the export includes the UI runtime automatically. See [Exporting](/docs/r1-alpha9/shipping/exporting).

# Custom Widgets

Build reusable UI components for editor panels and game HUDs with `renzora_ember` — plain bevy_ui builder functions, WGSL `UiMaterial` widgets, and the markup attribute kernel.

## Two ways to build a widget

Renzora's UI lives in one crate, `renzora_ember`, used by both the editor and exported games. There are two complementary ways to produce a widget:

1. **Rust builder functions** (`renzora_ember::widgets`) — a function that spawns one or more `bevy_ui` entities and returns the root `Entity`. This is how editor panels and Rust-driven HUDs are built. Registered by `WidgetsPlugin` (part of `EmberPlugin`).
2. **Markup** — author widgets declaratively in hot-reloadable `.html` files; the markup loader (`MarkupPlugin`) spawns the same `bevy_ui` entities for you, plus an attribute **interaction kernel** (`toggle=`, `drag_value=`, `fill=`, `vector=`). See *Markup & Templates* for the authoring format; this page covers the kernel attributes and how they relate to the Rust widgets.

Both paths produce ordinary `bevy_ui` entities (`Node`, `Text`, `BackgroundColor`, …). There is no retained widget VM and no per-frame re-layout pass beyond Bevy's own.

> ⚠️ **egui is gone.** `egui`/`bevy_egui` were removed from the engine entirely. There is no `egui::Ui`, no `egui::Widget` trait, no `ui.add(...)`, and no `EditorTheme`. Any example showing `impl egui::Widget` or `ui.label(...)` is a dead API — ignore it. Widgets are bevy_ui entities built from `Commands`.

## The builder-function pattern

A widget is a `pub fn` that takes `&mut Commands` (and, when it needs text, fonts), spawns the entity tree, and returns the root. The canonical signature:

```rust
use bevy::prelude::*;
use renzora_ember::font::{ui_font, EmberFonts};
use renzora_ember::theme::{accent, border, rgb, text_primary};

/// A labelled pill that shows a status color.
pub fn status_pill(commands: &mut Commands, fonts: &EmberFonts, label: &str, ok: bool) -> Entity {
    let color = if ok { accent() } else { (200, 80, 80) };
    let pill = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(10.0)),
                ..default()
            },
            BorderColor::all(rgb(border())),
            Name::new("status-pill"),
        ))
        .id();
    let text = commands
        .spawn((
            Text::new(label.to_string()),
            ui_font(&fonts.ui, 11.0),
            TextColor(rgb(color)),
        ))
        .id();
    commands.entity(pill).add_child(text);
    pill
}
```

Key conventions, matching every built-in widget:

- Colors come from the theme palette in `renzora_ember::theme`: accessor functions like `accent()`, `border()`, `card_bg()`, `window_bg()`, `text_primary()`, `text_muted()`, `tab_active()` each return an `(u8, u8, u8)` triple; `rgb(...)` turns one into a bevy `Color`. Don't hard-code hex.
- Text needs a font handle. `EmberFonts` carries three: `fonts.ui`, `fonts.phosphor` (icons), `fonts.mono`. `ui_font(&handle, size)` builds a `TextFont`; `icon_text(commands, &fonts.phosphor, name, color, size)` spawns a Phosphor glyph.
- Hiding UI with `display: Display::None` is fine for text: ember keeps hidden text from being measured again every frame when the UI is scaled, which Bevy alone does not. Glyph atlases are freed about ten seconds after no laid-out text uses them, so a size or font that is no longer on screen costs nothing; it is rebuilt if it comes back. Code that reads glyphs out of an atlas must copy them out while it builds (as the 3D text meshes do), not keep the atlas id for later.
- Give every node a `Name` — it's how markup bindings, the dock, and debug tooling find it.
- For interactivity, add `renzora_ember::UiInteraction::default()` and either a marker component your own system reads, or one of ember's existing markers (e.g. `EmberButton`). Bevy 0.20 deprecated `bevy::ui::Interaction` and the focus system behind it, so ember tracks hover and press with picking instead: `UiInteraction` has the same three variants (`Pressed`, `Hovered`, `None`) and is read the same way (`Changed<UiInteraction>`, `*i == UiInteraction::Pressed`). Don't query Bevy's `Interaction` on an ember widget: the widgets carry `UiInteraction` instead, so such a query never sees a press. Don't reach for `bevy_ui`'s `Button` either: 0.20 deprecated it and made its type private, so it can't be inserted. Game UI marks its buttons with ember's `UiButton` instead.

To call a builder from an editor panel, use the `build` closure of `register_panel_content` (see *Building Editor Panels*), which hands you exactly `(&mut Commands, &EmberFonts)`:

```rust
app.register_panel_content("my_panel", true, |commands, fonts| {
    let root = commands.spawn(Node {
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(8.0),
        padding: UiRect::all(Val::Px(12.0)),
        ..default()
    }).id();

    let ok  = status_pill(commands, fonts, "Connected", true);
    let bad = status_pill(commands, fonts, "Offline", false);
    commands.entity(root).add_children(&[ok, bad]);
    root
});
```

### Blocking the pointer

**A widget that owns a press needs an explicit `BLOCK`.** Blocking is `bevy::picking::Pickable`, and ember starts every UI node and text span as `renzora_ember::interaction::PASS_THROUGH` (hit-testable, does not block), the same default `FocusPolicy::Pass` used to give. So a node you never told to block does not capture the pointer. A press lands on every node under the cursor, front to back, until it meets one that blocks, and each of those direct hits goes `UiInteraction::Pressed`; a plain button therefore hands its press to whatever sits behind it, **its own ancestors included**:

```rust
use renzora_ember::interaction::BLOCK;
use renzora_ember::UiInteraction;

commands.spawn((
    Node { /* ... */ },
    UiInteraction::default(),
    BLOCK,      // without this, the press also lands on the row,
    MyButton,   // card or panel this button is sitting inside
));
```

`BLOCK` replaces `FocusPolicy::Block`, which picking ignores. `Pickable::IGNORE` takes a node out of picking altogether. `ResizeHandle` and game UI's `UiButton` insert `BLOCK` themselves.

Passing is the default, so blocking reads as "extra ceremony" and is easy to leave off. What it costs when you do: the splash launcher's ✕ removed a recent project *and* opened it, because the row behind the ✕ is the "open this project" hit-box (GH #82); and a press on any splash button also reached the whole-window drag handle underneath it.

Things that are **not** affected, and shouldn't be "fixed" with `BLOCK`:

- **Layout scaffolding.** Wrappers, spacers, text and icons inside a button want `PASS_THROUGH` (their default): that's how a click on a button's label reaches the button. Marking them `BLOCK` breaks the widget.
- **Hover.** `UiInteraction::Hovered` follows picking's `Hovered`, which counts descendants the way CSS `:hover` does, so a row stays hovered while the pointer is on a button inside it, blocking or not. Only the press is kept from the row. `UiCursor::cursor_over` (`renzora_ember::UiCursor`) follows the same rule: true for a node picking hit or that holds one, whoever captures the press, and many panel-level handlers gate on it. `UiCursor` replaced Bevy's `RelativeCursorPosition`, which Bevy removed after 0.20; its `normalized` field is the same position, and is filled outside the node too, for drags that run past an edge. (Ember's `correct_pointer_state` clears `cursor_over`, and `UiInteraction`, for anything clipped by a scroll area or covered by an overlay, so both stay trustworthy.)
- **The mouse cursor.** Several nodes are hovered at once whenever one overlaps another that passes the pointer, so ember's `apply_cursor_icon` resolves `HoverCursor` by **`ComputedStackIndex`**: the topmost hovered node supplies the cursor, and a node whose computed size is zero (hidden under the cursor, so stuck at `Hovered`) supplies nothing. Add `BLOCK` because your widget owns its press, not to win the cursor.

## The built-in widget library

`renzora_ember::widgets` ships ~80 widget modules, each a builder fn (or several) plus the interaction system that animates its state. They are registered by `WidgetsPlugin`. Import them with `use renzora_ember::widgets::*;`. A representative selection:

| Category | Builder fns |
|---|---|
| Buttons | `button`, `icon_button`, `icon_label_button` |
| Toggles | `checkbox`, `toggle`, `toggle_switch`, `radio`, `segmented` |
| Numeric | `slider`, `drag_value`, `spin_slider`, `stepper`, `knob`, `fader`, `range`, `xy_pad` |
| Selection | `dropdown`, `dropdown_compact`, `dropdown_with_icons`, `multi_select`, `search`, `tags_input` |
| Text entry | `text_input`, `textarea`, `floating_label`, `input_group`, `validation` |
| Color / curves | `color_picker`, `gradient` editor, `curve` editor |
| Data viz | `gauge`, `line_chart`, `bar_chart`, `sparkline`, `line_chart_live`, `waveform`, `vu_meter`, `mixer` |
| Containers | `card`, `section`, `accordion`, `collapsible`, `tabs`, `divider`, `scroll_area` |
| Data display | `table`, `tree`, `grid`, `avatar`, `chip`, `badge`, `list_group`, `timeline_view` |
| Pickers | `folder_picker`, `folder_new_button`, `font_picker`, `asset_slot` |
| Overlays | `modal`, `popover`, `tooltip`, `popup`, `menu`, `screen_menu`, `menu_submenu`, `context_menu`, `toast`, `alert` |
| Navigation | `navbar`, `breadcrumb`, `pagination` |
| Editors | `node_graph`, `code_editor`, `property_row`, `vec3_edit` |
| Feedback | `progress`, `spinner`, `skeleton` |

Most take `&mut Commands` plus their initial value or fonts. Examples:

```rust
let b = button(commands, &fonts.ui, "Apply");          // -> Entity
let c = checkbox(commands, true);                       // initial checked
let s = slider(commands, 0.5);                          // value in 0..1
let k = knob(commands, 0.25);
let g = gauge(commands, fonts, 0.8);                    // circular dial + % label
let chart = line_chart(commands, fonts, &samples);
let w = waveform(commands, &amplitudes);
let ng = node_graph(commands, fonts);
```

> The **Gallery** workspace in the editor is a living catalog of this widget set — open it to see every widget rendered live with its current theme.

### Faders and VU meters run either way

`fader` and the `vu_meter*` builders are vertical, which is what a mixing desk wants. Each also has a horizontal twin — `fader_horizontal`, `vu_meter_bound_horizontal` — for layouts where height is the scarce axis rather than width (the Mixer panel's horizontal channel rows use both):

```rust
let f = fader_horizontal(commands, 0.6);                       // travels left -> right
let m = vu_meter_bound_horizontal(commands, move |rx| level(rx));
```

They are one control mirrored, not two widgets: orientation is a field on the widget's component, and every dimension, the drag axis and the fill's anchor edge are picked from it. Both ship at 120px along the travel axis and 24px (fader) / 14px (meter) across it; stretch the travel axis by overriding `Node` (`flex_grow` plus `width: Auto` / `height: Auto`) — the fills and hit-testing are percentage-based, so any length works.

### Depth inside panel content: use `ZTier`, not a bare `GlobalZIndex`

Sometimes a widget genuinely needs `GlobalZIndex` — to layer a part against a sibling *subtree's* children, or to escape a clipping parent. `node_graph_view` does: cables live in viewport space while comments and nodes live in the pan/zoom canvas, so a cable must slot *between* two children of a sibling subtree, which local `ZIndex` can't express.

The catch is that `GlobalZIndex` is global — it pulls a node out of every ancestor's stacking context into the root order — so the depth you pick is only right while nothing above you claims a higher one. The editor has a container that does: the **global bottom panel sits at `GlobalZIndex(100)`**, so graph panels docked in the main area can't paint over it. Any panel content using a depth below 100 vanishes the moment the user docks *it* into the bottom panel — its parts render under that panel's own background.

`renzora_ember::stacking::ZTier` fixes the class instead of each case. Give the part a depth relative to your own widget and `z_tier_rebase` resolves it against whatever context the widget ends up in:

```rust
// Was: GlobalZIndex(10) — invisible inside the bottom panel.
commands.spawn((Node { .. }, ZTier(10), GlobalZIndex(10)));
```

Spawn both — the `GlobalZIndex` is the value used until the first rebase and the component the rebase writes into. If something changes a part's depth at runtime, write the `ZTier` and order it `.before(ZTierSet)`; writing `GlobalZIndex` directly gets overwritten next frame.

This is for depth *within* panel content. A genuinely floating surface — menu, dropdown, modal, drag ghost — wants to be above everything including the bottom panel, so it keeps its absolute band (500 / 700 / 1000 / …); `dropdown`'s `floating_z` does the same ancestor walk for those, upward.

A **full-window modal scrim** is the awkward middle case: it has to cover the bottom panel while still letting those bands open above it. Use `renzora_ember::stacking::MODAL_SCRIM_Z` (300) rather than picking a number. Settings picked 100 — a *tie* with the bottom panel, not a win, so ties fell back to tree order and an open bottom panel painted over the modal.

### Two copies of one panel are two independent views

The `+` picker doesn't filter out panels that are already open, so **any** panel can be mounted twice — in its workspace *and* in the global bottom panel, or twice in one dock. Anything a panel builds therefore has to be per-instance, not per-panel-id.

**Toolbar buttons must name what they drive.** A bare marker component (`struct FitBtn;`) makes a system that queries by marker act on every instance at once — one toolbar's Fit re-framed both graphs. Store the target entity on the marker (`ViewOpBtn { op, view }`) and build the toolbar *after* the thing it controls, so you have its entity. Split the state deliberately: view state (pan, zoom, framing, per-view selection) is per instance; document state (the graph itself, Apply, adding a node) is shared, so both copies show the same edit.

**Gating on `UiCursor::cursor_over` is fine and is the right default** — `correct_pointer_state` (in `renzora_ember`'s lib root) clears it on anything the topmost overlay or modal covers, so only the copy actually on top responds. **Do not** additionally check the `PointerOverOverlay` resource in a handler that already has a node to ask: the bottom panel is itself an overlay surface, so that resource reads true for a widget's own container and the widget goes dead for as long as it's docked there. That resource is for handlers with no UI rect of their own to test — a viewport raycast, a world-space drag.

### Node graphs (`node_graph_view`) — framing the view

A graph's node positions belong to the **document**, not to the viewport it is shown in. A view that opens at pan 0 / zoom 1 therefore shows wherever the file happened to put its nodes — for a material that is the far corner of a very tall PBR output node, i.e. empty canvas with the graph off to one side. So the widget **fits itself once**, automatically, the first time the mounted nodes have a real layout size, and records that it has done so (`NodeGraphView::framed`). Panning or zooming before that first fit lands cancels it: a view somebody positioned deliberately is never re-framed out from under them.

That covers *opening*. Loading a different document into an already-open view is the caller's to signal — set `fit_request` after swapping the model (the material editor does it in `load_material_tab` / when a `.material` document tab is opened), or the view stays parked where the previous graph left it.

Two rules make a fit land on the right thing:

- **A fit measures `ComputedNode`, which is layout — not the canvas's zoom.** The pan/zoom lives in the canvas `UiTransform` and never reaches the node's computed size, so dividing that size by the current zoom (an easy assumption) makes each re-fit misjudge the graph by exactly the zoom the *previous* fit set, and repeated Fit presses walk the view further out every time.
- **A node mounted this frame has a `ComputedNode` of size zero,** because `Node` requires the component but `ui_layout_system` hasn't run yet. Framing that bbox pins the zoom to the maximum and centres on nothing — the classic "off to the side and far too zoomed in" opening view. `ngv_view_ops` keeps the request standing and retries next frame instead, and runs `.after(run_keyed_lists)` so a document swap has already exchanged the node set before anything is measured.

Fit's zoom clamp is the shared `MIN_ZOOM`/`MAX_ZOOM`, so a framed view is always a zoom the wheel will hold.

**A "don't drag the node" guard goes on the control, not on its row.** Scrubbing an inline value editor must not drag the node underneath it, and because UI nodes pass the pointer through by default (`PASS_THROUGH`), a press over a field reaches the node root anyway; the guard is therefore a `UiCursor::cursor_over` test (`NgvInputEditor`), not focus blocking. Put that marker on the full-width row holding the editor and the whole line goes dead to node drags, empty space included, which reads as a broken node: an editor is content-sized, a row is not. Mark the editor entity.

### Tooltips (`HoverTooltip`)

Tooltips are a **global layer**, not per-widget bubbles: insert `renzora_ember::widgets::HoverTooltip::new("Label")` on any entity that has `UiInteraction`, and hovering it shows the shared cursor-following bubble after a short delay. Do **not** spawn a bubble node as a child of your widget — bevy_ui clips absolutely-positioned children by every scrolling/clipping ancestor, so a per-widget bubble silently disappears inside panels (`GlobalZIndex` changes paint order, not clipping). The shared bubble is a parentless root node with `Pickable::IGNORE`, so nothing clips it and it never steals hover. The `tooltip(...)` wrapper builder still exists for wrapping non-interactive content, and forwards to the same mechanism. Viewport toolbar buttons and panel toolbar buttons both use it.

### Dropdowns & popups — don't hand-roll them (`dropdown`, `Popup`)

Two builders cover almost every "click a thing, a panel appears" case, and using them is not just about saving code:

- **A selection** → `dropdown(commands, fonts, &options, selected)`, or `dropdown_compact(.., width)` for a toolbar row (fixed width, tighter padding, 22px tall so it lines up with icon buttons). Both carry a `Bound<usize>`, so `bind_2way(commands, dd, get, set)` wires the box to a resource in both directions. `dropdown_with_icons` takes `(icon, label)` pairs. To hide options that don't apply right now, flip `Node.display` on the rows whose `EmberDropdownOption.dropdown` is your box — `value` stays a stable index, so hiding never renumbers the rest.
- **A panel of mixed content** (switches, sliders, sections) → `popup_panel(commands, &rows)` for the surface, `icon_popup_trigger(commands, fonts, icon, panel)` for a toolbar-sized icon+caret trigger, and `popup_anchor(commands, trigger, panel)` for the wrapper you add to your layout. Add your own marker components to the trigger for styling. `popup_panel_aligned(.., PopupAlign::Left)` when the trigger sits at the *start* of a strip and a right-aligned panel would grow off-screen. For a plain button or icon trigger with one content node, `popover` / `labeled_icon_popover` / `icon_popover` wrap the same machinery in one call.

Ember toggles the panel on trigger clicks, closes it on an outside click, and flips it above the trigger when opening below would run out of sight.

**Author the panel opening downward** (`top: Val::Percent(100.0)`) and let ember place it. It flips to `bottom: 100%` on its own when below is where the room isn't, and it re-decides on every frame the popup is open — so a trigger that moves, or a panel whose height changes with its contents, stays on screen without you tracking it. Hard-coding an upward inset defeats that in the one direction it matters: the panel then opens up even when there is a whole window free below it. (`popup_position` did nothing at all until r1-alpha8 — it queried `GlobalTransform`, which Bevy 0.19's `Node` doesn't have — so anything written against its *absence*, i.e. authored upward on purpose, is now placed dynamically and should be re-checked.)

**Never put `Overflow::clip()` on a trigger.** The panel is a *child* of it, and a clipping parent clips absolutely-positioned descendants like everything else — so the popup opens, correctly, inside the trigger's own 20px-tall box and is never seen. It reads exactly like a dropdown that ignores clicks. If the trigger needs a width cap (a long document name, a set name), clip the **label** instead: `min_width: 0` + `Overflow::clip()` + `TextLayout::no_wrap()` on the text node.

"Out of sight" is measured against the **clip rect the trigger is in**, not the window — for both `dropdown` and `Popup`, which share the same `flips_up` rule. A menu still gets cut off at the bounds of any clipping ancestor, since `GlobalZIndex` fixes paint order and not clipping. So a dropdown at the bottom of a panel's scroll area opens upward even when the window below it is empty (a box near the end of Settings), and the bottom panel's set menu opens down into the panel when the panel is tall and up over the workspace when it's short — the dock wrapper clips it at the status bar either way. Cramped in both directions it stays down, rather than flipping into *less* room than it started with.

The reason to reach for these rather than rolling your own trigger + panel: **ember tags every popup panel and dropdown menu as an `OverlaySurface`**, which is what stops clicks, scrolls and hover from leaking through to whatever is behind the panel. A hand-rolled panel is invisible to that routing, so a click on one of its rows *also* lands in the viewport underneath (selecting an object, starting a box-select) and the viewport's crosshair cursor shows straight through the panel. That was the bug in the viewport toolbar's hand-rolled dropdowns, and — because it carried its own toggle component instead of `Popup` — in `popover` itself. If you must build a floating surface by hand, spawn it with `OverlaySurface` and a `UiCursor`.

### Floating menus & submenus (`screen_menu`, `menu_submenu`)

A right-click menu is a `screen_menu(commands, x, y)` at the cursor: ember keeps it on-screen, blocks pointer pass-through, and closes it when you click outside. Fill the entity it returns with `menu_item` / `menu_item_styled` / `menu_header` / `menu_sep` rows — each item carries a `Fn(&mut World)` closure that runs when it's clicked, after which the menu closes itself.

For a nested list, use `menu_submenu(commands, fonts, icon, label)`. It returns `(row, content)`: add `row` to the parent menu like any other item, and fill `content` with items — including further submenus, which nest to any depth. The panel opens on hover, follows the row as the menu scrolls, and flips to the other side when it would run off the window. `menu_submenu_styled` takes an icon color for color-coded rows; pair it with `category_color(name)` to tint a category the same accent the search overlay gives it.

```rust
let menu = screen_menu(&mut commands, cursor.x, cursor.y);
let (row, content) = menu_submenu(&mut commands, &fonts, "lightbulb", "Lighting");
let item = menu_item(&mut commands, &fonts, "lightbulb", "Point Light", move |w| spawn_light(w));
commands.entity(content).add_children(&[item]);
commands.entity(menu).add_children(&[row]);
```

The entity `screen_menu` returns is the scroll *content*, not the card that carries the menu's background, border and corner radius. When you need the card too — to paint a menu on a different surface, say — use `screen_menu_parts(commands, x, y)`, which returns `(content, card)`; `menu_submenu_parts` is the same escape hatch one level down, returning `(row, content, panel)`. The top bar's hamburger dropdown is the one caller of both: it paints itself `window_bg()` so it continues the bar it drops out of, where every other menu keeps the lighter `popup_bg()` that separates it from the panel it covers.

Every row — `menu_item`, `menu_header`, `menu_submenu` — shares one set of metrics (`MENU_ICON`, `MENU_TEXT`, `MENU_PAD_X/Y`, `MENU_GAP` in `popup.rs`): a glyph larger than the label on a thin row, so you pick a row by its icon and a long list still fits on screen. Change them there, not per builder.

Three rules worth knowing when you touch this machinery:

- **Never order a system against `screen_menu_dismiss`.** Any `.before`/`.after` on it makes bevy insert an `ApplyDeferred` in front of it, which flushes *every* pending command — including the menu a panel just spawned for the very press being handled. Dismiss would then see a brand-new menu while the opening click is still `just_pressed` and close it on the frame it appeared.
- **A submenu panel is a parentless root node**, positioned in window pixels and despawned by an `on_remove` hook on its row. It can't be a child of the row: a `screen_menu` keeps its items in a height-capped scroll area, and a scroll area clips its children, so the panel would be sliced off at the menu's edge. Same clipping trap tooltips avoid — and the reason `GlobalZIndex` alone never fixes a vanishing popup.
- **Read a UI node's placement from `UiGlobalTransform`, never `GlobalTransform`.** Bevy's layout (since 0.19) writes the former (an `Affine2` whose `translation` is the node's **centre**, in *physical* px; multiply by `ComputedNode::inverse_scale_factor()` for the logical px that `Val::Px` speaks). A UI node's `GlobalTransform` is left at the origin, so anything positioned from it lands in the window's top-left corner.

### Capped tab strips (`overflow_strip`)

`overflow_strip(commands, budget, name)` is a horizontal strip that refuses to outgrow its width budget: items that don't fit are hidden and folded into a **caret button** (`⌄`) at its end, which opens a menu of exactly those items. It returns `(row, items)` — mount `row`, add your items (or point a `keyed_list` at `items`).

```rust
let (row, items) = overflow_strip(
    commands,
    OverflowBudget::Fill { measure: bar, reserve: 66.0 },
    "my-tab",
);
keyed_list(commands, items, my_tab_snapshot);
// …and on each item, so it can be reached once it folds:
commands.entity(tab).insert(
    OverflowEntry::new("file", name, move |w| activate(w, id))
        .on_drag(move |w| start_drag(w, id)),   // optional: draggable out of the menu
);
commands.entity(tab).insert(OverflowKeep);      // active item: never folds
```

Two budgets. `OverflowBudget::Fill { measure, reserve }` takes whatever `measure` was laid out to, less `reserve` for the buttons sharing that container. Use it wherever the strip has a container that fills its slot, so nothing folds while there's still room. `OverflowBudget::Fixed(px)` is a constant cap, for a strip with no container of its own to measure (the centered workspace ribbon). Either way the item container hugs its content, so a trailing button (an add `+`) stays glued to the last item instead of stranding itself at the far edge. Where the layout *around* a strip must not move, fix the width of the strip's container rather than the strip.

The fold is computed from each item's **last width measured while visible**, cached on the item, not from live layout — a hidden node measures zero, so folding an item would shrink the measured content, unfold it, and oscillate every frame. Widths are remembered, so the decision doesn't depend on what's currently folded and settles in one pass.

A **new** item has no remembered width, and the obvious answer — leave it in the flow for a frame so it can be measured — is one frame of an item visibly sitting in a strip it doesn't fit in before folding away. So an item is instead spawned `position: absolute` and `Visibility::Hidden`: taffy still measures it, invisibly and without pushing its neighbours, and `overflow_fit` puts it back the instant it has a width. The strip also caches widths **by `OverflowEntry::label`**, which survives the rebuild a `keyed_list` performs when a row's content changes — the row is a new entity, so its own cached width is gone, and without the label cache every tab activation would re-measure (and so blink) every row the rebuild touched. With it, a rebuilt row is decided in the same frame it was built. `overflow_fit` is ordered after `run_keyed_lists` for exactly that reason.

`OverflowEntry::on_drag` makes the item's row in the caret menu draggable: press and move past a small threshold and the menu closes and the handler runs (the host takes over the drag), press and release without moving and the normal `action` runs. Setting it changes *when* the click fires: an ordinary menu row acts on press, which can't work when the press is also how a drag starts. Use it for a reorderable strip, so a folded item can be dragged back out into it.

`OverflowEntry::icon_color` paints that row's glyph a given colour instead of the menu's muted default, for a strip where the icon's colour carries meaning the label doesn't. Pass an item's type colour, for example, and an item that folds into the caret menu keeps the same glyph in the same colour it had in the strip. It is only honoured on a draggable row; a plain row is drawn by `menu_item`, which owns its own colours.

### Wrapping, rearrangeable toolbars (`arrange_row`)

`arrange_row(commands, name)` is a toolbar row that **wraps** rather than hiding what it can't fit, and whose groups can be dragged into a different order.

```rust
let bar = arrange_row(commands, "vp-toolbar");
let holders = arrange_row_items(commands, fonts, bar, &[(tools, "tools"), (snaps, "snaps")]);
// Bind visibility on the returned holders, not on the groups: hiding a group
// directly would leave its grip behind.
```

Each entry is a group plus the stable key its position is saved under. The row publishes its current order on itself as `ArrangeOrder(Vec<String>)`, rewritten after every drop — save that list and write it back to restore an arrangement; the row reorders to match and leaves keys it doesn't recognise where they already are. (The editor mirrors it into `ViewportSettings.toolbar_order`, which rides along to `project.toml`.)

Each group gets a holder with a small **grip** on its left. A holder is one flex item, so a group never splits across lines — one that doesn't fit moves down whole. Hovering the grip highlights the group it belongs to; dragging it carries the group under the cursor with a blue marker opening at the drop point, so the neighbours visibly shift aside. Only the grip starts a drag, so the controls stay clickable at all times — there's no edit mode to enter and leave.

Three earlier versions of this widget solved "more controls than bar" by taking controls *away* — into a dropdown, a floating panel, then a tray under the bar. Each needed a measure-and-fold pass with its own oscillation traps, and each meant the control you wanted might not be on screen. Wrapping has neither problem: the bar gets taller, everything stays visible, and flexbox does all the work. Pass **clusters**, not individual buttons — a group is what moves and what wraps.

Two rules it depends on, both learned by crashing:

- **Never orphan a live node to carry it.** The dragged holder is `position: absolute` but stays parented. Removing its `ChildOf` to float it makes it an untargeted layout root mid-frame and panics taffy inside `ui_layout_system`.
- **Nothing in the chain may clip.** The dragged holder travels outside its container, and bevy_ui clips absolutely positioned descendants like everything else — the trap that eats tooltips and submenu panels.

The drop index is counted against each group's own box in reading order (line, then x), never as a fraction of the row's width: once a row wraps, that fraction says nothing about where the groups actually are.

### Draggable floating cards (`drag_grip`, `DragHandle`)

A floating card that the user can shove out of the way needs a **handle that moves its parent**, not a node that moves itself. `drag_grip(commands, &fonts.phosphor, target)` spawns the conventional six-dot grip already wired to drag `target`; add it to your header and you're done.

```rust
let card = commands.spawn(( /* absolute-positioned card */ )).id();
let grip = drag_grip(&mut commands, &fonts.phosphor, card);
commands.entity(header).add_child(grip);
```

Insert `DragHandle::new(target)` yourself if you'd rather drag by a whole title bar than by a grip, and `.with_margin(px)` to change how much of the card must stay reachable on screen (24px by default).

This is **not** markup's `draggable="true"` ([`Draggable`](#the-markup-interaction-kernel)), which moves the node it's on — right for a game-UI element you drag directly, wrong for a window, where tagging the card would make every press on it (a button, a list row, a text selection) start a drag.

Three things it handles that `Node.left += delta` does not:

- **Anchor handover.** Cards are usually pinned with `right`/`bottom`, leaving `left` as `Val::Auto`. Reading that as zero teleports the card on the first drag, so the handle resolves the target's real on-screen rect from `UiGlobalTransform` instead, then writes `left`/`top` and clears the opposite pair — the two anchor sets fight if you leave both set.
- **Staying reachable.** A card flung past the window edge takes its close button with it, so the position is clamped to keep a margin on screen.
- **Release anywhere.** The drag ends on mouse-button release, not on `UiInteraction`, so moving faster than the handle follows doesn't silently drop it.

For a floating card parked in a corner, put the handle on the **whole header strip** rather than the grip alone (a 13px glyph is a fussy target for something you reach for precisely when the card is in your way), and give any buttons inside that header `BLOCK` so their press doesn't also start a drag (see *Blocking the pointer* above).

### Folder picker (`folder_picker`)

`folder_picker(commands, fonts, root, selected, max_depth)` is the shared "where should this land?" control: the project's own directory tree as a bordered, scrolling list of rows, one of them selected. It returns a single box entity that **flex-grows**, so drop it into an overlay body between the fixed content above and the buttons below and it fills the leftover height.

```rust
let picker = folder_picker(commands, fonts, &project_root, &default_dest, 2);

// Let the user make a folder that doesn't exist yet. Spawned parentless — drop
// it into your right-aligned button row and it floats at that row's left edge.
let new_folder = folder_new_button(commands, fonts, picker);
commands.entity(buttons).add_children(&[new_folder, cancel, confirm]);

// …later, when your overlay is confirmed:
let dest = pick.path().unwrap_or(&default_dest);   // pick: Res<FolderPick>
```

The pick lives in **one `FolderPick` resource**, not in each caller's state. That's deliberate — a picker only ever appears inside a modal overlay, so at most one is on screen, and a shared resource is what lets the selected-row highlight be a plain reactive `bind_bg` rather than click plumbing rewritten per caller. Seed it by passing `selected`; read it with `FolderPick::path()`.

`root` is always the first row (so "top level" needs no scrolling), `max_depth` bounds the walk below it, and the scan skips dotfolders, `target/` and `node_modules/` and caps out at 300 rows so a huge project can't stall the overlay opening. `folder_dirs(root, max_depth)` exposes the same walk if you want to render rows yourself.

**Creating a destination (`folder_new_button`).** It behaves like a file manager's New Folder, not like a form. Click the row you want the folder to sit *inside*, press **New Folder**, and the folder is created **immediately** as `New Folder` (or `New Folder 1`, `New Folder 2`, … if that name is taken), selected, with its name open for editing **in place on its own row**. **Enter** keeps what you typed, **Escape** keeps the generated name, and clicking away commits like Enter. There is no confirm/cancel pair because there is nothing to confirm — the folder exists either way, so the only open question is what it's called, and there is no half-finished state to abandon.

The button is handed back **parentless** on purpose: it belongs at the left end of the overlay's own Cancel/Confirm row, and a bar of its own under the tree reads as a second, competing row of controls. Only the widget knows how to wire it, only the caller knows where it goes.

It positions itself **absolutely at the row's left edge**, out of flow, so the row's existing buttons lay out exactly as they did before it was added. Don't "fix" that back to an in-flow child with `margin-right: auto`: in a `JustifyContent::FlexEnd` row the auto margin claims the free space the other buttons were sized against, and anything still on the default `flex_shrink: 1` — a plain `button`, unlike `icon_label_button` — gets squeezed to zero width and disappears from the row.

The new folder comes back **already selected**, so confirming the host overlay immediately afterwards lands the asset in it — the caller needs no extra wiring beyond placing the button, and every picker gets the affordance at once instead of three overlays growing three versions of it.

Three things to know if you host a picker:

- **An open rename owns Enter and Escape.** `folder_rename_keys` runs in `PreUpdate` ahead of both `form_enter_submit` and `overlay_dismiss` and consumes the press with `clear_just_pressed` — otherwise Escape would close your whole overlay and Enter would fire its Create button mid-rename.
- A folder created below the picker's `max_depth` **raises** that bound rather than being created invisibly.
- Names are validated before the rename — no separators, no `..`, no reserved Windows characters, and no leading dot (the walk skips dotfolders, so creating one would look exactly like a silent failure). An unusable or already-taken name keeps the generated one and logs to the console rather than holding the field open; the folder is validly named either way.

Used by the marketplace's **Install into** confirmation, the Hierarchy's **Create asset** overlay and the material editor's **Save as** prompt.

### Code editor (`code_editor`)

The `code_editor` widget is a monospace, syntax-highlighted, editable text view. It owns no document model: the host crate attaches a `CodeBindingSpec` (via `bind_code`) of closures that shuttle text in and out — `doc_key` (document identity), `load`, `store`, `make_highlighter` (a per-language tokenizer producing colored `CodeToken` runs), and an optional `font_size` (the live zoom). `renzora_code_editor` wires this to its `CodeEditorState` (open files, active tab, zoom).

**Languages.** The tokenizer (`renzora_code_editor::highlight`) covers Lua, Rust, WGSL, Python, Shell, SQL, JSON, TOML, **BSN** (the `.bsn` scene format — `//` / `/* */` comments, `entity`/`resource` keywords, PascalCase component type paths), and **HTML** (`.html`/`.htm` markup UI — tag names, attributes, quoted values, `&entities;`, and `<!-- -->` comments that thread across lines), picked by file extension. Cross-line state (block comments, HTML comments) threads between lines as an opaque `u32` so a comment opened off-screen still colors correctly when scrolled into view.

**Korean and other IME input.** The editor takes IME input under the same rules as the text inputs below: the syllable being composed is drawn at the caret but is not in the buffer (nor the undo history, nor the bound document) until the IME commits it, a commit undoes as typing, and moving focus mid-composition commits it into the editor being left. Hangul, CJK and other wide characters come from a fallback font at their own advance, measured by a second hidden probe (`wide_w`), so the caret, selection and click positions after them line up. Word wrap still splits lines by character count, so a wrapped line of wide text can run past the right edge.

**Colors are themed.** Every token color and editor-chrome color comes from the active theme's `[syntax]` section via ember's `SyntaxPalette` — see *Theming → Code-editor syntax colors*. Editing them in Settings → Theme recolors the open editor live.

**Editor chrome.** Each row carries its own absolute-positioned overlays, spawned back-to-front ahead of the row's gutter and text: the **current-line highlight** (`current_line`, full viewport width), **indent guides** (`indent_guide`, a vertical rule at each interior indent stop — `TAB_WIDTH` = 4 cols), the **selection** rect (`selection`), and **matching-bracket** boxes (`bracket_match`, shown when the caret is next to a bracket and has no selection; the match is found nesting-aware across lines, bounded so a huge file can't stall the render).

**Rendering is incremental.** `code_render` hashes everything a row draws — its token spans and colors, gutter number, fold state, chrome overlays, and the shared metrics/palette epoch — and a row whose hash is unchanged is left completely untouched: no despawn, no respawn, no relayout, and no text re-shaping. This matters because every keystroke dirties the editor, so a full rebuild ran at frame rate while a key was held (~500 entities per frame, which cost enough to drop the editor to ~25 FPS); an edit now rebuilds only the row it changed. Rows are appended to and popped from the tail only, keeping child order equal to visual order. The chrome overlays live on the row for the same reason — as body-level overlays they had to be rebuilt whenever any row changed.

**Sizing is zoom-aware.** All metrics — line height, gutter width, caret height, and the character advance — are derived from the live `font_size` (logical px) the host pushes through the binding (`CodeEditorState.font_size`, driven by Ctrl +/- and the Settings code-font size). There are no hardcoded pixel sizes.

**Advance is measured, not assumed.** Rather than hardcoding a 0.6em advance, a hidden probe (`code_probe`) reads the active mono font's real laid-out width from its `TextLayoutInfo` and feeds the per-font advance ratio back, so Fira Code / Source Code Pro / custom mono fonts get pixel-correct carets. The measurement is scale-invariant and tightly guarded — a bad/early reading falls back to 0.6 with no regression.

**Monospace is intentional.** Bevy's `PositionedGlyph` (0.19 and 0.20 alike) exposes a glyph's pixel position but *not* its source character/cluster index, so an arbitrary glyph can't be mapped back to a column, which is what proportional-font click/caret hit-testing would need across our multi-token text. Monospace keeps column ↔ pixel math exact and matches every real code editor; ligature mono fonts still work, since a ligature keeps the combined cell advance.

### Text inputs & forms (`text_input`, `textarea`, `EmberForm`)

`text_input` / `password_input` are single-line fields with full caret editing: click places the caret (measured-advance hit-testing), double-click selects all, **drag selects a range** (highlighted, and consumed by typing/Backspace/Delete/paste like an OS field), arrows/Home/End move, and Ctrl+C/X/V/A plus a right-click Copy/Cut/Paste menu operate on the selection when one exists. `textarea` shares the same component (`EmberTextInput`) but keeps Enter as a literal newline.

**IME input (Korean, Japanese, Chinese).** While any text input is focused, ember allows the OS input method on the window and places its candidate window under the caret. The syllable being composed is drawn inline at the caret, replacing the selection it will overwrite, but it is **not** in `EmberTextInput.value` until the IME commits it, so bindings and validators never see half-built text; the in-progress text is the `ImeComposition` resource if a panel needs it. A key the IME consumed (reported as `Key::Process`) is not applied as an edit, and ember clears its `just_pressed` in `ButtonInput<KeyCode>` straight after Bevy's input pass, so an Enter or Escape that finishes a composition submits no form, commits no rename and fires no shortcut, wherever it is read. Ember writes `Window::ime_enabled` only when its own answer changes, so a plugin or game with a text box of its own can switch the IME on while no ember input is focused. Moving focus mid-composition commits what was being composed into the field being left, as an OS text field does; none of it reaches the field that took focus. The game UI's markup `<input>` keeps its own focus (`UiFocus`) and follows the same rules, sharing the window's IME switch with these inputs, as does the code editor (see *Code editor* above). wasm takes no IME input, because winit's IME support is a no-op there.

**Panels may write `EmberTextInput.value` directly** — e.g. clearing it after a send — and the displayed text follows automatically (back to the placeholder when emptied); a sync system watches for external value changes, so no manual `Text` update is needed.

**Forms.** Insert `EmberForm { submit }` on any container holding inputs and a submit button:

```rust
let input = text_input(commands, &fonts.ui, "Say something...", "");
let send  = button(commands, &fonts.ui, "Send");
commands.entity(row).insert(EmberForm { submit: send });
commands.entity(row).add_children(&[input, send]);
```

- **Enter** in a focused single-line input inside the container simulates a press of `submit` by writing `UiInteraction::Pressed` on it: the panel's existing `Changed<UiInteraction>` click handler fires unchanged, so there is no separate "submitted" event to wire. (The simulated press is set in `PreUpdate`, so every `Update` handler sees it regardless of system order, and it is replaced by the pointer's state the next frame; hidden forms, those with a `Display::None` ancestor, never submit.)
- **Tab / Shift+Tab** cycles focus between the form's visible inputs (wrapping, selecting the tabbed-into value). Tab also works without the marker: it falls back to the smallest ancestor subtree containing at least two inputs.

The sign-in modal, chat composer, feed comments, forum reply/new-thread, and teams create/invite forms all use this.

### Reactive values

Builders run once; dynamic values are wired through `renzora_ember::reactive`. A slider stores its value in a `Bound<f32>` so `bind_2way` can read and write it; text is driven with `bind_text`, visibility with `bind_display`, and variable-length lists with `keyed_list`. See *Building Editor Panels → Reactive content* for the full helper table — the same helpers drive widget contents.

### Scroll areas & remembered position

`scroll_view` / `scroll_view_bar` / `scroll_view_pinned` / `scroll_area` wrap content in a smooth-scrolling, auto-hiding-scrollbar viewport. Their position lives on the entity, so a view that gets despawned and rebuilt (a panel that re-spawns, the whole chrome rebuilding on a theme switch) normally snaps back to the top.

To keep the position across rebuilds, use the **keyed** variants and give the view a stable string key:

```rust
let s = scroll_view_keyed(commands, content, "hierarchy");          // flex-fill
let m = scroll_area_keyed(commands, content, 260.0, "status-theme-menu"); // capped
```

The offset is saved in the `ScrollMemory` resource under that key and restored — once the content is laid out — when an identically-keyed view spawns again. Use one **unique** key per logical list; two unrelated lists sharing a key would fight over the same saved offset.

**Scrubbing a ranged field.** Give a `drag_value` a `DragRange` and it draws a fill bar for the value and maps **its own width to the range**, so one pixel of drag is one pixel of bar and the fill keeps pace with the cursor. The widget's authored `step` still sets the feel of an *unranged* field, where there is no width to map. Holding **Shift** scrubs at a tenth of the rate, in both cases.

**Typing into a numeric field.** Click one and the whole value reads as selected — an accent highlight fills the field, and the first keystroke replaces the number wholesale. Once you've typed, the highlight gives way to a caret. Both the boxed and the **flat** variants show the highlight; a flat field has no border or background of its own to put a focus ring on, so it is the only thing saying the field is live. (Skipping it there is what left the viewport toolbar's snap steps and camera-speed field silently in edit mode.) The value fill of a ranged field stands down while you type — a field being typed into is a text box, not a gauge.

**Tab between fields.** A `drag_value` is a Tab stop alongside text inputs (see `widgets/form.rs`). **Tab** commits what was typed, exactly as Enter does, and starts editing the next field with its value selected; **Shift+Tab** goes back. The scope is the same as for text inputs: the nearest `EmberForm`, else the smallest group holding at least two stops, wrapping at either end. Tab in a field with nowhere to go still commits it.

**Wheel over a numeric field.** A `drag_value` (and the markup `drag_value=` kernel) only scrubs its value on **Shift+wheel**. A plain wheel is always handed to the enclosing scroll area, so dragging the panel scrollbar past a field never snags on it and silently changes the number — the panel scroll always wins, and value-scrubbing is an explicit opt-in gesture.

**Three gestures, one target.** The wheel, holding **↑/↓** while hovering, and **middle-click drag** (grab-the-content panning, both axes on `scroll_view_xy` views) all scroll the same view: the frontmost scroll area under the cursor, honoring modal/overlay confinement. Arrow-key scroll stands down while anything owns the arrows as caret keys (focused text input, code editor, editing drag-value). All three multiply by the `ScrollConfig` resource's `speed` — the editor's Settings panel pushes its *Scroll Speed* preference into it (ember can't read `EditorSettings`), the same one-way sync as `DragValueConfig`.

## Theming with `Styled` and `Role`

Instead of baking colors into a widget, attach a `Styled` component naming a `Role`. The `apply_theme` system (in `style::ThemePlugin`) repaints every `Styled` entity from the active `Theme` whenever the theme or the widget's state changes — no rebuild.

```rust
use renzora_ember::style::{Role, Styled, WidgetState};
use renzora_ember::UiInteraction;

commands.spawn((
    Node { /* … */ ..default() },
    BackgroundColor(rgb(tab_active())),   // starting color; apply_theme overrides it
    UiInteraction::default(),
    Styled::new(Role::Button),            // paints from theme.token(Role::Button)
    Name::new("my-button"),
));
```

`Role` values: `Button`, `ButtonAccent`, `IconButton`, `Input`, `Checkbox`, `Segment`, `Toggle`, `Card`, `Badge`, `Alert`, `Toast`, `Tab`, `Panel`, `Menu`. Each maps to a `StyleToken` with per-state fills (`bg`, `bg_hover`, `bg_pressed`, `bg_active`, `bg_disabled`), border colors, geometry (`radius`, padding), and text colors. Your interaction system sets `Styled.state` (`Normal`/`Hover`/`Pressed`/`Active`/`Disabled`); `apply_theme` does the painting:

```rust
fn my_button_interact(
    mut q: Query<(&UiInteraction, &mut Styled), (With<MyMarker>, Changed<UiInteraction>)>,
) {
    for (interaction, mut styled) in &mut q {
        styled.state = match interaction {
            UiInteraction::Pressed => WidgetState::Pressed,
            UiInteraction::Hovered => WidgetState::Hover,
            UiInteraction::None    => WidgetState::Normal,
        };
    }
}
```

The `Theme` is a `Reflect` + Serde resource loaded from project `themes/*.toml` (colors are `#RRGGBB` / `#RRGGBBAA` hex), so the editor and the exported game read the same theme. (Game-side UIs may instead use `renzora_game_ui::UiTheme` semantic tokens with the `UiThemed` marker.)

## GPU vector widgets — WGSL `UiMaterial`s

Gauges, charts, and waveforms aren't drawn with rectangles — they're painted by fragment shaders bound to `bevy_ui` `MaterialNode`s. ember ships three `UiMaterial`s, each backed by an embedded `.wgsl` file:

| Material | Shader | Drives |
|---|---|---|
| `ArcMaterial` | `widgets/gauge/gauge.wgsl` | `gauge`, `knob`, and markup `vector="arc"` / `speedometer` |
| `ChartMaterial` | `widgets/chart/chart.wgsl` | `line_chart`, `sparkline`, `line_chart_live`, markup `vector="line"` |
| `WaveMaterial` | `widgets/waveform/waveform.wgsl` | `waveform`, markup `vector="wave"` |

Each material plugin (`GaugePlugin`/`ChartPlugin`/`WaveformPlugin`) is `is_plugin_added`-guarded, because both `WidgetsPlugin` and the markup `vector` runtime register them and re-adding a `UiMaterialPlugin` for the same material would panic. You don't add them yourself — use the builder fns or markup.

> ⚠️ This used to be drawn with `vello` / `bevy_vello` (`UiVelloScene`, a `Camera2d` + `VelloView` on a `RenderLayers` layer). **vello was removed.** Everything now renders as ordinary `bevy_ui` `MaterialNode`s with `bevy_text` children for labels/readouts. There is likewise **no `renzora_gauges` crate** anymore — gauge drawing is ember's `gauge` widget (`ArcMaterial`).

### Vector widgets in markup

In `.html` markup, request a vector widget with the `vector=` attribute. The loader stamps a `VectorSpec` and the attach/sync systems pick the right material and bind `{{ }}` paths every frame:

```html
<!-- a dial bound to a script variable, with a centred readout -->
<node width="120px" height="120px"
      vector="gauge" value="{{ speed }}" min="0" max="240"
      color="#39d98a" readout="{{ speed }}" unit="km/h" />

<!-- a live line chart from a comma string -->
<node width="200px" height="80px" vector="line" data="{{ frame_times }}" />

<!-- a full speedometer composite: arc + ticks + numeric labels + needle -->
<node width="160px" height="160px"
      vector="speedometer" value="{{ rpm }}" min="0" max="8000"
      start="135" sweep="270" count="8" readout="{{ rpm }}" unit="rpm" />
```

Current `VectorKind`s (and their aliases):

| `vector=` | Aliases | Renders with |
|---|---|---|
| `arc` | `gauge`, `ring` | `ArcMaterial` (+ optional centred `readout`) |
| `bars` | `bar` | bevy_ui rectangles, one per datum |
| `line` | `chart` | `ChartMaterial` |
| `wave` | `waveform` | `WaveMaterial` |
| `speedometer` | `dial` | composite: `ArcMaterial` + `bevy_text` ticks/labels + needle + centre readout |

Common attributes: `value`, `data` (comma string, literal or `{{ path }}`), `min`/`max`, `color`, `track`, `fill`, `thickness`, `count`, `start` (deg, default 135), `sweep` (deg, default 270), `inset` (px), `len` (tick px), `readout`, `unit`, `size`/`readsize`.

> The standalone `ticks` / `labels` / `needle` primitives no longer exist as their own `vector=` kinds — they are assembled inside the `speedometer` composite.

## The markup interaction kernel

Separate from the Rust widget library, markup nodes can opt into behavior through kernel attributes (`renzora_ember::markup::widgets`). These are the declarative analogues of the Rust widgets, and their writes route through the scripting layer's `ScriptReflectionQueue` / `ScriptComponent`:

| Attribute | Component | Behavior |
|---|---|---|
| `toggle="Path.bool"` | `Toggle` | Click flips the bound boolean (checkbox / switch). |
| `drag_value="Path.num" drag_min drag_max` | `DragValue` | Drag horizontally to set the bound number (slider / scrollbar). |
| `fill="Path.num" fill_min fill_max` | `ValueFill` | Node width tracks the value's fraction of the range (slider fill / progress). |
| `toggles="name"` | `Disclose` | Click shows/hides the entity with that `Name` (dropdown / accordion / modal). |

Events (`on_press`, `on_enter`, `on_exit`, `on_spawn`, `on_change`) use bevy_hui's `OnUiPress`/`OnUiEnter`/`OnUiExit`/`OnUiSpawn`/`OnUiChange` components, which feed the firing node into a script's `on_ui(name, args, entity)` hook.

> There is **no `MarkupOnPress`, `MarkupId`, or `MarkupClass` component, and no `class=` attribute.** `id=` and `name=` simply set the entity's `Name`. Reference a reusable markup component with `<node template="path/to/widget.html">` — the old file-stem custom-tag registry was removed, and a bare unknown tag now warns and renders nothing.

## Writing your own GPU widget (advanced)

To paint a custom widget on the GPU, define a `UiMaterial` exactly like ember's. Embed a WGSL shader, derive `AsBindGroup`, register a `UiMaterialPlugin`, and attach a `MaterialNode` to your node. The shape mirrors `ArcMaterial`:

```rust
use bevy::asset::{embedded_asset, Asset};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::ui_render::prelude::{MaterialNode, UiMaterial};
use bevy::ui_render::UiMaterialPlugin;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct RingMaterial {
    #[uniform(0)]
    pub color: Vec4,
    #[uniform(0)]
    pub params: Vec4, // x = progress 0..1, y/z/w = your knobs
}

impl UiMaterial for RingMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://my_plugin/ring.wesl".into()
    }
}

pub struct RingPlugin;
impl Plugin for RingPlugin {
    fn build(&self, app: &mut App) {
        // Guard against double-registration if more than one path adds it.
        if app.is_plugin_added::<UiMaterialPlugin<RingMaterial>>() {
            return;
        }
        embedded_asset!(app, "ring.wesl");
        app.add_plugins(UiMaterialPlugin::<RingMaterial>::default());
    }
}
```

```wgsl
// ring.wesl: a UiMaterial fragment shader, in WESL like every shader since Bevy 0.20.
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

struct Ring { color: vec4<f32>, params: vec4<f32> };
@group(1) @binding(0) var<uniform> u: Ring;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let c = in.size * 0.5;
    let p = in.uv * in.size - c;
    let r = length(p) / (min(in.size.x, in.size.y) * 0.5);
    let on = step(0.85, r) * step(r, 1.0);     // a thin outer ring
    if (on <= 0.0) { discard; }
    return vec4<f32>(u.color.rgb, u.color.a * u.params.x);
}
```

Then spawn the node with a `MaterialNode`, creating the material from `Assets<RingMaterial>`:

```rust
fn spawn_ring(mut commands: Commands, mut mats: ResMut<Assets<RingMaterial>>) {
    let mat = mats.add(RingMaterial {
        color: Vec4::new(0.22, 0.85, 0.54, 1.0),
        params: Vec4::new(0.7, 0.0, 0.0, 0.0),
    });
    commands.spawn((
        Node { width: Val::Px(64.0), height: Val::Px(64.0), ..default() },
        MaterialNode(mat),
        Name::new("ring"),
    ));
}
```

Update the value by mutating the material via its handle in a system (`materials.get_mut(&node.0)`), exactly as `arc_sync`/`chart_sync` do — that's the cheapest way to animate, since it touches only the uniform buffer.

A `.wgsl` written in the old `#import` dialect still loads, because the engine translates it to WESL as it loads; see [Shaders](../rendering/shaders.md).

## Keeping an unused widget free

A widget's systems run every frame for every editor and game that has `EmberPlugin`, whether or not that widget is anywhere on screen. Each one the scheduler starts costs something even when it finds nothing to do, so the built-in widgets gate theirs, in groups, on the one thing that can give them work:

- **The widget existing**: `(knob_drag, knob_apply).run_if(any_with_component::<EmberKnob>)`. Use this for drag, apply and animation systems that only ever touch the widget's own entities.
- **A press or hover changing**: the handlers whose only query is filtered on `Changed<UiInteraction>` share one gate, `any_match_filter::<Changed<UiInteraction>>`, so on a frame where the pointer does nothing they all stand down together.

Put the condition on the tuple, not on each system: a tuple's condition is checked once for the whole group.

The same goes for a panel's or tool's click handlers, across crates. A system in `Update` whose only trigger is a `Changed<UiInteraction>` query joins the shared set `renzora_ember::UiInteractionReactions`:

```rust
app.add_systems(Update, (settings_btn_click, palette_btn_click).in_set(UiInteractionReactions));
```

The set runs only on a frame where some `UiInteraction` changed, or a key, mouse or gamepad button went down or up (keyboard and gamepad navigation write `Pressed` directly during `Update`, so input counts too). On an idle frame its condition is checked once and every handler in it is skipped. The three kinds of system below stay out of it, for the same reasons.

Three kinds of system stay ungated, and a new widget's systems should follow the same rules:

- one that resets a shared flag every frame (the "pointer is over an overlay" flag, the "a number field is being edited" flag), since a gated one would leave it stuck;
- one holding a `Local` drag that has to see the mouse release even after its widget is gone;
- one reading a message stream such as `KeyboardInput` or `MouseWheel`. A gated reader picks up again on messages from before its widget existed, so a shortcut that opens a search box would type its own key into it.

## Where widgets live

Widgets are contributed by plugins. Editor-only widgets and panels ride in editor-scope plugins (`scope = "Editor"` in the crate's `[[package.metadata.renzora.plugin]]` table), linked into the removable `renzora_editor` bundle; game HUD widgets ride in runtime-scope plugins and ship inside the game. Either way you import builders from `renzora_ember::widgets` and theme helpers from `renzora_ember::theme` / `renzora_ember::style`. There is no `renzora::prelude` — use `use renzora::*;` or import individual items.

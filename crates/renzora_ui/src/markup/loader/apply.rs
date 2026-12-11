//! Building one parsed `XNode` onto an entity: [`apply_xnode_to`], which turns
//! a node's tag, attributes and compiled `{prop}` references into bevy_ui
//! components. Everything around it (walking the tree, loading components,
//! attribute helpers, fonts) is in the sibling modules.

use super::*;

/// Build one `XNode` onto `entity`: insert the appropriate bevy_ui components
/// based on node type, parsed `StyleAttr`s, and compiled `{prop}` references.
pub(super) fn apply_xnode_to(
    commands: &mut Commands,
    ctx: &BuildCtx,
    entity: Entity,
    node: &XNode,
    template: &HtmlTemplate,
    node_path: &[u32],
) {
    // `template="path/to/foo.html"` — explicit-path expansion. Takes priority
    // over `<custom_tag>` resolution so an author can use `<node template="x"
    // .../>` on any built-in element and have the inner template's root
    // collapse onto this entity. Property overrides come from `node.defs`
    // (every unknown attribute), slot children come from `node.children` —
    // identical semantics to the registry path, just resolved differently.
    if let Some(written_path) = &node.template {
        let template_path = &component_path(template_dir(ctx.server, ctx.template_handle).as_deref(), written_path);
        let handle: Handle<HtmlTemplate> = ctx.server.load(template_path);
        // `template_deps_ready` already gated us — the asset *should* be in
        // `Assets<HtmlTemplate>` by the time we get here. Bail gracefully if
        // the gate missed an edge case (e.g. hot-reload races); the parent
        // build will be retried next frame and pick it up.
        let Some(component_template) = ctx.templates.get(&handle) else {
            match ctx.server.load_state(handle.id()) {
                bevy::asset::LoadState::Failed(err) => {
                    report_failed_component(template_path, &err.to_string());
                }
                _ => warn!("markup: template `{template_path}` not loaded yet; re-try next frame"),
            }
            return;
        };
        // `<node template="x" label="HP" fill="72%">` → `node.defs = { label,
        // fill }`. Substitute any `{prop}` refs in those override values from
        // the OUTER scope, so chaining works.
        let mut overrides: HashMap<String, String> = HashMap::default();
        for (k, v) in &node.defs {
            overrides.insert(k.clone(), substitute_text(v, ctx.props));
        }
        // `src="..."` is parsed as `Attribute::Path` → `node.src`, not into
        // `defs`. Forward it manually so a template can use `{src}` for its
        // own image source (e.g. the cursor template's `<image src="{src}">`).
        if let Some(s) = &node.src {
            overrides
                .entry("src".to_string())
                .or_insert_with(|| substitute_text(s, ctx.props));
        }
        // The host entity's provenance still points at the *outer* template
        // (it's the entity the user sees and clicks), so stamp it before
        // recursing into the inner template. Children spawned by
        // `build_template_onto` will get their own MarkupSource entries
        // anchored at the inner template's handle.
        commands.entity(entity).insert(MarkupSource { template_handle: ctx.template_handle.clone() });
        // Slot content written inside a scene element is part of that
        // element's markup, not scene entities of its own: it is built like the
        // component around it, hidden and named, and remade with it.
        let slot_ctx = BuildCtx { scene_node: false, ..*ctx };
        let fill = SlotFill {
            nodes: &node.children,
            template,
            ctx: &slot_ctx,
            path: node_path,
        };
        expand_template(
            commands,
            ctx.server,
            ctx.host,
            entity,
            component_template,
            handle,
            ctx.templates,
            &overrides,
            Some(fill),
            // The component's root is built onto this entity, which stays the
            // scene's when it is one.
            ctx.is_scene_entity(entity).then_some(entity),
        );
        return;
    }

    // `<for group="...">` — a runtime-reactive list. Stamp a `ForEach` and fall
    // through to normal node styling so the `<for>` is itself a styled flex
    // container (its `flex_direction`, `row_gap`, etc. apply); the foreach
    // system fills it with one copy of its children per group member.
    if is_for_node(node) && ctx.scene_node {
        let group = node.defs.get("group").cloned().unwrap_or_default();
        commands.entity(entity).insert(crate::markup::foreach::SceneForEach::new(group));
    } else if is_for_node(node) {
        let group = node.defs.get("group").cloned().unwrap_or_default();
        commands.entity(entity).insert(crate::markup::foreach::ForEach::new(
            ctx.template_handle.clone(),
            node_path.to_vec(),
            group,
        ));
    } else if is_input_node(node) {
        // `<input bind="Entity.var" placeholder=".." password="true">` — a
        // focusable text field. Stamp TextInput + UiButton (for click focus);
        // the `Text` is added in the node-type match below. Falls through to
        // node styling so its box/border/padding apply.
        let bind = node.defs.get("bind").cloned().unwrap_or_default();
        let placeholder = node.defs.get("placeholder").cloned().unwrap_or_default();
        let password = node
            .defs
            .get("password")
            .map(|v| v != "false")
            .unwrap_or(false);
        commands
            .entity(entity)
            .insert(crate::markup::input_field::TextInput::new(
                bind,
                placeholder,
                password,
                ctx.host,
            ));
        commands.entity(entity).insert(crate::game_ui::components::UiButton);
    } else if is_icon_node(node) {
        // `<icon>` — styled like a node here; the glyph + Phosphor font are
        // applied later by `icons::apply_icons` (stamped below where the font
        // size/color are known). Fall through to node styling.
    } else if is_canvas_node(node) {
        // `<canvas width=.. height=..>` — a script draw surface. The owning
        // script's `on_draw(g)` (bound to `ctx.host`) paints into it via the SDF
        // shape pool. Falls through to node styling so its size/background apply.
        commands
            .entity(entity)
            .insert(crate::game_ui::script_canvas::ScriptCanvas::new(ctx.host));
    } else if is_camera_view_node(node) {
        // `<camera_view camera="name">`: a scene camera's live picture. The
        // image is made and kept the box's size by `camera_view.rs`; the
        // box itself is styled like any node.
        let camera = node.defs.get("camera").cloned().unwrap_or_default();
        let transparent = node.defs.get("transparent").is_none_or(|v| v != "false");
        commands.entity(entity).insert((
            crate::markup::camera_view::CameraView::new(camera, transparent),
            ImageNode::default(),
        ));
    } else if is_video_node(node) {
        // `<video src="videos/intro.mp4">`: the video plugin decodes it and
        // points this box's image at the frame, so it fits, tints and rounds
        // like an `<image>`. The box is styled like any node.
        let defs = &node.defs;
        let flag = |key: &str, default: bool| {
            defs.get(key).map_or(default, |v| crate::markup::image_attrs::attr_is_true(v))
        };
        let player = renzora_video_api::VideoPlayer {
            path: node.src.clone().or_else(|| defs.get("src").cloned()).unwrap_or_default(),
            playing: flag("autoplay", true) && !flag("paused", false),
            looping: flag("loop", true),
            speed: defs.get("speed").and_then(|s| s.trim().parse().ok()).unwrap_or(1.0),
            muted: flag("muted", false),
            volume: defs.get("volume").and_then(|s| s.trim().parse().ok()).unwrap_or(1.0),
            bus: defs.get("bus").map_or_else(|| "Master".into(), |b| b.trim().to_string()),
            ..Default::default()
        };
        commands.entity(entity).insert((player, ImageNode::default()));
    } else if element_kind(node).is_some() {
        // A widget element: styled like a node here, and stamped once its
        // attributes are compiled (below), so a `{prop}` in `setting=` or
        // `options=` resolves first.
    } else if let NodeType::Custom(name) = &node.node_type {
        // Bare `<custom_tag>` with no `template=` attribute. The file-stem
        // registry that used to resolve these is gone: components are
        // referenced by explicit path. Most unknown tags are a slip of the
        // keyboard, so the Console names the tag that was most likely meant.
        crate::markup::report::warn_once(crate::markup::report::unknown_tag_message(name));
        return;
    }

    let mut layout = Node::default();
    let mut background = None;
    let mut border_color = None;
    let mut border_radius_rect: Option<UiRect> = None;
    let mut font_size = None;
    let mut font_color = None;
    let mut image_src: Option<String> = node.src.clone();

    // Statically-parsed styles (no `{prop}` in attribute value).
    for style in &node.styles {
        apply_style(
            style,
            &mut layout,
            &mut background,
            &mut border_color,
            &mut border_radius_rect,
            &mut font_size,
            &mut font_color,
        );
    }

    // Effective property map = statically-parsed `defs` plus any `{prop}`
    // attributes compiled below. This is what the widget/vector/decoration
    // stampers read, so a component template can forward props into a widget
    // (`<node vector="arc" value="{speed}" min="{min}">`).
    let mut defs = node.defs.clone();

    // Attributes with `{prop}` refs — compile them now with the current scope.
    let mut adapter = AssetServerAdaptor { server: ctx.server };
    let mut compiled_styles: Vec<StyleAttr> = Vec::new();
    let mut compiled_name: Option<String> = None;
    let mut compiled_actions: Vec<Action> = Vec::new();
    for tokens in &node.uncompiled {
        if let Some(attr) = compile_attr(tokens, ctx.props, &mut adapter) {
            match attr {
                Attribute::Style(s) => {
                    apply_style(
                        &s,
                        &mut layout,
                        &mut background,
                        &mut border_color,
                        &mut border_radius_rect,
                        &mut font_size,
                        &mut font_color,
                    );
                    compiled_styles.push(s);
                }
                Attribute::Path(p) => image_src = Some(p),
                // A compiled `key="{prop}"` (non-style) → an effective def, so
                // widget/vector attributes accept props from the call site.
                Attribute::PropertyDefinition(k, v) => {
                    defs.insert(k, v);
                }
                // `name="{glyph}"`: the name, filled in. Dropped here, an
                // icon written that way in a component had no name and every
                // use showed the fallback glyph.
                Attribute::Name(n) => compiled_name = Some(n),
                // `on_press="{action}"`: a component's button sends the event
                // its caller names. Dropped here, the button did nothing.
                Attribute::Action(a) => compiled_actions.push(a),
                // Other compiled attribute kinds (Tag, Id, Target, Watch,
                // Uncompiled) aren't applied per-node here.
                _ => {}
            }
        }
    }

    // `<badge>New</badge>`, `<markdown># Title</markdown>`: text written inside
    // a widget tag is its `text`, the way anyone who has written HTML expects.
    // Widgets read only the attribute, so the text inside was dropped without
    // a word and the badge, chip, alert or card came out empty. The attribute
    // still wins when both are written.
    if element_kind(node).is_some_and(|k| !k.takes_children()) && !defs.contains_key("text") {
        let inner = template.content.get(node.content_id).map(|raw| dedent(raw)).unwrap_or_default();
        let inner = substitute_text(&inner, ctx.props);
        if !inner.is_empty() {
            defs.insert("text".to_string(), inner);
        }
    }

    // Design tokens (see `tokens.rs`): `$name` values, and the attribute sets
    // `class` and `text_style` name. The parser could not read a `$accent` as
    // a colour, so every such attribute is in `defs`; resolved here, each goes
    // back through the parser and lands where it would have if written out.
    let mut tags = node.tags.clone();
    for (key, value) in token_attributes(node, &defs) {
        let (prefix, ident) = match key.split_once(':') {
            Some((p, k)) => (Some(p), k),
            None => (None, key.as_str()),
        };
        match parse_attribute(prefix, ident, &value, &mut adapter) {
            Some(Attribute::Style(s)) => {
                apply_style(
                    &s,
                    &mut layout,
                    &mut background,
                    &mut border_color,
                    &mut border_radius_rect,
                    &mut font_size,
                    &mut font_color,
                );
                compiled_styles.push(s);
                defs.remove(&key);
            }
            Some(Attribute::Path(p)) => image_src = Some(p),
            Some(Attribute::PropertyDefinition(k, v)) => {
                defs.insert(k, v);
            }
            Some(Attribute::Tag(k, v)) => {
                tags.insert(k, v);
            }
            _ => {}
        }
    }
    // Every style the element has, written, compiled from a `{prop}` or from
    // a token, in the order they apply.
    let styles: Vec<StyleAttr> = node.styles.iter().cloned().chain(compiled_styles).collect();

    // `border_radius` lives on `Node`; map `UiRect` (top,right,bottom,left) to
    // the adjacent corners (top→top_left, right→top_right, …).
    if let Some(r) = border_radius_rect {
        layout.border_radius.top_left = r.top.into();
        layout.border_radius.top_right = r.right.into();
        layout.border_radius.bottom_right = r.bottom.into();
        layout.border_radius.bottom_left = r.left.into();
    }

    // Capture the authored display before `layout` is moved, so a `show=`
    // conditional can restore it when the condition is true.
    let display_when_shown = layout.display;
    // What a `shape` needs from the layout, before it moves into the entity.
    let layout_border = layout.border;
    let corner_round = match layout.border_radius.top_left.x {
        Val::Px(r) => r,
        _ => 0.0,
    };

    let mut ec = commands.entity(entity);
    ec.insert(layout);
    for style in &styles {
        apply_component_style(style, &mut ec);
    }
    if let Some(kind) = element_kind(node) {
        // A container element (scroll, tabs, tree) moves its markup children
        // into the widget it builds. A scene node's children are scene
        // entities, which that move would hide inside a generated widget the
        // next rebuild despawns, taking them with it. Until containers learn to
        // leave scene children where they are, a scene node is a plain box.
        if ctx.scene_node && kind.takes_children() {
            warn!(
                "renzora_ui: a <{}> placed in the scene is not supported yet; it shows as a box",
                display_name(node)
            );
        } else {
            ec.insert(crate::markup::elements::MarkupElement::new(kind, &defs, ctx.host));
        }
    }

    // `show="{{ cond }}"` — conditional visibility. Stamp a `ShowBinding` the
    // binding system evaluates each frame (Display::None when falsy).
    if let Some(expr) = tags.get("show") {
        ec.insert(crate::markup::binding::ShowBinding::new(
            expr.clone(),
            ctx.host,
            display_when_shown,
        ));
    }

    // Interactive widget behaviors (see `widgets.rs`). Each needs `UiButton` so
    // it tracks `UiInteraction`. Targets are plain paths (not `{{ }}`).
    if let Some(target) = defs.get("toggle") {
        ec.insert(crate::markup::widgets::Toggle {
            target: target.clone(),
            host: ctx.host,
        });
        ec.insert(crate::game_ui::components::UiButton);
    }
    if let Some(target) = defs.get("drag_value") {
        let min = defs.get("drag_min").and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let max = defs.get("drag_max").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        ec.insert(crate::markup::widgets::DragValue {
            target: target.clone(),
            min,
            max,
            host: ctx.host,
        });
        ec.insert(crate::game_ui::components::UiButton);
        // `UiCursor` is kept up to date from picking and gives the cursor's
        // position within the node, which is what the drag reads.
        ec.insert(crate::UiCursor::default());
    }
    // `image_fill="0.75"` — declare a textured fill with a starting fraction and
    // let something else drive it later, by writing `UiImageFill.value` from a
    // script or from the inspector. The `fill=` attribute below is the other
    // half of the same idea: it *binds* the fraction to a reflected path.
    // Both exist because a Rust script has no reflected path to point at — it
    // holds the component and writes it — while Lua and the inspector do.
    if let Some(spec) = defs.get("image_fill") {
        match spec.trim().parse::<f32>() {
            Ok(value) => {
                let direction = defs
                    .get("fill_dir")
                    .and_then(|s| parse_progress_direction(s))
                    .unwrap_or(crate::game_ui::components::ProgressDirection::LeftToRight);
                let extent_px = defs
                    .get("fill_extent")
                    .and_then(|s| s.trim().trim_end_matches("px").parse().ok())
                    .unwrap_or(0.0);
                ec.insert(crate::game_ui::components::UiImageFill {
                    value,
                    max: 1.0,
                    direction,
                    extent_px,
                });
            }
            Err(_) => warn!(
                "renzora_ui: image_fill=\"{spec}\" is not a number — use \
                 fill=\"Some.path\" to bind a fraction, or a literal like \
                 image_fill=\"0.75\" to set a starting one"
            ),
        }
    }

    if let Some(target) = defs.get("fill") {
        let min = defs.get("fill_min").and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let max = defs.get("fill_max").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let direction = defs
            .get("fill_dir")
            .and_then(|s| parse_progress_direction(s))
            .unwrap_or(crate::game_ui::components::ProgressDirection::LeftToRight);
        let extent_px = defs
            .get("fill_extent")
            .and_then(|s| s.trim().trim_end_matches("px").parse().ok())
            .unwrap_or(0.0);
        ec.insert(crate::markup::widgets::ValueFill {
            target: target.clone(),
            min,
            max,
            host: ctx.host,
            direction,
            extent_px,
        });
        // A fill is decorative — let clicks pass through to the slider track
        // beneath it so dragging works across the filled portion.
        ec.insert(PASS_THROUGH);
    }
    if let Some(target) = defs.get("toggles") {
        ec.insert(crate::markup::widgets::Disclose {
            target: target.clone(),
        });
        ec.insert(crate::game_ui::components::UiButton);
    }

    // `<icon name="...">` — stamp the Icon; the icons system renders the glyph
    // in the Phosphor font. Size from `font_size` (or `size`), color from
    // `font_color`.
    if is_icon_node(node) {
        let raw_size = font_size
            .or_else(|| defs.get("size").and_then(|s| s.parse().ok()))
            .unwrap_or(16.0);
        let size = if raw_size.is_finite() {
            raw_size.clamp(1.0, 512.0)
        } else {
            16.0
        };
        // `name="check"` parses to the entity `Name` (node.name), not defs —
        // that's the icon name. Fall back to defs["icon"] if someone used that.
        let icon_name = compiled_name
            .clone()
            .or_else(|| node.name.clone())
            .or_else(|| defs.get("icon").cloned())
            .unwrap_or_default();
        ec.insert(crate::icons::Icon::new(icon_name, size, font_color));
    }
    // Every markup node is its own selectable widget — the canvas editor
    // hit-tests `UiWidget` entities, so clicking a `<text>` inside a `<panel>`
    // lands on the text (deepest match wins). Combined with `MarkupSource`
    // below, that makes per-element edits round-trip to the `.html` file.
    ec.insert((crate::game_ui::UiWidget::default(), crate::markup::provenance::MarkupBuilt));
    // …and no markup node belongs in the scene hierarchy.
    //
    // The `.html` is the source of truth for this tree: it is rebuilt from the
    // file on every load and hot-reload, and `finalize_pending_templates`
    // despawns the whole subtree before rebuilding it. So the hierarchy showing
    // it offered a tree you could select in and reorder, whose edits the next
    // rebuild silently threw away — and the scene *saved* it, serialising a
    // duplicate of the template into the scene file that is discarded on load.
    //
    // The scene panel shows the canvas; the canvas's own editor shows what is on
    // it. Marked per node rather than once on the root because the hierarchy's
    // `HideInHierarchy` deliberately does not cascade to children (it is how
    // dropped-model wrapper nodes are skipped without hiding the meshes under
    // them); the scene *saver* does cascade, via `has_hidden_ancestor`.
    //
    // A scene node is the exception: it is saved and edited like any entity,
    // and so is one a component's root was built onto.
    if !ctx.is_scene_entity(entity) {
        ec.insert(renzora_scene_api::HideInHierarchy);
    }

    // `hover:` / `pressed:` color overrides + tween timing → `Interactive`.
    // The parser makes these `StyleAttr::Hover/Pressed(inner)`; collect the
    // background/border ones so `transitions::apply_interactive` can swap/ease
    // them on interaction. (Base colors are the already-computed `background` /
    // `border_color`.)
    {
        let mut hover_bg = None;
        let mut hover_border = None;
        let mut hover_text = None;
        let mut pressed_bg = None;
        let mut pressed_border = None;
        let mut pressed_text = None;
        let mut tween = 0.0_f32;
        for style in &styles {
            match style {
                StyleAttr::Hover(inner) => match inner.as_ref() {
                    StyleAttr::Background(c) => hover_bg = Some(*c),
                    StyleAttr::BorderColor(c) => hover_border = Some(*c),
                    StyleAttr::FontColor(c) => hover_text = Some(*c),
                    _ => {}
                },
                StyleAttr::Pressed(inner) => match inner.as_ref() {
                    StyleAttr::Background(c) => pressed_bg = Some(*c),
                    StyleAttr::BorderColor(c) => pressed_border = Some(*c),
                    StyleAttr::FontColor(c) => pressed_text = Some(*c),
                    _ => {}
                },
                StyleAttr::Delay(d) | StyleAttr::Duration(d) => tween = *d,
                _ => {}
            }
        }

        if hover_bg.is_some()
            || hover_border.is_some()
            || pressed_bg.is_some()
            || pressed_border.is_some()
            || hover_text.is_some()
            || pressed_text.is_some()
        {
            // The transition system mutates BackgroundColor/BorderColor, so make
            // sure they exist even when only a hover/pressed value was given.
            if background.is_none() && (hover_bg.is_some() || pressed_bg.is_some()) {
                ec.insert(BackgroundColor(Color::NONE));
            }
            // UiInteraction must be present to detect hover/press. Buttons already
            // require it; insert for plain hover nodes too (harmless on buttons).
            // Text and icons follow the button they are in instead (see
            // `transitions::interaction_of`), and taking the pointer themselves
            // would only make a hover flicker as it crosses the letters.
            let paints_box = hover_bg.is_some() || hover_border.is_some() || pressed_bg.is_some() || pressed_border.is_some();
            if !is_label(node) || paints_box {
                ec.insert(UiInteraction::default());
            }
            let shaped = defs.contains_key("shape");
            // A plain box with only a hover colour goes back to clear, not
            // to whatever it showed last. (A shape with no fill goes back
            // to its gradient, which `None` already means.)
            let unset = |base: Option<Color>, other: bool| match base {
                None if other && !shaped => Some(Color::NONE),
                b => b,
            };
            ec.insert(crate::markup::transitions::Interactive {
                base_bg: unset(background, hover_bg.is_some() || pressed_bg.is_some()),
                hover_bg,
                pressed_bg,
                base_border: unset(border_color, hover_border.is_some() || pressed_border.is_some()),
                hover_border,
                pressed_border,
                base_text: font_color
                    .or((hover_text.is_some() || pressed_text.is_some()).then_some(Color::WHITE)),
                hover_text,
                pressed_text,
                duration: tween,
                ..default()
            });
        }
    }

    // `draggable="true"` (parsed into `node.tags`) opts the entity into the
    // drag system. Any value except `"false"` counts as truthy — same loose
    // semantics HTML's own `draggable` attr uses.
    if let Some(v) = tags.get("draggable") {
        if v != "false" {
            ec.insert(Draggable);
        }
    }

    // `drag_item` — a drag-and-drop source. Payload is the binding host (the
    // item entity inside a `<for>`). Needs UiButton for UiInteraction.
    if defs.contains_key("drag_item") || tags.contains_key("drag_item") {
        ec.insert(crate::markup::dnd::DragItem { payload: ctx.host });
        ec.insert(crate::game_ui::components::UiButton);
        // Pass so the item still receives UiInteraction (for pickup) but doesn't
        // block the drop zone beneath it from detecting the cursor.
        ec.insert(PASS_THROUGH);
    }
    // `cursor="grab"` — OS cursor icon shown while this node is hovered.
    if let Some(name) = defs.get("cursor") {
        if let Some(icon) = crate::cursor_icon::parse_cursor(name) {
            ec.insert(crate::cursor_icon::HoverCursor(icon));
            ec.insert(UiInteraction::default());
        }
    }
    // `dropzone drop_group="basket" on_drop="..."` — a drop target.
    if defs.contains_key("dropzone") || tags.contains_key("dropzone") {
        ec.insert(crate::markup::dnd::DropZone {
            drop_group: defs.get("drop_group").cloned(),
            on_drop: defs.get("on_drop").cloned(),
        });
        ec.insert(crate::UiCursor::default());
        ec.insert(UiInteraction::default());
    }

    // `vector="gauge|ring|bars|line|waveform|speedometer"` — a vector graphic
    // rendered with ember's own WGSL widgets (see `vector.rs`). bevy_ui lays the
    // node out; the `vector_attach`/`*_sync` systems then add the right material
    // / children and drive them from the spec + live `{{ }}` bindings.
    if defs.contains_key("vector") {
        if let Some(spec) = crate::markup::vector::spec_from_defs(&defs, ctx.host) {
            ec.insert(spec);
        }
    }

    // `particles="vfx/sparks.vfx"`: a particle effect pinned to the box, drawn
    // on the canvas's 2D layer (`game_ui::draw2d::particles`).
    if let Some(p) = crate::game_ui::draw2d::UiParticles::from_attrs(
        defs.get("particles").map(|s| s.as_str()),
        defs.get("particle_scale").map(|s| s.as_str()),
    ) {
        ec.insert(p);
    }

    // `text_outline` and `text_gradient` (see `text_fx.rs`).
    crate::markup::text_fx::apply(&defs, &mut ec);
    // `filter="grayscale(1) brightness(0.6)"` (see `colour_filter.rs`).
    crate::markup::colour_filter::apply(&defs, &mut ec);

    // `shape="hexagon"` etc.: the box's paint goes into its `BoxShape` (see
    // `shape.rs`), which the 2D shape renderer draws (`game_ui::draw2d`). It
    // reads the same `background` / `gradient` / `border` / `shadow` a plain
    // box would, plus `border_gradient` and `glow`.
    use crate::markup::decor;
    use crate::markup::shape;
    let glow = defs.get("glow").and_then(|v| shape::parse_glow(v));

    // Movement, fades and animations (see `motion.rs`): parsed here, ahead of
    // the shape, because a shape's paint layer is sized for the largest glow
    // it will ever show, and a hover glow can be larger than its own.
    let fx_duration = styles.iter().find_map(|s| match s {
        StyleAttr::Duration(d) | StyleAttr::Delay(d) => Some(*d),
        _ => None,
    });
    let hover_fx = crate::markup::transitions::HoverFx::from_defs(&defs, fx_duration);
    let animate = crate::markup::animate::UiAnimate::from_defs(&defs);
    let opacity = defs.get("opacity").and_then(|v| crate::markup::motion::parse_opacity(v));
    let fx_glow_reach = hover_fx.as_ref().and_then(|f| f.max_glow_reach());
    let glow_reach = match (glow.map(|(r, _)| r), fx_glow_reach) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    // The glow a shape is made with: its own, widened to the hover glow's
    // reach, or a clear one that a hover glow fades into.
    let shape_glow = glow_reach.map(|r| (r, glow.map_or(Color::NONE, |(_, c)| c)));
    // A free outline, `polygon(...)`, is drawn from the element's `Shape2d`
    // (see `game_ui::element_shape`). A scene element is given one from its
    // markup; a box a template builds has no markup to be given it from, so
    // it gets it here, or it draws its rectangle. That is also how a world
    // sign's copy of its scene UI keeps the outlines the scene shows, since
    // the copy is built as a template.
    if !ctx.scene_node {
        if let Some(outline) = defs.get("shape").and_then(|s| crate::game_ui::element_shape::outline_from_spec(s)) {
            if outline.kind == renzora_ui_api::shape::Shape2dKind::Polygon {
                ec.insert(outline);
            }
        }
    }
    let box_shape = match defs.get("shape") {
        Some(spec) => match shape::ShapeKind::parse(spec) {
            Some(kind) => {
                let px = |v: Val| match v {
                    Val::Px(p) => p,
                    _ => 0.0,
                };
                let shadow = defs.get("shadow").and_then(|v| decor::parse_shadow(v)).and_then(|s| {
                    s.0.first().map(|s| {
                        (vec2(px(s.x_offset), px(s.y_offset)), px(s.blur_radius), s.color)
                    })
                });
                Some(shape::BoxShape {
                    kind,
                    round: corner_round,
                    fill: background,
                    gradient: defs
                        .get("gradient")
                        .and_then(|v| decor::parse_gradient_parts(v))
                        .map(Into::into),
                    stroke_width: px(layout_border.top),
                    stroke: border_color,
                    stroke_gradient: defs
                        .get("border_gradient")
                        .and_then(|v| decor::parse_gradient_parts(v))
                        .map(Into::into),
                    glow: shape_glow,
                    shadow,
                    image: None,
                    opacity: 1.0,
                })
            }
            None => {
                warn!(
                    "renzora_ui: shape=\"{spec}\" is not a shape; expected rect, hexagon, \
                     hexagon flat, diamond, octagon, ellipse, chamfer <px>, skew <deg>, \
                     polygon <sides>, star <points> or polygon(<x>% <y>%, ...)"
                );
                None
            }
        },
        None => None,
    };
    let is_shape = box_shape.is_some();
    // `shadow="inset 0 2px 10px #000000AA"`: inside the box, plain or shaped.
    if let Some(inset) = defs.get("shadow").and_then(|v| decor::parse_inset_shadows(v)) {
        ec.insert(inset);
    }
    // `border_style="dashed"` / `"dotted"`, with `border_dash="12px 6px"`.
    if let Some(style) =
        defs.get("border_style").and_then(|v| decor::UiBorderStyle::parse(v, defs.get("border_dash").map(|d| d.as_str())))
    {
        ec.insert(style);
    }
    // `shadow` may list several, separated by commas.
    let own_shadows: Vec<bevy::ui::ShadowStyle> = defs
        .get("shadow")
        .and_then(|v| decor::parse_shadow(v))
        .map(|s| s.0)
        .unwrap_or_default();
    if let Some(s) = box_shape {
        ec.insert(s);
    } else {
        // `gradient="linear 180deg #A #B"` / `shadow="0px 6px 16px #00000088"`:
        // native bevy_ui decoration (see `decor.rs`). Static; no per-frame
        // system.
        if let Some(g) = defs.get("gradient").and_then(|v| decor::parse_gradient(v)) {
            ec.insert(g);
        }
        if let Some(g) = defs.get("border_gradient").and_then(|v| decor::parse_border_gradient(v)) {
            ec.insert(g);
        }
        let mut shadows = own_shadows.clone();
        if let Some((reach, color)) = glow {
            shadows.push(decor::glow_shadow(reach, color));
        }
        // A hover glow needs a shadow list to be written into, even on a box
        // with none of its own.
        if !shadows.is_empty() || fx_glow_reach.is_some() {
            ec.insert(BoxShadow(shadows));
        }
    }

    // `rotate="45deg"` / `scale="1.2"`: turn or grow a box (and everything in
    // it) about its centre, without changing the layout around it.
    let rotate = defs
        .get("rotate")
        .and_then(|v| v.trim().trim_end_matches("deg").parse::<f32>().ok());
    let scale = defs.get("scale").and_then(|v| v.trim().parse::<f32>().ok());
    let moves = hover_fx.is_some() || animate.is_some() || opacity.is_some();
    if rotate.is_some() || scale.is_some() || moves {
        ec.insert(bevy::ui::UiTransform {
            rotation: Rot2::degrees(rotate.unwrap_or(0.0)),
            scale: Vec2::splat(scale.unwrap_or(1.0)),
            ..bevy::ui::UiTransform::IDENTITY
        });
    }
    if moves {
        use crate::markup::motion::{Motion, Pose};
        let mut motion = Motion::new(Pose {
            rotate: rotate.unwrap_or(0.0),
            scale: Vec2::splat(scale.unwrap_or(1.0)),
            opacity: opacity.unwrap_or(1.0),
            ..Pose::NEUTRAL
        });
        motion.base_glow = glow;
        motion.shadows = own_shadows;
        if is_shape {
            motion.shape_glow_reach = glow_reach;
        }
        let spins = animate.as_ref().is_some_and(|a| a.uses_gradient());
        if spins {
            motion.base_gradient_angle = defs
                .get("gradient")
                .and_then(|v| decor::parse_gradient_parts(v))
                .filter(|g| !g.radial)
                .map(|g| g.angle_deg);
        }
        ec.insert(motion);
        // Hover and press need the pointer; text and icons follow the button
        // they are in.
        let on_pointer = hover_fx.is_some()
            || animate
                .as_ref()
                .is_some_and(|a| a.tracks.iter().any(|t| t.trigger != crate::markup::animate::Trigger::Always));
        if on_pointer && !is_label(node) {
            ec.insert(UiInteraction::default());
        }
        if let Some(fx) = hover_fx {
            ec.insert(fx);
        }
        if let Some(a) = animate {
            ec.insert(a);
        }
    }

    // Event listeners (`on_press="..."`, `on_enter="..."`, `on_exit="..."`,
    // `on_spawn`, `on_change`) get attached as the parser's `OnUi*` components.
    // `interactions.rs` then watches `Changed<UiInteraction>` on these entities
    // and forwards the names into `renzora::ScriptUiInbox` so every script's
    // `on_ui(name, args, entity)` Lua hook fires.
    for action in node.event_listener.iter().chain(&compiled_actions) {
        match action {
            Action::OnPress(fns) => {
                ec.insert(OnUiPress(fns.clone()));
            }
            Action::OnEnter(fns) => {
                ec.insert(OnUiEnter(fns.clone()));
            }
            Action::OnExit(fns) => {
                ec.insert(OnUiExit(fns.clone()));
            }
            Action::OnSpawn(fns) => {
                ec.insert(OnUiSpawn(fns.clone()));
            }
            Action::OnChange(fns) => {
                ec.insert(OnUiChange(fns.clone()));
            }
        }
    }

    // Provenance: which template built this node, so the editor knows it is a
    // live template's (edited in its file) and the code editor can open it.
    // Skipped for entities whose handle is `default()` (built from text with
    // no file behind it).
    if ctx.template_handle != &Handle::<HtmlTemplate>::default() {
        ec.insert(MarkupSource { template_handle: ctx.template_handle.clone() });
    }

    // A shaped box paints through its shape layer, never as a rectangle.
    if !is_shape {
        if let Some(c) = background {
            ec.insert(BackgroundColor(c));
        }
        if let Some(c) = border_color {
            ec.insert(BorderColor::all(c));
        }
    }
    // Always set a `Name` so the entity is visible in the hierarchy panel and
    // identifiable. A scene node already has the one it was imported with or
    // renamed to, and keeps it.
    if !ctx.is_scene_entity(entity) {
        ec.insert(Name::new(compiled_name.clone().unwrap_or_else(|| display_name(node))));
    }

    match &node.node_type {
        NodeType::Button => {
            ec.insert(crate::game_ui::components::UiButton);
        }
        NodeType::Text => {
            // `<text>HERE</text>`: text content lives in the template's slot
            // map, indexed by the node's `content_id` (captured at parse). May
            // contain `{prop}` references.
            let raw = template
                .content
                .get(node.content_id)
                .cloned()
                .unwrap_or_default();
            let content = substitute_text(raw.trim(), ctx.props);
            if !content.is_empty() {
                // Runtime binding (`{{ Component.field }}`): stamp a
                // `TextBinding` so `binding::update_text_bindings` re-resolves
                // it against `ctx.host`'s live components each frame. The
                // initial `Text` is the raw token; the system overwrites it
                // on the first tick.
                if has_binding(&content) {
                    ec.insert(crate::markup::binding::TextBinding::new(content.clone(), ctx.host));
                }
                // `font="fonts/x.ttf"` names the text's own font, which it
                // keeps; otherwise it follows the UI font (see `MarkupText`).
                // The attribute was parsed and then dropped, so a sign written
                // in one typeface came out in another.
                //
                // The parser files `font` as a style, not a plain attribute, so
                // it is read from there first; looking only in `defs` found
                // nothing and every `font=` was silently ignored.
                let own_font = styles
                    .iter()
                    .find_map(|s| match s {
                        StyleAttr::Font(crate::markup::parse::FontReference::Handle(h)) => {
                            Some(bevy::text::FontSource::Handle(h.clone()))
                        }
                        // No extension: a family name, which picks the face
                        // matching `font_weight` / `font_style` from every font
                        // loaded (a project's `fonts/` folder is).
                        StyleAttr::Font(crate::markup::parse::FontReference::Path(p)) => {
                            Some(bevy::text::FontSource::Family(p.trim().into()))
                        }
                        _ => None,
                    })
                    .or_else(|| {
                        defs.get("font")
                            .map(|p| p.trim())
                            .filter(|p| !p.is_empty())
                            .map(|p| bevy::text::FontSource::Handle(ctx.server.load(p.to_string())))
                    });
                let content = match defs.get("text_transform") {
                    Some(t) => crate::markup::typography::transform_text(&content, t),
                    None => content,
                };
                ec.insert(Text::new(content));
                let typo = crate::markup::typography::Typography::from_defs(&defs, font_size);
                let mut tf = TextFont::default();
                if let Some(s) = font_size {
                    tf.font_size = TextFont::from_font_size(s).font_size;
                }
                if let Some(w) = typo.weight {
                    tf.weight = w;
                }
                if let Some(s) = typo.style {
                    tf.style = s;
                }
                if let Some(w) = typo.width {
                    tf.width = w;
                }
                match own_font {
                    Some(font) => {
                        tf.font = font;
                        ec.insert(tf);
                    }
                    None => {
                        ec.insert((MarkupText, tf));
                    }
                }
                typo.insert(&mut ec);
                if let Some(c) = font_color {
                    ec.insert(TextColor(c));
                }
                // `text_align="center"` lines the text up inside its own box. It
                // was read nowhere, so a centred label came out left-aligned
                // with no warning; the box still has to be wider than the text
                // (a `width`, or `align_self="stretch"`) for it to show.
                let justify = match defs.get("text_align").or_else(|| defs.get("text-align")) {
                    Some(align) => {
                        let parsed = parse_text_align(align);
                        if parsed.is_none() {
                            warn!(
                                "renzora_ui: text_align=\"{align}\" is not an alignment; \
                                 expected left, center, right or justify"
                            );
                        }
                        parsed
                    }
                    None => None,
                };
                // One `TextLayout` carries both the alignment and the wrapping,
                // so they are inserted together.
                if justify.is_some() || typo.linebreak.is_some() {
                    ec.insert(bevy::text::TextLayout {
                        justify: justify.unwrap_or_default(),
                        linebreak: typo.linebreak.unwrap_or_default(),
                    });
                }
            }
        }
        NodeType::Image => {
            // Every `<image>` gets a `MarkupImage` marker so the inspector can
            // surface the "UI Image" drag-drop slot even before `src` is set.
            ec.insert(MarkupImage);
            // `ImageNode` only gets inserted when `src` actually resolves to a
            // non-empty path — otherwise `server.load("")` errors out and we'd
            // be left with a broken image handle on what's meant to render as
            // a styled `<node>` fallback (e.g. the default `<cursor>` dot).
            if let Some(src) = image_src {
                if !src.is_empty() {
                    // `image_mode="sliced(8)"` etc. A bad value warns and falls
                    // back to `Auto` rather than being ignored in silence —
                    // "my nine-slice did nothing" is otherwise indistinguishable
                    // from a misspelled attribute.
                    let image_mode = match defs.get("image_mode") {
                        Some(spec) => {
                            crate::markup::image_attrs::parse_image_mode(spec).unwrap_or_else(|| {
                                warn!(
                                    "renzora_ui: image_mode=\"{spec}\" is not a valid mode — \
                                     expected auto, stretch, sliced(..) or tiled(..); using auto"
                                );
                                NodeImageMode::Auto
                            })
                        }
                        None => NodeImageMode::Auto,
                    };

                    // `pixelated` swaps the asset server's default linear
                    // sampler for nearest, which pixel art needs at any scale
                    // but 1:1. Opt-in per node: the editor's own interface is
                    // built from this markup, so this cannot key off a
                    // project-wide art-style setting.
                    let pixelated = defs
                        .get("pixelated")
                        .is_some_and(|v| crate::markup::image_attrs::attr_is_true(v));
                    let image = if pixelated {
                        let sampler = crate::markup::image_attrs::pixelated_sampler();
                        ctx.server
                            .load_builder()
                            .with_settings(move |s: &mut bevy::image::ImageLoaderSettings| {
                                s.sampler = sampler.clone();
                            })
                            .load::<bevy::image::Image>(src)
                    } else {
                        ctx.server.load(src)
                    };

                    ec.insert(ImageNode {
                        image,
                        image_mode,
                        ..default()
                    });
                }
            }
        }
        NodeType::Node
        | NodeType::Custom(_)
        | NodeType::Slot
        | NodeType::Template
        | NodeType::Property => {}
    }

    // `<input>` renders its edited value as text on the entity itself; the
    // input system (`input_field::sync_inputs`) keeps it updated.
    if is_input_node(node) {
        ec.insert((Text::new(String::new()), MarkupText));
        if let Some(s) = font_size {
            ec.insert(TextFont::from_font_size(s));
        }
        if let Some(c) = font_color {
            ec.insert(TextColor(c));
        }
    }
}

/// The text inside a widget tag, without the indentation the template gave it.
///
/// Text written inside `<markdown>` or `<code_block>` is usually indented to
/// line up with the markup around it. Kept as written, every line would start
/// with the same run of spaces, which markdown reads as a code block and a
/// code block shows as a margin, so the indent all lines share is removed and
/// the blank lines around it dropped.
pub(crate) fn dedent(raw: &str) -> String {
    let lines: Vec<&str> = raw.lines().collect();
    let first = lines.iter().position(|l| !l.trim().is_empty());
    let last = lines.iter().rposition(|l| !l.trim().is_empty());
    let (Some(first), Some(last)) = (first, last) else {
        return String::new();
    };
    let body = &lines[first..=last];
    let indent = body
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    body.iter()
        // `get`, not slicing: a line indented with a wider space character
        // than the others would put the cut inside a character.
        .map(|l| l.get(indent..).map_or(l.trim(), str::trim_end))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod dedent_tests {
    use super::dedent;

    #[test]
    fn inner_text_loses_its_shared_indent_and_blank_edges() {
        assert_eq!(dedent("New"), "New");
        assert_eq!(dedent("\n    # Title\n\n    Body text\n      indented\n  "), "# Title\n\nBody text\n  indented");
        assert_eq!(dedent("   \n  "), "");
    }
}


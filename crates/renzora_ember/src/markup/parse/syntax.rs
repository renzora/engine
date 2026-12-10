use super::adaptor::AssetLoadAdaptor;
use super::components::{AnimationDirection, Atlas};
use super::data::{
    Action, AttrSpan, AttrTokens, Attribute, FontReference, HtmlTemplate, NodeType, Span, StyleAttr, XNode,
};
use super::util::SlotMap;
use bevy::math::{Rect, UVec2, Vec2};
use bevy::platform::collections::HashMap;
use bevy::prelude::EaseFunction;
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use bevy::text::{Justify, LineBreak, TextLayout};
use bevy::ui::widget::{NodeImageMode, TextShadow};
use bevy::ui::{
    AlignContent, AlignItems, AlignSelf, Display, FlexDirection, FlexWrap, GlobalZIndex,
    GridAutoFlow, GridPlacement, GridTrack, JustifyContent, JustifyItems, JustifySelf, Outline,
    Overflow, OverflowAxis, VisualBox, OverflowClipMargin, PositionType, RepeatedGridTrack,
    ZIndex,
};
use bevy::{
    color::Color,
    ui::{UiRect, Val},
};
use nom::{
    branch::alt,
    bytes::complete::{is_not, tag, take_until, take_while, take_while1, take_while_m_n},
    character::complete::{char, multispace0},
    combinator::{complete, map, map_parser, not, rest},
    error::{context, ContextError, ErrorKind, ParseError},
    multi::{many0, separated_list1},
    number::complete::float,
    sequence::{delimited, preceded, terminated, tuple},
    IResult, Parser,
};

impl std::fmt::Debug for XmlAttr<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "(prefix:{} key:{} value:{})",
            std::str::from_utf8(self.prefix.unwrap_or_default()).unwrap_or_default(),
            std::str::from_utf8(self.key).unwrap_or_default(),
            std::str::from_utf8(self.value).unwrap_or_default(),
        )
    }
}

pub fn parse_template<'a, 'b, E>(
    input: &'a [u8],
    loader: &'b mut impl AssetLoadAdaptor,
) -> IResult<&'a [u8], HtmlTemplate, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    // Snapshot the original buffer's base pointer so every parser site can
    // compute byte offsets via pointer arithmetic (`slice.as_ptr() - base`)
    // without threading position through every nom combinator.
    let base = input.as_ptr() as usize;
    let source = input.to_vec();

    trim_comments0(input)?;
    let (input, _xml_header) = alt((
        delimited(tag("<?"), take_until("?>"), tag("?>")).map(Some),
        |i| Ok((i, None)),
    ))(input)?;

    let (_, mut xml) = parse_xml_node(input)?;

    let mut name = None;
    let mut properties = HashMap::default();
    let mut root = vec![];
    let mut content = SlotMap::<String>::default();

    for child in xml.children.drain(..) {
        match child.name {
            b"property" => {
                if let (Some(key), Some(value)) = (
                    child
                        .attributes
                        .iter()
                        .find_map(|attr| (attr.key == b"name").then_some(attr.value)),
                    child.value,
                ) {
                    let str_key = String::from_utf8_lossy(key).to_string();
                    let str_val = String::from_utf8_lossy(value).to_string();
                    properties.insert(str_key, str_val);
                };
            }
            b"name" => {
                if let Some(content) = child.value {
                    let str_name = String::from_utf8_lossy(content).to_string();
                    name = Some(str_name);
                };
            }
            _ => {
                let (_, node) = from_raw_xml::<E>(child, &mut content, loader, base)?;
                root.push(node);
            }
        }
    }

    Ok((
        "".as_bytes(),
        HtmlTemplate {
            name,
            properties,
            root,
            content,
            source,
        },
    ))
}

/// Compute a `Span` for any sub-slice of the original parser input. The
/// caller must guarantee `slice` is from the same buffer that `base` was
/// snapshotted from (which is true for every slice nom hands back from
/// `parse_template`'s input).
#[inline]
fn span_of(slice: &[u8], base: usize) -> Span {
    let start = (slice.as_ptr() as usize).saturating_sub(base) as u32;
    let end = start + slice.len() as u32;
    Span { start, end }
}

/// Turns HTML character references in a tag's text into the characters they
/// stand for: `&amp;` `&lt;` `&gt;` `&quot;` `&apos;` `&nbsp;`, and numeric
/// ones such as `&#8212;` or `&#x2665;`. Templates are written like web pages,
/// so `Click &amp; drag` must read as it would in a browser rather than
/// showing the reference itself. Anything that is not a known reference is
/// left exactly as written, so a bare `&` still works.
fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let decoded = after.find(';').filter(|&end| end <= 10).and_then(|end| {
            let name = &after[..end];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{A0}'),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .map(|hex| u32::from_str_radix(hex, 16))
                    .or_else(|| name.strip_prefix('#').map(|dec| dec.parse::<u32>()))
                    .and_then(|n| n.ok())
                    .and_then(char::from_u32),
            };
            ch.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn trim_comments0<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Vec<&'a [u8]>, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    many0(parse_comment::<E>)(input)
}

fn parse_comment<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], &'a [u8], E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    preceded(
        multispace0,
        delimited(tag("<!--"), take_until("-->"), tag("-->")),
    )(input)
}

// try from
fn from_raw_xml<'a, 'b, 'c, E>(
    mut xml: Xml<'a>,
    content_map: &'b mut SlotMap<String>,
    loader: &'c mut impl AssetLoadAdaptor,
    base: usize,
) -> IResult<&'a [u8], XNode, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let mut xnode = XNode::default();
    let (_, node_type) = parse_node_type(xml.name)?;
    xnode.node_type = node_type;

    // Span bookkeeping for the editor:
    // - `open_tag_close` is a zero-length insertion point for new attributes.
    // - `content_span` records the text content slice (None when the tag is
    //   self-closing or holds only child elements).
    // - `attr_spans` runs parallel to the parser-visited attribute order so
    //   the inspector can look up "where is the `font_size` attribute" by
    //   identifier without caring which `XNode` field (`styles`,
    //   `uncompiled`, `tags`, …) the value ultimately landed in.
    xnode.open_tag_close = span_of(xml.open_tag_close, base);
    xnode.content_span = xml.value.map(|v| span_of(v, base));
    // Both are zero-length markers, so the element's range runs from one
    // `start` to the other.
    xnode.element = Span {
        start: span_of(xml.elem_start, base).start,
        end: span_of(xml.elem_end, base).start,
    };

    // Decoded here, for display only: the source keeps `&amp;` as written, so
    // the editor's write-back of an element's text, which copies the source
    // slice, needs no escaping to stay valid markup.
    xnode.content_id = xml
        .value
        .map(|bytes| decode_entities(&String::from_utf8_lossy(bytes)))
        .map(|raw| content_map.insert(raw))
        .unwrap_or_default();

    for attr in xml.attributes.iter() {
        xnode.attr_spans.push(AttrSpan {
            key_ident: String::from_utf8_lossy(attr.key).to_string(),
            prefix: attr.prefix.map(|p| String::from_utf8_lossy(p).to_string()),
            key: span_of(attr.key, base),
            value: span_of(attr.value, base),
        });

        // Unknown attributes always fall back to `PropertyDefinition` so any
        // element — not just `NodeType::Custom` — can carry overrides for a
        // `template="..."` expansion. e.g. `<node template="cursor.html"
        // size="32px">` needs `size` to land in `defs`, not error as an
        // unknown style. Trade-off: typoed style names (e.g. `bagckround`)
        // are silently stored as props instead of surfacing as parse errors.
        let (_input, compiled_attr) =
            match attribute_from_parts::<E>(attr.prefix, attr.key, attr.value, loader) {
                Ok(attr) => attr,
                // A prefixed attribute the parser has no style for
                // (`hover:scale`, `pressed:animate`) keeps its prefix in the
                // key. Stored bare it overwrote the plain attribute, so a hover
                // value became the element's permanent one.
                Err(_) => match attr.prefix {
                    Some(prefix) => {
                        let (_, value_str) = as_string(attr.value)?;
                        let key = format!(
                            "{}:{}",
                            String::from_utf8_lossy(prefix),
                            String::from_utf8_lossy(attr.key)
                        );
                        (attr.key, Attribute::PropertyDefinition(key, value_str))
                    }
                    None => as_prop(attr.key, attr.value)?,
                },
            };

        match compiled_attr {
            Attribute::Style(style_attr) => xnode.styles.push(style_attr),
            Attribute::PropertyDefinition(key, val) => {
                xnode.defs.insert(key, val);
            }
            Attribute::Name(s) => xnode.name = Some(s),
            Attribute::Template(s) => xnode.template = Some(s),
            Attribute::Uncompiled(attr_tokens) => xnode.uncompiled.push(attr_tokens),
            Attribute::Action(action) => xnode.event_listener.push(action),
            Attribute::Path(path) => xnode.src = Some(path),
            Attribute::Target(tar) => xnode.target = Some(tar),
            Attribute::Id(i) => xnode.id = Some(i),
            Attribute::Tag(key, val) => {
                xnode.tags.insert(key, val);
            }
            Attribute::Watch(watch_id) => xnode.watch = Some(watch_id),
        }
    }

    for child in xml.children.drain(..) {
        let (_, node) = from_raw_xml(child, content_map, loader, base)?;
        xnode.children.push(node);
    }

    Ok(("".as_bytes(), xnode))
}

struct Xml<'a> {
    prefix: Option<&'a [u8]>,
    name: &'a [u8],
    value: Option<&'a [u8]>,
    attributes: Vec<XmlAttr<'a>>,
    children: Vec<Xml<'a>>,
    /// Zero-length slice pointing at the `>` (or `/>`) byte that closes the
    /// open tag. Used by the editor as the insertion point for *new*
    /// attributes — span derived via `span_of` in `from_raw_xml`.
    open_tag_close: &'a [u8],
    /// Zero-length slices at the `<` that opens this element and at the byte
    /// just past its `/>` or `</name>`. Together they bound the element's whole
    /// source text, which is what the editor needs to *move* a node rather than
    /// just patch an attribute inside one.
    elem_start: &'a [u8],
    elem_end: &'a [u8],
}

struct XmlAttr<'a> {
    prefix: Option<&'a [u8]>,
    key: &'a [u8],
    value: &'a [u8],
}

impl std::fmt::Debug for Xml<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "\n prefix:{} \n name:{} \n value:{} \n attributes:{:?} \n children:{:?}",
            std::str::from_utf8(self.prefix.unwrap_or_default()).unwrap_or_default(),
            std::str::from_utf8(self.name).unwrap_or_default(),
            std::str::from_utf8(self.value.unwrap_or_default()).unwrap_or_default(),
            self.attributes,
            self.children,
        )
    }
}

fn parse_xml_node<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Xml<'a>, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = trim_comments0(input)?;
    let (input, _) = multispace0(input)?;

    not(tag("</"))(input)?;

    // Captured before the `<` is consumed, so it points at the element's first
    // byte. Comments and leading whitespace have already been trimmed, so the
    // span covers the element itself and nothing around it.
    let elem_start: &[u8] = &input[..0];

    let (input, (prefix, start_name)) = preceded(
        tag("<"),
        preceded(multispace0, tuple((parse_prefix0, take_snake))),
    )(input)?;

    let (input, attributes) = parse_xml_attr(input)?;
    // Skip whitespace separately so we can snapshot a zero-length slice that
    // points at the `>`/`/>` byte itself — that position is where the
    // inspector inserts brand-new attributes.
    let (input, _) = multispace0(input)?;
    let open_tag_close: &[u8] = &input[..0];
    let (input, is_empty) = alt((
        tag("/>").map(|_| true),
        tag(">").map(|_| false),
    ))(input)?;

    if is_empty {
        let elem_end: &[u8] = &input[..0];
        return Ok((
            input,
            Xml {
                prefix,
                name: start_name,
                attributes,
                value: None,
                children: vec![],
                open_tag_close,
                elem_start,
                elem_end,
            },
        ));
    }

    let (input, children) = many0(parse_xml_node)(input)?;

    let (input, _) = trim_comments0(input)?;

    let (input, value) = map(take_while(|b: u8| b != b'<'), |c: &[u8]| {
        (!c.is_empty()).then_some(c)
    })(input)?;

    let (input, (end_prefix, end_name)) = parse_xml_end(input)?;
    if start_name != end_name || prefix != end_prefix {
        let err = E::from_error_kind(input, ErrorKind::Tag);
        return Err(nom::Err::Failure(E::add_context(
            input,
            "unclosed tag",
            err,
        )));
    }
    let elem_end: &[u8] = &input[..0];
    Ok((
        input,
        Xml {
            prefix,
            name: start_name,
            attributes,
            value,
            children,
            open_tag_close,
            elem_start,
            elem_end,
        },
    ))
}

fn parse_xml_end<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], (Option<&'a [u8]>, &'a [u8]), E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, (_, prefix, end_tag, _)) =
        tuple((tag("</"), parse_prefix0, take_snake, tag(">")))(input)?;

    Ok((input, (prefix, end_tag)))
}

fn parse_xml_attr<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Vec<XmlAttr<'a>>, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    many0(map(
        tuple((
            preceded(multispace0, parse_prefix0),
            terminated(take_snake, tag("=")),
            // `take_while` (not `is_not`) so empty values like `count=""` parse.
            delimited(tag("\""), take_while(|b: u8| b != b'"'), tag("\"")),
        )),
        |(prefix, key, value)| XmlAttr { prefix, key, value },
    ))(input)
}

fn parse_node_type<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], NodeType, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    alt((
        map(tag("node"), |_| NodeType::Node),
        map(tag("image"), |_| NodeType::Image),
        map(tag("button"), |_| NodeType::Button),
        map(tag("text"), |_| NodeType::Text),
        map(tag("slot"), |_| NodeType::Slot),
        map(tag("template"), |_| NodeType::Template),
        map(rest, |val| {
            let custom = String::from_utf8_lossy(val).to_string();
            NodeType::Custom(custom)
        }),
    ))(input)
}

fn parse_uncompiled<'a>(
    prefix: Option<&'a [u8]>,
    key: &'a [u8],
    value: &'a [u8],
) -> Option<Attribute> {
    let result: IResult<&[u8], &[u8]> = delimited(tag("{"), is_not("}"), tag("}"))(value);
    match result {
        Ok((_, prop)) => {
            // `{{ ... }}` is a *runtime* binding (`markup::binding`), not a
            // build-time `{prop}` ref. The delimited match above grabs the outer
            // `{`, so a double brace leaves a leading `{` in `prop`: detect that
            // and bail so the normal attribute match (and the property fallback)
            // handles it. `show="{{ ... }}"` etc. then route through their own
            // paths.
            if prop.first() == Some(&b'{') {
                return None;
            }
            Some(Attribute::Uncompiled(AttrTokens {
                prefix: prefix.map(|p| String::from_utf8_lossy(p).to_string()),
                ident: String::from_utf8_lossy(key).to_string(),
                key: String::from_utf8_lossy(prop).to_string(),
            }))
        }
        Err(_) => None,
    }
}

pub(crate) fn as_prop<'a, E>(key: &'a [u8], value: &'a [u8]) -> IResult<&'a [u8], Attribute, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (_, key_str) = as_string(key)?;
    let (_, value_str) = as_string(value)?;
    Ok((key, Attribute::PropertyDefinition(key_str, value_str)))
}

pub(crate) fn attribute_from_parts<'a, 'b, 'c, E>(
    prefix: Option<&'a [u8]>,
    key: &'a [u8],
    value: &'a [u8],
    loader: &'c mut impl AssetLoadAdaptor,
) -> IResult<&'a [u8], Attribute, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    if let Some(attr) = parse_uncompiled(prefix, key, value) {
        return Ok((b"", attr));
    }

    if let Some(b"tag") = prefix {
        let (_, prop_ident) = as_string(key)?;
        let (_, prop_value) = as_string(value)?;
        return Ok((b"", Attribute::Tag(prop_ident, prop_value)));
    }

    match key {
        b"watch" => {
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Watch(val)))
        }
        b"id" => {
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Id(val)))
        }
        b"name" => {
            // Plain `name="foo"` — gets attached as a Bevy `Name` so scripts can
            // find / hide / show / target the entity by that label. Distinct
            // from `id`, which does the same thing but gets a `#` prefix when
            // rendered into the hierarchy.
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Name(val)))
        }
        b"template" => {
            // Explicit "expand this template here" — points at an asset path,
            // not a file-stem registry name. Loader does the same thing it
            // does for `<custom_tag>` but resolves by `server.load(path)`.
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Template(val)))
        }
        b"draggable" => {
            // `draggable="true"` opts the node into markup's drag system.
            // Routed through the existing tags map so we don't grow `Attribute`
            // every time something new wants a marker — the loader keys off
            // `node.tags.get("draggable")`.
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Tag("draggable".into(), val)))
        }
        b"show" => {
            // `show="{{ cond }}"` conditional visibility. Stored raw in the tags
            // map; the loader stamps a `ShowBinding` that toggles `Display`
            // (None when falsy) each frame. Also accepts a literal `show="true"`.
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Tag("show".into(), val)))
        }
        b"target" => {
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Target(val)))
        }
        b"src" => {
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Path(val)))
        }
        b"on_enter" => {
            let (_, list) = as_string_list(value)?;
            Ok((key, Attribute::Action(Action::OnEnter(list))))
        }
        b"on_exit" => {
            let (_, list) = as_string_list(value)?;
            Ok((key, Attribute::Action(Action::OnExit(list))))
        }
        b"on_press" => {
            let (_, list) = as_string_list(value)?;
            Ok((key, Attribute::Action(Action::OnPress(list))))
        }
        b"on_spawn" => {
            let (_, list) = as_string_list(value)?;
            Ok((key, Attribute::Action(Action::OnSpawn(list))))
        }
        b"on_change" => {
            let (_, list) = as_string_list(value)?;
            Ok((key, Attribute::Action(Action::OnChange(list))))
        }
        _ => {
            let (_, style) = parse_style(prefix, key, value, loader)?;
            Ok((key, Attribute::Style(style)))
        }
    }
}

#[rustfmt::skip]
fn parse_style<'a, E>(
    prefix: Option<&'a [u8]>,
    ident: &'a [u8],
    value: &'a [u8],
    loader: &mut impl AssetLoadAdaptor
) -> IResult<&'a [u8], StyleAttr,E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, style) = match ident {
        b"bottom" => map(parse_val, StyleAttr::Bottom)(value)?,
        b"top" => map(parse_val, StyleAttr::Top)(value)?,
        b"right" => map(parse_val, StyleAttr::Right)(value)?,
        b"left" => map(parse_val, StyleAttr::Left)(value)?,
        b"height" => map(parse_val, StyleAttr::Height)(value)?,
        b"width" => map(parse_val, StyleAttr::Width)(value)?,
        b"padding" => map(parse_ui_rect, StyleAttr::Padding)(value)?,
        b"margin" => map(parse_ui_rect, StyleAttr::Margin)(value)?,
        b"border" => map(parse_ui_rect, StyleAttr::Border)(value)?,
        b"border_radius" => map(parse_ui_rect, StyleAttr::BorderRadius)(value)?,
        b"outline" => map(parse_outline, StyleAttr::Outline)(value)?,
        b"background" => map(parse_color, StyleAttr::Background)(value)?,
        b"border_color" => map(parse_color, StyleAttr::BorderColor)(value)?,
        // A value with no file extension is a family name (`font="Rajdhani"`),
        // resolved by whoever builds the text; loading it as a file would
        // only log a missing asset.
        b"font" => map(as_string, |str| {
            if std::path::Path::new(&str).extension().is_some() {
                StyleAttr::Font(FontReference::Handle((*loader).load(str)))
            } else {
                StyleAttr::Font(FontReference::Path(str))
            }
        })(value)?,
        b"font_color" => map(parse_color, StyleAttr::FontColor)(value)?,
        b"text_layout" =>  map(parse_text_layout, StyleAttr::TextLayout)(value)?,
        b"font_size" => map(parse_float, StyleAttr::FontSize)(value)?,
        b"max_height" => map(parse_val, StyleAttr::MaxHeight)(value)?,
        b"max_width" => map(parse_val, StyleAttr::MaxWidth)(value)?,
        b"min_height" => map(parse_val, StyleAttr::MinHeight)(value)?,
        b"min_width" => map(parse_val, StyleAttr::MinWidth)(value)?,
        b"delay" => map(parse_delay, StyleAttr::Delay)(value)?,
        b"ease" => map(parse_easing, StyleAttr::Easing)(value)?,
        b"image_color" => map(parse_color, StyleAttr::ImageColor)(value)?,
        b"image_region" => map(parse_rect, StyleAttr::ImageRegion)(value)?,
        b"position" => map(parse_position_type, StyleAttr::Position)(value)?,
        b"display" => map(parse_display, StyleAttr::Display)(value)?,
        b"zindex" => map(parse_number, |i| StyleAttr::Zindex(ZIndex(i32::try_from(i).unwrap_or_default())))(value)?,
        b"global_zindex" => map(parse_number, |i| StyleAttr::GlobalZIndex(GlobalZIndex(i32::try_from(i).unwrap_or_default())))(value)?,
        b"aspect_ratio" => map(parse_float, StyleAttr::AspectRatio)(value)?,
        b"overflow" => map(parse_overflow, StyleAttr::Overflow)(value)?,
        b"overflow_clip_margin" => map(parse_overflow_margin, StyleAttr::OverflowClipMargin)(value)?,

        // align & justify
        b"align_self" => map(parse_align_self, StyleAttr::AlignSelf)(value)?,
        b"align_items" => map(parse_align_items, StyleAttr::AlignItems)(value)?,
        b"align_content" => map(parse_align_content, StyleAttr::AlignContent)(value)?,
        b"justify_self" => map(parse_justify_self, StyleAttr::JustifySelf)(value)?,
        b"justify_items" => map(parse_justify_items, StyleAttr::JustifyItems)(value)?,
        b"justify_content" => map(parse_justify_content, StyleAttr::JustifyContent)(value)?,

        // flex
        b"flex_direction" => map(parse_flex_direction, StyleAttr::FlexDirection)(value)?,
        b"flex_wrap" => map(parse_flex_wrap, StyleAttr::FlexWrap)(value)?,
        b"flex_grow" => map(float, StyleAttr::FlexGrow)(value)?,
        b"flex_shrink" => map(float, StyleAttr::FlexShrink)(value)?,
        b"flex_basis" => map(parse_val, StyleAttr::FlexBasis)(value)?,
        b"row_gap" => map(parse_val, StyleAttr::RowGap)(value)?,
        b"column_gap" => map(parse_val, StyleAttr::ColumnGap)(value)?,

        // grid
        b"grid_auto_flow" => map(parse_auto_flow, StyleAttr::GridAutoFlow)(value)?,
        b"grid_auto_rows" => map(many0(parse_grid_track), StyleAttr::GridAutoRows)(value)?,
        b"grid_auto_columns" => map(many0(parse_grid_track), StyleAttr::GridAutoColumns)(value)?,
        b"grid_template_rows" => map(many0(parse_grid_track_repeated), StyleAttr::GridTemplateRows)(value)?,
        b"grid_template_columns" => map(many0(parse_grid_track_repeated), StyleAttr::GridTemplateColumns)(value)?,
        b"grid_row" => map(parse_grid_placement, StyleAttr::GridRow)(value)?,
        b"grid_column" => map(parse_grid_placement, StyleAttr::GridColumn)(value)?,

        //slices
        b"image_mode" => map(parse_image_scale_mode, StyleAttr::ImageScaleMode)(value)?,

        //shadow
        b"shadow_color" => map(parse_color, StyleAttr::ShadowColor)(value)?,
        b"shadow_offset" => map(tuple((parse_val,preceded(multispace0,parse_val))),|(x,y)| StyleAttr::ShadowOffset(x,y))(value)?,
        b"shadow_blur" => map(parse_val, StyleAttr::ShadowBlur)(value)?,
        b"shadow_spread" => map(parse_val, StyleAttr::ShadowSpread)(value)?,
        b"text_shadow" => map(parse_text_shadow, StyleAttr::TextShadow)(value)?,

        //animation
        b"atlas" => map(parse_atlas, StyleAttr::Atlas)(value)?,
        b"duration" => map(parse_delay, StyleAttr::Duration)(value)?,
        b"direction" => map(parse_direction, StyleAttr::Direction)(value)?,
        b"iterations" => map(parse_number, StyleAttr::Iterations)(value)?,
        b"fps" => map(parse_number, StyleAttr::FPS)(value)?,
        b"frames" => map(parse_number_vec, StyleAttr::Frames)(value)?,

        _ => {
            let err = E::from_error_kind(
                ident,
                ErrorKind::NoneOf,
            );
            return Err(nom::Err::Error(E::add_context(ident, "Not a valid style", err)));
        }
    };

    match prefix {
        Some(b"pressed") => Ok((input, StyleAttr::Pressed(Box::new(style)))),
        Some(b"hover") => Ok((input, StyleAttr::Hover(Box::new(style)))),
        Some(b"active") => Ok((input, StyleAttr::Active(Box::new(style)))),
        None => Ok((input, style)),
        // A prefix this parser has no style state for (`focus:`, `disabled:`,
        // a typo). Returning the bare style applied a `focus:background` all
        // the time; as an error, the caller keeps it as a prefixed property
        // for whoever understands the prefix.
        Some(_) => {
            let err = E::from_error_kind(ident, ErrorKind::NoneOf);
            Err(nom::Err::Error(E::add_context(ident, "Not a style prefix", err)))
        }
    }
}

fn parse_float<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], f32, E>
where
    E: nom::error::ParseError<&'a [u8]>,
{
    nom::number::complete::float(input)
}

fn parse_easing<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], EaseFunction, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    match input {
        b"quadratic_in" => Ok((input, EaseFunction::QuadraticIn)),
        b"quadratic_out" => Ok((input, EaseFunction::QuadraticOut)),
        b"quadratic_in_out" => Ok((input, EaseFunction::QuadraticInOut)),
        b"cubic_in" => Ok((input, EaseFunction::CubicIn)),
        b"cubic_out" => Ok((input, EaseFunction::CubicOut)),
        b"cubic_in_out" => Ok((input, EaseFunction::CubicInOut)),
        b"quartic_in" => Ok((input, EaseFunction::QuarticIn)),
        b"quartic_out" => Ok((input, EaseFunction::QuarticOut)),
        b"quartic_in_out" => Ok((input, EaseFunction::QuarticInOut)),
        b"quintic_in" => Ok((input, EaseFunction::QuinticIn)),
        b"quintic_out" => Ok((input, EaseFunction::QuinticOut)),
        b"quintic_in_out" => Ok((input, EaseFunction::QuinticInOut)),
        b"sine_in" => Ok((input, EaseFunction::SineIn)),
        b"sine_out" => Ok((input, EaseFunction::SineOut)),
        b"sine_in_out" => Ok((input, EaseFunction::SineInOut)),
        b"circular_in" => Ok((input, EaseFunction::CircularIn)),
        b"circular_out" => Ok((input, EaseFunction::CircularOut)),
        b"circular_in_out" => Ok((input, EaseFunction::CircularInOut)),
        b"exponential_in" => Ok((input, EaseFunction::ExponentialIn)),
        b"exponential_out" => Ok((input, EaseFunction::ExponentialOut)),
        b"exponential_in_out" => Ok((input, EaseFunction::ExponentialInOut)),
        b"elastic_in" => Ok((input, EaseFunction::ElasticIn)),
        b"elastic_out" => Ok((input, EaseFunction::ElasticOut)),
        b"elastic_in_out" => Ok((input, EaseFunction::ElasticInOut)),
        b"back_in" => Ok((input, EaseFunction::BackIn)),
        b"back_out" => Ok((input, EaseFunction::BackOut)),
        b"back_in_out" => Ok((input, EaseFunction::BackInOut)),
        b"bounce_in" => Ok((input, EaseFunction::BounceIn)),
        b"bounce_out" => Ok((input, EaseFunction::BounceOut)),
        b"bounce_in_out" => Ok((input, EaseFunction::BounceInOut)),
        _ => {
            let err = E::from_error_kind(input, ErrorKind::NoneOf);
            Err(nom::Err::Failure(E::add_context(
                input,
                "Is not a valid easing function",
                err,
            )))
        }
    }
}

fn parse_position_type<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], PositionType, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `PositionType`, try `absolute` `relative`",
        alt((
            map(tag("absolute"), |_| PositionType::Absolute),
            map(tag("relative"), |_| PositionType::Relative),
        )),
    )(input)
}

fn parse_display<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Display, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `Display`, try `none` `flex` `block` `grid`",
        alt((
            map(tag("none"), |_| Display::None),
            map(tag("flex"), |_| Display::Flex),
            map(tag("block"), |_| Display::Block),
            map(tag("grid"), |_| Display::Grid),
        )),
    )(input)
}

fn parse_overflow_margin<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], OverflowClipMargin, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `OverflowClipMargin`, try `content_box (float)` `padding_box (float)` `border_box (float)`",
        map(
            tuple((
                parse_overflow_visual_box,
                preceded(multispace0, parse_float),
            )),
            |(visual_box, margin)| OverflowClipMargin { visual_box, margin },
        ),
    )(input)
}

fn parse_overflow_visual_box<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], VisualBox, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `VisualBox`, try `content_box` `padding_box` `border_box`",
        alt((
            map(tag("content_box"), |_| VisualBox::ContentBox),
            map(tag("padding_box"), |_| VisualBox::PaddingBox),
            map(tag("border_box"), |_| VisualBox::BorderBox),
        )),
    )(input)
}

fn parse_overflow<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Overflow, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, (x, _, y)) = context(
        "Is not a valid `Overflow`, try `X-Value Y-Value`, use `visible` `hidden` `clip`",
        tuple((parse_overflow_axis, multispace0, parse_overflow_axis)),
    )(input)?;

    Ok((input, Overflow { x, y }))
}

fn parse_text_shadow<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], TextShadow, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    map(
        tuple((parse_vec2, preceded(multispace0, parse_color))),
        |(o, c)| TextShadow {
            offset: o,
            color: c,
        },
    )(input)
}

fn parse_overflow_axis<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], OverflowAxis, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    alt((
        map(tag("visible"), |_| OverflowAxis::Visible),
        map(tag("hidden"), |_| OverflowAxis::Hidden),
        map(tag("clip"), |_| OverflowAxis::Clip),
        map(tag("scroll"), |_| OverflowAxis::Scroll),
    ))(input)
}

fn parse_align_items<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], AlignItems, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `AlignItems`, try `default` `center` `start` `flex_end` `stretch` `end` `baseline` `flex_start`",
        alt((
            // RENZORA: Bevy renamed `AlignItems::Default` to `Normal`; markup
            // keeps the `default` keyword.
            map(tag("default"), |_| AlignItems::Normal),
            map(tag("center"), |_| AlignItems::Center),
            map(tag("start"), |_| AlignItems::Start),
            map(tag("flex_end"), |_| AlignItems::FlexEnd),
            map(tag("stretch"), |_| AlignItems::Stretch),
            map(tag("end"), |_| AlignItems::End),
            map(tag("baseline"), |_| AlignItems::Baseline),
            map(tag("flex_start"), |_| AlignItems::FlexStart),
        )),
    )(input)
}

fn parse_align_content<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], AlignContent, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `AlignContent`, try `space_evenly` `space_around` `space_between` `center` `start` `flex_end` `stretch` `end` `flex_start`",
    alt((
        map(tag("center"), |_| AlignContent::Center),
        map(tag("start"), |_| AlignContent::Start),
        map(tag("flex_end"), |_| AlignContent::FlexEnd),
        map(tag("stretch"), |_| AlignContent::Stretch),
        map(tag("end"), |_| AlignContent::End),
        map(tag("space_evenly"), |_| AlignContent::SpaceEvenly),
        map(tag("space_around"), |_| AlignContent::SpaceAround),
        map(tag("space_between"), |_| AlignContent::SpaceBetween),
        map(tag("flex_start"), |_| AlignContent::FlexStart),
    )))(input)
}

fn parse_align_self<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], AlignSelf, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `AlignSelf`, try `auto` `start` `flex_end` `stretch` `end` `flex_start`",
        alt((
            map(tag("auto"), |_| AlignSelf::Auto),
            map(tag("center"), |_| AlignSelf::Center),
            map(tag("start"), |_| AlignSelf::Start),
            map(tag("flex_end"), |_| AlignSelf::FlexEnd),
            map(tag("stretch"), |_| AlignSelf::Stretch),
            map(tag("end"), |_| AlignSelf::End),
            map(tag("flex_start"), |_| AlignSelf::FlexStart),
        )),
    )(input)
}

fn parse_justify_items<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], JustifyItems, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `JustifyItems`, try `default` `center` `start` `end` `baseline`",
        alt((
            // RENZORA: renamed to `Normal` in Bevy, as with `AlignItems`.
            map(tag("default"), |_| JustifyItems::Normal),
            map(tag("center"), |_| JustifyItems::Center),
            map(tag("start"), |_| JustifyItems::Start),
            map(tag("stretch"), |_| JustifyItems::Stretch),
            map(tag("end"), |_| JustifyItems::End),
            map(tag("baseline"), |_| JustifyItems::Baseline),
        )),
    )(input)
}

fn parse_justify_content<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], JustifyContent, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "justifiy_content has no valid value. Try `center` `start` `flex_start` `stretch` `end` `space_evenly` `space_around` `space_between` `flex_start`",
        alt((
            map(tag("center"), |_| JustifyContent::Center),
            map(tag("start"), |_| JustifyContent::Start),
            map(tag("flex_end"), |_| JustifyContent::FlexEnd),
            map(tag("stretch"), |_| JustifyContent::Stretch),
            map(tag("end"), |_| JustifyContent::End),
            map(tag("space_evenly"), |_| JustifyContent::SpaceEvenly),
            map(tag("space_around"), |_| JustifyContent::SpaceAround),
            map(tag("space_between"), |_| JustifyContent::SpaceBetween),
            map(tag("flex_start"), |_| JustifyContent::FlexStart),
        )),
    )(input)
}

fn parse_justify_self<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], JustifySelf, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "justifiy_self has no valid value. Try `auto` `center` `start` `stretch` `end` `baseline`",
        alt((
            map(tag("auto"), |_| JustifySelf::Auto),
            map(tag("center"), |_| JustifySelf::Center),
            map(tag("start"), |_| JustifySelf::Start),
            map(tag("stretch"), |_| JustifySelf::Stretch),
            map(tag("end"), |_| JustifySelf::End),
            map(tag("baseline"), |_| JustifySelf::Baseline),
        )),
    )(input)
}

fn parse_flex_direction<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], FlexDirection, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "flex_direction has no valid value. Try `row` `column` `column_reverse` `row_reverse` `default`",
        alt((
            map(tag("row"), |_| FlexDirection::Row),
            map(tag("column"), |_| FlexDirection::Column),
            map(tag("column_reverse"), |_| FlexDirection::ColumnReverse),
            map(tag("row_reverse"), |_| FlexDirection::RowReverse),
            map(tag("default"), |_| FlexDirection::DEFAULT),
        )),
    )(input)
}

fn parse_flex_wrap<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], FlexWrap, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "flex_wrap has no valid value. Try `wrap` `no_wrap` `wrap_reverse`",
        alt((
            map(tag("wrap"), |_| FlexWrap::Wrap),
            map(tag("no_wrap"), |_| FlexWrap::NoWrap),
            map(tag("wrap_reverse"), |_| FlexWrap::WrapReverse),
        )),
    )(input)
}

fn as_string<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], String, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    map(rest, |v| String::from_utf8_lossy(v).to_string())(input)
}

fn as_string_list<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Vec<String>, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    map(
        separated_list1(tag(","), take_while1(|b: u8| b != b',' && b != b'"')),
        |bytes: Vec<&[u8]>| {
            bytes
                .iter()
                .map(|b| String::from_utf8_lossy(b).to_string())
                .collect::<Vec<_>>()
        },
    )(input)
}

// parse xml prefix
fn parse_prefix0<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Option<&'a [u8]>, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    match terminated(take_snake::<E>, tag(":"))(input) {
        Ok((input, prefix)) => Ok((input, Some(prefix))),
        Err(_) => Ok((input, None)),
    }
}

// parses snake case identifier
fn take_snake<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], &'a [u8], E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    take_while(|b: u8| b.is_ascii_alphabetic() || b == b'_')(input)
}

fn parse_image_scale_mode<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], NodeImageMode, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "image_scale has no valid value. Try `10px tiled(1) tiled(1) 1` for nine slice or `true true 1` for tiled mode",
        alt((
            map(tag("auto"),|_| NodeImageMode::Auto),
            map(tag("stretch"),|_| NodeImageMode::Stretch),
            parse_image_tile,
            parse_image_slice
            )),
    )(input)
}

fn parse_direction<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], AnimationDirection, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "flex_wrap has no valid value. Try `wrap` `no_wrap` `wrap_reverse`",
        alt((
            map(tag("forward"), |_| AnimationDirection::Forward),
            map(tag("reverse"), |_| AnimationDirection::Reverse),
            map(tag("alternate_forward"), |_| {
                AnimationDirection::AlternateForward
            }),
            map(tag("alternate_reverse"), |_| {
                AnimationDirection::AlternateReverse
            }),
        )),
    )(input)
}

fn parse_dimensions<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], UVec2, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "dimension has no valid value. Try `(32, 32)` or `32`",
        alt((
            // (10, 10)
            complete(map(preceded(multispace0, parse_uvec2), |val| val)),
            // 10
            complete(map(preceded(multispace0, parse_number), |val| {
                UVec2::new(val as u32, val as u32)
            })),
        )),
    )(input)
}

fn parse_atlas<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Option<Atlas>, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "image_atlas has no valid value. Try `(32, 32) 1 7 p(0, 0) o(0, 0)`",
        alt((
            complete(map(
                tuple((
                    preceded(multispace0, parse_dimensions),
                    preceded(multispace0, parse_number),
                    preceded(multispace0, parse_number),
                    preceded(tuple((multispace0, char('p'))), parse_dimensions),
                    preceded(tuple((multispace0, char('o'))), parse_dimensions),
                )),
                |(size, columns, rows, padding, offset)| {
                    Some(Atlas {
                        size,
                        columns: columns as u32,
                        rows: rows as u32,
                        padding: Some(padding),
                        offset: Some(offset),
                    })
                },
            )),
            complete(map(
                tuple((
                    preceded(multispace0, parse_dimensions),
                    preceded(multispace0, parse_number),
                    preceded(multispace0, parse_number),
                    preceded(tuple((multispace0, char('p'))), parse_dimensions),
                )),
                |(size, columns, rows, padding)| {
                    Some(Atlas {
                        size,
                        columns: columns as u32,
                        rows: rows as u32,
                        padding: Some(padding),
                        offset: None,
                    })
                },
            )),
            complete(map(
                tuple((
                    preceded(multispace0, parse_dimensions),
                    preceded(multispace0, parse_number),
                    preceded(multispace0, parse_number),
                    preceded(tuple((multispace0, char('o'))), parse_dimensions),
                )),
                |(size, columns, rows, offset)| {
                    Some(Atlas {
                        size,
                        columns: columns as u32,
                        rows: rows as u32,
                        padding: None,
                        offset: Some(offset),
                    })
                },
            )),
            complete(map(
                tuple((
                    preceded(multispace0, parse_dimensions),
                    preceded(multispace0, parse_number),
                    preceded(multispace0, parse_number),
                )),
                |(size, columns, rows)| {
                    Some(Atlas {
                        size,
                        columns: columns as u32,
                        rows: rows as u32,
                        padding: None,
                        offset: None,
                    })
                },
            )),
        )),
    )(input)
}

// 10px tiled tiled 1
fn parse_image_slice<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], NodeImageMode, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, (border, x, y, s)) = tuple((
        preceded(multispace0, parse_border_rect),
        preceded(multispace0, parse_slice_scale),
        preceded(multispace0, parse_slice_scale),
        preceded(multispace0, parse_float),
    ))(input)?;

    Ok((
        input,
        NodeImageMode::Sliced(TextureSlicer {
            border,
            center_scale_mode: x,
            sides_scale_mode: y,
            max_corner_scale: s,
        }),
    ))
}

fn parse_image_tile<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], NodeImageMode, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, (x, y, s)) = tuple((
        preceded(multispace0, parse_bool),
        preceded(multispace0, parse_bool),
        preceded(multispace0, parse_float),
    ))(input)?;

    Ok((
        input,
        NodeImageMode::Tiled {
            tile_x: x,
            tile_y: y,
            stretch_value: s,
        },
    ))
}

fn parse_bool<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], bool, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Not a valid bool, try `true` `false`",
        alt((map(tag("true"), |_| true), map(tag("false"), |_| false))),
    )(input)
}

// 10px 10px color
fn parse_outline<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Outline, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, (width, offset, color)) = context(
        "Is not a valid outline, try `(width) (offset) (color)`",
        tuple((
            preceded(multispace0, parse_val),
            preceded(multispace0, parse_val),
            preceded(multispace0, parse_color),
        )),
    )(input)?;

    Ok((
        input,
        Outline {
            width,
            offset,
            color,
        },
    ))
}

// stretch
// tile(1)
fn parse_slice_scale<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], SliceScaleMode, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    alt((parse_stretch, parse_tile))(input)
}

fn parse_stretch<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], SliceScaleMode, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    map(tag("stretch"), |_| SliceScaleMode::Stretch)(input)
}

fn parse_tile<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], SliceScaleMode, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    map(
        tuple((tag("tile"), delimited(tag("("), parse_float, tag(")")))),
        |(_, v)| SliceScaleMode::Tile { stretch_value: v },
    )(input)
}

/// convert string values to [UiRect]
/// 20px/% single
/// 10px/% 20px vertical horizontal, as in CSS
/// 10px 10px 10px 10px rect
fn parse_ui_rect<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], UiRect, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "is not a valid `UiRect`, try  all:`10px` axis:`10px 10px` full: `10px 10px 10px 10px`",
        alt((
            // 10px 10px 10px 10px
            complete(map(
                tuple((
                    preceded(multispace0, parse_val),
                    preceded(multispace0, parse_val),
                    preceded(multispace0, parse_val),
                    preceded(multispace0, parse_val),
                )),
                |(top, right, bottom, left)| UiRect {
                    left,
                    right,
                    top,
                    bottom,
                },
            )),
            // 10px 20px: vertical then horizontal, as CSS reads it. This
            // was once taken the other way round, so every template's
            // `padding="5px 12px"` button came out tall and narrow.
            complete(map(
                tuple((
                    preceded(multispace0, parse_val),
                    preceded(multispace0, parse_val),
                )),
                |(vertical, horizontal)| UiRect::axes(horizontal, vertical),
            )),
            // 10px
            complete(map(preceded(multispace0, parse_val), |all| {
                UiRect::all(all)
            })),
        )),
    )(input)
}

/// Convert string values to [BorderRect]
/// Valid options:
/// - 10px - all sides
/// - 10px 20px - vertical horizontal, as in CSS
/// - 10px 10px 10px 10px - top right bottom left
fn parse_border_rect<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], BorderRect, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "is not a valid `BorderRect`, try  all:`10px` axis:`10px 10px` full: `10px 10px 10px 10px`",
        alt((
            // 10px 10px 10px 10px
            complete(map(
                tuple((
                    preceded(multispace0, parse_px),
                    preceded(multispace0, parse_px),
                    preceded(multispace0, parse_px),
                    preceded(multispace0, parse_px),
                )),
                |(top, right, bottom, left)| BorderRect {
                    min_inset: Vec2::new(left, top),
                    max_inset: Vec2::new(right, bottom),
                },
            )),
            // 10px 20px: vertical then horizontal, as CSS reads it (see
            // `parse_ui_rect`).
            complete(map(
                tuple((
                    preceded(multispace0, parse_px),
                    preceded(multispace0, parse_px),
                )),
                |(vertical, horizontal)| BorderRect::axes(horizontal, vertical),
            )),
            // 10px
            complete(map(preceded(multispace0, parse_px), |all| {
                BorderRect::all(all)
            })),
        )),
    )(input)
}

/// A simple [bevy::math::Rect]
/// `(10,10)(10,10)`
fn parse_rect<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Rect, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `Rect`, try `(float,float)(float,float)` -> min max",
        map(
            tuple((
                preceded(multispace0, parse_vec2),
                preceded(multispace0, parse_vec2),
            )),
            |(min, max)| Rect::from_corners(min, max),
        ),
    )(input)
}

/// A simple [bevy::math::Vec2]
/// `(10.2,10.1)`
fn parse_vec2<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Vec2, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid Vec2, try `(float,float)`",
        map(
            delimited(
                tag("("),
                tuple((
                    preceded(multispace0, parse_float),
                    preceded(tag(","), preceded(multispace0, parse_float)),
                )),
                tag(")"),
            ),
            |(x, y)| Vec2::new(x, y),
        ),
    )(input)
}

/// A simple [alloc::vec::Vec]
/// `(10.2,10.1)`
fn parse_number_vec<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Vec<i64>, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (_, val_str) = parse_str(input)?;

    let vals = val_str
        .split(',')
        .filter_map(|s| s.trim().parse::<i64>().ok())
        .collect();

    Ok((input, vals))
}

/// A simple [glam::u32::UVec2]
/// `(10,10)`
fn parse_uvec2<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], UVec2, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid Vec2, try `(u32,u32)`",
        map(
            delimited(
                tag("("),
                tuple((
                    preceded(multispace0, parse_number),
                    preceded(tag(","), preceded(multispace0, parse_number)),
                )),
                tag(")"),
            ),
            |(x, y)| UVec2::new(x as u32, y as u32),
        ),
    )(input)
}

// grid_template_rows="auto 10% 10%"
fn parse_grid_track<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], GridTrack, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, track) = context(
        "Is not a valid `GriTrack`, try `(float/int) + px/%/fr/flex/vh/vw/vmin/vmax` or `auto`, `min`, `max`",
        delimited(
            multispace0,
            alt((
                map(tag("auto"), |_| GridTrack::auto()),
                map(tag("min"), |_| GridTrack::min_content()),
                map(tag("max"), |_| GridTrack::max_content()),
                map(tuple((float, tag("px"))), |(val, _)| GridTrack::px(val)),
                map(tuple((float, tag("%"))), |(val, _)| GridTrack::percent(val)),
                map(tuple((float, tag("fr"))), |(val, _)| GridTrack::fr(val)),
                map(tuple((float, tag("flex"))), |(val, _)| GridTrack::flex(val)),
                map(tuple((float, tag("vh"))), |(val, _)| GridTrack::vh(val)),
                map(tuple((float, tag("vw"))), |(val, _)| GridTrack::vw(val)),
                map(tuple((float, tag("vmin"))), |(val, _)| GridTrack::vmin(val)),
                map(tuple((float, tag("vmax"))), |(val, _)| GridTrack::vmax(val)),
            )),
            multispace0,
        ),
    )(input)?;

    Ok((input, track))
}

// (5, auto)
// (2, 150px)
fn parse_grid_track_repeated<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], RepeatedGridTrack, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, (_, repeat, _, value, _)) = context(
        "`RepeatedGridTrack` syntax error, try `(repeats, size)`",
        tuple((
            preceded(multispace0, tag("(")),
            preceded(
                multispace0,
                map(parse_number, |n| u16::try_from(n).unwrap_or_default()),
            ),
            preceded(multispace0, tag(",")),
            preceded(multispace0, take_until(")")),
            preceded(multispace0, tag(")")),
        )),
    )(input)?;

    let (_, track): (&[u8], RepeatedGridTrack) = context(
        "Is not a valid `RepeatedGridTrack`, try `(float/int) + px/%/fr/flex/vh/vw/vmin/vmax` or `auto`, `min`, `max`",
        alt((
            map(tag("auto"), |_| {
                RepeatedGridTrack::auto::<RepeatedGridTrack>(repeat)
            }),
            map(tag("min"), |_| RepeatedGridTrack::min_content(repeat)),
            map(tag("max"), |_| RepeatedGridTrack::max_content(repeat)),
            map(tuple((float, tag("px"))), |(val, _)| {
                RepeatedGridTrack::px(repeat, val)
            }),
            map(tuple((float, tag("%"))), |(val, _)| {
                RepeatedGridTrack::percent(repeat, val)
            }),
            map(tuple((float, tag("fr"))), |(val, _)| {
                RepeatedGridTrack::fr(repeat, val)
            }),
            map(tuple((float, tag("flex"))), |(val, _)| {
                RepeatedGridTrack::flex(repeat, val)
            }),
            map(tuple((float, tag("vh"))), |(val, _)| {
                RepeatedGridTrack::vh(repeat, val)
            }),
            map(tuple((float, tag("vw"))), |(val, _)| {
                RepeatedGridTrack::vw(repeat, val)
            }),
            map(tuple((float, tag("vmin"))), |(val, _)| {
                RepeatedGridTrack::vmin(repeat, val)
            }),
            map(tuple((float, tag("vmax"))), |(val, _)| {
                RepeatedGridTrack::vmax(repeat, val)
            }),
        )),
    )(value)?;

    Ok((input, track))
}

fn parse_auto_flow<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], GridAutoFlow, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid `GridAutoFlow`, try `row` `column` `row_dense` `column_dense`",
        delimited(
            multispace0,
            alt((
                map(tag("row"), |_| GridAutoFlow::Row),
                map(tag("column"), |_| GridAutoFlow::Column),
                map(tag("row_dense"), |_| GridAutoFlow::RowDense),
                map(tag("column_dense"), |_| GridAutoFlow::ColumnDense),
            )),
            multispace0,
        ),
    )(input)
}

fn parse_str<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], &'a str, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    match std::str::from_utf8(input) {
        Ok(str) => Ok(("".as_bytes(), str)),
        Err(_) => Err(nom::Err::Error(E::from_error_kind(
            input,
            nom::error::ErrorKind::MapRes,
        ))),
    }
}

fn parse_number<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], i64, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, num_bytes) =
        take_while(|u: u8| u.is_ascii_alphanumeric() || u == b'-' || u == b'+')(input)?;

    let (_, str) = parse_str(num_bytes)?;

    match str.parse::<i64>() {
        Ok(num) => Ok((input, num)),
        Err(_) => Err(nom::Err::Error(E::from_error_kind(
            input,
            nom::error::ErrorKind::MapRes,
        ))),
    }
}

// auto
// start_span(5,5)
// end_span(5,5)
fn parse_grid_placement<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], GridPlacement, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = multispace0(input)?;
    let (input, ident) = take_while1(|b: u8| b != b'(' && b != b'"')(input)?;
    match ident {
        b"auto" => Ok((input, GridPlacement::auto())),
        // span(5)
        b"span" => map(
            delimited(
                tag("("),
                delimited(
                    multispace0,
                    map(parse_number, |i| u16::try_from(i).unwrap_or_default()),
                    multispace0,
                ),
                tag(")"),
            ),
            GridPlacement::span,
        )(input),
        // end(5)
        b"end" => map(
            delimited(
                tag("("),
                delimited(
                    multispace0,
                    map(parse_number, |i| i16::try_from(i).unwrap_or_default()),
                    multispace0,
                ),
                tag(")"),
            ),
            GridPlacement::end,
        )(input),
        // start(5)
        b"start" => map(
            delimited(
                tag("("),
                delimited(
                    multispace0,
                    map(parse_number, |i| i16::try_from(i).unwrap_or_default()),
                    multispace0,
                ),
                tag(")"),
            ),
            GridPlacement::start,
        )(input),
        // start_span(5,5)
        b"start_span" => map(
            delimited(
                tag("("),
                tuple((
                    delimited(
                        multispace0,
                        map(parse_number, |i| i16::try_from(i).unwrap_or_default()),
                        multispace0,
                    ),
                    tag(","),
                    delimited(
                        multispace0,
                        map(parse_number, |i| u16::try_from(i).unwrap_or_default()),
                        multispace0,
                    ),
                )),
                tag(")"),
            ),
            |(a, _, b)| GridPlacement::start_span(a, b),
        )(input),
        // end_span(5,5)
        b"end_span" => map(
            delimited(
                tag("("),
                tuple((
                    delimited(
                        multispace0,
                        map(parse_number, |i| i16::try_from(i).unwrap_or_default()),
                        multispace0,
                    ),
                    tag(","),
                    delimited(
                        multispace0,
                        map(parse_number, |i| u16::try_from(i).unwrap_or_default()),
                        multispace0,
                    ),
                )),
                tag(")"),
            ),
            |(a, _, b)| GridPlacement::end_span(a, b),
        )(input),
        _ => {
            let err = E::from_error_kind(ident, ErrorKind::NoneOf);
            Err(nom::Err::Failure(E::add_context(
                input,
                "Not a valid `GridPlacement` span",
                err,
            )))
        }
    }
}

/// 10px 10%
fn parse_val<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Val, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "cannot be parsed as `Val`, expected number + `px`/`%`/`vw`/`vh`/`vmin`/`vmax`",
        delimited(
            multispace0,
            alt((
                map(tag("auto"), |_| Val::Auto),
                map(tuple((float, tag("px"))), |(val, _)| Val::Px(val)),
                map(tuple((float, tag("%"))), |(val, _)| Val::Percent(val)),
                map(tuple((float, tag("vw"))), |(val, _)| Val::Vw(val)),
                map(tuple((float, tag("vh"))), |(val, _)| Val::Vh(val)),
                map(tuple((float, tag("vmin"))), |(val, _)| Val::VMin(val)),
                map(tuple((float, tag("vmax"))), |(val, _)| Val::VMax(val)),
                // Bare `0`, the one length CSS lets you write without a unit.
                // It has to come *last*: `alt` takes the first branch that
                // matches, and `tag("0")` matches the leading `0` of `0px`
                // while consuming only that digit. It used to sit second, so
                // `parse_val("0px")` returned `Px(0)` and left `px` behind —
                // harmless on its own, fatal inside a multi-value shorthand.
                // `padding="0 0 0 88px"` parsed; `padding="0px 0px 0px 88px"`
                // left `px …` for the next value, failed the four-value branch,
                // fell through `alt` to the single-value one and came out as
                // `UiRect::all(0)`. So the padding vanished, and a
                // `margin="10px 0px 0px 0px"` meant to add a gap above a button
                // became a 10px margin on all four sides instead.
                map(tag("0"), |_| Val::Px(0.)),
            )),
            multispace0,
        ),
    )(input)
}

fn parse_px<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], f32, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    terminated(parse_float, tag("px"))(input)
}

// 100ms
// 3s
fn parse_delay<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], f32, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "Is not a valid delay, try `(float/int)s/ms`",
        alt((
            map(terminated(parse_float, tag("s")), |v| v),
            map(terminated(parse_float, tag("ms")), |v| v / 1000.),
            map(parse_float, |v| v),
        )),
    )(input)
}

// rgb(1,1,1)
// rgba(1,1,1,1)
// #000000
// #FFF
#[rustfmt::skip]
fn parse_color<'a,E>(input: &'a [u8]) -> IResult<&'a [u8], Color,E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context("is not a valid color",
    delimited(
        multispace0,
        alt((
            parse_rgba_color,
            parse_rgb_color,
            color_hex8_parser,
            color_hex6_parser,
            color_hex4_parser,
            color_hex3_parser,
        )),
        multispace0,
    ))(input)
}

fn parse_text_layout<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], TextLayout, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, (justify, _, linebreak)) = context(
        "Is not a valid `TextLayout`, try `layout-Value linerbreak-Value`",
        tuple((parse_justify_text, multispace0, parse_linerbreak)),
    )(input)?;

    Ok((input, TextLayout::new(justify, linebreak)))
}

fn parse_justify_text<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Justify, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "is not a valid justify text",
        alt((
            map(tag("left"), |_| Justify::Left),
            map(tag("center"), |_| Justify::Center),
            map(tag("justified"), |_| Justify::Justified),
            map(tag("right"), |_| Justify::Right),
        )),
    )(input)
}

fn parse_linerbreak<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], LineBreak, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    context(
        "is not a valid justify text",
        alt((
            map(tag("any_character"), |_| LineBreak::AnyCharacter),
            map(tag("no_wrap"), |_| LineBreak::NoWrap),
            map(tag("word_boundary"), |_| LineBreak::WordBoundary),
            map(tag("word_or_character"), |_| LineBreak::WordOrCharacter),
        )),
    )(input)
}
/*
alt((map(tuple((float, tag("px"))), |(_, _)| {
                TextLayout::new(JustifyText::Left, LineBreak::AnyCharacter)
            }),)),
*/
// rgba(1,1,1,1)
fn parse_rgba_color<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Color, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = tag("rgba")(input)?;

    let (input, (r, _, g, _, b, _, a)) = delimited(
        tag("("),
        tuple((float, tag(","), float, tag(","), float, tag(","), float)),
        tag(")"),
    )(input)?;

    Ok((input, Color::linear_rgba(r, g, b, a)))
}

// rgb(1,1,1)
fn parse_rgb_color<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Color, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = tag("rgb")(input)?;

    let (input, (r, _, g, _, b)) = delimited(
        tag("("),
        tuple((float, tag(","), float, tag(","), float)),
        tag(")"),
    )(input)?;

    Ok((input, Color::linear_rgb(r, g, b)))
}

// #FFFFFFFF (with alpha)
fn color_hex8_parser<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Color, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = tag("#")(input)?;

    if input.len() != 8 {
        return Err(nom::Err::Error(E::from_error_kind(
            input,
            nom::error::ErrorKind::LengthValue,
        )));
    }

    let (input, (r, g, b, a)) = tuple((hex_byte, hex_byte, hex_byte, hex_byte))(input)?;
    Ok((
        input,
        Color::LinearRgba(Color::srgba_u8(r, g, b, a).to_linear()),
    ))
}

// #FFFFFF
fn color_hex6_parser<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Color, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = tag("#")(input)?;

    if input.len() != 6 {
        return Err(nom::Err::Error(E::from_error_kind(
            input,
            nom::error::ErrorKind::LengthValue,
        )));
    }

    let (input, (r, g, b)) = tuple((hex_byte, hex_byte, hex_byte))(input)?;
    Ok((
        input,
        Color::LinearRgba(Color::srgb_u8(r, g, b).to_linear()),
    ))
}

// #FFFF (with alpha)
fn color_hex4_parser<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Color, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = tag("#")(input)?;

    if input.len() != 4 {
        return Err(nom::Err::Error(E::from_error_kind(
            input,
            nom::error::ErrorKind::LengthValue,
        )));
    }

    let (input, (r, g, b, a)) = tuple((hex_nib, hex_nib, hex_nib, hex_nib))(input)?;
    Ok((
        input,
        Color::LinearRgba(Color::srgba_u8(r, g, b, a).to_linear()),
    ))
}

// short
// #FFF
fn color_hex3_parser<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Color, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (input, _) = tag("#")(input)?;

    if input.len() != 3 {
        return Err(nom::Err::Error(nom::error::make_error(
            input,
            nom::error::ErrorKind::LengthValue,
        )));
    }

    let (input, (r, g, b)) = tuple((hex_nib, hex_nib, hex_nib))(input)?;
    Ok((
        input,
        Color::LinearRgba(Color::srgb_u8(r, g, b).to_linear()),
    ))
}

/// FF
fn hex_byte<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], u8, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    map_parser(take_while_m_n(2, 2, is_hex_digit), from_hex_byte)(input)
}

/// F
fn hex_nib<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], u8, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    map_parser(take_while_m_n(1, 1, is_hex_digit), from_hex_nib)(input)
}

fn is_hex_digit(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

/// FF -> u8
fn from_hex_byte<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], u8, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let (_, str) = parse_str(input)?;
    match u8::from_str_radix(str, 16) {
        Ok(byte) => Ok(("".as_bytes(), byte)),
        Err(_) => Err(nom::Err::Error(E::from_error_kind(
            input,
            nom::error::ErrorKind::MapRes,
        ))),
    }
}

/// F -> u8
fn from_hex_nib<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], u8, E>
where
    E: ParseError<&'a [u8]> + ContextError<&'a [u8]>,
{
    let str = std::str::from_utf8(input).expect("fix later");
    match u8::from_str_radix(format!("{}{}", str, str).as_str(), 16) {
        Ok(byte) => Ok(("".as_bytes(), byte)),
        Err(_) => Err(nom::Err::Error(E::from_error_kind(
            input,
            nom::error::ErrorKind::MapRes,
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::parse::error::VerboseHtmlError;
    use nom::error::VerboseError;
    use test_case::test_case;

    #[test_case("Click &amp; drag", "Click & drag")]
    #[test_case("&lt;3 &gt; &quot;hi&quot; it&apos;s", "<3 > \"hi\" it's")]
    #[test_case("&#9829; &#x2665;", "\u{2665} \u{2665}")]
    #[test_case("R&D & co", "R&D & co"; "bare ampersands stay")]
    #[test_case("&bogus; &amp", "&bogus; &amp"; "unknown or unterminated stay")]
    fn text_entities_decode(input: &str, expected: &str) {
        assert_eq!(decode_entities(input), expected);
    }

    #[test_case("#FFFFFFFF", Color::WHITE)]
    #[test_case("#FFFFFF", Color::WHITE)]
    #[test_case("#FFFF", Color::WHITE)]
    #[test_case("#FFF", Color::WHITE)]
    #[test_case("rgb(1,1,1)", Color::WHITE)]
    #[test_case("rgba(1,1,1,1)", Color::WHITE)]
    fn test_color(input: &str, expected: Color) {
        let result = parse_color::<nom::error::Error<_>>(input.as_bytes());
        assert_eq!(Ok(("".as_bytes(), expected)), result);
    }

    #[test_case("0", Val::Px(0.))]
    #[test_case("20vw", Val::Vw(20.))]
    #[test_case("20%", Val::Percent(20.))]
    #[test_case("20vh", Val::Vh(20.))]
    #[test_case("20px", Val::Px(20.))]
    #[test_case("20vmin", Val::VMin(20.))]
    #[test_case("20vmax", Val::VMax(20.))]
    #[test_case("0px", Val::Px(0.))]
    #[test_case("0%", Val::Percent(0.))]
    fn test_value(input: &str, expected: Val) {
        let result = parse_val::<nom::error::Error<_>>(input.as_bytes());
        assert_eq!(Ok(("".as_bytes(), expected)), result);
    }

    /// A zero with a unit has to consume its unit, or every value after it in a
    /// shorthand is parsed against leftover `px`. `alt` then falls back to the
    /// one-value branch and the whole rect silently becomes `all(0)` — the
    /// failure is a layout that looks plausible, not a parse error.
    #[test_case("0px 0px 0px 88px", UiRect { top: Val::Px(0.), right: Val::Px(0.), bottom: Val::Px(0.), left: Val::Px(88.) })]
    #[test_case("0 0 0 88px", UiRect { top: Val::Px(0.), right: Val::Px(0.), bottom: Val::Px(0.), left: Val::Px(88.) })]
    #[test_case("10px 0px 0px 0px", UiRect { top: Val::Px(10.), right: Val::Px(0.), bottom: Val::Px(0.), left: Val::Px(0.) })]
    // The two-value form is CSS's `vertical horizontal`. It used to be read
    // the other way round, while every template in the tree was written the
    // CSS way, so their buttons came out tall and narrow.
    #[test_case("14px 18px", UiRect::axes(Val::Px(18.), Val::Px(14.)))]
    #[test_case("0px", UiRect::all(Val::Px(0.)))]
    fn test_ui_rect_zero_with_unit(input: &str, expected: UiRect) {
        let result = parse_ui_rect::<VerboseHtmlError>(input.as_bytes());
        assert_eq!(expected, result.expect("should parse").1);
    }

    #[test_case("auto", GridPlacement::auto())]
    #[test_case("end_span(5,50)", GridPlacement::end_span(5, 50))]
    #[test_case("start_span(-5, 5)", GridPlacement::start_span(-5,5))]
    #[test_case("span( 55  )", GridPlacement::span(55))]
    #[test_case("span(5)", GridPlacement::span(5))]
    fn test_grid_placement(input: &str, expected: GridPlacement) {
        match parse_grid_placement::<VerboseHtmlError>(&input.as_bytes()) {
            Ok((rem, grid)) => {
                assert_eq!(expected, grid);
                assert_eq!(rem.len(), 0);
            }
            Err(_err) => {
                assert!(false, "");
            }
        };
    }

    #[test_case("min max auto", vec![GridTrack::min_content(), GridTrack::max_content(), GridTrack::auto()])]
    #[test_case("50% auto   8fr   ", vec![GridTrack::percent(50.), GridTrack::auto(), GridTrack::fr(8.)])]
    #[test_case("50px       ", vec![GridTrack::px(50.)])]
    fn test_tracks(input: &str, expected: Vec<GridTrack>) {
        let result = many0(parse_grid_track::<nom::error::Error<_>>)(input.as_bytes());
        assert_eq!(Ok(("".as_bytes(), expected)), result);
    }

    #[test_case("(4, 8flex)(1, 50px)", vec![RepeatedGridTrack::flex(4, 8.), RepeatedGridTrack::px(1,50.)])]
    #[test_case("(1, auto)(5, 50fr)", vec![RepeatedGridTrack::auto(1), RepeatedGridTrack::fr(5,50.)])]
    #[test_case("(1, auto)", vec![RepeatedGridTrack::auto(1)])]
    fn test_repeat_tracks(input: &str, expected: Vec<RepeatedGridTrack>) {
        match many0(parse_grid_track_repeated::<VerboseHtmlError>)(input.as_bytes()) {
            Ok((rem, grid)) => {
                assert_eq!(expected, grid);
                assert_eq!(rem.len(), 0);
            }
            Err(_err) => {
                assert!(false, "");
            }
        }
    }

    #[test_case("20px", UiRect::all(Val::Px(20.)))]
    #[test_case("20px 10px", UiRect::axes(Val::Px(10.), Val::Px(20.)))]
    #[test_case(
        "5px 10px 5% 6px",
        UiRect{ top:Val::Px(5.), right: Val::Px(10.), bottom: Val::Percent(5.), left: Val::Px(6.)}
    )]
    fn test_rect(input: &str, expected: UiRect) {
        let result = parse_ui_rect::<nom::error::Error<_>>(input.as_bytes());
        assert_eq!(Ok(("".as_bytes(), expected)), result);
    }

    #[test_case(
        "   \n<!-- hello world <button> test thah </button> fdsfsd-->\nok",
        "\nok"
    )]
    #[test_case(r#"  <!-- hello <tag/> <""/>world -->ok"#, "ok")]
    #[test_case("   <!-- hello world -->ok", "ok")]
    fn test_comments(input: &str, expected: &str) {
        match trim_comments0::<VerboseError<_>>(&input.as_bytes()) {
            Ok((rem, _)) => {
                assert_eq!(expected, std::str::from_utf8(rem).unwrap());
            }
            Err(_err) => {
                assert!(false, "");
            }
        };
    }

    #[test_case(r#"    pressed:background="fsdfsf"  pressed:background="fsdfsf"  <!-- test -->    pressed:background="fsdfsf" \n"#)]
    #[test_case(r#"pressed:background="fsdfsf"#)]
    #[test_case(r#"count="" letter="K""#)]
    fn test_parse_xml_attr(input: &str) {
        let (_, _attr) = parse_xml_attr::<nom::error::Error<_>>(input.as_bytes())
            .map_err(|err| err.map_input(|i| std::str::from_utf8(i).unwrap()))
            .unwrap();

        match parse_xml_attr::<VerboseError<_>>(&input.as_bytes()) {
            Ok((_rem, attributes)) => {
                dbg!(attributes);
            }
            Err(_err) => {
                assert!(false, "");
            }
        };

        // dbg!(&attr);
    }

    #[test_case(r#"<node pressed:background="rgb(1,1,1)" active="hello"><text p:hello="sdf">hello</text></node>"#)]
    #[test_case(r#"<slot/>"#)]
    #[test_case(r#"<node pressed:background="rgba(1,1,1,0)" active="hello" />"#)]
    #[test_case(r#"<node template="ui/components/item_slot.html" letter="K" count="" />"#)]
    #[test_case(r#"<property name="press"><property name="press"></property></property>"#)]
    #[test_case(
        r#"
    <node>
        <property this="press">test</property>
        <property this="press">test</property>
        <node></node>
    </node>
    "#
    )]
    fn test_parse_xml_node(input: &str) {
        match parse_xml_node::<VerboseHtmlError>(&input.as_bytes()) {
            Ok((_rem, node)) => {
                dbg!(node);
            }
            Err(_err) => {
                assert!(false, "");
            }
        };
    }

    #[test_case("../../example/assets/demo/menu.html")]
    #[test_case("../../example/assets/demo/panel.html")]
    #[test_case("../../example/assets/demo/button.html")]
    #[test_case("../../example/assets/demo/card.html")]
    fn test_parse_template_full(file_path: &str) {
        use bevy::asset::{Asset, AssetPath, Handle};
        struct DummyLoaderAdapter;
        impl AssetLoadAdaptor for DummyLoaderAdapter {
            fn load<'a, A: Asset>(&mut self, _path: impl Into<AssetPath<'a>>) -> Handle<A> {
                Handle::default()
            }
        }
        // The upstream `example/` directory isn't vendored into this repo —
        // skip instead of failing on the missing fixture.
        let Ok(input) = std::fs::read_to_string(file_path) else {
            return;
        };
        match parse_template::<nom::error::VerboseError<_>>(
            input.as_bytes(),
            &mut DummyLoaderAdapter,
        ) {
            Ok((_, node)) => {
                dbg!(node);
            }
            Err(_err) => {
                assert!(false, "");
            }
        };
    }

    #[test_case(r#"hover:background="{color}""#)]
    #[test_case(r#"pressed:width="10%""#)]
    #[test_case(r#"active:height="10vw""#)]
    fn parse_attribute_parts(input: &str) {
        match parse_xml_attr::<nom::error::VerboseError<_>>(input.as_bytes()) {
            Ok((rem, attrs)) => {
                assert_eq!(rem, "".as_bytes());
                dbg!(attrs);
            }
            Err(_err) => {
                assert!(false, "");
            }
        }
    }

    #[test_case("10px" => Some(BorderRect::all(10.0)); "all sides")]
    #[test_case("1px 2px" => Some(BorderRect::axes(2.0, 1.0)); "axis")]
    #[test_case("1px 2px 3px 4px" => Some(BorderRect::from([4.0, 2.0, 1.0, 3.0])); "individual sides")]
    // Invalid formats include any attempts to use a non-pixel unit type:
    #[test_case("10vmax 10%" => None)]
    #[test_case("100vw" => None)]
    #[test_case("10vh 40px 5px 13%" => None)]
    fn test_parse_border_rect(input: &str) -> Option<BorderRect> {
        parse_border_rect::<VerboseError<_>>(input.as_bytes())
            .map(|(_, border)| border)
            .ok()
    }

    #[test_case(r#"10px stretch stretch 1"#)]
    fn test_parse_nine_slice(input: &str) {
        let (_, slice) = parse_image_slice::<nom::error::Error<_>>(input.as_bytes()).unwrap();
        dbg!(slice);
        // let t = TextureSlicer{
        //     border: BorderRect::(Val::Px(10.)),
        //     center_scale_mode: todo!(),
        //     sides_scale_mode: todo!(),
        //     max_corner_scale: todo!(),
        // };
    }

    /// Verify that the spans recorded by `parse_template` round-trip back to
    /// the literal bytes the user wrote. Without this guarantee the editor's
    /// markup writeback would scribble the wrong byte ranges.
    #[test]
    fn test_attr_spans_round_trip() {
        struct NullAdaptor;
        impl AssetLoadAdaptor for NullAdaptor {
            fn load<'a, A: bevy::asset::Asset>(
                &mut self,
                _path: impl Into<bevy::asset::AssetPath<'a>>,
            ) -> bevy::asset::Handle<A> {
                bevy::asset::Handle::default()
            }
        }

        // The exact attribute shape the user called out: a `<text>` with
        // `font_size` and `font_color` plus a one-character body.
        let src = br##"<template><text font_size="12" font_color="#8A93A2">#</text></template>"##;
        let mut adapter = NullAdaptor;
        let (_, template) =
            parse_template::<VerboseHtmlError>(src, &mut adapter).expect("parse ok");

        // `source` retention — the template owns the bytes we passed in so the
        // editor can patch them later.
        assert_eq!(&template.source, src);

        let root = &template.root[0];
        assert!(matches!(root.node_type, NodeType::Text));

        // Two attribute spans, in source order. `key_ident` matches what the
        // user typed; `value` is the unquoted byte range.
        assert_eq!(root.attr_spans.len(), 2);
        let fs = &root.attr_spans[0];
        assert_eq!(fs.key_ident, "font_size");
        assert_eq!(&template.source[fs.value.as_range()], b"12");
        assert_eq!(&template.source[fs.key.as_range()], b"font_size");

        let fc = &root.attr_spans[1];
        assert_eq!(fc.key_ident, "font_color");
        assert_eq!(&template.source[fc.value.as_range()], b"#8A93A2");

        // `open_tag_close` points exactly at the closing `>` of `<text …>`.
        // Inserting a new attribute means writing into `start` of this span.
        let close_at = root.open_tag_close.start as usize;
        assert_eq!(template.source[close_at], b'>');
        assert_eq!(root.open_tag_close.len(), 0);

        // Text content span.
        let cs = root.content_span.expect("text has content span");
        assert_eq!(&template.source[cs.as_range()], b"#");

        // The whole element, `<` to past `</text>`. Cutting exactly this range
        // out of the source has to leave valid markup behind, which is what
        // moving a node in the file relies on.
        assert_eq!(
            &template.source[root.element.as_range()],
            br##"<text font_size="12" font_color="#8A93A2">#</text>"##
        );
    }

    /// Element spans for a nested tree: children, self-closing tags, and
    /// siblings separated by whitespace and comments. A move splices at these
    /// boundaries, so an off-by-one here corrupts the file.
    #[test]
    fn test_element_spans_nested() {
        struct NullAdaptor;
        impl AssetLoadAdaptor for NullAdaptor {
            fn load<'a, A: bevy::asset::Asset>(
                &mut self,
                _path: impl Into<bevy::asset::AssetPath<'a>>,
            ) -> bevy::asset::Handle<A> {
                bevy::asset::Handle::default()
            }
        }

        let src = br##"<template><node id="root"><text>a</text>
    <!-- a comment --> <image src="x.png" />
    <button on_press="go"><text>b</text></button></node></template>"##;
        let mut adapter = NullAdaptor;
        let (_, template) =
            parse_template::<VerboseHtmlError>(src, &mut adapter).expect("parse ok");

        let root = &template.root[0];
        let at = |n: &XNode| String::from_utf8(template.source[n.element.as_range()].to_vec()).unwrap();

        assert!(at(root).starts_with(r##"<node id="root">"##));
        assert!(at(root).ends_with("</node>"));

        assert_eq!(root.children.len(), 3);
        assert_eq!(at(&root.children[0]), "<text>a</text>");
        // A self-closing tag ends just past `/>`, and the comment before it is
        // *not* part of the element.
        assert_eq!(at(&root.children[1]), r##"<image src="x.png" />"##);
        assert_eq!(
            at(&root.children[2]),
            r##"<button on_press="go"><text>b</text></button>"##
        );
        // A child's span sits strictly inside its parent's.
        for child in &root.children {
            assert!(child.element.start > root.element.start);
            assert!(child.element.end < root.element.end);
        }
    }

    /// A style behind a prefix the parser has no state for is kept as a
    /// prefixed property, never applied as the element's own style.
    #[test]
    fn test_unknown_style_prefix_is_not_applied() {
        struct NullAdaptor;
        impl AssetLoadAdaptor for NullAdaptor {
            fn load<'a, A: bevy::asset::Asset>(
                &mut self,
                _path: impl Into<bevy::asset::AssetPath<'a>>,
            ) -> bevy::asset::Handle<A> {
                bevy::asset::Handle::default()
            }
        }
        let src = br##"<template><node background="#111111" focus:background="#222222" hover:background="#333333" /></template>"##;
        let (_, template) =
            parse_template::<VerboseHtmlError>(src, &mut NullAdaptor).expect("parse ok");
        let root = &template.root[0];
        let plain: Vec<&StyleAttr> = root
            .styles
            .iter()
            .filter(|s| matches!(s, StyleAttr::Background(_)))
            .collect();
        assert_eq!(plain.len(), 1, "only the unprefixed background applies: {:?}", root.styles);
        assert!(root.styles.iter().any(|s| matches!(s, StyleAttr::Hover(_))));
        assert_eq!(root.defs.get("focus:background").map(String::as_str), Some("#222222"));
    }
}

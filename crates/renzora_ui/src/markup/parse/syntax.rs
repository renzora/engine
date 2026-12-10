//! The structure of a template: tags, nesting, attributes, `<property>` and
//! `<name>`, and which attribute becomes which kind of [`Attribute`]. The
//! values those attributes hold (colours, lengths, grid tracks, ...) are read
//! by [`super::values`].
//!
//! Every span the editor writes back through is taken here, from the byte
//! offsets nom's sub-slices have in the original buffer.

use super::adaptor::AssetLoadAdaptor;
use super::data::{
    Action, AttrSpan, AttrTokens, Attribute, FontReference, HtmlTemplate, NodeType, Span, StyleAttr, XNode,
};
use super::util::SlotMap;
use super::values::*;
use bevy::platform::collections::HashMap;
use bevy::ui::{GlobalZIndex, ZIndex};
use nom::{
    branch::alt,
    bytes::complete::{is_not, tag, take_until, take_while},
    character::complete::multispace0,
    combinator::{map, not, rest},
    error::{ContextError, ErrorKind, ParseError},
    multi::many0,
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
pub(super) fn decode_entities(text: &str) -> String {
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

pub(super) fn trim_comments0<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Vec<&'a [u8]>, E>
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

/// One parsed element as an `XNode`, its attributes sorted into the field each
/// kind belongs in, and its children after it.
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
        // element, not just `NodeType::Custom`, can carry overrides for a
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

pub(super) struct Xml<'a> {
    prefix: Option<&'a [u8]>,
    name: &'a [u8],
    value: Option<&'a [u8]>,
    attributes: Vec<XmlAttr<'a>>,
    children: Vec<Xml<'a>>,
    /// Zero-length slice pointing at the `>` (or `/>`) byte that closes the
    /// open tag. Used by the editor as the insertion point for *new*
    /// attributes; span derived via `span_of` in `from_raw_xml`.
    open_tag_close: &'a [u8],
    /// Zero-length slices at the `<` that opens this element and at the byte
    /// just past its `/>` or `</name>`. Together they bound the element's whole
    /// source text, which is what the editor needs to *move* a node rather than
    /// just patch an attribute inside one.
    elem_start: &'a [u8],
    elem_end: &'a [u8],
}

pub(super) struct XmlAttr<'a> {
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

pub(super) fn parse_xml_node<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Xml<'a>, E>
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
    // points at the `>`/`/>` byte itself: that position is where the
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

pub(super) fn parse_xml_attr<'a, E>(input: &'a [u8]) -> IResult<&'a [u8], Vec<XmlAttr<'a>>, E>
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
            // Plain `name="foo"`: attached as a Bevy `Name` so scripts can
            // find / hide / show / target the entity by that label. Distinct
            // from `id`, which does the same thing but gets a `#` prefix when
            // rendered into the hierarchy.
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Name(val)))
        }
        b"template" => {
            // Explicit "expand this template here": points at an asset path,
            // not a file-stem registry name. Loader does the same thing it
            // does for `<custom_tag>` but resolves by `server.load(path)`.
            let (_, val) = as_string(value)?;
            Ok((key, Attribute::Template(val)))
        }
        b"draggable" => {
            // `draggable="true"` opts the node into markup's drag system.
            // Routed through the existing tags map so we don't grow `Attribute`
            // every time something new wants a marker; the loader keys off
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

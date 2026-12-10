//! Why a template did not parse, in words a person can act on.
//!
//! The parser is built from nom combinators, which report a failure as a trace:
//! the innermost thing that went wrong first, then every enclosing step on the
//! way out. Most of those steps are noise (`Tag`, `Alt`, `Many0`); what helps is
//! the innermost *described* step (`unclosed tag`, `is not a valid color`) and
//! the line it happened on. [`VerboseHtmlError::message`] picks exactly that.
//!
//! It is plain text on purpose. The Console panel shows what it is given, so the
//! terminal colour codes this used to carry arrived as `[31m[HTML ERROR][39m`,
//! and the old `Debug` form had no source to find a line in and always said
//! line 0.

use thiserror::Error;

#[derive(Error, Debug)]
pub enum ParseError {
    #[error("failed to read bytes to end `{0}`")]
    FailedToRead(String),

    #[error("the file is not UTF-8 text")]
    Utf8Error,

    #[error("{0}")]
    Nom(String),

    #[error("the file ended before the template did")]
    Incomplete,
}

pub enum HtmlError<'a> {
    Tag(&'a [u8], nom::error::ErrorKind),
    Ctx(&'a [u8], &'static str),
}

pub struct VerboseHtmlError<'a> {
    trace: Vec<HtmlError<'a>>,
}

impl std::fmt::Debug for VerboseHtmlError<'_> {
    /// Only the trace's kinds: without the source there is no line to name.
    /// Use [`VerboseHtmlError::message`] for anything a person reads.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut list = f.debug_list();
        for err in &self.trace {
            match err {
                HtmlError::Tag(_, kind) => list.entry(kind),
                HtmlError::Ctx(_, ctx) => list.entry(ctx),
            };
        }
        list.finish()
    }
}

impl<'a> VerboseHtmlError<'a> {
    /// One readable line plus the offending source line, for example:
    ///
    /// ```text
    /// line 3: unclosed tag
    ///     <text>unclosed
    /// ```
    ///
    /// `source` must be the bytes that were parsed, since the trace points into
    /// them. `file`, when not empty, goes in front as `file:line`; callers that
    /// already name the file in their own message pass `""`.
    pub fn message(&self, source: &[u8], file: &str) -> String {
        // The innermost described step is the specific one; a bare combinator
        // kind is the fallback when nothing on the way out said anything.
        let (at, what) = match self.trace.iter().find_map(|e| match e {
            HtmlError::Ctx(input, ctx) => Some((*input, ctx.to_string())),
            HtmlError::Tag(..) => None,
        }) {
            Some(found) => found,
            None => match self.trace.first() {
                Some(HtmlError::Tag(input, kind)) => (*input, format!("unexpected input ({})", kind.description())),
                _ => (&source[..0], "the template could not be read".to_string()),
            },
        };

        let place = match (line_of(source, at), file.is_empty()) {
            (Some(line), true) => format!("line {line}: "),
            (Some(line), false) => format!("{file}:{line}: "),
            (None, true) => String::new(),
            (None, false) => format!("{file}: "),
        };
        let mut out = format!("{place}{what}");
        if let Some(text) = line_text(source, at).filter(|t| !t.trim().is_empty()) {
            out.push_str("\n    ");
            out.push_str(text.trim());
        }
        out
    }
}

impl<'a> nom::error::ParseError<&'a [u8]> for VerboseHtmlError<'a> {
    fn from_error_kind(input: &'a [u8], kind: nom::error::ErrorKind) -> Self {
        Self {
            trace: vec![HtmlError::Tag(input, kind)],
        }
    }

    fn append(input: &'a [u8], kind: nom::error::ErrorKind, mut other: Self) -> Self {
        other.trace.push(HtmlError::Tag(input, kind));
        other
    }
}

impl<'a> nom::error::ContextError<&'a [u8]> for VerboseHtmlError<'a> {
    fn add_context(input: &'a [u8], ctx: &'static str, mut other: Self) -> Self {
        other.trace.push(HtmlError::Ctx(input, ctx));
        other
    }
}

/// Byte offset of `slice` within `source`, or `None` when `slice` does not
/// point into `source`. The pointer arithmetic is only valid for sub-slices, and
/// a caller can hand over the wrong buffer, which used to panic with a garbage
/// index here.
fn offset_in(source: &[u8], slice: &[u8]) -> Option<usize> {
    let off = (slice.as_ptr() as usize).checked_sub(source.as_ptr() as usize)?;
    (off <= source.len()).then_some(off)
}

/// The 1-based line `slice` starts on.
fn line_of(source: &[u8], slice: &[u8]) -> Option<usize> {
    let at = offset_in(source, slice)?;
    Some(source[..at].iter().filter(|&&c| c == b'\n').count() + 1)
}

/// The whole source line `slice` starts on.
fn line_text<'s>(source: &'s [u8], slice: &[u8]) -> Option<&'s str> {
    let at = offset_in(source, slice)?;
    let start = source[..at].iter().rposition(|&c| c == b'\n').map_or(0, |p| p + 1);
    let end = source[at..].iter().position(|&c| c == b'\n').map_or(source.len(), |p| at + p);
    std::str::from_utf8(&source[start..end]).ok()
}

#[cfg(test)]
mod tests {
    use super::super::{parse_template, VerboseHtmlError};
    use bevy::prelude::*;

    fn message(html: &str) -> String {
        message_in(html, "")
    }

    fn message_in(html: &str, file: &str) -> String {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        let server = app.world().resource::<AssetServer>().clone();
        let mut adaptor = super::super::AssetServerAdaptor { server: &server };
        match parse_template::<VerboseHtmlError>(html.as_bytes(), &mut adaptor) {
            Ok(_) => panic!("`{html}` parsed"),
            Err(nom::Err::Error(e) | nom::Err::Failure(e)) => e.message(html.as_bytes(), file),
            Err(nom::Err::Incomplete(_)) => panic!("incomplete"),
        }
    }

    #[test]
    fn names_the_line_and_shows_it_without_colour_codes() {
        let msg = message("<template>\n    <node>\n        <text>unclosed\n    </node>\n");
        assert!(!msg.contains('\u{1b}'), "terminal escape codes in {msg:?}");
        assert!(!msg.starts_with("line 0"), "{msg:?}");
        assert!(msg.starts_with("line "), "{msg:?}");
        assert!(msg.lines().count() >= 2, "no source line shown: {msg:?}");
    }

    #[test]
    fn file_goes_in_front_when_given() {
        let msg = message_in("<template>\n    <node>\n        <text>unclosed\n    </node>\n", "ui/hud.html");
        assert!(msg.starts_with("ui/hud.html:"), "{msg:?}");
    }
}

//! A UI node that lives in the scene: its own markup, kept on the entity.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// One UI element, as the markup that describes it: its tag, its attributes in
/// the order they were written, and its text.
///
/// This is what a scene saves for a UI node, and all it saves: the `Node`,
/// colours, text, shape, hover styles and event listeners are built from it by
/// the same code that builds a `.html` template (see `markup::scene_node`), and
/// rebuilt whenever it changes. The alternative, saving each built component,
/// would mean every markup feature (a gauge, a toggle, a `{{ }}` binding) needed
/// a saveable form of its runtime state, and the two would drift apart.
///
/// Children are the entity's children; a `UiMarkup` describes only its own tag.
///
/// The type path is fixed so the scene saver can recognise it by name: it keeps
/// a UI node's markup and drops what was built from it. It also keeps scenes
/// loading now the type lives in the contract rather than the UI framework.
#[derive(Component, Clone, Debug, Default, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora::ui"]
#[serde(default)]
pub struct UiMarkup {
    /// `node`, `text`, `button`, `image`, `icon`, `input`, or a widget element
    /// such as `dropdown`.
    pub tag: String,
    /// In the order written, so the HTML view shows them as they were.
    #[reflect(default)]
    pub attrs: Vec<UiAttr>,
    /// The text between the tags, for a `<text>`.
    #[reflect(default)]
    pub text: String,
}

/// One `key="value"` attribute. A `hover:` or `pressed:` prefix stays part of
/// the key, as written.
#[derive(Clone, Debug, Default, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora::ui"]
#[serde(default)]
pub struct UiAttr {
    pub key: String,
    pub value: String,
}

impl UiMarkup {
    pub fn new(tag: impl Into<String>) -> Self {
        Self { tag: tag.into(), ..default() }
    }

    /// The value of `key`, if it is set.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.key == key).map(|a| a.value.as_str())
    }

    /// Set `key` to `value`, in place if it is already there so the order is
    /// kept, or at the end if it is new.
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.attrs.iter_mut().find(|a| a.key == key) {
            Some(a) => a.value = value,
            None => self.attrs.push(UiAttr { key: key.to_string(), value }),
        }
    }

    /// Remove `key`. Whether it was there.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.attrs.len();
        self.attrs.retain(|a| a.key != key);
        self.attrs.len() != before
    }

    /// The element as markup, without its children: what the builder parses.
    pub fn to_html(&self) -> String {
        let mut out = format!("<{}", self.tag);
        for a in &self.attrs {
            out.push(' ');
            out.push_str(&a.key);
            out.push_str("=\"");
            out.push_str(&a.value);
            out.push('"');
        }
        if self.text.is_empty() {
            out.push_str(" />");
        } else {
            out.push('>');
            out.push_str(&self.text);
            out.push_str("</");
            out.push_str(&self.tag);
            out.push('>');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_keeps_the_written_order_and_html_writes_it_back() {
        let mut m = UiMarkup::new("text");
        m.set("font_size", "18");
        m.set("hover:font_color", "#FFF");
        m.set("font_size", "20");
        m.text = "Play".into();
        assert_eq!(m.to_html(), r##"<text font_size="20" hover:font_color="#FFF">Play</text>"##);
        assert!(m.remove("font_size"));
        assert_eq!(UiMarkup::new("node").to_html(), "<node />");
    }
}

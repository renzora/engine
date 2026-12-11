//! Telling a UI's author what is wrong with it, in the Console.
//!
//! `warn!` alone reaches the log file and the diagnostics feed, never the
//! Console, which is the one place someone writing a template looks. So a
//! template that cannot do what it says left its author with an empty box and
//! nothing to go on. Everything here goes to both.
//!
//! A template is rebuilt on every save and a scene element on every edit, so
//! the same problem is found many times over. [`warn_once`] says each one
//! once per run; the Console would only stack the repeats into a count.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use bevy::prelude::*;

/// The Console category every UI message is filed under.
const CATEGORY: &str = "UI";

/// Say `message` in the Console and the log.
pub fn console_warn(message: impl Into<String>) {
    let message = message.into();
    warn!("{message}");
    renzora_log_api::console_warn(CATEGORY, message);
}

/// [`console_warn`], the first time this exact message comes up.
pub(crate) fn warn_once(message: impl Into<String>) {
    static SAID: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let message = message.into();
    let fresh = SAID
        .get_or_init(Default::default)
        .lock()
        .map(|mut said| said.insert(message.clone()))
        .unwrap_or(true);
    if fresh {
        console_warn(message);
    }
}

/// The candidate closest to `word` by edit distance, if it is close enough to
/// be what was meant: a slip of a letter or two, not a different word.
pub(crate) fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let word = word.to_ascii_lowercase();
    // Short words tolerate one slip, longer ones a slip per four letters.
    let limit = (word.chars().count() / 4).max(1);
    candidates
        .into_iter()
        .map(|c| (edit_distance(&word, c), c))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// Levenshtein distance, counting a swap of two neighbouring letters as one
/// slip (`buttno` is one away from `button`, as a typist would count it).
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[n][m]
}

/// Every tag a template may use: the built-ins, the elements the loader
/// handles itself, and every widget element.
pub(crate) fn known_tags() -> impl Iterator<Item = &'static str> {
    const OWN: &[&str] = &[
        "node", "text", "image", "button", "slot", "template", "property", "for", "input", "icon",
        "canvas", "camera_view", "video",
    ];
    OWN.iter().copied().chain(crate::markup::elements::tag_names())
}

/// What to tell the author about a tag nobody knows.
pub(crate) fn unknown_tag_message(tag: &str) -> String {
    match closest(tag, known_tags()) {
        Some(meant) => format!("<{tag}> is not a UI tag. Did you mean <{meant}>?"),
        None => format!(
            "<{tag}> is not a UI tag. To use a component, write \
             <node template=\"path/to/{tag}.html\" ...>"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_misspelt_tag_names_the_one_meant() {
        assert_eq!(closest("buton", known_tags()), Some("button"));
        assert_eq!(closest("dropdwon", known_tags()), Some("dropdown"));
        assert_eq!(closest("chekbox", known_tags()), Some("checkbox"));
        assert_eq!(closest("imgae", known_tags()), Some("image"));
        assert!(unknown_tag_message("slidr").contains("<slider>"));
    }

    #[test]
    fn a_different_word_is_not_a_slip() {
        assert_eq!(closest("healthbar", known_tags()), None);
        assert!(unknown_tag_message("healthbar").contains("template="));
    }
}

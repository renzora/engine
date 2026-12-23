//! Errors shown on their lines while the text around them is being edited.
//!
//! An error is reported against a line number, and the numbers go stale with the
//! first line added above. So each error remembers the text of its line as well,
//! and is drawn wherever that text now is. Editing the line itself takes the
//! mark away, which is right: the error was about what the line used to say.

/// The errors on one document, as the host last reported them.
#[derive(Default)]
pub(crate) struct LineErrors {
    /// What the host said, to notice when it says something else.
    pub reported: Vec<(usize, String)>,
    pub document: Option<u64>,
    /// `(line, its text, message)`, 0-based.
    placed: Vec<(usize, String, String)>,
}

impl LineErrors {
    pub fn new(reported: Vec<(usize, String)>, document: u64, text: &[String]) -> Self {
        let placed = reported
            .iter()
            .filter_map(|(line, message)| {
                let line = line.checked_sub(1)?;
                Some((line, text.get(line)?.clone(), message.clone()))
            })
            .collect();
        Self { reported, document: Some(document), placed }
    }

    /// Each error still in `text`, as `(line, message)`: on the nearest line that
    /// reads as its own did.
    pub fn on(&self, text: &[String]) -> Vec<(usize, &str)> {
        self.placed
            .iter()
            .filter_map(|(line, was, message)| {
                let now = text
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| *t == was)
                    .map(|(i, _)| i)
                    .min_by_key(|i| i.abs_diff(*line))?;
                Some((now, message.as_str()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn an_error_follows_its_line_and_goes_when_the_line_is_edited() {
        let errors = LineErrors::new(vec![(2, "no".into()), (9, "past the end".into())], 1, &lines("a\nbad\nb"));
        assert_eq!(errors.on(&lines("a\nbad\nb")), [(1, "no")]);
        assert_eq!(errors.on(&lines("a\nnew\nnew\nbad\nb")), [(3, "no")]);
        assert_eq!(errors.on(&lines("a\ngood\nb")), []);
    }

    #[test]
    fn of_two_lines_that_read_the_same_the_nearer_is_marked() {
        let errors = LineErrors::new(vec![(4, "no".into())], 1, &lines("}\na\nb\n}"));
        assert_eq!(errors.on(&lines("}\na\nb\nc\n}")), [(4, "no")]);
    }
}

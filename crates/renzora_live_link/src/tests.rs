//! The wire format: one message per line, whatever it carries.

use crate::{GameInput, LinkMessage};

#[test]
fn messages_are_one_json_line_each() {
    // Typed text is the one payload that can hold a newline of its own.
    let message = LinkMessage::Input(GameInput::Text { text: "two\nlines".into() });
    let line = serde_json::to_string(&message).unwrap();
    assert!(!line.contains('\n'));
    assert_eq!(serde_json::from_str::<LinkMessage>(&line).unwrap(), message);
}

#[test]
fn a_screenshot_and_its_failure_both_round_trip() {
    for message in [
        LinkMessage::Screenshot { req: 3, png: Ok("aGk=".into()) },
        LinkMessage::Screenshot { req: 4, png: Err("no window".into()) },
    ] {
        let line = serde_json::to_string(&message).unwrap();
        assert_eq!(serde_json::from_str::<LinkMessage>(&line).unwrap(), message);
    }
}

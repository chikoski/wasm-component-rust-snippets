wit_bindgen::generate!({
    path: "../wit",
    world: "guest",
});

use exports::example::grep::filter::{Guest, LineList};

struct Component;

impl Guest for Component {
    fn apply(input: LineList) -> Option<LineList> {
        Some(input)
    }
}

export!(Component);
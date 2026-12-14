wit_bindgen::generate!({
    path: "../wit",
    world: "reactor",
});

use crate::exports::component::composition::calculation::Guest;

struct Component;

impl Guest for Component {
    fn add(a: u32, b: u32) -> u32 {
        a + b
    }
}

export!(Component);

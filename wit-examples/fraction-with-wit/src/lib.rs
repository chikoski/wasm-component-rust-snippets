wit_bindgen::generate!();

use exports::component::fraction_with_wit::fraction::{Fraction, Guest};

struct Component;

impl Guest for Component {
    fn new(numerator: i32, denominator: i32) -> Fraction {
        Fraction {
            numerator,
            denominator,
        }
    }
}

export!(Component);

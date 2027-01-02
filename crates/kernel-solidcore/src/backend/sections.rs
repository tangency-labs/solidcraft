//! solidcore's blend sections ([`Sections`]): the solidcore-ops calls this crate's callers made
//! before the interface existed, their refusals' words kept whole.

use solidcore_ops::sweep::railed;
use solidcraft_kernel_api::sections::{Sections, TurnRefusal};

use super::Solidcore;

impl Sections for Solidcore {
    fn open_section_turns(&self, ends: &[[[f64; 3]; 2]]) -> Result<Vec<bool>, TurnRefusal> {
        railed::open_section_turns(ends).map_err(|e| match e {
            solidcore_ops::Error::Unsupported(_) => TurnRefusal::Closed(e.to_string()),
            e => TurnRefusal::Refused(e.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_ops::sweep::railed;

    #[test]
    fn the_adapters_sections_carry_solidcores_words() {
        let ends = [[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], [[10.0, 0.0, 5.0], [0.0, 0.0, 5.0]]];
        assert_eq!(Solidcore.open_section_turns(&ends).unwrap(), railed::open_section_turns(&ends).unwrap());
        // a closed section is told apart, in solidcore's words
        let closed = [[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0]], [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0]]];
        let words = railed::open_section_turns(&closed).unwrap_err().to_string();
        assert_eq!(Solidcore.open_section_turns(&closed), Err(TurnRefusal::Closed(words)));
    }
}

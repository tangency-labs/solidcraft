//! Blend sections ([`Sections`]): which open sections of a blend to turn round so that each runs
//! the way the one before it does. Plain numbers in and out.

use crate::Backend;

/// Why the kernel will not say which sections to turn.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TurnRefusal {
    /// A closed section (its ends within the kernel's zone tolerance), whose winding and seam a
    /// turn does not match; the kernel's words.
    #[error("{0}")]
    Closed(String),
    /// Anything else it refuses (an end not finite), in its words.
    #[error("{0}")]
    Refused(String),
}

/// The blend sections of one kernel ([`crate::OpKind::Sections`]).
pub trait Sections: Backend {
    /// For each open section, given its first and last point in the blend's order, whether to
    /// turn it round so that it runs the way the one before it does.
    fn open_section_turns(&self, ends: &[[[f64; 3]; 2]]) -> Result<Vec<bool>, TurnRefusal>;
}

//! Where on a body something is ([`Place`]), for a kernel's failure
//! ([`crate::BackendError::Located`]) and for what it has to say about a body it made ([`Note`]).

use crate::Vec3;

/// The body a [`Place`]'s ids belong to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceOn {
    /// An operand of the call, by its number: in the order the call names them, a list's bodies
    /// one after the other.
    Operand(usize),
    /// The body that was made.
    Made,
}

/// A place on a body: whatever of it the kernel knows, faces and edges by the kernel's ids. A
/// vertex goes in as its point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The body the ids belong to.
    pub on: PlaceOn,
    /// A point there (mm).
    pub point: Option<Vec3>,
    /// The edge, by the id its kernel gives it.
    pub edge: Option<u64>,
    /// The face, by the id its kernel gives it.
    pub face: Option<u64>,
}

/// For a log: "edge 3 of operand 0 at (1.000, 2.000, 3.000)". No user reads ids.
impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(edge) = self.edge {
            write!(f, "edge {edge} of ")?;
        }
        if let Some(face) = self.face {
            write!(f, "face {face} of ")?;
        }
        match self.on {
            PlaceOn::Operand(n) => write!(f, "operand {n}")?,
            PlaceOn::Made => f.write_str("the body made")?,
        }
        match self.point {
            Some(p) => write!(f, " at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z),
            None => Ok(()),
        }
    }
}

/// What a kernel has to say about the operation that made a body ([`crate::HeldBody::notes`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// The words the user reads, with the feature's own warnings.
    pub text: String,
    /// Where: empty where the kernel doesn't know.
    pub at: Vec<Place>,
}

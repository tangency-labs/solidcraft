// Written for solidcorex. Apache-2.0.
//! A part of a body, as plain data. A part is a result the kernel computes (the bounded material
//! regions of a body, cut out as a record of their own); a body file does not store one, so
//! there is no tree to map it from. What the pin does give a wire form is how two material
//! regions touch ([`RegionContact`]), which is read here for callers that carry it.

use super::read::{Fields, R, fixed, text, unknown_variant, usize_of};
use super::topology::Brep;
use crate::Value;

/// A record cut from a larger one, and the source index of each of its items.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// The cut record.
    pub brep: Brep,
    /// The source face of each face.
    pub faces: Vec<u32>,
    /// The source edge of each edge.
    pub edges: Vec<u32>,
    /// The source vertex of each vertex.
    pub vertices: Vec<u32>,
}

/// The most two material regions share, least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Contact {
    /// A vertex and no edge or face.
    Vertex,
    /// An edge and no face.
    Edge,
    /// A face.
    Face,
}

/// Two material regions that meet, and the most they share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionContact {
    /// Positions among the body's material regions, the lower first.
    pub regions: [usize; 2],
    /// What they share.
    pub contact: Contact,
}

impl Contact {
    /// The contact a text names.
    ///
    /// # Errors
    ///
    /// [`RecordError`]: not text, or not `vertex`, `edge` or `face`.
    pub fn from_value(v: &Value) -> R<Self> {
        match text(v)? {
            "vertex" => Ok(Self::Vertex),
            "edge" => Ok(Self::Edge),
            "face" => Ok(Self::Face),
            other => unknown_variant(other),
        }
    }
}

impl RegionContact {
    /// The contact an object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["contact", "regions"])?;
        Ok(Self {
            regions: f.req("regions", |v| fixed(v, usize_of))?,
            contact: f.req("contact", Contact::from_value)?,
        })
    }
}

// Written for solidcorex. Apache-2.0.
//! The body record solidcore saves, mapped by hand from the value tree ([`crate::native`]) to
//! plain data (research 86 §7, `IS1b`).
//!
//! A body file's tree is `{metadata, runtime, solid}`: [`Saved`]. `solid` is the [`Brep`]
//! (schema 4: regions, shells, faces, loops, edges, vertices, with [`Curve`]s, [`Surface`]s,
//! pcurves ([`Curve2`]) and blend definitions ([`blend`])); `metadata` is what the body carries
//! ([`Metadata`]); `runtime` what it measured about itself ([`Runtime`]).
//!
//! The mapping is hand-written, one reader per record, with no serde:
//!
//! - every field is read by name and kind, and refused with a typed [`RecordError`] holding its
//!   path (`solid.faces[3].loops[0].edges[2].pcurve.knots[5]`);
//! - an absent required field, a field the schema does not name, a value of the wrong kind, a
//!   fixed-size array of the wrong length, an integer past its field or a float that is not
//!   exactly the `f32` it is stored as are all refused; nothing defaults;
//! - the schema's optional fields (the pin's `Option`s) read as absent when missing or null;
//!   the three with a documented default are `tube_start` (0), a chamfer's `kind` (offsets)
//!   and nothing else;
//! - the mapping computes nothing. Whether indices point anywhere, knot vectors are well formed
//!   or the topology closes is checked when the body is built (`IS2`).

pub mod blend;
mod error;
mod geom;
mod meta;
mod part;
mod read;
pub mod sweep;
mod topology;
mod validate;

pub use error::{ReadError, RecordCause, RecordError, Shape, Step, Want};
pub use geom::{Curve, Curve2, Frame, Surface};
pub use meta::{
    Change, EdgeHistory, EdgeOrigin, FaceHistory, FaceOrigin, FacePaint, FaceSource, History,
    METADATA_VERSION, Metadata, Paint, Runtime, Segment, SketchRegion,
};
pub use part::{Contact, Part, RegionContact};
pub use topology::{
    Brep, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace, Region, Shell, VERSION, Vertex,
};
pub use validate::{
    BlendWhy, MAX_BLEND_DEPTH, MAX_DEPTH, MAX_ITEMS, MAX_SHELLS, MAX_SPLINE_CONTROLS,
    MAX_SPLINE_DEGREE, Site, StructureCause, StructureError, SweepWhy, Table,
};

use crate::{Limits, Value, decode_value};
use read::{Fields, R};

/// How deep the mapping follows geometry nested in geometry (a curve's surfaces, a revolution's
/// profile, a blend's supports, a shell's source). The file's own nesting cap (48) is lower, so
/// a decoded file never meets this; a tree built by hand does.
pub const MAX_NEST: usize = 64;

/// The most operands a history may name: the value reader's item cap, as in solidcore.
pub const MAX_OPERANDS: usize = 1_000_000;

/// One body as saved: its record, what it carries and what it measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    /// The body's record.
    pub solid: Brep,
    /// What it carries.
    pub metadata: Metadata,
    /// What it measured about itself.
    pub runtime: Runtime,
}

impl Saved {
    /// The body a tree holds: `{metadata, runtime, solid}`.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the first field, in schema order (`solid`, `metadata`,
    /// `runtime`), that does not read, else of the first rule [`Saved::check`] finds broken.
    /// Never panics, whatever the tree.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["metadata", "runtime", "solid"])?;
        let saved = Self {
            solid: f.req("solid", Brep::from_value)?,
            metadata: f.req("metadata", Metadata::from_value)?,
            runtime: f.req("runtime", Runtime::from_value)?,
        };
        saved.check()?;
        Ok(saved)
    }

    /// The rules that tie the metadata and runtime to the body, and the ranges their numbers
    /// have: one face source per face, one history entry per face and per edge, history edges'
    /// faces and paint's faces among the body's, `operands` at most
    /// [`MAX_OPERANDS`], colour and opacity channels in 0 to 1, and a size that is not
    /// negative. [`Saved::from_value`] runs it. It reads counts only; whether the body's own
    /// indices and topology are sound is checked when it is built (`IS2`).
    ///
    /// # Errors
    ///
    /// [`RecordError`] with [`RecordCause::Inconsistent`] and the path of the first field
    /// that breaks a rule, in the order metadata, runtime.
    pub fn check(&self) -> R<()> {
        let (faces, edges) = (self.solid.faces.len(), self.solid.edges.len());
        let m = &self.metadata;
        let bad = |path: &[Step], what| {
            let mut e = RecordError::new(RecordCause::Inconsistent { what });
            e.path = path.to_vec();
            Err(e)
        };
        let unit = |c: &[f32]| c.iter().all(|x| (0.0..=1.0).contains(x));
        let meta = Step::Field("metadata");
        if let Some(c) = &m.color
            && !unit(c)
        {
            return bad(
                &[meta, Step::Field("color")],
                "a colour channel is in 0 to 1",
            );
        }
        if let Some(s) = &m.face_sources
            && s.len() != faces
        {
            return bad(
                &[meta, Step::Field("face_sources")],
                "there is one face source per face",
            );
        }
        if let Some(h) = &m.history {
            let at = [meta, Step::Field("history")];
            if h.faces.len() != faces {
                return bad(
                    &[at[0], at[1], Step::Field("faces")],
                    "there is one history entry per face",
                );
            }
            if h.edges.len() != edges {
                return bad(
                    &[at[0], at[1], Step::Field("edges")],
                    "there is one history entry per edge",
                );
            }
            if h.operands as usize > MAX_OPERANDS {
                return bad(
                    &[at[0], at[1], Step::Field("operands")],
                    "the operand count is within the item cap",
                );
            }
            for (i, e) in h.edges.iter().enumerate() {
                if let Some(j) = e.faces.iter().position(|&f| f as usize >= faces) {
                    return bad(
                        &[
                            at[0],
                            at[1],
                            Step::Field("edges"),
                            Step::Item(i),
                            Step::Field("faces"),
                            Step::Item(j),
                        ],
                        "a history edge's face is a face of the body",
                    );
                }
            }
        }
        if let Some(p) = &m.paint {
            let at = [meta, Step::Field("paint")];
            if !unit(&[p.opacity]) {
                return bad(
                    &[at[0], at[1], Step::Field("opacity")],
                    "an opacity is in 0 to 1",
                );
            }
            for (i, x) in p.faces.iter().enumerate() {
                let face = [at[0], at[1], Step::Field("faces"), Step::Item(i)];
                let with = |s| [face[0], face[1], face[2], face[3], s];
                if x.face as usize >= faces {
                    return bad(
                        &with(Step::Field("face")),
                        "a painted face is a face of the body",
                    );
                }
                if !unit(&x.color) {
                    return bad(&with(Step::Field("color")), "a colour channel is in 0 to 1");
                }
                if !unit(&[x.opacity]) {
                    return bad(&with(Step::Field("opacity")), "an opacity is in 0 to 1");
                }
            }
        }
        if self.runtime.size < 0.0 {
            return bad(
                &[Step::Field("runtime"), Step::Field("size")],
                "the size is not negative",
            );
        }
        Ok(())
    }
}

/// A body file's record: the bytes read under `limits` ([`decode_value`]), then mapped
/// ([`Saved::from_value`]).
///
/// # Errors
///
/// [`ReadError::Decode`] with the byte offset, or [`ReadError::Record`] with the field path.
/// Every input either opens or is refused; none panics.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Saved, ReadError> {
    let tree = decode_value(bytes, limits)?;
    Ok(Saved::from_value(&tree)?)
}

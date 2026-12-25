//! A body's blend faces between its record and the kernel, body by body in the body's face order:
//! each face's definition as the record keeps it ([`definitions`]), and the definitions a record
//! holds given back to the faces of the body built from it, rebuilt and their nets certified again
//! ([`adopt`]). The kernel reads and rebuilds; `solidcore-convert` copies the fields.

use solidcore::kernel::Kernel;
use solidcore::surface::procedural_blend::convert::{
    adopt_definitions, adopt_unchecked_definitions, face_definition, offset_record_bound,
};
use solidcore::{Brep, SolidError};
use solidcore_record::brep::blend::{BlendDefinition, OffsetDefinitionRecord};

use crate::error::{status, Error, Result};

/// Each face's definition, in the body's face order, where its surface carries one a record keeps:
/// a procedural blend's, or a round of an exact class's whose net has no analytic label of its own
/// (`face_definition`). `None` for every other face.
///
/// # Errors
///
/// The kernel's, as the operation's ([`Error`]).
pub fn definitions(k: &Kernel, b: &Brep) -> Result<Vec<Option<BlendDefinition>>> {
    let mut out = Vec::with_capacity(b.face_list().len());
    for &f in b.face_list() {
        out.push(match b.face(f).map_err(status)?.surface.as_ref() {
            Some(surface) => face_definition(k, surface)
                .map_err(status)?
                .map(solidcore_convert::blend::record_blend),
            None => None,
        });
    }
    Ok(out)
}

/// Give the faces `faces` names (each by its index in the body's face order) the definitions their
/// record holds: the face's surface, its net, becomes the blend the definition makes, the net
/// certified against it again (`adopt_definitions`).
///
/// # Errors
///
/// [`Error::Argument`] for an index past the body's faces; [`Error::DefinitionNotCertified`] for a
/// net its definition does not certify; the kernel's other refusals, as the operation's.
pub fn adopt(k: &Kernel, b: &mut Brep, faces: &[(usize, &BlendDefinition)]) -> Result<()> {
    let ids = b.face_list().to_vec();
    for (i, d) in faces {
        let f = *ids.get(*i).ok_or(Error::Argument)?;
        let definition = [(f, solidcore_convert::blend::blend(d))];
        adopt_definitions(k, b, &solidcore::topology::loopuse::notify_ref, &definition).map_err(
            |e| match e {
                SolidError::DefinitionNotCertified { eps, .. } => {
                    Error::DefinitionNotCertified { face: *i, eps }
                }
                e => status(e),
            },
        )?;
    }
    Ok(())
}

/// The bound a record stores for an offset face whose definition is `definition` and whose net
/// (its NURBS form, the face's `nurbs`) is `net`: the distance the record's reader proves on these
/// very numbers (`offset_record_bound`), so a record moved outside the kernel, its numbers moved
/// by the mover's own rounding, reads as the kernel's writer would have written it. The proof is
/// kept in the memos the session shares, where the reader finds it.
///
/// # Errors
///
/// [`Error::Argument`] for a net that is no spline; the kernel's refusals of the definition and
/// of the proof, as the operation's (a cancel included).
pub fn offset_bound(
    definition: &OffsetDefinitionRecord,
    net: &solidcore_record::brep::Surface,
) -> Result<f64> {
    let net = solidcore_convert::blend::net(net).ok_or(Error::Argument)?;
    let solidcore::surface::procedural_blend::record::FaceDefinition::Offset(definition) =
        solidcore_convert::blend::blend(&BlendDefinition::Offset(Box::new(definition.clone())))
    else {
        return Err(Error::Argument);
    };
    crate::session::run("offset_bound", |k| {
        offset_record_bound(k, &definition, &net)
    })
}

/// The bound to write for the offset face `definition` whose net goes to a record as `net`: one
/// that holds for the numbers a reader has. Arrays carry a rational net's points divided by their
/// weights, so its record, and the net read back from that, are each a rounding off the net the
/// kernel proved its bound on. The proof on those numbers can come out a hair above the bound, and
/// the reader then refuses the body (solidcraft#39525: 5.62436e-12 mm proved against 5.62409e-12
/// stated). Only a difference the rounding explains is taken: past that, or where nothing is
/// proved, the stated bound stays, and the reader refuses the net as it should. A net without
/// weights is carried exactly.
///
/// # Errors
///
/// [`Error::Cancelled`].
pub fn offset_bound_as_read(
    definition: &OffsetDefinitionRecord,
    net: &solidcore_record::brep::Surface,
) -> Result<f64> {
    use solidcore_record::brep::Surface;
    let Surface::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    } = net
    else {
        return Ok(definition.bound);
    };
    let through_arrays = |h: &[f64; 4]| {
        let [x, y, z, w] = *h;
        [x / w * w, y / w * w, z / w * w, w]
    };
    let read = Surface::RationalSpline {
        u_knots: u_knots.clone(),
        v_knots: v_knots.clone(),
        homogeneous: homogeneous
            .iter()
            .map(|row| row.iter().map(through_arrays).collect())
            .collect(),
    };
    // each way there and back moves a coordinate by at most two roundings
    let size = homogeneous
        .iter()
        .flatten()
        .flat_map(|&[x, y, z, w]| [x / w, y / w, z / w])
        .fold(0.0, |m: f64, x| m.max(x.abs()));
    let rounding = 16.0 * f64::EPSILON * size;
    let mut bound = definition.bound;
    for net in [net, &read] {
        match offset_bound(definition, net) {
            Ok(proved) if proved <= definition.bound + rounding => bound = bound.max(proved),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(bound)
}

/// [`adopt`] for faces built with "Certify geometry" off: a procedural blend is given its
/// definition with its stated bound, marked and never refused for want of a proof
/// (`adopt_unchecked_definitions`); any other definition as [`adopt`] gives it.
///
/// # Errors
///
/// As [`adopt`].
pub fn adopt_unchecked(
    k: &Kernel,
    b: &mut Brep,
    faces: &[(usize, &BlendDefinition)],
) -> Result<()> {
    let ids = b.face_list().to_vec();
    for (i, d) in faces {
        let f = *ids.get(*i).ok_or(Error::Argument)?;
        let definition = [(f, solidcore_convert::blend::blend(d))];
        adopt_unchecked_definitions(k, b, &solidcore::topology::loopuse::notify_ref, &definition)
            .map_err(status)?;
    }
    Ok(())
}

/// What proving one blend face built with "Certify geometry" off gave
/// ([`crate::body::Body::prove_unchecked`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceProof {
    /// Proved within its stated bound.
    Proved,
    /// Proved within a looser bound, which the face now carries.
    Rebounded,
    /// Not proved: it keeps its stated bound and stays unchecked.
    NotProved,
}

impl crate::session::Answer for Vec<(usize, FaceProof)> {}

/// Whether face `f` of `b` is a blend, or an offset sheet, built with "Certify geometry" off;
/// or a weld bead's face in a shaped end's zone, whose bound is stated, never proved
/// ([`is_unproved_bead`]).
pub(crate) fn is_unchecked(b: &Brep, f: solidcore::topology::FaceId) -> solidcore::Result<bool> {
    Ok(b.face(f)?.surface.as_ref().is_some_and(|s| {
        matches!(
            s.kind(),
            solidcore::surface::surface::SurfaceKind::ProceduralBlend(pb) if pb.is_uncertified()
        ) || s
            .offset_definition()
            .is_some_and(solidcore::surface::offset_definition::OffsetDefinition::is_uncertified)
            || is_unproved_bead(s)
    }))
}

/// Whether `s` is a weld bead's face in a shaped end's zone: its net sampled, its bound stated
/// ([`solidcore::blend::foot_blend::FootBlendDefinition::is_uncertified`]).
fn is_unproved_bead(s: &solidcore::surface::surface::Surface) -> bool {
    s.procedural_blend()
        .and_then(|b| b.foot_blend())
        .is_some_and(solidcore::blend::foot_blend::FootBlendDefinition::is_uncertified)
}

impl crate::body::Body {
    /// The body's faces (indices in its face order, which a record's import keeps) that are
    /// blends or offset sheets built with "Certify geometry" off, and weld beads' faces in
    /// shaped ends' zones: their bounds sampled, not proved.
    ///
    /// # Errors
    ///
    /// Those of reading the body.
    pub fn unchecked_faces(&self) -> Result<Vec<usize>> {
        crate::session::read_body("unchecked_faces", self, |_, b| {
            let mut out = Vec::new();
            for (i, &f) in b.face_list().iter().enumerate() {
                if is_unchecked(b, f)? {
                    out.push(i);
                }
            }
            Ok(out)
        })
    }

    /// Proves the body's blends built with "Certify geometry" off, `faces` of them (indices in
    /// the body's face order) or every one, certified whatever the calling thread's setting:
    /// each within its stated bound, or failing that within a looser bound it then carries; a
    /// face neither proves keeps its bound and its mark. A weld bead's face in a shaped end's
    /// zone has no proof: it is [`FaceProof::NotProved`]. The geometry is not changed, and
    /// nothing is refused (docs/definitions-and-certificates.md §4.7). Gives each face looked at,
    /// in order, with what its proof gave.
    ///
    /// # Errors
    ///
    /// A cancel; those of reading and editing the body.
    pub fn prove_unchecked(&self, faces: Option<&[usize]>) -> Result<Vec<(usize, FaceProof)>> {
        crate::session::with_body("prove_unchecked", self, |k, b| {
            let mut out = Vec::new();
            for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
                if faces.is_some_and(|asked| !asked.contains(&i)) || !is_unchecked(b, f)? {
                    continue;
                }
                let Some(surface) = b.face_mut(f)?.surface.as_mut() else {
                    continue;
                };
                // a bead's shaped end: no proof of its net is made
                if is_unproved_bead(surface) {
                    out.push((i, FaceProof::NotProved));
                    continue;
                }
                // an offset sheet built with the setting off is proved against its definition
                let sheet = surface.prove_offset_in_place(k)?;
                let proof = if let Some(proof) = sheet {
                    proof
                } else {
                    let solidcore::surface::surface::SurfaceKind::ProceduralBlend(pb) =
                        surface.kind_mut()
                    else {
                        continue;
                    };
                    pb.prove_in_place(k)?
                };
                let proof = match proof {
                    solidcore::surface::procedural_blend::Proof::Proved(_) => FaceProof::Proved,
                    solidcore::surface::procedural_blend::Proof::Rebounded(_) => {
                        FaceProof::Rebounded
                    }
                    solidcore::surface::procedural_blend::Proof::NotProved => FaceProof::NotProved,
                };
                out.push((i, proof));
            }
            Ok(out)
        })
    }
}

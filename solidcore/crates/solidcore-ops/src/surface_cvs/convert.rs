//! Faces of a body converted to their exact NURBS forms: a plane, cylinder, cone, sphere, torus,
//! ball patch or revolution face put on the B-spline surface it is, so that its control net reads
//! and the net tools take it. The body keeps its faces, edges, vertices and loops in their order,
//! each converted face its box and its pcurves.
//!
//! The kernel holds every analytic surface as its exact NURBS form (SMLib's analytic surfaces are
//! B-spline surfaces; `solidcore::eval::form` builds them on the frame's quarter grid), and a
//! record face on one carries that form as its `nurbs`, its box and pcurves in the form's own
//! parameters (`cad_values::brep::Face::nurbs`), proved on the label when the kernel reads it
//! (`solidcore::surface::face_surface`). Converting such a face is dropping its label: its
//! surface becomes its form, and every point of it and of its edges stays where it was, a closed
//! surface's seam and a sphere's poles included (they are the form's own: the seam's two uses lie
//! on its first and last parameter lines, a pole is a row of one point). A plane's parameters are
//! its own affine ones, and its form is the kernel's bilinear B-spline on the face's box
//! ([`solidcore::eval::form::plane`]), on the same parameters, over the box its trims reach
//! ([`reach`]: its own box, and every pcurve that runs a hair past it), so a face whose trims
//! stay in its box is its whole net, untrimmed, as the net edits take it. Every face the kernel writes on a cylinder, cone, sphere or
//! torus carries its form; a label without one (a record written elsewhere, its pcurves in the
//! analytic surface's own angles) is refused, never re-parameterised here.
//!
//! A face already on a B-spline surface is left as it is. A blend or sweep face is its
//! definition, and its net only that definition's certified stand-in: it is refused.

use solidcore_record::brep::{Brep, Curve2, Face, Loop, Surface};

use super::surface_kind;
use crate::body::Body;
use crate::Error;

/// What [`convert_faces`] did to one face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceConverted {
    /// The face, by its index in the record.
    pub face: usize,
    /// What its surface was (`plane`, `cylinder`, ..., `spline`, `rational_spline`).
    pub was: &'static str,
    /// What its surface is now: `spline` or `rational_spline`; `was` itself for a face that was
    /// a B-spline already and is left as it is.
    pub now: &'static str,
}

impl FaceConverted {
    /// Whether the face was on a B-spline surface already, and is unchanged.
    pub fn already(&self) -> bool {
        self.was == self.now
    }
}

/// Why [`convert_faces`] made nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum ConvertRefusal {
    /// No face was asked for.
    NoFaces,
    /// A face is past the record's list of `faces`.
    NoFace {
        /// The face asked for.
        face: usize,
        /// How many faces the record has.
        faces: usize,
    },
    /// A face is a blend or a sweep by its definition: its net is a certified stand-in for that
    /// definition, not its exact surface.
    Definition {
        /// The face.
        face: usize,
        /// Its kind (`blend`, `sweep`).
        kind: &'static str,
    },
    /// A face on an analytic surface whose record carries no exact NURBS form (a label written
    /// without one, or a kind with none).
    NoForm {
        /// The face.
        face: usize,
        /// Its kind.
        kind: &'static str,
    },
    /// The kernel's failure, or a cancellation.
    Failed(Error),
}

impl From<Error> for ConvertRefusal {
    fn from(e: Error) -> Self {
        Self::Failed(e)
    }
}

/// How a face's surface is converted.
enum Plan {
    /// Already a B-spline surface.
    Already,
    /// Its NURBS form, as the record holds it.
    Form(Surface),
    /// A plane: the kernel's form on the face's box.
    Plane,
}

/// The box face `f`'s trims reach in its surface's parameters: its own box grown to hold every
/// control point of its pcurves (a B-spline lies in the hull of its control points, a rational
/// one with positive weights too), so every point of its edges' pcurves is in it. A face whose
/// pcurves stay in its box reaches its box. `None` for a pcurve weight not positive or a point
/// not finite.
fn reach(f: &Face) -> Option<[[f64; 2]; 2]> {
    let [mut u, mut v] = f.domain;
    let mut hold = |p: [f64; 2]| {
        if !(p[0].is_finite() && p[1].is_finite()) {
            return None;
        }
        u = [u[0].min(p[0]), u[1].max(p[0])];
        v = [v[0].min(p[1]), v[1].max(p[1])];
        Some(())
    };
    for l in &f.loops {
        let Loop::Edges { edges } = l else { continue };
        for used in edges {
            match &used.pcurve {
                Curve2::Spline { points, .. } => {
                    for &p in points {
                        hold(p)?;
                    }
                }
                Curve2::RationalSpline { homogeneous, .. } => {
                    for &[x, y, w] in homogeneous {
                        if !(w.is_finite() && w > 0.0) {
                            return None;
                        }
                        hold([x / w, y / w])?;
                    }
                }
            }
        }
    }
    Some([u, v])
}

/// How face `face` of `body` is converted, or why it is not.
fn plan(body: &Brep, face: usize) -> Result<Plan, ConvertRefusal> {
    let f = body.faces.get(face).ok_or(ConvertRefusal::NoFace {
        face,
        faces: body.faces.len(),
    })?;
    match (&f.surface, &f.nurbs) {
        (Surface::Spline { .. } | Surface::RationalSpline { .. }, None) => Ok(Plan::Already),
        (s @ (Surface::Blend { .. } | Surface::Sweep { .. }), _) => {
            Err(ConvertRefusal::Definition {
                face,
                kind: surface_kind(s),
            })
        }
        (_, Some(n @ (Surface::Spline { .. } | Surface::RationalSpline { .. }))) => {
            Ok(Plan::Form(n.clone()))
        }
        (Surface::Plane { .. } | Surface::PlaneThrough { .. }, None) => Ok(Plan::Plane),
        (s, _) => Err(ConvertRefusal::NoForm {
            face,
            kind: surface_kind(s),
        }),
    }
}

/// The body record `body` with each of `faces` (indices into its faces; a repeat is one) on its
/// exact NURBS form (module docs), with what was done to each, in the order asked. The record's
/// faces, edges, vertices and loops keep their indices; the converted faces their boxes and
/// pcurves; every face not asked for its surface. A face already on a B-spline surface is left
/// as it is and reported so ([`FaceConverted::already`]).
///
/// The result is read by the kernel once before it is given, so a record the kernel would not
/// take is never returned.
///
/// # Errors
/// [`ConvertRefusal`]: no faces, a face past the list, a blend or sweep face, a face whose
/// record carries no exact NURBS form, and the kernel's failure to read the result.
pub fn convert_faces(
    body: &Brep,
    faces: &[usize],
) -> Result<(Brep, Vec<FaceConverted>), ConvertRefusal> {
    convert_faces_unchecked(body, faces, &[])
}

/// [`convert_faces`] of a record whose blend faces `unchecked` (record face indices, sorted) were
/// built with "Certify geometry" off: the result is read as [`Body::from_record_unchecked`] reads
/// it, those faces taken with their stated bounds, never refused for want of a proof. A blend
/// face itself is never converted (its definition), so the list is the input's.
///
/// # Errors
/// As [`convert_faces`]; [`Error::Record`] for `unchecked` not sorted.
pub fn convert_faces_unchecked(
    body: &Brep,
    faces: &[usize],
    unchecked: &[usize],
) -> Result<(Brep, Vec<FaceConverted>), ConvertRefusal> {
    if faces.is_empty() {
        return Err(ConvertRefusal::NoFaces);
    }
    let mut asked: Vec<usize> = Vec::new();
    for &f in faces {
        if !asked.contains(&f) {
            asked.push(f);
        }
    }
    let mut plans = Vec::new();
    for &f in &asked {
        plans.push(plan(body, f)?);
    }
    let mut out = body.clone();
    let mut report = Vec::new();
    for (&f, p) in asked.iter().zip(plans) {
        let face = out.faces.get_mut(f).ok_or(ConvertRefusal::NoFace {
            face: f,
            faces: body.faces.len(),
        })?;
        let was = surface_kind(&face.surface);
        match p {
            Plan::Already => {}
            Plan::Form(form) => {
                face.surface = form;
                face.nurbs = None;
            }
            Plan::Plane => {
                let plane = solidcore_convert::surface(&face.surface)
                    .map_err(|e| Error::Record(e.to_string()))?;
                let form = reach(face)
                    .and_then(|r| solidcore::eval::form::plane(&plane, r))
                    .ok_or(ConvertRefusal::NoForm { face: f, kind: was })?;
                face.surface = solidcore_convert::record_surface(form)
                    .map_err(|e| Error::Record(e.to_string()))?;
                face.nurbs = None;
            }
        }
        report.push(FaceConverted {
            face: f,
            was,
            now: surface_kind(&face.surface),
        });
    }
    // the kernel takes the result as it takes the body
    Body::from_record_unchecked(&out, true, unchecked)?;
    Ok((out, report))
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;

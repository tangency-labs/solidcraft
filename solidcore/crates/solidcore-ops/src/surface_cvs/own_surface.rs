//! Faces cut along parameter lines of their spline surface, each put on a surface of its own.
//!
//! A cut leaves a face the whole surface and a smaller loop, which the net edits refuse as
//! trimmed. Where the loop runs along parameter lines, the kernel cuts the net itself
//! ([`solidcore::eval::own_surface`]: the same surface at every parameter) and the face is then
//! the whole of its surface. Only the face's own surface, box and pcurves change: every edge with
//! its curve, every vertex, the other faces and the topology are the record's. Ops picks the faces
//! and puts the kernel's answer in the record.

use solidcore::eval::own_surface::{
    exchanged, exchanged_pcurve, own_surface, parameter_line as line_of, past_line, the_same_loops,
    Held, LoopUse, NoLine,
};
use solidcore::eval::Curve2 as KernelCurve2;
use solidcore_convert::{curve2, record_curve2, record_surface, surface};
use solidcore_record::brep::{Brep, Face, Loop};

use super::{solid_verdict, stays_solid, untrimmed_face, Direction, Surface};
use crate::body::Body;
use crate::sweep::Curve;
use crate::trim::LineOnFace;
use crate::{Error, Result};

/// What [`own_surfaces`] did, by face of the record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnSurfaces {
    /// The faces put on a surface of their own.
    pub made: Vec<usize>,
    /// The trimmed spline faces left on their whole surface: a side does not follow a parameter
    /// line, or the face has a hole.
    pub left: Vec<usize>,
}

/// The kernel's words for a surface it cannot read or cut.
#[allow(clippy::needless_pass_by_value)] // as `map_err` hands it over
fn unmade(e: solidcore::eval::pcurve::Error) -> Error {
    Error::Record(e.to_string())
}

/// A use of a loop: its pcurve, direction and its edge's tolerance.
type Use = (KernelCurve2, bool, f64);

/// The loops of `face` for the kernel, by their uses; `None` for a face with a loop that is no run
/// of edges.
///
/// # Errors
/// [`Error::Argument`] for a use of an edge the record has not.
fn loops_of(body: &Brep, face: &Face) -> Result<Option<Vec<Vec<Use>>>> {
    let mut loops = Vec::new();
    for l in &face.loops {
        let Loop::Edges { edges } = l else {
            return Ok(None);
        };
        let uses = edges
            .iter()
            .map(|used| {
                let edge = usize::try_from(used.edge)
                    .ok()
                    .and_then(|e| body.edges.get(e))
                    .ok_or(Error::Argument)?;
                Ok((curve2(&used.pcurve), used.forward, edge.tolerance))
            })
            .collect::<Result<Vec<_>>>()?;
        loops.push(uses);
    }
    Ok(Some(loops))
}

fn loop_uses(uses: &[Use]) -> Vec<LoopUse<'_>> {
    uses.iter()
        .map(|(pcurve, forward, tolerance)| LoopUse {
            pcurve,
            forward: *forward,
            tolerance: *tolerance,
        })
        .collect()
}

fn all_uses(loops: &[Vec<Use>]) -> Vec<Vec<LoopUse<'_>>> {
    loops.iter().map(|l| loop_uses(l)).collect()
}

/// Whether `face` lies on a spline surface it is not the whole of.
fn trimmed_spline(face: &Face) -> bool {
    face.nurbs.is_none()
        && matches!(
            face.surface,
            Surface::Spline { .. } | Surface::RationalSpline { .. }
        )
        && untrimmed_face(face).is_err()
}

/// `body` with every trimmed spline face that `before` does not have, and whose loop runs once
/// round a box of its surface's parameters, on the surface over that box: the same points at the
/// same parameters, a net of the face's own. Faces, edges, vertices and loops keep their places,
/// and every edge its curve. A face `before` has, on the same surface with the same loops, was not
/// cut since and is left as it is, as is any face on another surface. Every other trimmed spline
/// face is in the answer, made or left.
///
/// # Errors
/// [`Error::Record`] for a record the kernel refuses or a net it cannot cut; [`Error::Argument`]
/// for a record whose loops name no edge of it.
pub fn own_surfaces(body: &Brep, before: &[&Brep]) -> Result<(Brep, OwnSurfaces)> {
    let mut out = body.clone();
    let mut done = OwnSurfaces::default();
    for (n, (face, slot)) in body.faces.iter().zip(&mut out.faces).enumerate() {
        if !trimmed_spline(face) {
            continue;
        }
        let on = surface(&face.surface).map_err(|_| Error::Argument)?;
        let loops = loops_of(body, face)?;
        if had(before, face, &on, loops.as_deref())? {
            continue;
        }
        let own = match loops.as_deref() {
            Some([uses]) => own_surface(&on, &loop_uses(uses)).map_err(unmade)?,
            // a hole, or no loop of edges: no box of the surface
            _ => None,
        };
        let Some(own) = own else {
            done.left.push(n);
            continue;
        };
        slot.surface = record_surface(own.surface).map_err(|_| Error::Argument)?;
        slot.domain = own.domain;
        if let [Loop::Edges { edges }] = slot.loops.as_mut_slice() {
            for (used, pcurve) in edges.iter_mut().zip(own.pcurves) {
                used.pcurve = record_curve2(pcurve);
            }
        }
        done.made.push(n);
    }
    if !done.made.is_empty() {
        let was_solid = solid_verdict(&Body::from_record(body, true)?.0)?;
        stays_solid(was_solid, &Body::from_record(&out, true)?.0)?;
    }
    Ok((out, done))
}

/// Whether a body of `before` has `face`, whose loops for the kernel are `loops`: a face on the same
/// surface with the same loops ([`the_same_loops`]; the record's own where one is no run of edges).
/// A sheet's face that its body uses backward comes back from any operation turned over, its
/// surface's u and v exchanged ([`crate::Body::turn_over_listed`]): that face is the same one too.
fn had(
    before: &[&Brep],
    face: &Face,
    on: &solidcore::eval::Surface,
    loops: Option<&[Vec<Use>]>,
) -> Result<bool> {
    let turned = exchanged(on).and_then(|s| record_surface(s).ok());
    for body in before {
        for old in &body.faces {
            let as_it_was = old.surface == face.surface;
            if !as_it_was && turned.as_ref() != Some(&old.surface) {
                continue;
            }
            let same = match (loops, loops_of(body, old)?) {
                (Some(now), Some(mut then)) => {
                    if !as_it_was {
                        for (pcurve, ..) in then.iter_mut().flatten() {
                            *pcurve = exchanged_pcurve(pcurve);
                        }
                    }
                    the_same_loops(on, &all_uses(now), &all_uses(&then)).map_err(unmade)?
                }
                (None, None) => as_it_was && old.loops == face.loops,
                _ => false,
            };
            if same {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Why [`parameter_line`] has no line for a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineRefusal {
    /// The face is not on a B-spline surface of its own.
    NotSpline,
    /// The value is not strictly between the face's ends that way, which these are.
    Outside([f64; 2]),
}

/// The parameter `along` a knot vector, as the one its line holds.
///
/// # Errors
/// [`Error::Argument`] for both at once.
fn held(along: Direction) -> Result<Held> {
    match along {
        Direction::U => Ok(Held::U),
        Direction::V => Ok(Held::V),
        Direction::UV => Err(Error::Argument),
    }
}

/// The uses of every loop of `face`, which reach as far as the face does: its holes lie inside its
/// outer loop. None for a face with a loop that is no run of edges.
///
/// # Errors
/// Those of [`loops_of`].
fn uses_of(body: &Brep, face: &Face) -> Result<Vec<Use>> {
    let loops = loops_of(body, face)?.unwrap_or_default();
    Ok(loops.into_iter().flatten().collect())
}

/// The line on face `face` of `body` where its parameter `along` is `value`: a row of the
/// surface's own net ([`solidcore::eval::own_surface::parameter_line`]), as far as the face
/// reaches, for [`crate::trim::split_face_along_line`] to split the face along.
///
/// # Errors
/// [`Error::Argument`] for a face the body has not, loops that name no edge of it or both ways at
/// once; [`Error::Record`] for a net the kernel cannot read or cut.
pub fn parameter_line(
    body: &Brep,
    face: usize,
    along: Direction,
    value: f64,
) -> Result<std::result::Result<LineOnFace, LineRefusal>> {
    let face = body.faces.get(face).ok_or(Error::Argument)?;
    if face.nurbs.is_some() {
        return Ok(Err(LineRefusal::NotSpline));
    }
    let on = surface(&face.surface).map_err(|_| Error::Argument)?;
    // The split keeps what of the line lies in the face.
    let uses = uses_of(body, face)?;
    Ok(
        match line_of(&on, &loop_uses(&uses), held(along)?, value).map_err(unmade)? {
            Ok(line) => Ok(LineOnFace {
                curve: Curve::Nurbs {
                    degree: line.degree,
                    points: line.points,
                    knots: line.knots,
                },
                uv: line.uv,
            }),
            Err(NoLine::NotSpline) => Err(LineRefusal::NotSpline),
            Err(NoLine::Outside(ends)) => Err(LineRefusal::Outside(ends)),
        },
    )
}

/// Which of the faces `pieces` of `split`, the pieces of face `face` of `whole` split along
/// [`parameter_line`], lie past the line (the larger parameter), by place. The parameter is the one
/// `whole`'s surface has: a sheet's face used backward comes back turned over, its pieces' surface
/// with u and v exchanged, and is read so. `None` where a piece's loops do not tell, or its surface
/// is the face's neither way.
///
/// # Errors
/// [`Error::Argument`] for a face the bodies have not, loops that name no edge of them or both ways
/// at once.
pub fn past_parameter_line(
    whole: &Brep,
    face: usize,
    split: &Brep,
    pieces: &[usize],
    along: Direction,
    value: f64,
) -> Result<Vec<Option<bool>>> {
    let held = held(along)?;
    let was = &whole.faces.get(face).ok_or(Error::Argument)?.surface;
    let turned =
        exchanged(&surface(was).map_err(|_| Error::Argument)?).and_then(|s| record_surface(s).ok());
    pieces
        .iter()
        .map(|&f| {
            let piece = split.faces.get(f).ok_or(Error::Argument)?;
            let held = if piece.surface == *was {
                held
            } else if turned.as_ref() == Some(&piece.surface) {
                match held {
                    Held::U => Held::V,
                    Held::V => Held::U,
                }
            } else {
                return Ok(None);
            };
            let uses = uses_of(split, piece)?;
            Ok(past_line(&loop_uses(&uses), held, value))
        })
        .collect()
}

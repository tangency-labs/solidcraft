//! Faces cut along parameter lines of their spline surface, each put on a surface of its own.
//!
//! A cut leaves a face the whole surface and a smaller loop, which the net edits refuse as
//! trimmed. Where the loop runs along parameter lines, the kernel cuts the net itself
//! ([`solidcore::eval::own_surface`]: the same surface at every parameter) and the face is then
//! the whole of its surface. Only the face's own surface, box and pcurves change: every edge with
//! its curve, every vertex, the other faces and the topology are the record's. Ops picks the faces,
//! has the kernel prove every pcurve on its edge ([`GapFace`]) and puts the answer in the
//! record. Which faces a cut made is the caller's to say, from its history: two faces with the same
//! numbers may be two faces all the same, and one moved and moved back may have others.

use std::collections::BTreeSet;

use solidcore::eval::own_surface::{
    own_surface, parameter_line as line_of, past_line, Held, LoopUse, NoLine, ParameterLine,
};
use solidcore::eval::Curve2 as KernelCurve2;
use solidcore_convert::{curve2, record_curve2, record_surface, surface};
use solidcore_record::brep::{Brep, Face, Loop};

use super::{clamped, solid_verdict, stays_solid, untrimmed_face, Direction, Surface};
use crate::body::{backward_sheet_faces, Body};
use crate::curve_gap::{stated_gap_floor, GapFace};
use crate::sweep::Curve;
use crate::trim::LineOnFace;
use crate::{Error, Result};

/// What [`own_surfaces`] did, by face of the record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnSurfaces {
    /// The faces put on a surface of their own.
    pub made: Vec<usize>,
    /// The trimmed spline faces left on their whole surface: the face has a hole, an edge that is
    /// not proved to follow a parameter line within its tolerance, or a whole direction of a
    /// surface on periodic (or other unclamped) knots, which no net edit takes.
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

/// Whether `face` lies on a spline surface it is not the whole of.
fn trimmed_spline(face: &Face) -> bool {
    face.nurbs.is_none()
        && matches!(
            face.surface,
            Surface::Spline { .. } | Surface::RationalSpline { .. }
        )
        && untrimmed_face(face).is_err()
}

/// Whether `surface` is a spline whose knots are clamped both ways, as every net edit asks
/// ([`super::FaceNet::edit_refusal`]; periodic knots are not clamped).
fn clamped_both_ways(surface: &Surface) -> bool {
    let (u, v, rows, cols) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            u_knots,
            v_knots,
            points.len(),
            points.first().map_or(0, Vec::len),
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (
            u_knots,
            v_knots,
            homogeneous.len(),
            homogeneous.first().map_or(0, Vec::len),
        ),
        _ => return false,
    };
    [(u, rows), (v, cols)].into_iter().all(|(knots, count)| {
        let degree = knots.len().checked_sub(count + 1);
        degree.is_some_and(|degree| clamped(knots, degree))
    })
}

/// `body` with each of its faces `cut` that is a trimmed spline face, and whose loop runs once
/// round a box of its surface's parameters, on the surface over that box: the same points at the
/// same parameters, a net of the face's own. Faces, edges, vertices and loops keep their places,
/// and every edge its curve and tolerance: a face with a pcurve that would lie off its edge on the
/// new surface keeps its trim, and so does one whose net would still have periodic knots (a closed
/// surface cut across only). A face of `cut` on any other surface, or the whole of its own, is
/// left as it is; every other one is in the answer, made or left. No other face changes.
///
/// # Errors
/// [`Error::Argument`] for a face the record has not, or a record whose loops name no edge of it;
/// [`Error::Record`] for a record the kernel refuses or a net it cannot cut; [`Error::Cancelled`]
/// while the call's token is cancelled ([`crate::cancel`]).
pub fn own_surfaces(body: &Brep, cut: &[usize]) -> Result<(Brep, OwnSurfaces)> {
    let mut out = body.clone();
    let mut done = OwnSurfaces::default();
    for n in cut.iter().copied().collect::<BTreeSet<_>>() {
        not_cancelled()?;
        let face = body.faces.get(n).ok_or(Error::Argument)?;
        if !trimmed_spline(face) {
            continue;
        }
        let Some(own) = on_its_own(body, face)? else {
            done.left.push(n);
            continue;
        };
        if let Some(slot) = out.faces.get_mut(n) {
            *slot = own;
        }
        done.made.push(n);
    }
    if !done.made.is_empty() {
        let was_solid = solid_verdict(&Body::from_record(body, true)?.0)?;
        stays_solid(was_solid, &Body::from_record(&out, true)?.0)?;
    }
    not_cancelled()?;
    Ok((out, done))
}

/// Asks for a cancel where the kernel's part in a call may be too short to.
///
/// # Errors
/// [`Error::Cancelled`] while the call's token is cancelled.
fn not_cancelled() -> Result<()> {
    if crate::cancel::is_cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

/// `face` of `body` on the surface over its own box; `None` where its loop is no such box (it has a
/// hole, or no loop of edges), its net would not be clamped both ways, or a pcurve is not proved on
/// its edge.
///
/// # Errors
/// Those of [`own_surfaces`].
fn on_its_own(body: &Brep, face: &Face) -> Result<Option<Face>> {
    let loops = loops_of(body, face)?;
    let Some([uses]) = loops.as_deref() else {
        return Ok(None);
    };
    let on = surface(&face.surface).map_err(|_| Error::Argument)?;
    let Some(own) = own_surface(&on, &loop_uses(uses)).map_err(unmade)? else {
        return Ok(None);
    };
    let mut made = face.clone();
    made.surface = record_surface(own.surface).map_err(|_| Error::Argument)?;
    made.domain = own.domain;
    // The kernel keeps the knots of a direction the face has the whole of.
    if !clamped_both_ways(&made.surface) {
        return Ok(None);
    }
    // The kernel bounds how far the move takes a pcurve's image, and not how far that was from its
    // edge: the two add up, and the edge's tolerance holds their sum or the face stays a trim. A
    // pcurve that did not move is proved too: the cut net's points are rounded, so its image is not
    // the old one to the last digit. Asked only of the faces cut, once for each of their edges.
    let mut on_new = None;
    if let [Loop::Edges { edges }] = made.loops.as_mut_slice() {
        for (used, pcurve) in edges.iter_mut().zip(own.pcurves) {
            let pcurve = record_curve2(pcurve);
            let edge = usize::try_from(used.edge)
                .ok()
                .and_then(|e| body.edges.get(e))
                .ok_or(Error::Argument)?;
            if on_new.is_none() {
                on_new = GapFace::new(&made.surface, made.domain)?;
            }
            let Some(on_new) = &on_new else {
                return Ok(None);
            };
            let gap = on_new.same_parameter_gap(
                edge.parameters(),
                edge.interval,
                &pcurve,
                stated_gap_floor(edge.tolerance),
                [edge.tolerance; 2],
            )?;
            let on_its_edge = gap.is_some_and(|gap| gap <= edge.tolerance);
            if !on_its_edge {
                return Ok(None);
            }
            used.pcurve = pcurve.into();
        }
    }
    Ok(Some(made))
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
/// reaches, for [`crate::trim::split_face_along_line`] to split the face along. A sheet's face that
/// `body` uses backward is held turned over by the body made from it, u and v exchanged
/// ([`backward_sheet_faces`]), and the line's `uv` is given on that surface.
///
/// # Errors
/// [`Error::Argument`] for a face the body has not, loops that name no edge of it or both ways at
/// once; [`Error::Record`] for a net the kernel cannot read or cut; [`Error::Cancelled`] when the
/// call's token is cancelled, also while the line is made.
pub fn parameter_line(
    body: &Brep,
    face: usize,
    along: Direction,
    value: f64,
) -> Result<std::result::Result<LineOnFace, LineRefusal>> {
    line_made_by(line_of, body, face, along, value)
}

/// What the kernel's [`line_of`] gives.
type LineMade =
    std::result::Result<std::result::Result<ParameterLine, NoLine>, solidcore::eval::pcurve::Error>;

/// [`parameter_line`], the kernel's line made by `make`, which is [`line_of`]. A test hands over one
/// that is cancelled on the way.
fn line_made_by(
    make: impl FnOnce(&solidcore::eval::Surface, &[LoopUse<'_>], Held, f64) -> LineMade,
    body: &Brep,
    face: usize,
    along: Direction,
    value: f64,
) -> Result<std::result::Result<LineOnFace, LineRefusal>> {
    not_cancelled()?;
    let turned = u32::try_from(face).is_ok_and(|f| backward_sheet_faces(body).contains(&f));
    let face = body.faces.get(face).ok_or(Error::Argument)?;
    if face.nurbs.is_some() {
        return Ok(Err(LineRefusal::NotSpline));
    }
    let on = surface(&face.surface).map_err(|_| Error::Argument)?;
    // The split keeps what of the line lies in the face.
    let uses = uses_of(body, face)?;
    let made = make(&on, &loop_uses(&uses), held(along)?, value);
    // the kernel's line runs outside the session, which would ask this after it: no line, and no
    // refusal, of a call that was stopped
    not_cancelled()?;
    Ok(match made.map_err(unmade)? {
        Ok(line) => Ok(LineOnFace {
            curve: Curve::Nurbs {
                degree: line.degree,
                points: line.points,
                knots: line.knots,
            },
            uv: if turned {
                line.uv.map(|[u, v]| [v, u])
            } else {
                line.uv
            },
        }),
        Err(NoLine::NotSpline) => Err(LineRefusal::NotSpline),
        Err(NoLine::Outside(ends)) => Err(LineRefusal::Outside(ends)),
    })
}

/// Which of the faces `pieces` of `split`, the pieces a face was split into along `line`
/// ([`parameter_line`], [`crate::trim::split_face_along_line`]), lie past the line, at the larger
/// values of the parameter it holds, by place: each by the side of its edges on the line
/// ([`past_line`]). `None` where they do not tell.
///
/// # Errors
/// [`Error::Argument`] for a face the body has not, or loops that name no edge of it.
pub fn past_parameter_line(
    split: &Brep,
    pieces: &[usize],
    line: &LineOnFace,
) -> Result<Vec<Option<bool>>> {
    pieces
        .iter()
        .map(|&f| {
            let piece = split.faces.get(f).ok_or(Error::Argument)?;
            Ok(past_line(&loop_uses(&uses_of(split, piece)?), line.uv))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cancel::{within, CancelToken};
    use solidcore::eval::pcurve::Error as KernelError;
    use solidcore_record::brep::Curve;

    /// A call stopped while the kernel makes the line gives neither the line nor the kernel's
    /// refusal or failure, only that it was stopped. The same calls, not stopped, give each.
    #[test]
    fn a_parameter_line_stopped_while_it_is_made_is_a_cancel() {
        let section = |y: f64, z: [f64; 4]| Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: [0.0, 3.0, 6.0, 9.0]
                .into_iter()
                .zip(z)
                .map(|(x, z)| [x, y, z])
                .collect(),
        };
        let (a, b) = (
            section(0.0, [0.0, 2.0, -1.0, 0.0]),
            section(8.0, [1.0, 0.0, 2.0, 1.0]),
        );
        let sheet = crate::surface::ruled(&a, &b, false).unwrap();
        let [low, high] = sheet.faces[0].domain[0];
        let (inside, end) = (low + 0.25 * (high - low), high);
        let line = |stop: Option<&CancelToken>, value: f64, fails: bool| {
            line_made_by(
                |surface, uses, held, value| {
                    let made = line_of(surface, uses, held, value);
                    if let Some(token) = stop {
                        token.cancel();
                    }
                    if fails {
                        Err(KernelError::Failed("no line".into()))
                    } else {
                        made
                    }
                },
                &sheet,
                0,
                Direction::U,
                value,
            )
        };
        assert!(matches!(line(None, inside, false), Ok(Ok(_))));
        assert!(matches!(
            line(None, end, false),
            Ok(Err(LineRefusal::Outside(_)))
        ));
        assert!(matches!(line(None, inside, true), Err(Error::Record(_))));
        for (value, fails) in [(inside, false), (end, false), (inside, true)] {
            let token = CancelToken::new();
            let stopped = within(&token, || line(Some(&token), value, fails));
            assert!(
                matches!(stopped, Err(Error::Cancelled)),
                "{value} {fails}: {stopped:?}"
            );
        }
    }
}

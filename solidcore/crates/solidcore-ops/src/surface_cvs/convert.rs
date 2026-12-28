//! Faces of a body converted to their exact NURBS forms: a plane, cylinder, cone, sphere, torus,
//! ball patch or revolution face put on the B-spline surface it is, so that its control net reads
//! and the net tools take it. The body keeps its faces, edges, vertices and loops in their order,
//! each converted face its box and its pcurves (but a planar face put on its edges' own net).
//!
//! The kernel holds every analytic surface as its exact NURBS form (SMLib's analytic surfaces are
//! B-spline surfaces; `solidcore::eval::form` builds them on the frame's quarter grid), and a
//! record face on one carries that form as its `nurbs`, its box and pcurves in the form's own
//! parameters (`cad_values::brep::Face::nurbs`), proved on the label when the kernel reads it
//! (`solidcore::surface::face_surface`). Converting such a face is dropping its label: its
//! surface becomes its form, and every point of it and of its edges stays where it was, a closed
//! surface's seam and a sphere's poles included (they are the form's own: the seam's two uses lie
//! on its first and last parameter lines, a pole is a row of one point).
//!
//! A plane has many exact nets, and Edit Face already moves one of them: the Coons spline of the
//! face's edges, for a planar face with no hole and three or four edges ([`super::face_sheet`]).
//! Such a face is put on that net ([`on_edit_net`]), made by the same code, so the control points a
//! client reads before a conversion (`face_edit_net`) are the ones the converted face has, at the
//! same indices, and an edit kept on them stays on them. Its parameters are then that net's: the
//! face is its whole box, each edge a side of it. The net is made of the edges, which lie on the
//! plane only within a tolerance, so its points are put square on the plane
//! ([`solidcore::eval::form::on_plane`]): the face stays on the surface it had. Each edge is then
//! proved against that surface, the one the face gets, within the edge's
//! tolerance. The net must also pass the kernel's check of a body, as a face of its own over its
//! whole box ([`net_passes`]): two edges that run on smoothly at a corner (the arc and a side of a
//! plate with a round end) make a net whose two directions are parallel there, which the check
//! refuses, and with it every later operation on the body. Every other plane keeps its own affine
//! parameters: a hole, five edges, a circle or an outline whose Coons patch folds has no such net,
//! an edge not proved to run along its side at the side's even pace (an arc cut from
//! a longer one) would leave the face trimmed on it, and a net the check refuses is no net to keep. The plane's form is the kernel's bilinear B-spline on the face's box
//! ([`solidcore::eval::form::plane`]), on the same parameters, over the box its trims reach
//! ([`reach`]: its own box, and every pcurve that runs a hair past it), the face trimmed on it.
//!
//! Every face the kernel writes on a cylinder, cone, sphere or torus carries its form; a label
//! without one (a record written elsewhere, its pcurves in the analytic surface's own angles) is
//! refused, never re-parameterised here.
//!
//! The converted body is checked whole before it is given ([`stays_valid`]): one that fails a test
//! the body passed is refused, so a conversion never gives a body the next operation refuses.
//!
//! A face already on a B-spline surface is left as it is. A blend or sweep face is its
//! definition, and its net only that definition's certified stand-in: it is refused. A face that
//! keeps its offset ([`Face::keeps_offset`]) is a blend in the record but counts as its net
//! everywhere ([`Face::modelled`]): it is put on that net, a plain spline face, and gives up the
//! definition, as a face the net edits move does ([`super::on_offset_nets`]).

use solidcore_record::brep::{Brep, Curve2, Face, Loop, OrientedEdge, Surface};

use solidcore::curve::from_parameters::zone_tolerance;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::topology::brep::sheet::sheet_on;

use super::{face_sheet_of, kernel_surface, surface_kind, untrimmed_face};
use crate::body::Body;
use crate::check::CheckLevel;
use crate::curve_gap::GapFace;
use crate::error::status;
use crate::session::run;
use crate::Error;

/// What [`convert_faces`] did to one face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceConverted {
    /// The face, by its index in the record.
    pub face: usize,
    /// What its surface was (`plane`, `cylinder`, ..., `spline`, `rational_spline`; `offset` for a
    /// face that kept its offset).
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
    /// definition, not its exact surface. Never one that keeps its offset, which counts as its net.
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
    /// The converted body fails tests of the kernel's check that the body passed
    /// ([`stays_valid`]), so the next operation on it would be refused.
    Check {
        /// Each such test, by the kernel's name for it.
        tests: Vec<String>,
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
    /// Its NURBS form, as the record holds it, or the net of a face that keeps its offset.
    Form(Surface),
    /// A plane: the net the net edits move on the face where it can be on it ([`on_edit_net`]), else
    /// the kernel's form on the face's box.
    Plane,
}

/// The first and last control points of a pcurve: its ends, for a clamped one. `None` for a
/// rational one (a side of a sheet's box has a polynomial pcurve).
fn pcurve_ends(c: &Curve2) -> Option<[[f64; 2]; 2]> {
    match c {
        Curve2::Spline { points, .. } => Some([*points.first()?, *points.last()?]),
        Curve2::RationalSpline { .. } => None,
    }
}

/// The B-spline `net` of a planar face, each of its points put square on the face's own plane
/// ([`solidcore::eval::form::on_plane`]): the net's surface is made of the face's edges, so it is as
/// far off the plane as they are. `None` where the kernel puts it on none.
fn on_own_plane(net: &Surface, plane: &Surface) -> crate::Result<Option<Surface>> {
    let read =
        |s: &Surface| solidcore_convert::surface(s).map_err(|e| Error::Record(e.to_string()));
    solidcore::eval::form::on_plane(&read(net)?, &read(plane)?)
        .map(|s| solidcore_convert::record_surface(s).map_err(|e| Error::Record(e.to_string())))
        .transpose()
}

/// The two surfaces an edge is proved on when a planar face is put on its edges' net
/// ([`side_line`]).
struct NetSurfaces {
    /// The net as the edges make it.
    made: GapFace,
    /// That net put on the face's own plane ([`on_own_plane`]): the surface the face gets.
    put: GapFace,
}

/// The pcurve of edge use `used` of `body` along its side of a net's box: `side` is the use that has
/// this one's place in the net's own sheet. The straight line from corner to corner of that side, or
/// `None` where it is not proved to be the edge:
/// - on the net as made, within the edge's zone, half its tolerance ([`GapFace::corner_line`]): the
///   edge runs along its side at the side's pace;
/// - on the net as put on the plane, within the edge's tolerance: an edge `e` off the plane whose
///   pace is `t` off is `sqrt(e^2 + t^2)` off the face it gets, which can pass that tolerance where
///   neither does.
fn side_line(
    body: &Brep,
    on: &NetSurfaces,
    used: &OrientedEdge,
    side: &OrientedEdge,
) -> crate::Result<Option<Curve2>> {
    let edge = usize::try_from(used.edge)
        .ok()
        .and_then(|e| body.edges.get(e));
    let (Some(e), Some([a, b])) = (edge, pcurve_ends(&side.pcurve)) else {
        return Ok(None);
    };
    // both run round the loop the same way, each along or against its own edge
    let ends = if side.forward == used.forward {
        [a, b]
    } else {
        [b, a]
    };
    let curve = e.nurbs.as_deref().unwrap_or(&e.curve);
    let Some(line) = on.made.corner_line(curve, e.interval, ends, e.tolerance)? else {
        return Ok(None);
    };
    let held = on.put.holds(curve, e.interval, &line, e.tolerance)?;
    Ok(held.then_some(line))
}

/// Whether the kernel's check ([`Body::check`], every test) takes the face `f`, on its whole box, as a
/// sheet of its own at the zone the kernel gives a body of `tolerance` ([`zone_tolerance`]): the check a body with the face on it gets, its tests of the
/// surface among them (no corner whose two directions are parallel, no side nearly a point and not
/// one), decided on the net before the face is put on it.
fn net_passes(f: &Face, tolerance: f64) -> crate::Result<bool> {
    let ((u, v), net) = untrimmed_face(f)?;
    let surface = BSplineSurface::from_gw_nurb(&kernel_surface(u, v, net)?);
    let sheet = run("surface_cvs::convert_faces", |k| {
        Ok(sheet_on(k, surface.into(), zone_tolerance(tolerance))
            .map(|(b, _)| b)
            .map_err(status))
    })??;
    Ok(Body::new(sheet).check(CheckLevel::All)?.is_valid())
}

/// Refuses `after`, the record `before` converted, where the kernel's check ([`Body::check`], every
/// test) finds a test failing there more often than in `before` (each read with its blend faces
/// `unchecked` as built): the check every modelling operation makes of its result, which a
/// conversion must pass as well, since the operation after it is refused for what it finds. A body
/// that fails the check as it comes (an import) may still be converted, as long as the conversion
/// adds nothing to it. `before` is checked only where `after` fails.
fn stays_valid(before: &Brep, after: &Body, unchecked: &[usize]) -> Result<(), ConvertRefusal> {
    if after.check(CheckLevel::All)?.is_valid() {
        return Ok(());
    }
    let (was, _) = Body::from_record_unchecked(before, true, unchecked)?;
    let tests = after.fails_beyond(&was, CheckLevel::All)?;
    if tests.is_empty() {
        return Ok(());
    }
    Err(ConvertRefusal::Check { tests })
}

/// Planar face `face` of `body` on the net of `sheet`, its one-face sheet as the net edits make it
/// ([`super::face_sheet`]): the sheet's surface, put on the face's own plane ([`on_own_plane`]), and
/// its box, and each edge along the side of that box its place in the loop has, from corner to corner
/// ([`side_line`]). The sheet lists its edges in the face's order and its surface faces the way the
/// plane does (the kernel's `face_spline_sheet`), so the loop and the shells' uses of the face stay
/// as they are. `None` where the net does not pass the kernel's check ([`net_passes`]), and where an
/// edge is not proved to run along its side at its own pace and to lie
/// on the face it gets, each within its tolerance: the face would not be the net's whole box, which
/// the net edits ask for.
///
/// An edge off its face's plane within its tolerance is no reason to leave the net: the plane's own
/// form is as far from it. So the pace alone is held to half the tolerance, on the net as the edges
/// make it, and how far off the plane the edge lies counts only with the pace, to the whole
/// tolerance, on the surface the face gets.
fn on_edit_net(body: &Brep, face: usize, sheet: &Brep) -> crate::Result<Option<Face>> {
    let (Some(held), [net]) = (body.faces.get(face), sheet.faces.as_slice()) else {
        return Ok(None);
    };
    let ([Loop::Edges { edges: sides }], [Loop::Edges { edges }]) =
        (net.loops.as_slice(), held.loops.as_slice())
    else {
        return Ok(None);
    };
    if sides.len() != edges.len() {
        return Ok(None);
    }
    let Some(surface) = on_own_plane(&net.surface, &held.surface)? else {
        return Ok(None);
    };
    let (Some(made), Some(put)) = (
        GapFace::new(&net.surface, net.domain)?,
        GapFace::new(&surface, net.domain)?,
    ) else {
        return Ok(None);
    };
    let on = NetSurfaces { made, put };
    let mut laid = edges.clone();
    for (used, side) in laid.iter_mut().zip(sides) {
        let Some(line) = side_line(body, &on, used, side)? else {
            return Ok(None);
        };
        used.pcurve = line.into();
    }
    let f = Face {
        surface,
        nurbs: None,
        domain: net.domain,
        loops: vec![Loop::Edges { edges: laid }],
    };
    Ok(net_passes(&f, body.tolerance)?.then_some(f))
}

/// The box face `f`'s trims reach in its surface's parameters ([`solidcore::eval::form::reach`]:
/// its own box grown to hold every control point of its pcurves). `None` for a pcurve weight not
/// positive or a point not finite.
fn reach(f: &Face) -> Option<[[f64; 2]; 2]> {
    let controls = f
        .loops
        .iter()
        .filter_map(|l| match l {
            Loop::Edges { edges } => Some(edges),
            Loop::Vertex { .. } => None,
        })
        .flatten()
        .flat_map(|used| -> Vec<[f64; 3]> {
            match &*used.pcurve {
                Curve2::Spline { points, .. } => points.iter().map(|&[x, y]| [x, y, 1.0]).collect(),
                Curve2::RationalSpline { homogeneous, .. } => homogeneous.clone(),
            }
        });
    solidcore::eval::form::reach(f.domain, controls)
}

/// How face `face` of `body` is converted, or why it is not.
fn plan(body: &Brep, face: usize) -> Result<Plan, ConvertRefusal> {
    let f = body.faces.get(face).ok_or(ConvertRefusal::NoFace {
        face,
        faces: body.faces.len(),
    })?;
    match (&f.surface, f.nurbs.as_deref()) {
        (Surface::Spline { .. } | Surface::RationalSpline { .. }, None) => Ok(Plan::Already),
        (_, Some(net)) if f.keeps_offset() => Ok(Plan::Form(net.clone())),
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
/// faces, edges, vertices and loops keep their indices; every face not asked for stays as it is. A
/// converted face keeps its box and pcurves, but a planar one that [`super::face_edit_net`] reads
/// a net of, whose edges run along that net's sides at an even pace, within their tolerances of
/// the face it gets, and whose net passes the kernel's check, which is put on that net, untrimmed
/// ([`on_edit_net`]). A face already on a
/// B-spline surface is left as it is and reported so ([`FaceConverted::already`]).
///
/// The result is read and checked by the kernel once before it is given ([`stays_valid`]), so a
/// record the kernel would not take, or whose next operation it would refuse for the conversion, is
/// never returned.
///
/// # Errors
/// [`ConvertRefusal`]: no faces, a face past the list, a blend (no kept offset) or sweep face, a face whose
/// record carries no exact NURBS form, a result that fails a test of the kernel's check the body
/// passed, and the kernel's failure to read or check the result.
pub fn convert_faces(
    body: &Brep,
    faces: &[usize],
) -> Result<(Brep, Vec<FaceConverted>), ConvertRefusal> {
    convert_faces_unchecked(body, faces, &[])
}

/// [`convert_faces`] of a record whose blend faces `unchecked` (record face indices, sorted) were
/// built with "Certify geometry" off: the result is read as [`Body::from_record_unchecked`] reads
/// it, those faces taken with their stated bounds, never refused for want of a proof. Of the
/// list only a face that keeps its offset can be converted: on its net it states no bound, so the
/// result's list is the input's without the converted faces.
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
    // the body as the kernel holds it, read once for the planar faces' nets
    let held = if plans.iter().any(|p| matches!(p, Plan::Plane)) {
        Some(Body::from_record_unchecked(body, true, unchecked)?)
    } else {
        None
    };
    let mut out = body.clone();
    let mut report = Vec::new();
    for (&f, p) in asked.iter().zip(plans) {
        let face = out.faces.get_mut(f).ok_or(ConvertRefusal::NoFace {
            face: f,
            faces: body.faces.len(),
        })?;
        let was = if face.keeps_offset() {
            "offset"
        } else {
            surface_kind(&face.surface)
        };
        match p {
            Plan::Already => {}
            Plan::Form(form) => {
                face.surface = form;
                face.nurbs = None;
            }
            Plan::Plane => {
                let on_net = match &held {
                    Some((kb, order)) => match face_sheet_of(body, kb, order, f)
                        .and_then(|sheet| on_edit_net(body, f, &sheet))
                    {
                        Ok(on_net) => on_net,
                        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => {
                            return Err(e.into())
                        }
                        // no net the net edits take (a hole, five edges, a fold) or none the
                        // kernel makes a sheet on; a record that is
                        // refused is no net either: the plane's own form then says what is wrong
                        Err(_) => None,
                    },
                    None => None,
                };
                if let Some(on_net) = on_net {
                    *face = on_net;
                } else {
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
        }
        report.push(FaceConverted {
            face: f,
            was,
            now: surface_kind(&face.surface),
        });
    }
    // the kernel takes the result as it takes the body, and finds no more wrong with it
    let still: Vec<usize> = unchecked
        .iter()
        .copied()
        .filter(|f| !report.iter().any(|r| r.face == *f && !r.already()))
        .collect();
    let (converted, _) = Body::from_record_unchecked(&out, true, &still)?;
    if !report.iter().all(FaceConverted::already) {
        stays_valid(body, &converted, unchecked)?;
    }
    Ok((out, report))
}

#[cfg(test)]
// The tests measure their fixtures (how far edges lie off a surface, a cone's slant); ops itself
// computes none.
#[allow(clippy::disallowed_methods)]
#[path = "convert_tests.rs"]
mod tests;

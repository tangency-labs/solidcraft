//! SMLib B-reps out to SolidCraft's schema 4 B-rep (`solidcraft_geom::brep`, docs/native-brep.md),
//! and the primitive solids beyond the box.
//!
//! The C API hands out SMLib's B-rep as flat arrays (`smlib_brep_export`, laid out like USD's
//! BrepArray: analytic surfaces as their kinds, ranges in radians, converted end by end from
//! SMLib's NURB parameters). This module reads them as hostile input and maps them to schema 4:
//! - **Geometry:** each analytic surface to its schema kind (SMLib's cone of semi-angle 0 is its
//!   cylinder), NURBS as splines. Edge curves come as their own kinds, or as NURBS where SMLib
//!   holds the edge as one; nothing is recognised. The report counts the NURBS edges.
//! - **Sides:** SMLib keeps a face's loops relative to its own natural normal, which may be
//!   opposite the STEP form's (a surface with SMLib's `insideOut` or `swapUV`). Schema 4 keeps
//!   them relative to the record's normal, outer loop counter-clockwise: a face whose outer loop
//!   comes out clockwise in the record's parameters has its loops reversed and its sides flipped.
//! - **Shells and regions:** SMLib keeps a closed boundary as two runtime shells, one per side,
//!   each face's use in a shell facing into that shell's region; schema 4 keeps one record, its
//!   oriented faces as the side in the region that is not material uses them (out of the
//!   material). A sheet's one shell holds both uses of each face: the `same` one is kept. The
//!   infinite region is never a void (SMLib marks it one).
//! - **Touching:** an edge or vertex solids touching each other share is copied once per solid;
//!   an edge one solid touches itself along (four or more uses in a shell) is copied once per
//!   pair of faces SMLib's radial order puts across one sector round it, so every edge bounds
//!   two faces.
//! - **Order:** faces, edges and vertices renumbered in the canonical walk; each edge's uses
//!   from that walk (`upper = !forward`), never SMLib's radial entry flags.
//! - **Pcurves:** on a B-spline face, SMLib's own UV trims, exactly: the face's parameters are
//!   SMLib's, and each trim's knots are moved onto its edge record's parameter where that is an
//!   affine image of SMLib's (a spline edge's is SMLib's own; a line's the line's STEP
//!   parameter, which the C side maps the trims onto). SMLib keeps an analytic surface's trims
//!   on the surface's internal rational B-spline, whose angular parameter is not the angle
//!   (SmCylinder.h: "the map from one to the other is not linear"), and a circle's or ellipse's
//!   on its NURBS parameter, not its angle; those pcurves are computed from the edge record on
//!   the face's surface record (`solidcore_ops::pcurve`). Every loop is moved by whole
//!   periods into the face's domain.
//! - **Tolerances:** each edge's and vertex's own as SMLib reports it (`EDGE_TOLERANCE`,
//!   `VERTEX_TOLERANCE`), never below a floor of 10⁻⁶ of the body's size (at least 10⁻⁵ mm),
//!   which is the body's; from a library without them, SMLib's intersection tolerance (or the
//!   floor where larger) for the body, every edge and every vertex.
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::TAU;

use std::collections::{HashMap, HashSet};

use solidcore_record::Vec3;
use solidcore_record::brep as b;
use solidcore_record::brep::blend::BlendDefinition;

use crate::core::MAX_VALUE;
use crate::flat::{self, *};
use crate::history::{Order, Piece};
use crate::import::Arrays;
use crate::{Brep, Result};

impl Brep {
    /// A cylinder about +Z: base centre, radius and height (mm, > 0).
    pub fn make_cylinder(origin: [f64; 3], radius: f64, height: f64) -> Result<Brep> {
        let r = crate::core::make_cylinder(origin, radius, height).map(Brep::made_core);
        crate::trace::made("make_cylinder", &[], &r, || serde_json::json!({"origin": origin, "radius": radius, "height": height}));
        r
    }

    /// A sphere: centre and radius (mm, > 0).
    pub fn make_sphere(center: [f64; 3], radius: f64) -> Result<Brep> {
        let r = crate::core::make_sphere(center, radius).map(Brep::made_core);
        crate::trace::made("make_sphere", &[], &r, || serde_json::json!({"center": center, "radius": radius}));
        r
    }

    /// A cone or frustum about +Z: base centre, base radius (> 0), top radius (≥ 0, not the base
    /// radius) and height (> 0), in mm.
    pub fn make_cone(origin: [f64; 3], base_radius: f64, top_radius: f64, height: f64) -> Result<Brep> {
        let r = crate::core::make_cone(origin, base_radius, top_radius, height).map(Brep::made_core);
        crate::trace::made(
            "make_cone",
            &[],
            &r,
            || serde_json::json!({"origin": origin, "base_radius": base_radius, "top_radius": top_radius, "height": height}),
        );
        r
    }

    /// A ring torus about +Z: centre, major radius > minor radius > 0 (mm).
    pub fn make_torus(center: [f64; 3], major_radius: f64, minor_radius: f64) -> Result<Brep> {
        let r = crate::core::make_torus(center, major_radius, minor_radius).map(Brep::made_core);
        crate::trace::made(
            "make_torus",
            &[],
            &r,
            || serde_json::json!({"center": center, "major_radius": major_radius, "minor_radius": minor_radius}),
        );
        r
    }

    /// The flat arrays of this body that the mapping reads.
    pub fn arrays(&self) -> Result<Arrays> {
        crate::core::to_arrays(self.core())
    }

    /// This body as a schema 4 B-rep, validated.
    pub fn to_native(&self) -> std::result::Result<b::Brep, ExportError> {
        self.to_native_report().map(|(brep, _)| brep)
    }

    /// [`Brep::to_native`], with what the mapping kept as SMLib wrote it.
    pub fn to_native_report(&self) -> std::result::Result<(b::Brep, Report), ExportError> {
        self.to_native_ordered_report().map(|(brep, _, report)| (brep, report))
    }

    /// [`Brep::to_native`], with where each of SMLib's faces and edges went in the record's
    /// canonical order: what [`crate::history::Raw::history`] renumbers this body's history with.
    /// SMLib's export lists faces and edges in the body's own order (`SmBrep::GetFaces`,
    /// `GetEdges`), the order its history uses.
    pub fn to_native_ordered(&self) -> std::result::Result<(b::Brep, Order), ExportError> {
        self.to_native_ordered_report().map(|(brep, order, _)| (brep, order))
    }

    /// The faces, in the record order `order` gives (empty: SMLib's own order is the record's),
    /// that the record holds as a net fitted to a surface with no B-spline form, not that surface
    /// (an implicit offset with no certified sheet: a crease inside its base), each with the
    /// bound off it (its fit's tolerance and its knot removal's), checked at samples, not proved. Sorted by face; a face the record leaves out is in no list.
    pub fn fitted_faces(&self, order: &Order) -> crate::Result<Vec<(usize, f64)>> {
        Ok(in_record_order(crate::core::fitted_faces(self.core())?, order))
    }

    /// [`Brep::to_native_ordered`], with what the mapping kept as SMLib wrote it and repaired.
    pub fn to_native_ordered_report(&self) -> std::result::Result<(b::Brep, Order, Report), ExportError> {
        let arrays = self.arrays().map_err(ExportError::Smlib)?;
        let r = match native_ordered(&arrays) {
            Ok((mut brep, report, order)) => {
                self.with_definitions(&mut brep, &order)?;
                Ok((brep, order, report))
            }
            Err(refused @ ExportError::PcurveTooLarge(_)) => self.exact_offset_record()?.ok_or(refused),
            Err(refused) => Err(refused),
        };
        if let Ok((record, _, _)) = &r {
            crate::trace::exported(self, record);
        }
        r
    }

    /// A large offset screw fit can exceed the evaluator's budget for recreating pcurves from
    /// flat arrays. Its own record already carries the trims and the exact screw definition.
    fn exact_offset_record(&self) -> Res<Option<(b::Brep, Order, Report)>> {
        let body = self.core();
        let sweeps = crate::core::definition::sweeps(body).map_err(ExportError::Smlib)?;
        if !sweeps.iter().flatten().any(|definition| definition.normal_offset.is_some()) {
            return Ok(None);
        }
        let (record, canonical) = crate::core::call::ops("offset screw record", || body.to_record()).map_err(ExportError::Smlib)?;
        let own = body.own_order();
        let record_faces = canonical.record_faces();
        let record_edges = canonical.record_edges();
        let own_edges: HashMap<_, _> = own.edges.iter().enumerate().map(|(index, &edge)| (edge, index)).collect();
        let faces = own
            .faces
            .iter()
            .map(|face| record_faces.get(face).map(|&index| index as usize).ok_or_else(|| invalid("offset record face order")))
            .collect::<Res<_>>()?;
        let edges = own
            .edges
            .iter()
            .map(|edge| record_edges.get(edge).map(|&index| index as usize).ok_or_else(|| invalid("offset record edge order")))
            .collect::<Res<_>>()?;
        let pieces = canonical
            .pieces(&record)
            .map_err(|error| invalid(format!("offset record edge pieces: {error}")))?
            .into_iter()
            .map(|piece| {
                Ok(Piece {
                    edge: *own_edges.get(&piece.kernel).ok_or_else(|| invalid("offset record edge piece"))?,
                    canonical: piece.edge as usize,
                    faces: piece.faces.into_iter().map(|face| face as usize).collect(),
                })
            })
            .collect::<Res<_>>()?;
        let report = Report {
            nurbs_edges: record.edges.iter().filter(|edge| matches!(edge.curve, b::Curve::Spline { .. } | b::Curve::RationalSpline { .. })).count(),
            split_edges: canonical.split_edges,
            ..Report::default()
        };
        Ok(Some((record, Order { faces, edges, pieces }, report)))
    }

    /// [`Brep::to_native_ordered`] of a sheet made only to read a file's trims from
    /// ([`crate::pcurves`]): the trims SMLib builds for it raise their edges by upstream's
    /// sampled distance, not a proved one (see [`crate::core::to_arrays_sampled_trims`] and
    /// [`solidcore::Kernel::with_sampled_trim_raise`]).
    pub(crate) fn to_native_ordered_sampled_trims(&self) -> std::result::Result<(b::Brep, Order), ExportError> {
        let arrays = crate::core::to_arrays_sampled_trims(self.core()).map_err(ExportError::Smlib)?;
        native_ordered(&arrays).and_then(|(mut brep, _, order)| {
            self.with_definitions(&mut brep, &order)?;
            Ok((brep, order))
        })
    }

    /// Export the canonical record and, when a complex shell order was already confirmed,
    /// prepare its runtime body for the STEP import's modelling check. The runtime body
    /// is built from this export so it agrees with the body reconstructed from a saved file.
    pub fn to_native_prepared(&self) -> Res<(b::Brep, Order, Option<Brep>, Report)> {
        let (record, order, report) = self.to_native_ordered_report()?;
        let ready = (self.enclosing_shell_order_proven && record.regions.iter().skip(1).any(|region| region.shells.len() > 1))
            .then(|| Self::from_proven_shell_order(&record).ok())
            .flatten();
        Ok((record, order, ready, report))
    }
}

impl Brep {
    /// The record's blend faces as their definitions: each face of this body whose surface carries
    /// a definition a record keeps (a procedural blend, a round of an exact class whose net has no
    /// analytic label) is written as that definition, with its net, the face's NURBS, as its form.
    /// The arrays carry the net alone; `order` places this body's faces in the record.
    fn with_definitions(&self, record: &mut b::Brep, order: &Order) -> Res<()> {
        let definitions = crate::core::definition::definitions(self.core()).map_err(ExportError::Smlib)?;
        for (i, definition) in definitions.into_iter().enumerate() {
            let Some(mut definition) = definition else { continue };
            let at = if order.faces.is_empty() { i } else { *order.faces.get(i).ok_or_else(|| invalid("a face the order does not place"))? };
            let face = record.faces.get_mut(at).ok_or_else(|| invalid("a face the record does not have"))?;
            let net = face.nurbs.as_deref().unwrap_or(&face.surface);
            if !matches!(net, b::Surface::Spline { .. } | b::Surface::RationalSpline { .. }) {
                continue;
            }
            let net = face.nurbs.take().unwrap_or_else(|| face.surface.clone().into());
            if let BlendDefinition::Offset(offset) = &mut definition {
                offset.bound = crate::core::call::ops("offset bound", || solidcore_ops::blend_definition::offset_bound_as_read(offset, &net))
                    .map_err(ExportError::Smlib)?;
            }
            face.surface = b::Surface::Blend { definition: Box::new(definition) };
            face.nurbs = Some(net);
        }
        // A screw-swept wall: its definition as its label, its net as its form.
        let sweeps = crate::core::definition::sweeps(self.core()).map_err(ExportError::Smlib)?;
        for (i, definition) in sweeps.into_iter().enumerate() {
            let Some(definition) = definition else { continue };
            let at = if order.faces.is_empty() { i } else { *order.faces.get(i).ok_or_else(|| invalid("a face the order does not place"))? };
            let face = record.faces.get_mut(at).ok_or_else(|| invalid("a face the record does not have"))?;
            if face.nurbs.is_some() || !matches!(face.surface, b::Surface::Spline { .. } | b::Surface::RationalSpline { .. }) {
                continue;
            }
            let net = std::mem::replace(&mut face.surface, b::Surface::Sweep { definition: Box::new(definition) });
            face.nurbs = Some(net.into());
        }
        Ok(())
    }
}

/// What the mapping could not put in its own kind, or turned.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// NURBS edge curves kept as splines (neither a line nor a circular arc).
    pub nurbs_edges: usize,
    /// Faces whose loops were reversed (SMLib's natural normal against the record's).
    pub reversed_faces: usize,
    /// SMLib edges split because sheet faces use them more than twice: each counts once, however
    /// many copies the further uses were given (an edge of four uses is one, with two copies).
    pub split_edges: usize,
}

/// Why an SMLib body has no schema 4 record.
#[derive(Clone, Debug, PartialEq)]
pub enum ExportError {
    /// The SMLib call failed.
    Smlib(super::Error),
    /// SMLib holds something schema 4 (or this mapping) has no record for, named.
    Unsupported(String),
    /// Reconstructing the flat record's UV trims exceeded the evaluator's budget.
    PcurveTooLarge(String),
    /// The arrays are malformed or inconsistent.
    Invalid(String),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Smlib(e) => write!(f, "SMLib export: {e}"),
            ExportError::Unsupported(what) => write!(f, "SMLib export: not supported yet: {what}"),
            ExportError::PcurveTooLarge(what) => write!(f, "SMLib export: pcurve: {what}"),
            ExportError::Invalid(what) => write!(f, "SMLib export: {what}"),
        }
    }
}

impl std::error::Error for ExportError {}

type Res<T> = std::result::Result<T, ExportError>;

fn invalid(what: impl std::fmt::Display) -> ExportError {
    ExportError::Invalid(what.to_string())
}
fn unsupported(what: impl std::fmt::Display) -> ExportError {
    ExportError::Unsupported(what.to_string())
}

// ---- The arrays (ids and kinds from `crate::flat`, as in capi/include/smlib.h) ------------

// The kind values as the arrays hold them (int64); a local item shadows the glob import.
const SURFACE_NURBS: i64 = flat::SURFACE_NURBS as i64;
const SURFACE_PLANE: i64 = flat::SURFACE_PLANE as i64;
const SURFACE_CYLINDER: i64 = flat::SURFACE_CYLINDER as i64;
const SURFACE_CONE: i64 = flat::SURFACE_CONE as i64;
const SURFACE_SPHERE: i64 = flat::SURFACE_SPHERE as i64;
const SURFACE_TORUS: i64 = flat::SURFACE_TORUS as i64;
const SURFACE_BALL_PATCH: i64 = flat::SURFACE_BALL_PATCH as i64;
const CURVE_NURBS: i64 = flat::CURVE_NURBS as i64;
const CURVE_LINE: i64 = flat::CURVE_LINE as i64;
const CURVE_CIRCLE: i64 = flat::CURVE_CIRCLE as i64;
const CURVE_ELLIPSE: i64 = flat::CURVE_ELLIPSE as i64;

/// Read access to the arrays: a missing array reads as empty.
#[derive(Clone, Copy)]
struct View<'a>(&'a Arrays);

impl View<'_> {
    fn i(&self, id: i32) -> &[i64] {
        self.0.ints.get(&id).map_or(&[], Vec::as_slice)
    }
    fn f(&self, id: i32) -> &[f64] {
        self.0.reals.get(&id).map_or(&[], Vec::as_slice)
    }
}

fn at<T: Copy>(a: &[T], k: usize, what: &str) -> Res<T> {
    a.get(k).copied().ok_or_else(|| invalid(format!("{what}: index {k} out of range")))
}
fn idx(x: i64, n: usize, what: &str) -> Res<usize> {
    usize::try_from(x).ok().filter(|i| *i < n).ok_or_else(|| invalid(format!("{what}: {x} out of range")))
}
/// A count in the arrays: at most SMLib's longest array ([`flat::MAX_LEN`], checked on entry), as
/// no block is longer than the array it lies in, so offsets worked out from counts cannot overflow.
fn count(x: i64, what: &str) -> Res<usize> {
    usize::try_from(x).ok().filter(|n| *n <= flat::MAX_LEN).ok_or_else(|| invalid(format!("{what}: count {x}")))
}
fn index(i: usize) -> Res<u32> {
    u32::try_from(i).map_err(|_| invalid("index"))
}
fn v3(a: &[f64], k: usize, what: &str) -> Res<[f64; 3]> {
    Ok([at(a, 3 * k, what)?, at(a, 3 * k + 1, what)?, at(a, 3 * k + 2, what)?])
}
/// Consecutive blocks of `counts` covering `0..total`.
fn blocks(counts: &[i64], total: usize, what: &str) -> Res<Vec<std::ops::Range<usize>>> {
    let mut start = 0usize;
    let mut out = Vec::with_capacity(counts.len());
    for &c in counts {
        let end = start.checked_add(count(c, what)?).filter(|e| *e <= total).ok_or_else(|| invalid(format!("{what}: blocks overrun")))?;
        out.push(start..end);
        start = end;
    }
    if start != total {
        return Err(invalid(format!("{what}: blocks do not cover the array")));
    }
    Ok(out)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
/// A frame from an origin, z axis and x axis (y = z × x).
fn frame(origin: [f64; 3], axis: [f64; 3], x: [f64; 3]) -> b::Frame {
    b::Frame { origin, x_axis: x, y_axis: cross(axis, x) }
}

/// The frame of conic `i`: its own Y axis from `y` where the arrays carry one, so that a body's
/// circles are the same after it is written and read, else [`frame`]'s.
fn conic_frame(origin: [f64; 3], axis: [f64; 3], x: [f64; 3], y: &[f64], i: usize) -> Res<b::Frame> {
    if y.is_empty() {
        return Ok(frame(origin, axis, x));
    }
    Ok(b::Frame { origin, x_axis: x, y_axis: v3(y, i, "conic")? })
}

// ---- Geometry ---------------------------------------------------------------------------

/// The schema record of each face's surface, in face order, and its NURBS form when the arrays give
/// one (`FACE_NURBS_FORM`: an analytic face with the NURBS SMLib holds it as; a ball patch: its
/// net, the face's own NURBS block, with its sphere from `FACE_DEFINITION_REALS`).
fn surfaces(flat: View, n_faces: usize) -> Res<Vec<(b::Surface, Option<b::Surface>)>> {
    let kinds = flat.i(FACE_SURFACE_TYPE);
    if kinds.len() != n_faces {
        return Err(invalid("face surface kinds"));
    }
    // The NURBS blocks, in face order: each NURBS face's surface and each face's NURBS form.
    struct At {
        j: usize,
        cv: usize,
        uk: usize,
        vk: usize,
        w: usize,
    }
    let next_nurbs = |at_: &mut At| -> Res<b::Surface> {
        let j = at_.j;
        let nu = count(at(flat.i(FACE_NURBS_U_VERTEX_COUNT), j, "NURBS face")?, "NURBS face")?;
        let nv = count(at(flat.i(FACE_NURBS_V_VERTEX_COUNT), j, "NURBS face")?, "NURBS face")?;
        let ou = count(at(flat.i(FACE_NURBS_U_ORDER), j, "NURBS face")?, "NURBS face")?;
        let ov = count(at(flat.i(FACE_NURBS_V_ORDER), j, "NURBS face")?, "NURBS face")?;
        let n = nu.checked_mul(nv).filter(|n| *n <= flat::MAX_LEN).ok_or_else(|| invalid("NURBS face size"))?;
        let slice = |v: &[f64], from: usize, len: usize| v.get(from..from + len).map(<[f64]>::to_vec).ok_or_else(|| invalid("NURBS face arrays"));
        let pts = slice(flat.f(FACE_NURBS_CVS), 3 * at_.cv, 3 * n)?;
        let u_knots = slice(flat.f(FACE_NURBS_U_KNOTS), at_.uk, nu + ou)?;
        let v_knots = slice(flat.f(FACE_NURBS_V_KNOTS), at_.vk, nv + ov)?;
        let weights = if flat.f(FACE_NURBS_WEIGHTS).is_empty() { vec![1.0; n] } else { slice(flat.f(FACE_NURBS_WEIGHTS), at_.w, n)? };
        *at_ = At { j: j + 1, cv: at_.cv + n, uk: at_.uk + nu + ou, vk: at_.vk + nv + ov, w: at_.w + n };
        let point = |p: usize| -> [f64; 3] { [pts[3 * p], pts[3 * p + 1], pts[3 * p + 2]] };
        Ok(if weights.iter().all(|x| *x == 1.0) {
            b::Surface::Spline { u_knots, v_knots, points: (0..nu).map(|r| (0..nv).map(|c| point(r * nv + c)).collect()).collect() }
        } else {
            let h = |p: usize| {
                let (q, wt) = (point(p), weights[p]);
                [q[0] * wt, q[1] * wt, q[2] * wt, wt]
            };
            b::Surface::RationalSpline { u_knots, v_knots, homogeneous: (0..nu).map(|r| (0..nv).map(|c| h(r * nv + c)).collect()).collect() }
        })
    };
    let mut nurbs_at = At { j: 0, cv: 0, uk: 0, vk: 0, w: 0 };
    let forms = flat.i(FACE_NURBS_FORM);
    if !forms.is_empty() && forms.len() != n_faces {
        return Err(invalid("face NURBS forms"));
    }
    // The definitions, face by face: each defined face's count, then its reals from `defined`.
    let (counts, reals) = (flat.i(FACE_DEFINITION_REAL_COUNT), flat.f(FACE_DEFINITION_REALS));
    let mut defined = 0usize;
    let mut k = [0usize; 7];
    let mut out = Vec::with_capacity(n_faces);
    for (f, &kind) in kinds.iter().enumerate() {
        let slot = usize::try_from(kind).ok().filter(|s| *s < 7).ok_or_else(|| unsupported(format!("SMLib surface kind {kind}")))?;
        let i = at(&k, slot, "kind")?;
        if let Some(c) = k.get_mut(slot) {
            *c += 1;
        }
        let surface = match kind {
            SURFACE_PLANE => {
                let origin = v3(flat.f(FACE_PLANE_ORIGIN), i, "plane")?;
                let u_axis = v3(flat.f(FACE_PLANE_REF_DIRECTION), i, "plane")?;
                let v_axis = v3(flat.f(FACE_PLANE_Y_AXIS), i, "plane")?;
                let normal = v3(flat.f(FACE_PLANE_AXIS), i, "plane")?;
                let derived_v_axis = cross(normal, u_axis);
                // A coordinate-aligned normal can carry roundoff in its zero components.
                // In that frame the old cross product can leave second-order terms at zero.
                let axis_aligned = normal.iter().all(|n| n.abs() == 1.0 || n.abs() <= f64::EPSILON);
                let use_derived = v_axis
                    .into_iter()
                    .zip(derived_v_axis)
                    .all(|(stored, derived)| stored == derived || (axis_aligned && stored == 0.0 && derived.abs() <= f64::EPSILON * f64::EPSILON));
                let v_axis = if use_derived { derived_v_axis } else { v_axis };
                b::Surface::Plane { origin, u_axis, v_axis }
            }
            SURFACE_CYLINDER => b::Surface::Cylinder {
                frame: frame(
                    v3(flat.f(FACE_CYLINDER_ORIGIN), i, "cylinder")?,
                    v3(flat.f(FACE_CYLINDER_AXIS), i, "cylinder")?,
                    v3(flat.f(FACE_CYLINDER_REF_DIRECTION), i, "cylinder")?,
                ),
                radius: at(flat.f(FACE_CYLINDER_RADIUS), i, "cylinder")?,
            },
            SURFACE_CONE => {
                let f = frame(
                    v3(flat.f(FACE_CONE_ORIGIN), i, "cone")?,
                    v3(flat.f(FACE_CONE_AXIS), i, "cone")?,
                    v3(flat.f(FACE_CONE_REF_DIRECTION), i, "cone")?,
                );
                let (radius, half) = (at(flat.f(FACE_CONE_RADIUS), i, "cone")?, at(flat.f(FACE_CONE_SEMI_ANGLE), i, "cone")?);
                // SMLib's cone of semi-angle 0 is its cylinder, and one within rounding of it (a thread's
                // cone of 1e-13 comes out of the trims) is too: the portable record refuses it as a cone.
                if half.abs() < 1e-12 {
                    b::Surface::Cylinder { frame: f, radius }
                } else {
                    b::Surface::Cone { frame: f, radius_at_origin: radius, half_angle: half }
                }
            }
            SURFACE_SPHERE => b::Surface::Sphere {
                frame: frame(
                    v3(flat.f(FACE_SPHERE_CENTER), i, "sphere")?,
                    v3(flat.f(FACE_SPHERE_AXIS), i, "sphere")?,
                    v3(flat.f(FACE_SPHERE_REF_DIRECTION), i, "sphere")?,
                ),
                radius: at(flat.f(FACE_SPHERE_RADIUS), i, "sphere")?,
            },
            SURFACE_TORUS => b::Surface::Torus {
                frame: frame(
                    v3(flat.f(FACE_TORUS_ORIGIN), i, "torus")?,
                    v3(flat.f(FACE_TORUS_AXIS), i, "torus")?,
                    v3(flat.f(FACE_TORUS_REF_DIRECTION), i, "torus")?,
                ),
                major_radius: at(flat.f(FACE_TORUS_MAJOR_RADIUS), i, "torus")?,
                minor_radius: at(flat.f(FACE_TORUS_MINOR_RADIUS), i, "torus")?,
                // SMLib's torus has no tube start: the face's form carries where its tube begins.
                tube_start: 0.0,
            },
            SURFACE_NURBS => next_nurbs(&mut nurbs_at)?,
            SURFACE_BALL_PATCH => {
                if at(counts, i, "ball patch definition")? != 4 {
                    return Err(invalid("ball patch definition"));
                }
                let d = reals.get(defined..defined + 4).ok_or_else(|| invalid("ball patch definition"))?;
                defined += 4;
                b::Surface::BallPatch { center: [d[0], d[1], d[2]], radius: d[3] }
            }
            other => return Err(unsupported(format!("SMLib surface kind {other}"))),
        };
        // A NURBS face's or a ball patch's own block came first (the patch's is its form); a form
        // follows the analytic face's canonical entry.
        let form = match kind {
            SURFACE_NURBS => None,
            SURFACE_BALL_PATCH if forms.get(f) == Some(&1) => return Err(invalid("ball patch with a NURBS form")),
            SURFACE_BALL_PATCH => Some(next_nurbs(&mut nurbs_at)?),
            _ if forms.get(f) == Some(&1) => Some(next_nurbs(&mut nurbs_at)?),
            _ => None,
        };
        // The record's torus is a ring torus. SMLib keeps horn and spindle tori too (a half disc
        // revolved about a line through its rim's end, its tube touching the axis, the major
        // radius a rounding below the minor): such a face is its NURBS form, unlabelled.
        let (surface, form) = match (surface, form) {
            (b::Surface::Torus { major_radius, minor_radius, .. }, Some(n)) if !(major_radius > minor_radius) => (n, None),
            other => other,
        };
        out.push((surface, form));
    }
    Ok(out)
}

/// A circle's or ellipse's frame turned (y reversed) where needed so that its angle grows along
/// `form`, the NURBS the edge runs on over `range`: what [`b::Edge::curve_interval`] reads (an
/// ellipse's radii scale its axes, not the way its angle turns).
fn along(f: b::Frame, form: &b::Curve, range: [f64; 2]) -> Res<b::Frame> {
    let eval = solidcore_ops::eval_curve::ExactCurve::read(form).map_err(|e| invalid(format!("circle NURBS form: {e}")))?;
    let [t0, t1] = range;
    let (p, q) = (eval.point(t0), eval.point(t0 + 1e-3 * (t1 - t0)));
    let (Some(p), Some(q)) = (p, q) else { return Err(invalid("circle NURBS form")) };
    let (o, x, y) = (Vec3::from(f.origin), Vec3::from(f.x_axis), Vec3::from(f.y_axis));
    let angle = |s: Vec3| (s - o).dot(y).det_atan2((s - o).dot(x));
    let step = (angle(q) - angle(p)).rem_euclid(TAU);
    Ok(if step > std::f64::consts::PI { b::Frame { y_axis: [-f.y_axis[0], -f.y_axis[1], -f.y_axis[2]], ..f } } else { f })
}

/// A NURBS curve: full knots, cartesian control points and weights.
struct Nurbs {
    knots: Vec<f64>,
    points: Vec<[f64; 3]>,
    weights: Vec<f64>,
}

impl Nurbs {
    fn record(&self) -> b::Curve {
        if self.weights.iter().all(|w| *w == 1.0) {
            b::Curve::Spline { knots: self.knots.clone(), points: self.points.clone() }
        } else {
            b::Curve::RationalSpline {
                knots: self.knots.clone(),
                homogeneous: self.points.iter().zip(&self.weights).map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w]).collect(),
            }
        }
    }
}

/// The points of edge `e`'s start and end vertices, in SMLib's direction along it.
fn edge_ends(flat: View, e: usize) -> Res<[[f64; 3]; 2]> {
    let ends = flat.i(EDGE_VERTICES);
    let point = |k: usize| -> Res<[f64; 3]> {
        let v = usize::try_from(at(ends, k, "edge vertices")?).map_err(|_| invalid("edge vertex"))?;
        v3(flat.f(VERTEX_POSITION), v, "edge vertex")
    };
    Ok([point(2 * e)?, point(2 * e + 1)?])
}

/// `SM_INFINITE_PARAMETER`: the parameter range of an unbounded line.
const INFINITE_PARAMETER: f64 = 1_234_567.0;

/// A NURBS edge on an unbounded line given as a B-spline (degree 1, two control points of one
/// weight, knots at [`INFINITE_PARAMETER`]): the line through the edge's own vertices, its
/// interval, and the [`TrimMap`] that carries SMLib's parameter onto it (affine, as the
/// B-spline's is). SMLib's mirror gives every line so (upstream's `CreateMirrorCurve` over the
/// line's whole range): control points that far out lose the edge's precision and, once the edge
/// is longer than 810 mm, pass the 1e9 the flat arrays take back, so the mirrored body could not
/// be measured or used again. None for anything else: a B-spline with knots of its own (a round's
/// straight piece) stays as SMLib holds it.
fn straight_piece(n: &Nurbs, r: [f64; 2], ends: [[f64; 3]; 2]) -> Option<(b::Curve, [f64; 2], [f64; 2])> {
    let ([k0, k1], [w0, w1]) = match (n.knots.as_slice(), n.points.len(), n.weights.as_slice()) {
        ([a, b, c, d], 2, [w0, w1]) if a == b && c == d => ([*a, *c], [*w0, *w1]),
        _ => return None,
    };
    let (lo, hi) = (r[0].min(r[1]), r[0].max(r[1]));
    if w0 != w1 || k0 != -INFINITE_PARAMETER || k1 != INFINITE_PARAMETER || !(k0 < lo && lo < hi && hi < k1) || ends[0] == ends[1] {
        return None;
    }
    // The vertex at `lo` starts the line: SMLib's start vertex sits at r[0].
    let (start, end) = if r[0] <= r[1] { (ends[0], ends[1]) } else { (ends[1], ends[0]) };
    let scale = 1.0 / (hi - lo);
    let on = |t: f64| (t - lo) * scale;
    Some((b::Curve::Line { start, end }, [on(r[0]), on(r[1])], [scale, -lo * scale]))
}

/// An edge on an ellipse whose centre or radii pass the size the flat arrays take back
/// ([`MAX_VALUE`]), as its own arc between its vertices: a plane almost along a cylinder's axis
/// (leaning less than about 3·10⁻⁷ on a radius of 300 mm) cuts such an ellipse, and as an ellipse
/// the edge made the body one that could not be imported again. The arc runs from SMLib's start
/// to its end on [0, 1], whether or not the arrays give the ellipse its NURBS form (SMLib's own
/// always do). None for any other ellipse, and for an arc that is not a short one.
fn far_piece(f: &b::Frame, radii: [f64; 2], flat: View, e: usize) -> Res<Option<b::Curve>> {
    if !radii.iter().chain(&f.origin).any(|x| x.abs() > MAX_VALUE) {
        return Ok(None);
    }
    let arc = cad_geom::forms::conic_piece(&[f.origin, f.x_axis, f.y_axis], radii, edge_ends(flat, e)?);
    Ok(arc.map(|arc| b::Curve::RationalSpline { knots: arc.knots, homogeneous: arc.homogeneous }))
}

/// How a UV trim's parameter (SMLib's edge parameter, as the arrays carry it) becomes the edge
/// record's: t ↦ scale · t + offset, scale > 0. None where the record's parameter is not an
/// affine image of SMLib's (a circle or ellipse, whose angle is not its NURBS parameter).
type TrimMap = Option<[f64; 2]>;

/// Each edge's record and interval (in SMLib's direction along it) and its [`TrimMap`], and how
/// many edges are NURBS.
fn curves(flat: View, n_edges: usize) -> Res<(Vec<(b::Curve, Option<b::Curve>, [f64; 2], TrimMap)>, usize)> {
    let kinds = flat.i(EDGE_CURVE_TYPE);
    let range = flat.f(EDGE_RANGE);
    if kinds.len() != n_edges || range.len() != 2 * n_edges {
        return Err(invalid("edge kinds or ranges"));
    }
    let forms = flat.i(EDGE_NURBS_FORM);
    if !forms.is_empty() && forms.len() != n_edges {
        return Err(invalid("edge NURBS forms"));
    }
    let (mut nurbs, mut lines, mut circles, mut ellipses) = (0usize, 0usize, 0usize, 0usize);
    let (mut cv, mut kn) = (0usize, 0usize);
    // The next NURBS block, in edge order: a NURBS edge's curve or a circle's or ellipse's form.
    let mut next_nurbs = || -> Res<Nurbs> {
        let n = count(at(flat.i(EDGE_NURBS_VERTEX_COUNT), nurbs, "NURBS edge")?, "NURBS edge")?;
        let o = count(at(flat.i(EDGE_NURBS_ORDER), nurbs, "NURBS edge")?, "NURBS edge")?;
        let cvs = flat.f(EDGE_NURBS_CVS).get(3 * cv..3 * (cv + n)).ok_or_else(|| invalid("NURBS edge points"))?;
        let knots = flat.f(EDGE_NURBS_KNOTS).get(kn..kn + n + o).ok_or_else(|| invalid("NURBS edge knots"))?.to_vec();
        let weights = match flat.f(EDGE_NURBS_WEIGHTS) {
            [] => vec![1.0; n],
            w => w.get(cv..cv + n).ok_or_else(|| invalid("NURBS edge weights"))?.to_vec(),
        };
        nurbs += 1;
        cv += n;
        kn += n + o;
        Ok(Nurbs { knots, points: cvs.as_chunks::<3>().0.to_vec(), weights })
    };
    let mut kept = 0usize;
    let mut out = Vec::with_capacity(n_edges);
    for (e, &kind) in kinds.iter().enumerate() {
        let r = [at(range, 2 * e, "edge range")?, at(range, 2 * e + 1, "edge range")?];
        out.push(match kind {
            CURVE_LINE => {
                let (o, d) = (v3(flat.f(EDGE_LINE_ORIGIN), lines, "line")?, v3(flat.f(EDGE_LINE_DIRECTION), lines, "line")?);
                lines += 1;
                // The C side maps a line's trims onto the line's STEP parameter, the record's.
                // Its second point lies as far on as the edge needs to keep its direction: one
                // direction from the first, and further only where rounding would move the edge's end.
                let n = cad_geom::forms::line_reach(o, d, r);
                (
                    b::Curve::Line { start: o, end: [o[0] + d[0] * n, o[1] + d[1] * n, o[2] + d[2] * n] },
                    None,
                    [r[0] / n, r[1] / n],
                    Some([1.0 / n, 0.0]),
                )
            }
            CURVE_CIRCLE => {
                let f = conic_frame(
                    v3(flat.f(EDGE_CIRCLE_CENTER), circles, "circle")?,
                    v3(flat.f(EDGE_CIRCLE_AXIS), circles, "circle")?,
                    v3(flat.f(EDGE_CIRCLE_REF_DIRECTION), circles, "circle")?,
                    flat.f(EDGE_CIRCLE_Y_AXIS),
                    circles,
                )?;
                let radius = at(flat.f(EDGE_CIRCLE_RADIUS), circles, "circle")?;
                circles += 1;
                // A circle with its NURBS form is parameterised on it: its range and the trims
                // on it are that NURBS's, so the trims carry over as they are.
                if forms.get(e) == Some(&1) {
                    let form = next_nurbs()?.record();
                    (b::Curve::Circle { frame: along(f, &form, r)?, radius }, Some(form), r, Some([1.0, 0.0]))
                } else {
                    (b::Curve::Circle { frame: f, radius }, None, r, None)
                }
            }
            CURVE_ELLIPSE => {
                let f = conic_frame(
                    v3(flat.f(EDGE_ELLIPSE_CENTER), ellipses, "ellipse")?,
                    v3(flat.f(EDGE_ELLIPSE_AXIS), ellipses, "ellipse")?,
                    v3(flat.f(EDGE_ELLIPSE_REF_DIRECTION), ellipses, "ellipse")?,
                    flat.f(EDGE_ELLIPSE_Y_AXIS),
                    ellipses,
                )?;
                let radii = [at(flat.f(EDGE_ELLIPSE_X_RADIUS), ellipses, "ellipse")?, at(flat.f(EDGE_ELLIPSE_Y_RADIUS), ellipses, "ellipse")?];
                ellipses += 1;
                let form = (forms.get(e) == Some(&1)).then(&mut next_nurbs).transpose()?.map(|n| n.record());
                match (far_piece(&f, radii, flat, e)?, form) {
                    // its own arc stands for the ellipse and the form
                    (Some(piece), _) => (piece, None, [0.0, 1.0], None),
                    // Like a circle: on its NURBS form, the trims on it carry over as they are.
                    (None, Some(form)) => (b::Curve::Ellipse { frame: along(f, &form, r)?, radii }, Some(form), r, Some([1.0, 0.0])),
                    (None, None) => (b::Curve::Ellipse { frame: f, radii }, None, r, None),
                }
            }
            CURVE_NURBS => {
                let n = next_nurbs()?;
                if let Some((line, r, map)) = straight_piece(&n, r, edge_ends(flat, e)?) {
                    (line, None, r, Some(map))
                } else {
                    let c = n.record();
                    // A NURBS edge stays the NURBS SMLib holds, its trims on its own parameter: SMLib
                    // gives lines, circles and ellipses as their own kinds, and nothing else is recognised
                    // here (a piece of a straight B-spline is a line, [`straight_piece`]).
                    // SMLib's interval may start or end a rounding past its knots (a variable round's
                    // end trimmed by a cylinder, ladder 07-fillets/012: 7e-15 before the first knot).
                    kept += 1;
                    let r = onto(r, c.natural());
                    (c, None, r, Some([1.0, 0.0]))
                }
            }
            other => return Err(unsupported(format!("SMLib curve kind {other}"))),
        });
    }
    Ok((out, kept))
}

/// Each edgeuse record's UV trim as SMLib holds it (`EDGEUSE_NURBS_*`), along its edgeuse (the
/// C side writes a trim whose edgeuse runs against its edge reversed, on the reversed parameter
/// a + b − t of the edge's interval [a, b]); none where the arrays carry none for it (an analytic
/// face's, or an analytic edge's).
fn trims(flat: View, n_edgeuses: usize) -> Res<Vec<Option<b::Curve2>>> {
    let (counts, orders) = (flat.i(EDGEUSE_NURBS_VERTEX_COUNT), flat.i(EDGEUSE_NURBS_ORDER));
    if counts.is_empty() && orders.is_empty() {
        return Ok(vec![None; n_edgeuses]);
    }
    if counts.len() != n_edgeuses || orders.len() != n_edgeuses {
        return Err(invalid("UV trim arrays"));
    }
    let (cvs, knots, weights) = (flat.f(EDGEUSE_NURBS_CVS), flat.f(EDGEUSE_NURBS_KNOTS), flat.f(EDGEUSE_NURBS_WEIGHTS));
    let (mut cv, mut kn) = (0usize, 0usize);
    let mut out = Vec::with_capacity(n_edgeuses);
    for (&n, &o) in counts.iter().zip(orders) {
        let (n, o) = (count(n, "UV trim")?, count(o, "UV trim")?);
        if n == 0 || o == 0 {
            out.push(None);
            continue;
        }
        if o < 2 || n < o {
            return Err(invalid("UV trim order"));
        }
        if n > b::MAX_SPLINE_CONTROLS {
            // Longer than the record holds: the trim is left to be computed from its edge on the
            // face's surface (as an analytic face's is), which the export then checks against it.
            // A trim up to the record's cap is kept as SMLib gives it: SMLib writes a trim as cubic
            // Bézier pieces (3 · spans + 1 points), and the kernel builds only straight (u, v)
            // trims on a spline surface, so dropping a long curved one left its face out.
            cv += n;
            kn += n + o;
            out.push(None);
            continue;
        }
        let pts = cvs.get(2 * cv..2 * (cv + n)).ok_or_else(|| invalid("UV trim points"))?;
        let k = knots.get(kn..kn + n + o).ok_or_else(|| invalid("UV trim knots"))?.to_vec();
        let w = match weights {
            [] => vec![1.0; n],
            w => w.get(cv..cv + n).ok_or_else(|| invalid("UV trim weights"))?.to_vec(),
        };
        cv += n;
        kn += n + o;
        let pts = pts.as_chunks::<2>().0;
        out.push(Some(if w.iter().all(|x| *x == 1.0) {
            b::Curve2::Spline { knots: k, points: pts.to_vec() }
        } else {
            b::Curve2::RationalSpline { knots: k, homogeneous: pts.iter().zip(&w).map(|(p, w)| [p[0] * w, p[1] * w, *w]).collect() }
        }));
    }
    if 2 * cv != cvs.len() || kn != knots.len() {
        return Err(invalid("UV trim arrays: blocks do not cover them"));
    }
    Ok(out)
}

/// A trim along its edge, its parameter moved onto the edge record's ([`TrimMap`]): one whose
/// edgeuse runs against the edge (`same` false) reversed exactly (points reversed, knots
/// t ↦ −t, the inverse of how the arrays reverse it), then the knots mapped. SMLib
/// keeps a trim on its edge's interval; where the ends differ by the rounding of SMLib's own or
/// this remap (10⁻⁹ of the interval's magnitude, no floor: a micro edge on knots spanning 10⁻⁷
/// lies on [0, 6e-12]), or by more but at one point of the edge within its tolerance (`on_edge`:
/// a circle on its NURBS form ending a rounding past its trim's quarter line), every knot within
/// that of an end is that end, and the end spans left without length go with their control
/// points. Farther is an error naming the end, as is (worded apart) an interval of at most
/// `SM_EFF_ZERO` (10⁻¹², SMLib's absolute knot resolution: no trim fits on it).
fn mapped(
    trim: &b::Curve2,
    same: bool,
    [scale, offset]: [f64; 2],
    [t0, t1]: [f64; 2],
    on_edge: &dyn Fn(f64, f64) -> bool,
    carried_along_edge: &dyn Fn(&b::Curve2) -> bool,
) -> Res<b::Curve2> {
    fn along<T: Clone>(knots: &[f64], points: &[T], same: bool) -> (Vec<f64>, Vec<T>) {
        if same {
            return (knots.to_vec(), points.to_vec());
        }
        // By negation, exact: about the domain [a, b] (a + b − t) moved interior knots by an ulp
        // and, unless its ends were kept apart, a start at 4.3e-12 on a domain ending at 3e-4
        // came back 1e-20 lower, off the edge's curve, and the whole solid was refused.
        (knots.iter().rev().map(|t| -t).collect(), points.iter().rev().cloned().collect())
    }
    // The knots mapped, and the points with them: a knot within the slack of an end of the edge's
    // interval, inside or past it, is that end, and the end spans that leaves without length are
    // dropped with their control points (on an edgeuse against its edge the trim is reversed
    // first, so the issue's dead span sits inside the start as a run a rounding after it). SMLib can hand over a trim whose domain runs a rounding
    // past the edge's interval with a dead span there (knots `5 x4, 5.00000000003 x5` on an edge
    // ending at 5: the slot of a sloped bar, solidcraft#12365), or whose last interior knots lie
    // one ulp past its end knots. Moving the ends alone left a run of 9 knots at 5, or an
    // unordered vector, which the record refuses, and the body was lost. A basis function whose
    // support has no length is zero on the domain, so dropping its knot and point leaves the
    // curve on the edge as it was (exact where the dead span starts at a knot of multiplicity
    // degree + 1, within the slack otherwise).
    fn map<T: Clone>(
        k: Vec<f64>,
        points: Vec<T>,
        [scale, offset]: [f64; 2],
        [t0, t1]: [f64; 2],
        on_edge: &dyn Fn(f64, f64) -> bool,
        carried_along_edge: &dyn Fn(&b::Curve2) -> bool,
        build: &dyn Fn(&[f64], &[T]) -> b::Curve2,
    ) -> Res<(Vec<f64>, Vec<T>)> {
        // the largest knot before the remap, for its rounding below
        let unmapped = k.iter().fold(0.0_f64, |m, t| m.max(t.abs()));
        let k: Vec<f64> = k.into_iter().map(|t| scale * t + offset).collect();
        let n = points.len();
        let degree = k.len().checked_sub(n + 1).ok_or_else(|| invalid("UV trim knots"))?;
        let (a, z) = (at(&k, degree, "UV trim knots")?, at(&k, n, "UV trim knots")?);
        let trim_on = || format!("a UV trim on [{a}, {z}], its edge on [{t0}, {t1}]");
        if t1 - t0 <= 1e-12 {
            return Err(invalid(format!("{}: the edge's interval is no longer than SMLib's knot resolution (1e-12)", trim_on())));
        }
        // The remap's rounding: 1e-9 of the edge's parameter.
        let wide = 1e-9 * t0.abs().max(t1.abs());
        let quarter = 0.25 * (t1 - t0).abs();
        let mapped = snap(&k, &points, degree, [a, z], [t0, t1], wide, false, 0.0, on_edge, carried_along_edge, build)?;
        // Where that rounding is wider than the edge's whole interval (a parameter in the tens of
        // thousands, an edge 0.00002 long: a top face drafted down to 0.00002 wide on a block 60000
        // long), it snapped both ends of the trim onto its start, a domain without length the
        // record refuses. Only there the rounding is capped at a quarter of the interval, and a
        // knot inside the interval is a span of the trim, not a rounding of an end: it is an end
        // only within the remap's own rounding (`scale * t + offset` in floating point, and its
        // comparison with the end: a few units of rounding of their magnitudes), or between the
        // end and the trim's end knot. Every trim this rounding maps onto the edge's interval is
        // kept as it was, the short edges up to 4e-9 of their parameter included.
        let spans = |(k, points): &(Vec<f64>, Vec<T>)| k.get(degree) == Some(&t0) && k.get(points.len()) == Some(&t1);
        if wide <= quarter || spans(&mapped) {
            return Ok(mapped);
        }
        let remapped = 8.0 * f64::EPSILON * (unmapped * scale.abs() + offset.abs() + t0.abs().max(t1.abs()));
        snap(&k, &points, degree, [a, z], [t0, t1], quarter, true, remapped, on_edge, carried_along_edge, build)
    }

    /// The knots `k`, already remapped, snapped onto the edge's interval `[t0, t1]` with `rounding`
    /// as each end's rounding, for [`map`]: `capped`, a knot is an end only within `remapped` or
    /// between the end and the trim's end knot.
    #[allow(clippy::too_many_arguments)]
    fn snap<T: Clone>(
        k: &[f64],
        points: &[T],
        degree: usize,
        [a, z]: [f64; 2],
        [t0, t1]: [f64; 2],
        rounding: f64,
        capped: bool,
        remapped: f64,
        on_edge: &dyn Fn(f64, f64) -> bool,
        carried_along_edge: &dyn Fn(&b::Curve2) -> bool,
        build: &dyn Fn(&[f64], &[T]) -> b::Curve2,
    ) -> Res<(Vec<f64>, Vec<T>)> {
        let mut k = k.to_vec();
        // Each end's slack: the rounding, or the gap where it is one point of the edge (less
        // than a quarter of the interval, so the two ends' slacks never meet).
        let end = |x: f64, t: f64| {
            let gap = (x - t).abs();
            if gap <= rounding {
                Some(rounding)
            } else if gap < 0.25 * (t1 - t0).abs() && on_edge(x, t) {
                Some(gap * (1.0 + 1e-12) + rounding)
            } else {
                None
            }
        };
        let trim_on = || format!("a UV trim on [{a}, {z}], its edge on [{t0}, {t1}]");
        let (Some(s0), Some(s1)) = (end(a, t0), end(z, t1)) else {
            // SMLib gives the trim of an edge that runs further off its face than it tolerates
            // on the unit interval, whatever the edge's own parameter is (it reports it as
            // having no length): the same position along the edge, so the knots are carried
            // onto its interval, the ends exactly.
            // Only where each end that is not the edge's is far from it (a quarter of the interval,
            // as for `end`: a rounding or a point within tolerance short of it is refused as
            // before), and the edge is not a micro edge, whose [0, 1] trim stays refused. The
            // carried trim is then checked against the edge ([`along_edge`]): a [0, 1] trim that is
            // not the edge's own unit trim is refused as before.
            let far = |x: f64, t: f64| end(x, t).is_some() || (x - t).abs() >= 0.25 * (t1 - t0).abs();
            if a == 0.0 && z == 1.0 && t1 - t0 > 1e-6 && far(a, t0) && far(z, t1) {
                let mut carried: Vec<f64> = k.iter().map(|x| t0 * (1.0 - *x) + t1 * *x).collect();
                let mut points = points.to_vec();
                solidcore_ops::pcurve::drop_unsupported_knots(degree, &mut carried, &mut points);
                if carried_along_edge(&build(&carried, &points)) {
                    return Ok((carried, points));
                }
            }
            // Which ends: more than a rounding apart and not one point of the edge.
            let off: Vec<String> = [("start", a, t0), ("end", z, t1)]
                .into_iter()
                .filter(|(_, x, t)| end(*x, *t).is_none())
                .map(|(which, x, t)| format!("its {which} {} from the edge's", (x - t).abs()))
                .collect();
            return Err(invalid(format!(
                "{}: {}, more than a rounding and not at one point of the edge within its tolerance",
                trim_on(),
                off.join(" and ")
            )));
        };
        // A knot within the rounding of an end is that end, and so is one past the end on the
        // side the trim runs over it, up to the trim's end; a knot inside the edge's interval
        // farther than the rounding stays (moving it would change the curve).
        let snaps = |x: f64, t: f64, end: f64, slack: f64| {
            if capped {
                (x - t).abs() <= remapped || ((x - t) * (end - t) > 0.0 && (x - t).abs() <= (end - t).abs() + remapped)
            } else {
                (x - t).abs() <= rounding || ((x - t) * (end - t) > 0.0 && (x - t).abs() <= slack)
            }
        };
        for x in &mut k {
            if snaps(*x, t0, a, s0) {
                *x = t0;
            } else if snaps(*x, t1, z, s1) {
                *x = t1;
            }
        }
        // The end spans left without length, and any the map's rounding closed inside.
        let mut points = points.to_vec();
        solidcore_ops::pcurve::drop_unsupported_knots(degree, &mut k, &mut points);
        Ok((k, points))
    }
    Ok(match trim {
        b::Curve2::Spline { knots, points } => {
            let (k, points) = along(knots, points, same);
            let build = |knots: &[f64], points: &[[f64; 2]]| b::Curve2::Spline { knots: knots.to_vec(), points: points.to_vec() };
            let (knots, points) = map(k, points, [scale, offset], [t0, t1], on_edge, carried_along_edge, &build)?;
            b::Curve2::Spline { knots, points }
        }
        b::Curve2::RationalSpline { knots, homogeneous } => {
            let (k, homogeneous) = along(knots, homogeneous, same);
            let build =
                |knots: &[f64], homogeneous: &[[f64; 3]]| b::Curve2::RationalSpline { knots: knots.to_vec(), homogeneous: homogeneous.to_vec() };
            let (knots, homogeneous) = map(k, homogeneous, [scale, offset], [t0, t1], on_edge, carried_along_edge, &build)?;
            b::Curve2::RationalSpline { knots, homogeneous }
        }
    })
}

/// Whether `trim`, as the arrays carry it, stays within `reach` on its face's `surface` from the
/// edge record's parameter `t`, the edge's start or end, to its own end past it
/// ([`solidcore_ops::pcurve::trim_overhang_within`]): `t` taken back through the [`TrimMap`] and,
/// on a use against its edge (`same` false), through t ↦ −t, where the edge's start is the trim's
/// last end.
fn overhang_within(trim: &b::Curve2, surface: &b::Surface, same: bool, [scale, offset]: [f64; 2], start: bool, t: f64, reach: f64) -> bool {
    let at = (t - offset) / scale;
    solidcore_ops::pcurve::trim_overhang_within(trim, surface, start == same, if same { at } else { -at }, reach)
}

/// Whether `trim`, on the edge's interval, lies along the edge: at its ends and four interior
/// parameters, evenly spaced, the face's `surface` at the trim's point is the edge `curve`'s point
/// at the same parameter, within `reach` (the edge's tolerance). False where any of them cannot be
/// evaluated.
fn along_edge(trim: &b::Curve2, surface: &b::Surface, curve: Option<&solidcore_ops::pcurve::EdgePointEval>, [t0, t1]: [f64; 2], reach: f64) -> bool {
    let Some(curve) = curve else { return false };
    const STEPS: u8 = 5;
    let ts: Vec<f64> = (0..=STEPS).map(|i| if i == STEPS { t1 } else { t0 + (t1 - t0) * f64::from(i) / f64::from(STEPS) }).collect();
    let Some(uvs) = ts.iter().map(|t| solidcore_ops::pcurve::eval(trim, *t)).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let Some(on_face) = solidcore_ops::pcurve::surface_points(surface, &uvs) else {
        return false;
    };
    ts.iter().zip(&on_face).all(|(t, p)| match curve.point(*t) {
        Some(q) => (0..3).map(|c| (p[c] - q[c]).det_powi(2)).sum::<f64>().sqrt() <= reach,
        None => false,
    })
}

/// A domain side or an edge's interval moved onto the natural range where it overshoots it by
/// rounding (a sphere's latitudes, a cone's apex, a NURBS edge's end knots).
fn onto(r: [f64; 2], natural: b::Natural) -> [f64; 2] {
    match natural {
        b::Natural::Range(lo, hi) => {
            let slack = 1e-12 * (1.0 + r[0].abs().max(r[1].abs()));
            let snap = |x: f64| {
                if x < lo && x >= lo - slack {
                    lo
                } else if x > hi && x <= hi + slack {
                    hi
                } else {
                    x
                }
            };
            [snap(r[0]), snap(r[1])]
        }
        b::Natural::Periodic => r,
    }
}

// ---- The mapping ----------------------------------------------------------------------------

/// One face before renumbering: loops relative to the record's normal, as (edge, forward).
#[derive(Clone)]
struct Face {
    /// The NURBS form the face's (u, v) are on (`FACE_NURBS_FORM`), when it differs from `surface`.
    nurbs: Option<b::Surface>,
    surface: b::Surface,
    domain: [[f64; 2]; 2],
    /// SMLib's natural normal is the record's.
    agrees: bool,
    loops: Vec<Loop>,
    /// The array edgeuse record of each use, loop by loop as `loops` (none for a vertex loop).
    records: Vec<Vec<usize>>,
    /// Each use's pcurve, SMLib's own UV trim on the record's parameters, loop by loop as
    /// `loops`: on a B-spline face, for an edge whose record's parameter is an affine image of
    /// SMLib's; none elsewhere.
    given: Vec<Vec<Option<b::Curve2>>>,
}

#[derive(Clone)]
enum Loop {
    Edges(Vec<(u32, bool)>),
    Vertex(u32),
}

/// One edge before renumbering, along its record's parameter.
#[derive(Clone)]
struct Edge {
    curve: b::Curve,
    /// The NURBS form the edge's parameter is on (`EDGE_NURBS_FORM`), when it differs from `curve`.
    nurbs: Option<b::Curve>,
    interval: [f64; 2],
    vertices: [u32; 2],
    /// The record's parameter runs against SMLib's edge direction.
    reversed: bool,
    /// How SMLib's UV trims of this edge map onto the record's parameter.
    trim_map: TrimMap,
    /// How far the curve was moved to bring it within the record's size limit, proved by
    /// [`long_spline`]: added to the edge's tolerance.
    grown: f64,
}

/// The schema 4 B-rep of SMLib's flat arrays: mapped, renumbered canonically and validated.
pub fn native(arrays: &Arrays) -> Res<(b::Brep, Report)> {
    native_ordered(arrays).map(|(brep, report, _)| (brep, report))
}

/// [`native`], with the canonical place of each array face and edge.
fn native_ordered(arrays: &Arrays) -> Res<(b::Brep, Report, Order)> {
    let flat = View(arrays);
    let mut report = Report::default();
    if arrays.ints.values().map(Vec::len).chain(arrays.reals.values().map(Vec::len)).any(|n| n > flat::MAX_LEN) {
        return Err(invalid("array too long"));
    }

    // Tolerances exactly as SMLib gives them: each edge's and vertex's own, the body's the smallest
    // of them (only what needs more carries more). Without per-item tolerances, every tolerance is
    // the largest SMLib reports for the body. Nothing of ours is added: the record's tolerances go
    // back into SMLib, which makes its approximations to them.
    let largest = match flat.f(TOLERANCE) {
        [t] if t.is_finite() && *t > 0.0 => *t,
        _ => return Err(invalid("tolerance")),
    };
    let own = |id: i32, n: usize| -> Res<Option<Vec<f64>>> {
        match flat.f(id) {
            [] => Ok(None),
            t if t.len() == n && t.iter().all(|x| x.is_finite() && *x > 0.0) => Ok(Some(t.to_vec())),
            _ => Err(invalid("edge or vertex tolerances")),
        }
    };
    let n_vertex_points = flat.f(VERTEX_POSITION).len() / 3;
    let edge_tolerances = own(EDGE_TOLERANCE, flat.i(EDGE_CURVE_TYPE).len())?;
    let vertex_tolerances = own(VERTEX_TOLERANCE, n_vertex_points)?;
    let tolerance = match (&edge_tolerances, &vertex_tolerances) {
        (Some(e), Some(v)) => e.iter().chain(v).copied().fold(largest, f64::min),
        _ => largest,
    };
    let tolerances = Tolerances { body: tolerance, edges: edge_tolerances, vertices: vertex_tolerances };

    // Topology blocks.
    let n_faceuses = flat.i(FACEUSE_FACE).len();
    let n_faces = flat.i(FACE_LOOP_COUNT).len();
    let n_loops = flat.i(LOOP_EDGEUSE_COUNT).len();
    let n_edgeuses = flat.i(EDGEUSE_EDGE).len();
    let n_edges = flat.i(EDGE_CURVE_TYPE).len();
    let n_vertices = flat.f(VERTEX_POSITION).len() / 3;
    if flat.f(VERTEX_POSITION).len() != 3 * n_vertices
        || flat.i(FACEUSE_ORIENTATION).len() != n_faceuses
        || flat.i(EDGEUSE_ORIENTATION).len() != n_edgeuses
        || flat.i(LOOP_VERTEX).len() != n_loops
        || flat.i(EDGE_VERTICES).len() != 2 * n_edges
    {
        return Err(invalid("array lengths"));
    }
    // How many shells there are is not capped, as in `Brep::validate_built`: these arrays are a body
    // already in memory, and `b::MAX_SHELLS` bounds a record from outside the kernel. Loose sheets on
    // their way into a sew are a shell each, thousands for a large Form (#38761).
    let n_shells = flat.i(SHELL_FACEUSE_COUNT).len();
    if flat.i(SHELL_WIRE_EDGE_COUNT).len() != n_shells || flat.i(SHELL_POINT_TYPE).len() != n_shells {
        return Err(invalid("shell arrays"));
    }
    if flat.i(SHELL_WIRE_EDGE_COUNT).iter().any(|c| *c != 0) || flat.i(SHELL_POINT_TYPE).iter().any(|c| *c != 0) {
        return Err(unsupported("wire and point shells from SMLib"));
    }
    let region_shells = blocks(flat.i(REGION_SHELL_COUNT), n_shells, "region shells")?;
    if region_shells.is_empty() || flat.i(REGION_TYPE).len() != region_shells.len() {
        return Err(invalid("regions"));
    }
    let shell_faceuses = blocks(flat.i(SHELL_FACEUSE_COUNT), n_faceuses, "shell faceuses")?;
    let face_loops = blocks(flat.i(FACE_LOOP_COUNT), n_loops, "face loops")?;
    let loop_edgeuses = blocks(flat.i(LOOP_EDGEUSE_COUNT), n_edgeuses, "loop edgeuses")?;

    // Edges along their records' parameters.
    let (records, kept) = curves(flat, n_edges)?;
    report.nurbs_edges = kept;
    let mut edges = Vec::with_capacity(n_edges);
    for (e, (curve, nurbs, [a, z], trim_map)) in records.into_iter().enumerate() {
        if !(a.is_finite() && z.is_finite()) || a == z {
            return Err(invalid("edge interval"));
        }
        let start = index(idx(at(flat.i(EDGE_VERTICES), 2 * e, "edge vertices")?, n_vertices, "edge vertex")?)?;
        let end = index(idx(at(flat.i(EDGE_VERTICES), 2 * e + 1, "edge vertices")?, n_vertices, "edge vertex")?)?;
        let reversed = a > z;
        // A trace with more control points than the record holds is reduced by knot removal, to
        // within half the edge's tolerance, which its tolerance then grows by. Its ends, at the
        // edge's interval, are kept where they are.
        // Half is a chosen share, not a derived bound: the edge's tolerance (`reach`) is grown by the
        // proved deviation (`grown`, at most `reach / 2`), so it ends at most 1.5 times what SMLib
        // reported and the reduction can never double it.
        let reach = tolerances.edges.as_ref().and_then(|t| t.get(e)).copied().unwrap_or(tolerance);
        let long_spline::Reduced { curve, nurbs, bound: grown } = long_spline::within_cap(curve, nurbs, [a, z], reach / 2.0)?;
        edges.push(Edge {
            grown,
            curve,
            nurbs,
            interval: if reversed { [z, a] } else { [a, z] },
            vertices: if reversed { [end, start] } else { [start, end] },
            reversed,
            trim_map,
        });
    }

    // Faces: loops as SMLib keeps them, then turned where SMLib's normal is not the record's.
    let surfaces = surfaces(flat, n_faces)?;
    let trims = trims(flat, n_edgeuses)?;
    let range = flat.f(FACE_RANGE);
    if range.len() != 4 * n_faces {
        return Err(invalid("face ranges"));
    }
    let mut faces = Vec::with_capacity(n_faces);
    for (f, ((surface, nurbs), loops)) in surfaces.into_iter().zip(&face_loops).enumerate() {
        let r = range.get(4 * f..4 * f + 4).ok_or_else(|| invalid("face range"))?;
        // A face with a NURBS form is parameterised on it: its range and trims are that NURBS's.
        let params = nurbs.as_ref().unwrap_or(&surface);
        let natural = solidcore_ops::label::surface_natural(params);
        let domain = [onto([r[0], r[2]], natural[0]), onto([r[1], r[3]], natural[1])];
        // SMLib's own trims are taken where the arrays carry them: B-spline faces, NURBS forms, and
        // planes (mapped onto the plane's own (u, v) by the export).
        let spline = matches!(params, b::Surface::Spline { .. } | b::Surface::RationalSpline { .. } | b::Surface::Plane { .. });
        let mut out = Vec::with_capacity(loops.len());
        let mut records = Vec::with_capacity(loops.len());
        let mut given = Vec::with_capacity(loops.len());
        for l in loops.clone() {
            let uses = loop_edgeuses.get(l).ok_or_else(|| invalid("loop"))?;
            if uses.is_empty() {
                let v = idx(at(flat.i(LOOP_VERTEX), l, "loop vertex")?, n_vertices, "loop vertex")?;
                out.push(Loop::Vertex(index(v)?));
                records.push(Vec::new());
                given.push(Vec::new());
                continue;
            }
            let mut l = Vec::with_capacity(uses.len());
            let mut g = Vec::with_capacity(uses.len());
            records.push(uses.clone().collect());
            for u in uses.clone() {
                let e = idx(at(flat.i(EDGEUSE_EDGE), u, "edgeuse")?, n_edges, "edgeuse edge")?;
                let same = at(flat.i(EDGEUSE_ORIENTATION), u, "edgeuse")? == 1;
                let edge = edges.get(e).ok_or_else(|| invalid("edge"))?;
                l.push((index(e)?, same != edge.reversed));
                let trim = trims.get(u).ok_or_else(|| invalid("edgeuse"))?.as_ref();
                g.push(match (spline, edge.trim_map, trim) {
                    (true, Some(map), Some(trim)) => {
                        // The edge's points at two of its parameters lie within its tolerance.
                        let curve = edge.nurbs.as_ref().unwrap_or(&edge.curve);
                        // The curve is the reduced one: within the edge's tolerance grown by the reduction.
                        let reach = tolerances.edges.as_ref().and_then(|t| t.get(e)).copied().unwrap_or(tolerance) + edge.grown;
                        let evaluator = solidcore_ops::pcurve::EdgePointEval::new(curve);
                        let on_edge = |s: f64, t: f64| match evaluator.as_ref().map(|c| (c.point(s), c.point(t))) {
                            Some((Some(p), Some(q))) => (0..3).map(|c| (p[c] - q[c]).det_powi(2)).sum::<f64>().sqrt() <= reach,
                            // The trim runs past the end of the edge's spline, which has no point there: the
                            // same distance, on the face along the trim, which has both.
                            Some((None, Some(_))) => overhang_within(trim, params, same, map, t == edge.interval[0], t, reach),
                            _ => false,
                        };
                        let carried_along_edge = |carried: &b::Curve2| along_edge(carried, params, evaluator.as_ref(), edge.interval, reach);
                        Some(mapped(trim, same, map, edge.interval, &on_edge, &carried_along_edge)?)
                    }
                    _ => None,
                });
            }
            out.push(Loop::Edges(l));
            given.push(g);
        }
        faces.push(Face { nurbs, surface, domain, agrees: true, loops: out, records, given });
    }
    for face in &mut faces {
        if outer_is_clockwise(face, &edges, largest)? {
            face.agrees = false;
            for l in &mut face.loops {
                if let Loop::Edges(uses) = l {
                    uses.reverse();
                    uses.iter_mut().for_each(|u| u.1 = !u.1);
                }
            }
            face.records.iter_mut().for_each(|r| r.reverse());
            face.given.iter_mut().for_each(|g| g.reverse());
            report.reversed_faces += 1;
        }
    }

    // Shells: SMLib's two runtime sides of a closed boundary become one record, its faces as the
    // side in the region that is not material uses them.
    let material = |r: usize| r > 0 && flat.i(REGION_TYPE).get(r) == Some(&0);
    let any_material = (0..region_shells.len()).any(material);
    let is_outer = |shell: usize, reg: usize| reg > 0 && region_shells.get(reg).is_some_and(|b| b.start == shell);
    let mut region_of = vec![0usize; n_shells];
    for (r, shells) in region_shells.iter().enumerate() {
        for s in shells.clone() {
            if let Some(slot) = region_of.get_mut(s) {
                *slot = r;
            }
        }
    }
    let faceuse = |fu: usize| -> Res<(usize, bool)> {
        Ok((idx(at(flat.i(FACEUSE_FACE), fu, "faceuse")?, n_faces, "faceuse face")?, at(flat.i(FACEUSE_ORIENTATION), fu, "faceuse")? == 1))
    };
    let mut face_uses: Vec<Vec<(usize, bool)>> = vec![Vec::new(); n_faces];
    for (s, uses) in shell_faceuses.iter().enumerate() {
        for fu in uses.clone() {
            let (f, same) = faceuse(fu)?;
            face_uses.get_mut(f).ok_or_else(|| invalid("face"))?.push((s, same));
        }
    }
    // Each record shell is one closed boundary of material: the faces of one runtime shell on the
    // material side, as the empty side uses them. Solids touching along an edge or at a vertex
    // share their empty side's runtime shell but not their material side's, so each gets its own
    // record shell (the edges and vertices they share are split below). A sheet's one shell holds
    // both uses of each face: the `same` one is kept.
    let mut groups: Vec<Group> = Vec::new();
    let mut omitted_faces: HashSet<usize> = HashSet::new();
    for (s, uses) in shell_faceuses.iter().enumerate() {
        for fu in uses.clone() {
            let (f, same) = faceuse(fu)?;
            let key = match face_uses.get(f).map(Vec::as_slice) {
                Some([(a, _), (b, _)]) if a == b => {
                    if !same {
                        continue;
                    }
                    Side::Sheet(*a)
                }
                Some([(a, _), (b, _)]) => {
                    let other = if *a == s { *b } else { *a };
                    let (here, there) = (region_of.get(s).copied().unwrap_or(0), region_of.get(other).copied().unwrap_or(0));
                    match (material(here), material(there)) {
                        (false, true) => Side::Closed(other),
                        (true, false) => continue,
                        (false, false) if !any_material => match (is_outer(s, here), is_outer(other, there)) {
                            (false, true) => Side::Closed(other),
                            (true, false) => continue,
                            (true, true) => return Err(unsupported("a face between two bounded void regions")),
                            (false, false) => {
                                omitted_faces.insert(f);
                                continue;
                            }
                        },
                        (false, false) => {
                            omitted_faces.insert(f);
                            continue;
                        }
                        _ => return Err(unsupported("a face between two material regions")),
                    }
                }
                _ => return Err(invalid("a face without its two uses")),
            };
            let agrees = faces.get(f).ok_or_else(|| invalid("face"))?.agrees;
            let at = match groups.iter().position(|g| g.side == key) {
                Some(at) => at,
                None => {
                    groups.push(Group { side: key, empty: Vec::new(), faces: Vec::new(), from: Vec::new() });
                    groups.len() - 1
                }
            };
            let group = groups.get_mut(at).ok_or_else(|| invalid("shell"))?;
            if !group.empty.contains(&s) {
                group.empty.push(s);
            }
            group.faces.push((index(f)?, same == agrees));
            group.from.push(s);
        }
    }
    let mut regions = match record_regions(&region_shells, &region_of, &groups, material) {
        Err(refused @ ExportError::Unsupported(_)) => {
            if !part_pockets(&mut groups, &region_of, &faces)? {
                return Err(refused);
            }
            record_regions(&region_shells, &region_of, &groups, material)?
        }
        other => other?,
    };
    let shells: Vec<Vec<(u32, bool)>> = groups.into_iter().map(|g| g.faces).collect();
    // Shells renumbered in first appearance walking the regions.
    let mut order: Vec<u32> = Vec::new();
    for r in &regions {
        for s in &r.shells {
            if !order.contains(s) {
                order.push(*s);
            }
        }
    }
    let renumber: HashMap<u32, u32> = order.iter().enumerate().map(|(new, old)| Ok((*old, index(new)?))).collect::<Res<_>>()?;
    for r in &mut regions {
        r.shells.iter_mut().for_each(|s| *s = renumber.get(s).copied().unwrap_or(*s));
    }
    let shells: Vec<Vec<(u32, bool)>> = order.iter().filter_map(|s| shells.get(*s as usize).cloned()).collect();

    // Round each edge: SMLib's radial order of its uses, and the side of each face the material
    // is on, which say which faces bound the same material where a solid touches itself.
    let material_same =
        face_uses.iter().map(|uses| uses.iter().find(|(s, _)| material(region_of.get(*s).copied().unwrap_or(0))).map(|(_, same)| *same)).collect();
    let radial = radial(flat, n_edgeuses, n_edges, material_same)?;

    let parts = Parts { faces, edges, shells, regions, radial, omitted_faces };
    let made = match canonical(parts.clone(), n_vertices, flat, &tolerances) {
        // SMLib's own tolerance for an edge or vertex can understate what its approximated
        // geometry needs here (a blend's end curve 2.3e-5 mm off its plane at 2e-5): then the
        // largest SMLib reports for the body, everywhere, as without per-edge tolerances.
        Err(e) if tolerances.edges.is_some() || tolerances.vertices.is_some() => {
            let uniform = Tolerances { body: largest, edges: None, vertices: None };
            canonical(parts, n_vertices, flat, &uniform).map_err(|_| e)
        }
        other => other,
    };
    made.map(|(brep, order, split)| {
        report.split_edges = split;
        (brep, report, order)
    })
}

/// Which runtime shell a record shell is made from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    /// The enclosed side of a closed boundary (a material region, or an enclosed void region of
    /// an all-void closed sheet).
    Closed(usize),
    /// A sheet's one shell, both uses of each face in it.
    Sheet(usize),
}

/// One record shell: its runtime shell, the runtime shells on its empty side, and its faces as
/// the empty side uses them.
struct Group {
    side: Side,
    empty: Vec<usize>,
    faces: Vec<(u32, bool)>,
    /// The empty runtime shell each of `faces` is used from.
    from: Vec<usize>,
}

/// Closed pockets of empty space that one boundary of material faces together (two cavities
/// that share an edge: the material keeps one shell round both, each pocket its own), given a
/// record shell each: every group facing bounded regions only, whose faces from each region
/// close up by themselves (each edge used an even number of times), is parted by region.
/// Whether any was.
fn part_pockets(groups: &mut Vec<Group>, region_of: &[usize], faces: &[Face]) -> Res<bool> {
    let mut parted = Vec::new();
    let mut any = false;
    for g in groups.drain(..) {
        let mut parts: Vec<(usize, Group)> = Vec::new();
        for (&face, &s) in g.faces.iter().zip(&g.from) {
            let region = *region_of.get(s).ok_or_else(|| invalid("shell region"))?;
            let slot = if let Some(slot) = parts.iter().position(|p| p.0 == region) {
                slot
            } else {
                parts.push((region, Group { side: g.side, empty: Vec::new(), faces: Vec::new(), from: Vec::new() }));
                parts.len().checked_sub(1).ok_or_else(|| invalid("shell"))?
            };
            let part = &mut parts.get_mut(slot).ok_or_else(|| invalid("shell"))?.1;
            if !part.empty.contains(&s) {
                part.empty.push(s);
            }
            part.faces.push(face);
            part.from.push(s);
        }
        let mut closed = parts.len() > 1 && parts.iter().all(|p| p.0 != 0);
        for (_, part) in &parts {
            let mut odd = HashSet::new();
            for &(f, _) in &part.faces {
                for l in &faces.get(f as usize).ok_or_else(|| invalid("face"))?.loops {
                    let Loop::Edges(uses) = l else { continue };
                    for &(e, _) in uses {
                        if !odd.remove(&e) {
                            odd.insert(e);
                        }
                    }
                }
            }
            closed &= odd.is_empty();
        }
        if closed {
            any = true;
            parted.extend(parts.into_iter().map(|p| p.1));
        } else {
            parted.push(g);
        }
    }
    *groups = parted;
    Ok(any)
}

/// The record's regions, each listing its record shells (`groups` by index), outer first.
///
/// A material region is SMLib's own. An empty one is too, except where solids touch along a
/// closed chain of edges round a pocket of empty space (a loft whose wide end is flush with a
/// block's sides cuts the slab above it loose): SMLib keeps the pocket as a void of its own,
/// bounded by faces of more than one solid, or of one solid on both sides of where it touches
/// itself. The record splits what the solids share, so no shell bounds the pocket on its own:
/// each solid's one closed boundary faces both the pocket and the empty space round the solids,
/// and the pocket is part of that space. Empty regions a solid's boundary faces together are one
/// record region: the infinite region where it is among them, otherwise the void whose outer
/// shell bounds it alone (its solids face no other region of the set).
fn record_regions(
    region_shells: &[std::ops::Range<usize>],
    region_of: &[usize],
    groups: &[Group],
    material: impl Fn(usize) -> bool,
) -> Res<Vec<b::Region>> {
    let n = region_shells.len();
    let region = |s: usize| region_of.get(s).copied().ok_or_else(|| invalid("shell region"));
    // The empty regions each solid's boundary faces, joined (each set's root its lowest region).
    let mut root: Vec<usize> = (0..n).collect();
    fn find(root: &[usize], mut r: usize) -> usize {
        while let Some(&up) = root.get(r).filter(|up| **up != r) {
            r = up;
        }
        r
    }
    for g in groups {
        let mut it = g.empty.iter();
        let Some(&first) = it.next() else { continue };
        let mut a = find(&root, region(first)?);
        for &s in it {
            let b = find(&root, region(s)?);
            let (lo, hi) = (a.min(b), a.max(b));
            if let Some(slot) = root.get_mut(hi) {
                *slot = lo;
            }
            a = lo;
        }
    }
    let set: Vec<usize> = (0..n).map(|r| find(&root, r)).collect();
    // A region's outer runtime shell bounds it alone when every solid it faces faces no region
    // but this one.
    let alone = |r: usize| -> Res<bool> {
        let Some(outer) = region_shells.get(r).and_then(|b| (b.start < b.end).then_some(b.start)) else { return Ok(false) };
        for g in groups.iter().filter(|g| g.empty.contains(&outer)) {
            for &s in &g.empty {
                if region(s)? != r {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    };
    // The record region of each set of empty regions.
    let mut kept = vec![None; n];
    for r in 0..n {
        let s = set.get(r).copied().unwrap_or(r);
        if material(r) || s != r {
            continue;
        }
        let members: Vec<usize> = (0..n).filter(|q| set.get(*q) == Some(&r)).collect();
        let keep = if members.len() == 1 || members.contains(&0) {
            r
        } else {
            let mut candidates = Vec::new();
            for &q in &members {
                if alone(q)? {
                    candidates.push(q);
                }
            }
            match candidates.as_slice() {
                [q] => *q,
                _ => return Err(unsupported("solids touching round pockets of empty space that no one shell bounds")),
            }
        };
        if let Some(slot) = kept.get_mut(r) {
            *slot = Some(keep);
        }
    }
    let mut regions = Vec::with_capacity(n);
    for (r, block) in region_shells.iter().enumerate() {
        let mut listed: Vec<u32> = Vec::new();
        let list = |s: usize, listed: &mut Vec<u32>| -> Res<()> {
            for (g, group) in groups.iter().enumerate() {
                let here = match group.side {
                    Side::Closed(m) => m == s || group.empty.contains(&s),
                    Side::Sheet(a) => a == s,
                };
                let id = index(g)?;
                if here && !listed.contains(&id) {
                    listed.push(id);
                }
            }
            Ok(())
        };
        if material(r) {
            for s in block.clone() {
                list(s, &mut listed)?;
            }
        } else {
            let s = set.get(r).copied().unwrap_or(r);
            if kept.get(s).copied().flatten() != Some(r) {
                continue;
            }
            // This region's shells first, its outer shell the record region's, then the pockets'.
            let members = std::iter::once(r).chain((0..n).filter(|q| *q != r && set.get(*q) == Some(&s)));
            for q in members {
                for s in region_shells.get(q).cloned().unwrap_or_default() {
                    list(s, &mut listed)?;
                }
            }
        }
        if r > 0 && !material(r) && listed.is_empty() {
            continue;
        }
        regions.push(b::Region { shells: listed, void: r > 0 && !material(r) });
    }
    Ok(regions)
}

/// The mapped records before renumbering.
#[derive(Clone)]
struct Parts {
    faces: Vec<Face>,
    edges: Vec<Edge>,
    shells: Vec<Vec<(u32, bool)>>,
    regions: Vec<b::Region>,
    radial: Option<Radial>,
    omitted_faces: HashSet<usize>,
}

/// SMLib's order of the faces round each edge (`EDGEUSE_NEXT_RADIAL`, `EDGEUSE_RADIAL_ENTRY`),
/// read where the arrays have it. Each edgeuse record is a face's two sides along the edge; a
/// right-hand traversal round the edge meets one side of each record, then its other side, then
/// the next record. Between two records lies one sector of space round the edge, empty or
/// material.
#[derive(Clone)]
struct Radial {
    /// The next record round the edge.
    next: Vec<usize>,
    /// The traversal enters the record from its face's `same` side (SMLib's top edgeuse, the
    /// one on the faceuse the surface normal points out of) and leaves from the other.
    top_entry: Vec<bool>,
    /// Per array face: whether the material is on its `same` side; none for a face with no
    /// material on either side (a sheet's).
    material_same: Vec<Option<bool>>,
}

/// The radial arrays, checked: in range, entries 0 or 1, each edge's records one cycle or more.
/// None where the arrays have neither (the export of a library without them).
fn radial(flat: View, n_edgeuses: usize, n_edges: usize, material_same: Vec<Option<bool>>) -> Res<Option<Radial>> {
    let (next, entry) = (flat.i(EDGEUSE_NEXT_RADIAL), flat.i(EDGEUSE_RADIAL_ENTRY));
    if next.is_empty() && entry.is_empty() {
        return Ok(None);
    }
    if next.len() != n_edgeuses || entry.len() != n_edgeuses {
        return Err(invalid("radial arrays"));
    }
    let edge = flat.i(EDGEUSE_EDGE).iter().map(|e| idx(*e, n_edges, "edgeuse edge")).collect::<Res<Vec<_>>>()?;
    let next = next.iter().map(|n| idx(*n, n_edgeuses, "next radial edgeuse")).collect::<Res<Vec<_>>>()?;
    // Each record is some record's next (the lists are cycles), on its own edge.
    let mut reached = vec![false; n_edgeuses];
    for (u, n) in next.iter().enumerate() {
        let slot = reached.get_mut(*n).ok_or_else(|| invalid("next radial edgeuse"))?;
        if *slot || edge.get(u) != edge.get(*n) {
            return Err(invalid("a radial list that is not a cycle round its edge"));
        }
        *slot = true;
    }
    let top_entry = entry
        .iter()
        .map(|x| match x {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("radial entry")),
        })
        .collect::<Res<Vec<_>>>()?;
    Ok(Some(Radial { next, top_entry, material_same }))
}

/// The record in canonical order: faces in first appearance through the shells, edges through
/// the faces (a face whose first oriented face is reversed walked backwards), vertices through
/// the edges and then the vertex loops, with each face's pcurves; validated. With it, the
/// canonical index of each array face and edge.
/// The record's tolerances: the body's, and each array edge's and vertex's own where given.
struct Tolerances {
    body: f64,
    edges: Option<Vec<f64>>,
    vertices: Option<Vec<f64>>,
}

impl Tolerances {
    fn edge(&self, e: usize) -> f64 {
        self.edges.as_ref().and_then(|t| t.get(e)).copied().unwrap_or(self.body)
    }

    fn vertex(&self, v: usize) -> f64 {
        self.vertices.as_ref().and_then(|t| t.get(v)).copied().unwrap_or(self.body)
    }
}

fn canonical(parts: Parts, n_vertices: usize, flat: View, tolerances: &Tolerances) -> Res<(b::Brep, Order, usize)> {
    let tolerance = tolerances.body;
    let Parts { mut faces, mut edges, shells, regions, radial, omitted_faces } = parts;
    let n_edges = edges.len();
    // A copy made by the splits keeps the tolerance of the array edge or vertex it copies.
    let (mut edge_source, vertex_source) = split_shared(&mut faces, &mut edges, &shells, n_vertices)?;
    let split = split_touching(&mut faces, &mut edges, &mut edge_source, radial.as_ref(), &shells)?;
    let n_vertices = vertex_source.len();
    let mut face_new: Vec<Option<u32>> = vec![None; faces.len()];
    let (mut face_order, mut direction) = (Vec::new(), Vec::new());
    for shell in &shells {
        for &(f, forward) in shell {
            let slot = face_new.get_mut(f as usize).ok_or_else(|| invalid("face"))?;
            if slot.is_none() {
                *slot = Some(index(face_order.len())?);
                face_order.push(f);
                direction.push(forward);
            }
        }
    }
    for (f, mapped) in face_new.iter().enumerate() {
        if mapped.is_none() && !omitted_faces.contains(&f) {
            return Err(invalid("a face no shell uses"));
        }
    }
    let mut edge_new: Vec<Option<u32>> = vec![None; edges.len()];
    let mut edge_order = Vec::new();
    let mut edge_uses: Vec<Vec<b::EdgeUseRef>> = Vec::new();
    for (fi, (&f, &forward)) in face_order.iter().zip(&direction).enumerate() {
        let face = faces.get(f as usize).ok_or_else(|| invalid("face"))?;
        for (li, l) in face.loops.iter().enumerate() {
            let Loop::Edges(uses) = l else { continue };
            let n = uses.len();
            for k in 0..n {
                let p = if forward { k } else { n - 1 - k };
                let &(e, fwd) = uses.get(p).ok_or_else(|| invalid("loop"))?;
                let slot = edge_new.get_mut(e as usize).ok_or_else(|| invalid("edge"))?;
                let id = match slot {
                    Some(id) => *id,
                    None => {
                        let id = index(edge_order.len())?;
                        *slot = Some(id);
                        edge_order.push(e);
                        edge_uses.push(Vec::new());
                        id
                    }
                };
                let at = b::EdgeUseRef { face: index(fi)?, r#loop: index(li)?, position: index(p)?, upper: !fwd };
                edge_uses.get_mut(id as usize).ok_or_else(|| invalid("edge"))?.push(at);
            }
        }
    }
    let mut omitted_edges: HashSet<usize> = HashSet::new();
    for &f in &omitted_faces {
        if let Some(face) = faces.get(f) {
            for l in &face.loops {
                let Loop::Edges(uses) = l else { continue };
                for &(e, _) in uses {
                    let e = e as usize;
                    if edge_new.get(e).copied().flatten().is_none() {
                        omitted_edges.insert(e);
                    }
                }
            }
        }
    }
    for (e, mapped) in edge_new.iter().enumerate() {
        if mapped.is_none() && !omitted_edges.contains(&e) {
            return Err(unsupported("wire edges from SMLib"));
        }
    }
    if edge_uses.iter().any(|u| u.len() > 2) {
        return Err(unsupported("a solid touching itself along an edge"));
    }
    let mut vertex_new: Vec<Option<u32>> = vec![None; n_vertices];
    let mut vertex_order = Vec::new();
    let mut visit = |v: u32| -> Res<u32> {
        let slot = vertex_new.get_mut(v as usize).ok_or_else(|| invalid("vertex"))?;
        Ok(match slot {
            Some(id) => *id,
            None => {
                let id = index(vertex_order.len())?;
                *slot = Some(id);
                vertex_order.push(v);
                id
            }
        })
    };
    let mut edge_vertices = Vec::with_capacity(edge_order.len());
    for &e in &edge_order {
        let [a, z] = edges.get(e as usize).ok_or_else(|| invalid("edge"))?.vertices;
        edge_vertices.push([visit(a)?, visit(z)?]);
    }
    let mut loop_vertices: HashMap<(usize, usize), u32> = HashMap::new();
    for (fi, &f) in face_order.iter().enumerate() {
        for (li, l) in faces.get(f as usize).ok_or_else(|| invalid("face"))?.loops.iter().enumerate() {
            if let Loop::Vertex(v) = l {
                loop_vertices.insert((fi, li), visit(*v)?);
            }
        }
    }
    let mut omitted_vertices: HashSet<usize> = HashSet::new();
    for &e in &omitted_edges {
        if let Some(edge) = edges.get(e) {
            for &v in &edge.vertices {
                let v = v as usize;
                if vertex_new.get(v).copied().flatten().is_none() {
                    omitted_vertices.insert(v);
                }
            }
        }
    }
    for &f in &omitted_faces {
        if let Some(face) = faces.get(f) {
            for l in &face.loops {
                let Loop::Vertex(v) = *l else { continue };
                let v = v as usize;
                if vertex_new.get(v).copied().flatten().is_none() {
                    omitted_vertices.insert(v);
                }
            }
        }
    }
    for (v, mapped) in vertex_new.iter().enumerate() {
        if mapped.is_none() && !omitted_vertices.contains(&v) {
            return Err(unsupported("vertices no edge or vertex loop uses"));
        }
    }
    let edge_id = |e: u32| edge_new.get(e as usize).copied().flatten().ok_or_else(|| invalid("edge"));

    let mut edge_records = Vec::with_capacity(edge_order.len());
    for ((&e, vertices), uses) in edge_order.iter().zip(edge_vertices).zip(edge_uses) {
        let edge = edges.get(e as usize).ok_or_else(|| invalid("edge"))?;
        let source = edge_source.get(e as usize).copied().ok_or_else(|| invalid("edge"))?;
        edge_records.push(b::Edge {
            nurbs: edge.nurbs.clone().map(Into::into),
            curve: edge.curve.clone(),
            interval: edge.interval,
            vertices,
            tolerance: tolerances.edge(source) + edge.grown,
            uses,
        });
    }
    let record_geometry = |e: u32| {
        let edge = edge_records.get(e as usize)?;
        Some(EdgeGeometry { curve: edge.nurbs.as_deref().unwrap_or(&edge.curve), interval: edge.interval, tolerance: edge.tolerance })
    };
    let mut face_records = Vec::with_capacity(face_order.len());
    for (fi, &f) in face_order.iter().enumerate() {
        let face = faces.get(f as usize).ok_or_else(|| invalid("face"))?;
        let renumbered: Vec<Loop> = face
            .loops
            .iter()
            .map(|l| match l {
                Loop::Edges(u) => u.iter().map(|&(e, fw)| Ok((edge_id(e)?, fw))).collect::<Res<Vec<_>>>().map(Loop::Edges),
                Loop::Vertex(v) => Ok(Loop::Vertex(*v)),
            })
            .collect::<Res<_>>()?;
        let mut curves =
            pcurves(face.nurbs.as_ref().unwrap_or(&face.surface), face.domain, &renumbered, &face.given, record_geometry, tolerance)?.into_iter();
        let mut loops = Vec::with_capacity(renumbered.len());
        for (li, l) in renumbered.iter().enumerate() {
            loops.push(match l {
                Loop::Vertex(_) => b::Loop::Vertex { vertex: *loop_vertices.get(&(fi, li)).ok_or_else(|| invalid("vertex loop"))? },
                Loop::Edges(uses) => {
                    let pcs = curves.next().ok_or_else(|| invalid("pcurves"))?;
                    if pcs.len() != uses.len() {
                        return Err(invalid("pcurves"));
                    }
                    b::Loop::Edges {
                        edges: uses
                            .iter()
                            .zip(pcs)
                            .map(|(&(edge, forward), pcurve)| b::OrientedEdge { edge, forward, pcurve: pcurve.into() })
                            .collect(),
                    }
                }
            });
        }
        face_records.push(b::Face { nurbs: face.nurbs.clone().map(Into::into), surface: face.surface.clone(), domain: face.domain, loops });
    }
    let positions = flat.f(VERTEX_POSITION);
    let vertices = vertex_order
        .iter()
        .map(|&v| {
            let at = vertex_source.get(v as usize).copied().ok_or_else(|| invalid("vertex"))?;
            Ok(b::Vertex { point: v3(positions, at, "vertex")?, tolerance: tolerances.vertex(at) })
        })
        .collect::<Res<Vec<_>>>()?;
    let shells = shells
        .into_iter()
        .map(|s| {
            let faces = s
                .into_iter()
                .map(|(f, forward)| {
                    Ok(b::OrientedFace { face: face_new.get(f as usize).copied().flatten().ok_or_else(|| invalid("face"))?, forward })
                })
                .collect::<Res<Vec<_>>>()?;
            Ok(b::Shell::Faces { faces, wires: Vec::new() })
        })
        .collect::<Res<Vec<_>>>()?;
    let brep = b::Brep { version: b::VERSION, tolerance, regions, shells, faces: face_records, edges: edge_records, vertices };
    solidcore_ops::record_check::validate_built(&brep).map_err(|e| invalid(format!("the mapped B-rep does not validate: {e}")))?;
    let placed_faces = |new: &[Option<u32>]| -> Res<Vec<usize>> {
        new.iter()
            .enumerate()
            .map(|(f, i)| match i {
                Some(idx) => Ok(*idx as usize),
                None if omitted_faces.contains(&f) => Ok(usize::MAX),
                None => Err(invalid("an entity outside the canonical walk")),
            })
            .collect()
    };
    let placed_edges = |new: &[Option<u32>]| -> Res<Vec<usize>> {
        new.iter()
            .enumerate()
            .map(|(e, i)| match i {
                Some(idx) => Ok(*idx as usize),
                None if omitted_edges.contains(&e) => Ok(usize::MAX),
                None => Err(invalid("an entity outside the canonical walk")),
            })
            .collect()
    };
    let edge_new = placed_edges(&edge_new)?;
    // SMLib's edges split where solids touch: every piece, with the faces it bounds. How many
    // pieces each edge became, counted once rather than by a search of every edge for each.
    let mut copies: HashMap<usize, usize> = HashMap::new();
    for &s in &edge_source {
        *copies.entry(s).or_default() += 1;
    }
    let mut pieces = Vec::new();
    for (e, &canonical) in edge_new.iter().enumerate() {
        if canonical == usize::MAX {
            continue;
        }
        let edge = edge_source.get(e).copied().ok_or_else(|| invalid("edge"))?;
        if copies.get(&edge).is_some_and(|n| *n > 1) {
            let record = brep.edges.get(canonical).ok_or_else(|| invalid("edge"))?;
            let faces: std::collections::BTreeSet<usize> = record.uses.iter().map(|u| u.face as usize).collect();
            pieces.push(Piece { edge, canonical, faces: faces.into_iter().collect() });
        }
    }
    pieces.sort_by_key(|p| (p.edge, p.canonical));
    // Each split edge's first piece, as the sorted list has it (later ones collected first).
    let first: HashMap<usize, usize> = pieces.iter().rev().map(|p| (p.edge, p.canonical)).collect();
    let mut edges_out = Vec::with_capacity(n_edges);
    for e in 0..n_edges {
        let canonical_edge = match first.get(&e) {
            Some(&canonical) => canonical,
            None => match edge_new.get(e).copied() {
                Some(idx) => idx,
                None => return Err(invalid("edge")),
            },
        };
        edges_out.push(canonical_edge);
    }
    let order = Order { faces: placed_faces(&face_new)?, edges: edges_out, pieces };
    Ok((brep, order, split))
}

/// Edges and vertices that solids touching each other share (faces of more than one shell use
/// them), split into one copy per shell, so each shell is a closed manifold boundary of its own.
/// The geometry is unchanged. Returns, for every edge and vertex after the split, the array edge
/// and vertex it is (a copy's original).
fn split_shared(faces: &mut [Face], edges: &mut Vec<Edge>, shells: &[Vec<(u32, bool)>], n_vertices: usize) -> Res<(Vec<usize>, Vec<usize>)> {
    let mut shell_of = vec![None; faces.len()];
    for (k, shell) in shells.iter().enumerate() {
        for &(f, _) in shell {
            *shell_of.get_mut(f as usize).ok_or_else(|| invalid("face"))? = Some(k);
        }
    }
    let mut edge_source: Vec<usize> = (0..edges.len()).collect();
    // Edges: the first shell to use one keeps it, every other gets a copy.
    let mut edge_shell: Vec<Option<usize>> = vec![None; edges.len()];
    let mut copies: HashMap<(u32, usize), u32> = HashMap::new();
    for (f, face) in faces.iter_mut().enumerate() {
        let Some(k) = shell_of.get(f).copied().flatten() else { continue };
        for l in &mut face.loops {
            let Loop::Edges(uses) = l else { continue };
            for (e, _) in uses.iter_mut() {
                let slot = edge_shell.get_mut(*e as usize).ok_or_else(|| invalid("edge"))?;
                match slot {
                    None => *slot = Some(k),
                    Some(owner) if *owner == k => {}
                    Some(_) => {
                        let copy = match copies.get(&(*e, k)) {
                            Some(c) => *c,
                            None => {
                                let c = index(edges.len())?;
                                edges.push(edges.get(*e as usize).ok_or_else(|| invalid("edge"))?.clone());
                                edge_source.push(*e as usize);
                                edge_shell.push(Some(k));
                                copies.insert((*e, k), c);
                                c
                            }
                        };
                        *e = copy;
                    }
                }
            }
        }
    }
    // Vertices: likewise, through the edges (each now in one shell) and the vertex loops.
    let mut vertex_source: Vec<usize> = (0..n_vertices).collect();
    let mut vertex_shell: Vec<Option<usize>> = vec![None; n_vertices];
    let mut vertex_copies: HashMap<(u32, usize), u32> = HashMap::new();
    let mut place = |v: &mut u32, k: usize| -> Res<()> {
        let slot = vertex_shell.get_mut(*v as usize).ok_or_else(|| invalid("vertex"))?;
        match slot {
            None => *slot = Some(k),
            Some(owner) if *owner == k => {}
            Some(_) => {
                let copy = match vertex_copies.get(&(*v, k)) {
                    Some(c) => *c,
                    None => {
                        let c = index(vertex_source.len())?;
                        vertex_source.push(*v as usize);
                        vertex_shell.push(Some(k));
                        vertex_copies.insert((*v, k), c);
                        c
                    }
                };
                *v = copy;
            }
        }
        Ok(())
    };
    for (e, edge) in edges.iter_mut().enumerate() {
        let Some(k) = edge_shell.get(e).copied().flatten() else { continue };
        for v in &mut edge.vertices {
            place(v, k)?;
        }
    }
    for (f, face) in faces.iter_mut().enumerate() {
        let Some(k) = shell_of.get(f).copied().flatten() else { continue };
        for l in &mut face.loops {
            if let Loop::Vertex(v) = l {
                place(v, k)?;
            }
        }
    }
    Ok((edge_source, vertex_source))
}

/// Edges one shell uses more than twice, where a solid touches itself along a line (a hole
/// tangent to its outline, holes touching each other), split so that every edge bounds two faces:
/// SMLib's radial order round the edge pairs each record with the next one across a sector, and
/// each pair gets its own copy of the edge. The pairs are those across a material sector, so the
/// surface is cut apart along the line round each wedge of material, unless that would give one
/// face two copies (a face on both sides of the line, its loop running along one copy and back
/// along the other), which SMLib refuses (its check's tests 33 and 34, coincident edges in a
/// face): then the pairs across the empty sectors, so that face meets itself across the line as
/// SMLib's crack edges do, one edge used twice. The vertices at the ends stay shared, the points
/// where the boundary meets itself: copies would give a face whose loop passes the point twice two
/// coincident vertices, which SMLib also refuses (test 32). The geometry is unchanged; each copy
/// is added to `edge_source` with its original's source.
fn split_touching(
    faces: &mut [Face],
    edges: &mut Vec<Edge>,
    edge_source: &mut Vec<usize>,
    radial: Option<&Radial>,
    shells: &[Vec<(u32, bool)>],
) -> Res<usize> {
    let in_shell = |f: usize| shells.iter().any(|s| s.iter().any(|&(sf, _)| sf as usize == f));
    // The records using each edge, and where each record is: (face, loop, position).
    let mut records_of: Vec<Vec<usize>> = vec![Vec::new(); edges.len()];
    let mut place: HashMap<usize, (usize, usize, usize)> = HashMap::new();
    for (f, face) in faces.iter().enumerate() {
        if !in_shell(f) {
            continue;
        }
        for (li, (l, records)) in face.loops.iter().zip(&face.records).enumerate() {
            let Loop::Edges(uses) = l else { continue };
            if records.len() != uses.len() {
                return Err(invalid("loop records"));
            }
            for (p, (&(e, _), &r)) in uses.iter().zip(records).enumerate() {
                records_of.get_mut(e as usize).ok_or_else(|| invalid("edge"))?.push(r);
                if place.insert(r, (f, li, p)).is_some() {
                    return Err(invalid("an edgeuse record in two loops"));
                }
            }
        }
    }
    let crowded: Vec<usize> = (0..edges.len()).filter(|e| records_of.get(*e).is_some_and(|r| r.len() > 2)).collect();
    if crowded.is_empty() {
        return Ok(0);
    }
    let radial = radial.ok_or_else(|| unsupported("a solid touching itself along an edge, without SMLib's radial order"))?;
    let face_of = |r: usize| place.get(&r).map(|p| p.0).ok_or_else(|| invalid("edgeuse record"));
    let material_same = |r: usize| -> Res<bool> {
        radial.material_same.get(face_of(r)?).copied().flatten().ok_or_else(|| unsupported("a sheet touching itself along an edge"))
    };
    let top_entry = |r: usize| radial.top_entry.get(r).copied().ok_or_else(|| invalid("radial entry"));
    // Whether the sector the traversal leaves a record into, and the one it enters a record
    // from, is material: it leaves from the side it did not enter.
    let after = |r: usize| -> Res<bool> { Ok(material_same(r)? != top_entry(r)?) };
    let before = |r: usize| -> Res<bool> { Ok(material_same(r)? == top_entry(r)?) };

    // The original edges split because only sheet faces use them (each once).
    let mut split_sheets = 0;
    for e in crowded {
        let mine = records_of.get(e).cloned().unwrap_or_default();
        // An edge only sheet faces use (no material on either side of any of them) has no
        // sectors to pair across: the first two uses keep it, every further use gets a copy of
        // its own, so the sheet stays one open body with the extra uses as boundary edges.
        let only_sheets = mine.iter().all(|r| face_of(*r).ok().and_then(|f| radial.material_same.get(f).copied()).is_some_and(|m| m.is_none()));
        if only_sheets {
            split_sheets += 1;
            for &r in mine.iter().skip(2) {
                let c = edges.len();
                edges.push(edges.get(e).ok_or_else(|| invalid("edge"))?.clone());
                edge_source.push(edge_source.get(e).copied().ok_or_else(|| invalid("edge"))?);
                let (f, li, p) = place.get(&r).copied().ok_or_else(|| invalid("edgeuse record"))?;
                let slot = faces
                    .get_mut(f)
                    .and_then(|face| face.loops.get_mut(li))
                    .and_then(|l| if let Loop::Edges(u) = l { u.get_mut(p) } else { None })
                    .ok_or_else(|| invalid("edgeuse record"))?;
                slot.0 = index(c)?;
            }
            continue;
        }
        let start = *mine.first().ok_or_else(|| invalid("edge"))?;
        // The edge's radial list from one of its records, keeping this edge's (another solid's
        // faces may lie between them where solids touch each other too).
        let mut cycle = Vec::with_capacity(mine.len());
        let mut r = start;
        for _ in 0..radial.next.len() {
            if mine.contains(&r) {
                cycle.push(r);
            }
            r = radial.next.get(r).copied().ok_or_else(|| invalid("next radial edgeuse"))?;
            if r == start {
                break;
            }
        }
        if r != start || cycle.len() != mine.len() {
            return Err(invalid("a radial list that does not go once round its edge's uses"));
        }
        let k = cycle.len();
        let at = |i: usize| cycle.get(i % k).copied().ok_or_else(|| invalid("radial list"));
        // Sectors alternate material and space, each seen alike from the records on its sides.
        let mut alternate = k % 2 == 0;
        for i in 0..k {
            let (a, b) = (at(i)?, at(i + 1)?);
            alternate &= after(a)? == before(b)? && after(a)? != after(b)?;
        }
        if !alternate {
            return Err(unsupported("a solid touching itself along an edge whose faces do not alternate between material and space round it"));
        }
        // The pairs across material sectors, unless one face would get two copies; then those
        // across empty sectors, unless that does too.
        let material = if after(at(0)?)? { 0 } else { 1 };
        let one_copy_per_face = |first: usize| -> Res<bool> {
            let mut pair_of: HashMap<usize, usize> = HashMap::new();
            for i in 0..k {
                let f = face_of(at(first + i)?)?;
                if *pair_of.entry(f).or_insert(i / 2) != i / 2 {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        let first = if one_copy_per_face(material)? || !one_copy_per_face(1 - material)? { material } else { 1 - material };
        for pair in 0..k / 2 {
            let (a, b) = (at(first + 2 * pair)?, at(first + 2 * pair + 1)?);
            let copy = if pair == 0 {
                e
            } else {
                let c = edges.len();
                edges.push(edges.get(e).ok_or_else(|| invalid("edge"))?.clone());
                edge_source.push(edge_source.get(e).copied().ok_or_else(|| invalid("edge"))?);
                c
            };
            for r in [a, b] {
                let (f, li, p) = place.get(&r).copied().ok_or_else(|| invalid("edgeuse record"))?;
                let slot = faces
                    .get_mut(f)
                    .and_then(|face| face.loops.get_mut(li))
                    .and_then(|l| if let Loop::Edges(u) = l { u.get_mut(p) } else { None })
                    .ok_or_else(|| invalid("edgeuse record"))?;
                slot.0 = index(copy)?;
            }
        }
    }
    Ok(split_sheets)
}

/// What the pcurve routine needs of one edge: the curve its parameter is on, its interval and its
/// tolerance.
struct EdgeGeometry<'a> {
    curve: &'a b::Curve,
    interval: [f64; 2],
    tolerance: f64,
}

/// A face's pcurves, edge loop by edge loop: SMLib's own UV trims where `given` (loop by loop as
/// `loops`) has them, the plain-record routine on the face's records for the rest; each loop moved
/// by whole periods into the face's domain. `edge` looks up an edge of `loops` by its index.
fn pcurves<'a>(
    surface: &b::Surface,
    domain: [[f64; 2]; 2],
    loops: &[Loop],
    given: &'a [Vec<Option<b::Curve2>>],
    edge: impl Fn(u32) -> Option<EdgeGeometry<'a>>,
    tolerance: f64,
) -> Res<Vec<Vec<b::Curve2>>> {
    if given.len() != loops.len() {
        return Err(invalid("UV trims of a face"));
    }
    let mut uses = Vec::new();
    for (l, g) in loops.iter().zip(given) {
        let Loop::Edges(l) = l else { continue };
        if g.len() != l.len() {
            return Err(invalid("UV trims of a loop"));
        }
        let mut loop_uses = Vec::with_capacity(l.len());
        for (&(e, forward), given) in l.iter().zip(g) {
            let geometry = edge(e).ok_or_else(|| invalid("edge"))?;
            loop_uses.push(solidcore_ops::pcurve::EdgeUse {
                edge: e,
                curve: geometry.curve,
                interval: geometry.interval,
                forward,
                tolerance: geometry.tolerance,
                given: given.as_ref(),
            });
        }
        uses.push(loop_uses);
    }
    let mut curves = solidcore_ops::pcurve::pcurves_within(surface, &uses, tolerance, Some(domain)).map_err(|error| match error {
        solidcore_ops::pcurve::Error::TooLarge(detail) => ExportError::PcurveTooLarge(detail),
        other => invalid(format!("pcurve: {other}")),
    })?;
    into_domain(surface, domain, &mut curves);
    Ok(curves)
}

/// The outer loop's pcurves in the same parameters as the native record.
fn outer_pcurves(face: &Face, outer: &[(u32, bool)], edges: &[Edge], tolerance: f64) -> Res<Vec<b::Curve2>> {
    let geometry = |e: u32| {
        let edge = edges.get(e as usize)?;
        Some(EdgeGeometry { curve: edge.nurbs.as_ref().unwrap_or(&edge.curve), interval: edge.interval, tolerance: tolerance + edge.grown })
    };
    let given = face.given.first().map(std::slice::from_ref).unwrap_or(&[]);
    let curves = pcurves(face.nurbs.as_ref().unwrap_or(&face.surface), face.domain, &[Loop::Edges(outer.to_vec())], given, geometry, tolerance)?;
    curves.into_iter().next().ok_or_else(|| invalid("outer loop pcurves"))
}

/// The native record uses counter-clockwise outer loops. Reverse a face only when
/// the curve integral certifies clockwise winding: coarse sampling can give the
/// opposite sign for a narrow loop whose curves have different parameterizations.
fn outer_is_clockwise(face: &Face, edges: &[Edge], tolerance: f64) -> Res<bool> {
    let Some(Loop::Edges(outer)) = face.loops.first() else { return Ok(false) };
    let curves = outer_pcurves(face, outer, edges, tolerance)?;
    let uses: Vec<_> = curves.iter().zip(outer).map(|(curve, &(_, forward))| (curve, forward)).collect();
    Ok(solidcore_ops::pcurve::loop_is_clockwise(&uses).map_err(|e| invalid(format!("pcurve orientation: {e}")))? == Some(true))
}

/// The sampled area used by the edge-lookup parity test.
#[cfg(test)]
fn outer_area(face: &Face, edges: &[Edge], tolerance: f64) -> Res<f64> {
    let Some(Loop::Edges(outer)) = face.loops.first() else { return Ok(0.0) };
    let curves = outer_pcurves(face, outer, edges, tolerance)?;
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for (pc, &(e, forward)) in curves.iter().zip(outer) {
        let edge = edges.get(e as usize).ok_or_else(|| invalid("edge"))?;
        let [a, z] = edge.interval;
        let (knots, count) = match pc {
            b::Curve2::Spline { knots, points } => (knots, points.len()),
            b::Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
        };
        let Some(degree) = knots.len().checked_sub(count + 1) else { continue };
        let (Some(&lo), Some(&hi)) = (knots.get(degree), knots.get(count)) else { continue };
        let mut run: Vec<[f64; 2]> = (0..=32)
            .filter_map(|i| solidcore_ops::pcurve::eval(pc, (if i == 32 { z } else { a + (z - a) * f64::from(i) / 32.0 }).clamp(lo, hi)))
            .collect();
        if !forward {
            run.reverse();
        }
        pts.extend(run);
    }
    let n = pts.len();
    Ok(0.5 * (0..n).filter_map(|k| Some((pts.get(k)?, pts.get((k + 1) % n)?))).map(|(p, q)| p[0] * q[1] - q[0] * p[1]).sum::<f64>())
}

/// Moves each loop's pcurves by whole periods so the loop's middle is nearest the domain's.
fn into_domain(surface: &b::Surface, domain: [[f64; 2]; 2], curves: &mut [Vec<b::Curve2>]) {
    for (d, natural) in solidcore_ops::label::surface_natural(surface).into_iter().enumerate() {
        if natural != b::Natural::Periodic {
            continue;
        }
        let [lo, hi] = domain.get(d).copied().unwrap_or([0.0, TAU]);
        for l in curves.iter_mut() {
            let (mut a, mut z) = (f64::INFINITY, f64::NEG_INFINITY);
            for x in l.iter().flat_map(|c| coordinates(c, d)) {
                a = a.min(x);
                z = z.max(x);
            }
            if !(a.is_finite() && z.is_finite()) {
                continue;
            }
            let k = ((0.5 * (lo + hi) - 0.5 * (a + z)) / TAU).round();
            if k != 0.0 && k.is_finite() {
                l.iter_mut().for_each(|c| shift(c, d, k * TAU));
            }
        }
    }
}

fn coordinates(c: &b::Curve2, d: usize) -> Vec<f64> {
    match c {
        b::Curve2::Spline { points, .. } => points.iter().filter_map(|p| p.get(d).copied()).collect(),
        b::Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().filter_map(|p| Some(p.get(d)? / p[2])).collect(),
    }
}

fn shift(c: &mut b::Curve2, d: usize, by: f64) {
    match c {
        b::Curve2::Spline { points, .. } => points.iter_mut().for_each(|p| {
            if let Some(x) = p.get_mut(d) {
                *x += by;
            }
        }),
        b::Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter_mut().for_each(|p| {
            let w = p[2];
            if let Some(x) = p.get_mut(d) {
                *x += by * w;
            }
        }),
    }
}

/// The marks `own` of SMLib's faces, by their indices in its own order, on the record's faces
/// `order` gives, sorted. A face the record leaves out (`usize::MAX` in [`Order::faces`]) has none.
fn in_record_order(own: Vec<(usize, f64)>, order: &Order) -> Vec<(usize, f64)> {
    let mut out: Vec<(usize, f64)> = if order.faces.is_empty() {
        own
    } else {
        own.into_iter().filter_map(|(i, tol)| order.faces.get(i).filter(|&&f| f != usize::MAX).map(|&f| (f, tol))).collect()
    };
    out.sort_unstable_by_key(|&(f, _)| f);
    out
}

mod long_spline;

#[cfg(test)]
mod tests;

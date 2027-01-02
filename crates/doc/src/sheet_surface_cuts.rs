//! Cuts on a sheet made from surfaces (#6748). What a feature that is not sheet metal cuts from a
//! sheet's body, folded or unfolded, is read back onto the sheet's flat panels, so that the sheet
//! stays the master and the folded part, its flat and its DXF are all built from it alike:
//!
//! - where the cut goes through, the panel's outline loses it, as if the panel had been drawn so:
//!   no record of the cut is kept. Where it reaches an edge a rip cut the panel back to (the gap
//!   that closes a corner), it runs on across the rip's lap to the rip's line: the panel's
//!   outline runs to that line, past its material, and the rip cuts back what is left of it;
//! - where it gives a panel material back, through the sheet with square walls (a round or a
//!   chamfer in an inside corner of a cut-out or of the outline), the panel's outline holds it, and
//!   a cut across a joint that took it before loses it;
//! - where it stops inside the thickness on a floor parallel to the panel, the panel keeps a
//!   recess, from its own face or the face one thickness into the material, to the floor's depth;
//!   a later cut through a recess takes it with the material;
//! - where a conical countersink opens from a flat panel's face square to the panel, the panel
//!   keeps the countersink and its through-hole (or blind floor) as its flat cut-out, and folds,
//!   unfolds and refolds with it.
//!
//! The panels' faces are read before and after the feature, exactly, from the bodies' B-rep
//! records. A cut through a roll, or with walls not square to a flat panel (a hole at a slant),
//! goes through the panel as its shadow: everything whose fiber through the thickness meets
//! what the cut took, as a shop cuts it in the flat ([`crate::sheet_surface_shadow`]). Whether
//! walls are square is read from their surfaces too, not only from what the panel's faces show
//! of them: a bore lying in a panel (a cylinder along it) runs face to face, but its faces show it
//! narrower than it is at its axis. Its shadow is read in closed form, a band as wide as the bore
//! is where it is widest within the thickness, between its ends (see [`lying`]). A cut whose
//! walls cross a joint (a bend, a seam) is read the same way across every piece it
//! reaches at once, its outline in the flat, and kept as a cut of the sheet's (a cut that runs
//! across an opening of the sheet, which parts its walls, is read from all of them): what it leaves
//! of a bend bends, or is a tab of the one panel it still joins. Unfolded, the sheet lies in one
//! plane, and such a cut with walls square to it is what the flat's faces lost, read over the
//! whole flat at once, up to the sheet's outline where it reaches it. Every face the cut made
//! must be read; checking each step, the sheet built again must also weigh what the cut body
//! does, or, where a shadow was cut, no more (a tab weighs flat). Refused: walls that don't run
//! through the sheet from face to face (a rounded or chamfered face edge, a drill point, a cut
//! that stops inside a bend, a bore lying in the sheet that reaches one face or none), a recess in a
//! roll, a countersink in a roll or bend, a recess in a bend or across its edge that folding would
//! lose more than a small share of (see [`lost_in_bends`]), a bore lying in a panel that reaches its edge or ends other than
//! square to its axis, and, folded, a cut through the sheet's outline at a slant or across a
//! bend, or on a roll with a wall there that does not run square through it (not supported yet).
//! A piece a cut parts from a panel that holds none of its joints (a letter's counter, the end
//! of a flange cut off beside its bend) stays where it was, a loose piece of the sheet: in the
//! folded body, in the flat and in its DXF. A cut that parts a panel into pieces that each hold
//! some of its joints leaves the panel whole and is kept as a cut of the sheet's, in the panel's
//! chart: each piece folds and lies flat where the panel does. A cut that leaves the sheet in
//! several pieces says nothing of it: every piece is as much the sheet as any other.

use cad_geom::circle_points::off_line;
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::topology::TopoLoop;
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_holes::ops::bore_copies;
use solidcraft_feature_sheet_metal::{Cut, Development, EdgeFrom, Fold, Joint, JointKind, Query, Rigid2, Rigid3, Rip, Surface, Trim, curve_through};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface, planar_regions_boolean};

use crate::sheet::FlatWork;
use crate::sheet_surface::{Piece, holds_clear};
use crate::sheet_surface_convert::{COUNTERSINK_IN_BEND, reaches_bend};
use crate::sheet_surface_fold::face_to_face;
use crate::sheet_surface_shadow::{
    Carrier, Fibers, Folded, Slab, Unread, around, components, opens, reached, read_shadow, shadow, walls as made, within,
};
use crate::sheet_surface_sides::MovedSides;
use crate::{DocError, Feature, FeatureKind, ModelState, Result, SurfaceSheet};

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(DocError::Invalid(msg.into()))
}

/// A recess in a flat panel of a sheet made from surfaces: the panel's material within `region`
/// (in the panel's chart) taken out from its own face (the sheet's surface), or from its other
/// face when `far`, to `depth`, short of the thickness.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Recess {
    pub panel: usize,
    pub region: Region2,
    pub far: bool,
    pub depth: f64,
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

/// A conical countersink cut into a flat panel of a sheet made from surfaces: centred at `center`
/// (in the panel's chart), opening at `outer_radius` on the panel's own face (the sheet's surface)
/// or on its other face when `far`, optionally recessed by a cylindrical pocket `head_clearance` deep
/// from that face, tapering at half angle `half_angle` (radians) to `depth` into the thickness
/// (at most `t - head_clearance`, where the cone meets its bore or exits the other face).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Countersink {
    /// Index of the planar panel in `SurfaceSheet::sheet.panels`.
    pub panel: usize,
    /// Center of the countersink in the panel's 2D chart.
    pub center: Vec2,
    /// Opens on the panel's far face (one thickness into the material) when `true`, else on the
    /// sheet's surface (`z = 0`).
    pub far: bool,
    /// Opening radius of the cone (and head-clearance cylinder, if any) in mm.
    pub outer_radius: f64,
    /// Half of the included countersink angle, in radians (`0 < half_angle < π/2`).
    pub half_angle: f64,
    /// Depth of the conical wall into the thickness from the cone's start, in mm (`0 < depth <= t - head_clearance`).
    pub depth: f64,
    /// Cylindrical pocket depth from the entry face before the cone begins, in mm (`>= 0`).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub head_clearance: f64,
}

impl Countersink {
    /// The cone's radius where it ends `depth` into the thickness.
    pub fn inner_radius(&self) -> f64 {
        (self.outer_radius - self.depth * self.half_angle.det_tan()).max(0.0)
    }

    /// The outer opening circle in the panel's chart (counter-clockwise).
    pub(crate) fn outer_loop(&self) -> Loop2 {
        Loop2::circle(self.center, self.outer_radius)
    }

    /// The 2D annulus covered by the conical wall in the panel's chart.
    pub(crate) fn footprint(&self) -> Region2 {
        let r_in = self.inner_radius();
        let holes = if r_in > 1e-9 { vec![Loop2::circle(self.center, r_in).reversed()] } else { Vec::new() };
        Region2 { outer: self.outer_loop(), holes }
    }
}

/// What a body has of a flat panel, each in the panel's chart: the material of the panel's own
/// face (`near`) and of its face one thickness into the material (`far`), the floors between with
/// their depths from the face they are seen from, and any conical countersinks opening from either
/// face with the face indices of each cone.
#[derive(Default)]
struct OnPanel {
    near: Vec<Region2>,
    far: Vec<Region2>,
    near_floors: Vec<(f64, Region2)>,
    far_floors: Vec<(f64, Region2)>,
    countersinks: Vec<(Countersink, Vec<usize>)>,
}

/// Whether a panel's faces show in `after` what they showed in `before`, to `tol`: the same
/// regions on each face, the same floors as deep, and as many countersinks.
fn untouched(before: &OnPanel, after: &OnPanel, tol: f64) -> bool {
    let floors = |a: &[(f64, Region2)], b: &[(f64, Region2)]| {
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| (x.0 - y.0).abs() <= tol && same_regions(std::slice::from_ref(&x.1), std::slice::from_ref(&y.1), tol))
    };
    same_regions(&before.near, &after.near, tol)
        && same_regions(&before.far, &after.far, tol)
        && floors(&before.near_floors, &after.near_floors)
        && floors(&before.far_floors, &after.far_floors)
        && before.countersinks.len() == after.countersinks.len()
}

/// An extrude as it was drawn: its sketch plane and the interval along the plane's normal it ran
/// over (see `ModelState::cut_extents`).
pub(crate) type Drawn = (Plane, (f64, f64));

/// The depth of a floor through the point `floor` from the panel's face through `face`, the panel's
/// material toward `z`, `measured` in the panel's frame. Where the extrude `drawn` that cut it ran
/// from that face to the floor (each an end of its interval, to the `rounding` of the body's
/// numbers, see [`rounding`]), the pocket is as deep as the extrude ran, exactly: a folded
/// panel's frame is where its fold puts it, to a rounding, and the floor's plane measured in it is
/// that rounding off what was asked for. A floor any farther off is another floor.
fn drawn_depth(measured: f64, face: Vec3, floor: Vec3, z: Vec3, drawn: Option<&Drawn>, rounding: f64) -> f64 {
    let Some((plane, (a, b))) = drawn else { return measured };
    let n = plane.normal();
    if z.cross(n).len() > 64.0 * f64::EPSILON {
        return measured;
    }
    let at = |p: Vec3| (p - plane.origin).dot(n);
    let (from, to) = (at(face), at(floor));
    match [(*a, *b), (*b, *a)].into_iter().find(|(s, e)| (from - s).abs() <= rounding && (to - e).abs() <= rounding) {
        Some((s, e)) if ((e - s).abs() - measured).abs() <= rounding => (e - s).abs(),
        _ => measured,
    }
}

/// The planar faces of `b` parallel to a panel whose frame is `frame` (its material toward
/// `z`, `t` deep), within its region `own` (or, unfolded, the whole flat's regions), together with
/// any conical countersinks square to the panel opening from either face. A plane matches a panel
/// face within `level` if their outward normals agree. A floor the extrude `drawn` made is as
/// deep as it ran (see [`drawn_depth`]).
#[allow(clippy::too_many_arguments)]
fn on_panel(b: &Body, q: &Query, frame: &Rigid3, t: f64, own: &[Region2], tol: f64, level: f64, drawn: Option<&Drawn>) -> Result<OnPanel> {
    struct ConeGroup {
        center: Vec2,
        far: bool,
        outer_radius: f64,
        half_angle: f64,
        z_min: f64,
        z_max: f64,
        faces: Vec<usize>,
    }
    struct CylGroup {
        center: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
    }
    let mut out = OnPanel::default();
    let inv = frame.inverse();
    let size = b.size();
    let sag = (size * 1e-4).max(1e-4);
    let z_tol = tol * 10.0;
    let mut cone_groups: Vec<ConeGroup> = Vec::new();
    let mut cyl_groups: Vec<CylGroup> = Vec::new();
    for f in 0..q.face_count() {
        match face_surface(b, f) {
            Some(FaceSurface::Plane { normal, .. }) => {
                // Parallel to the panel within the body's tolerance across it: a body built again can
                // lean its planes by rounding.
                if normal.cross(frame.z).len() * size > tol {
                    continue;
                }
                let Some((plane, face_out)) = crate::sheet_surface_convert::planar_face(b, q, f, tol) else { continue };
                let depth = (plane.origin - frame.shift).dot(frame.z);
                // Allow rounding only on the side the normal points out of. A pocket floor
                // must stop short of the opposite face, even when the next layer of a hem
                // lies within `level` across the gap (#41841), or when a wall that stands on
                // the opposite face is a rounding inside the thickness (#45236).
                let toward = face_out.dot(frame.z) > 0.0;
                let in_panel = if toward { depth > level && depth < t + level } else { depth > -level && depth < t - level };
                if !in_panel {
                    continue;
                }
                // The panel's chart, at the face's depth.
                let Some(at) = Plane::new(frame.shift + frame.z * depth, frame.x, frame.y) else { continue };
                let Some(region) = crate::sheet_surface_convert::face_region(b, q, &at, face_out, f, tol) else {
                    return err(format!("a face of the sheet's body at depth {depth:.3} can't be read"));
                };
                // A face that is the panel's own outline with holes in it needs no boolean to keep to it.
                let mine = if inside_by_loops(std::slice::from_ref(&region), own, tol) {
                    vec![region]
                } else {
                    planar_regions_boolean(&[region], own, BoolOp::Intersect, tol)?
                };
                if mine.is_empty() {
                    continue;
                }
                if depth.abs() <= level && !toward {
                    out.near.extend(mine);
                } else if (depth - t).abs() <= level && toward {
                    out.far.extend(mine);
                } else if !toward && depth > level {
                    let depth = drawn_depth(depth, frame.shift, plane.origin, frame.z, drawn, rounding(b));
                    out.near_floors.extend(mine.into_iter().map(|r| (depth, r)));
                } else if toward && depth < t - level {
                    let depth = drawn_depth(t - depth, frame.shift + frame.z * t, plane.origin, frame.z, drawn, rounding(b));
                    out.far_floors.extend(mine.into_iter().map(|r| (depth, r)));
                }
            }
            Some(FaceSurface::Cone { apex, axis, half_angle }) if !own.is_empty() => {
                let a = inv.vector(axis.vec());
                if Vec2::new(a.x, a.y).len() * size > tol {
                    continue;
                }
                if !(half_angle.is_finite() && half_angle > 1e-6 && half_angle < FRAC_PI_2 - 1e-6) {
                    continue;
                }
                let far = a.z > 0.0;
                let apex_p = inv.point(apex);
                let tan_h = half_angle.det_tan();
                let outer_radius = if far { (t - apex_p.z) * tan_h } else { apex_p.z * tan_h };
                if !(outer_radius.is_finite() && outer_radius > tol) {
                    continue;
                }
                let Some(face) = q.face_loops(f) else { continue };
                let (mut z_min, mut z_max) = (f64::INFINITY, f64::NEG_INFINITY);
                let mut pts_3d = Vec::new();
                let mut pts_2d = Vec::new();
                for l in &face {
                    let TopoLoop::Edges(edges) = l else { continue };
                    for oe in edges {
                        let Some(pts) = q.edge_points(oe.0 as usize, sag) else { continue };
                        for (_, p) in pts {
                            let loc = inv.point(p);
                            z_min = z_min.min(loc.z);
                            z_max = z_max.max(loc.z);
                            pts_3d.push(p);
                            pts_2d.push(Vec2::new(loc.x, loc.y));
                        }
                    }
                }
                if !(z_min.is_finite() && z_max.is_finite()) || pts_2d.is_empty() || z_min < -z_tol || z_max > t + z_tol {
                    continue;
                }
                if !pts_2d.iter().all(|q2| own.iter().any(|r| holds(&r.outer, *q2) || outline_gap(r, *q2) <= tol * 100.0)) {
                    continue;
                }
                let concave = pts_3d.iter().find_map(|p| {
                    let uv = q.face_uv(f, *p, z_tol)?;
                    let n = inv.vector(q.face_normal(f, uv)?);
                    Some(if far { n.z > 0.5 * half_angle.det_sin() } else { n.z < -0.5 * half_angle.det_sin() })
                });
                if concave != Some(true) {
                    continue;
                }
                let center = Vec2::new(apex_p.x, apex_p.y);
                if let Some(group) = cone_groups.iter_mut().find(|g| {
                    g.far == far
                        && g.center.dist(center) <= z_tol
                        && (g.outer_radius - outer_radius).abs() <= z_tol
                        && (g.half_angle - half_angle).abs() <= 1e-6
                }) {
                    group.z_min = group.z_min.min(z_min);
                    group.z_max = group.z_max.max(z_max);
                    group.faces.push(f);
                } else {
                    cone_groups.push(ConeGroup { center, far, outer_radius, half_angle, z_min, z_max, faces: vec![f] });
                }
            }
            Some(FaceSurface::Cylinder { origin, axis, radius }) if !own.is_empty() => {
                let a = inv.vector(axis.vec());
                if Vec2::new(a.x, a.y).len() * size > tol || !(radius.is_finite() && radius > tol) {
                    continue;
                }
                let Some(face) = q.face_loops(f) else { continue };
                let (mut z_min, mut z_max) = (f64::INFINITY, f64::NEG_INFINITY);
                let mut pts_3d = Vec::new();
                for l in &face {
                    let TopoLoop::Edges(edges) = l else { continue };
                    for oe in edges {
                        let Some(pts) = q.edge_points(oe.0 as usize, sag) else { continue };
                        for (_, p) in pts {
                            let loc = inv.point(p);
                            z_min = z_min.min(loc.z);
                            z_max = z_max.max(loc.z);
                            pts_3d.push(p);
                        }
                    }
                }
                if !(z_min.is_finite() && z_max.is_finite()) || pts_3d.is_empty() || z_min < -z_tol || z_max > t + z_tol {
                    continue;
                }
                let origin_loc = inv.point(origin);
                let center = Vec2::new(origin_loc.x, origin_loc.y);
                let concave = pts_3d.iter().find_map(|p| {
                    let uv = q.face_uv(f, *p, z_tol)?;
                    let n = inv.vector(q.face_normal(f, uv)?);
                    let loc = inv.point(*p);
                    let radial = Vec2::new(loc.x - center.x, loc.y - center.y);
                    Some(radial.x * n.x + radial.y * n.y < -0.5 * radius)
                });
                if concave != Some(true) {
                    continue;
                }
                if let Some(group) = cyl_groups.iter_mut().find(|g| g.center.dist(center) <= z_tol && (g.radius - radius).abs() <= z_tol) {
                    group.z_min = group.z_min.min(z_min);
                    group.z_max = group.z_max.max(z_max);
                } else {
                    cyl_groups.push(CylGroup { center, radius, z_min, z_max });
                }
            }
            _ => continue,
        }
    }
    for g in cone_groups {
        let raw_hc = if g.far { (t - g.z_max).max(0.0) } else { g.z_min.max(0.0) };
        let (head_clearance, outer_radius, raw_depth) = if raw_hc <= z_tol {
            (0.0, g.outer_radius, if g.far { t - g.z_min } else { g.z_max })
        } else {
            let r_top = g.outer_radius - raw_hc * g.half_angle.det_tan();
            if r_top <= tol {
                continue;
            }
            let has_pocket = cyl_groups.iter().any(|c| {
                c.center.dist(g.center) <= z_tol
                    && (c.radius - r_top).abs() <= z_tol
                    && if g.far {
                        (t - c.z_max).abs() <= z_tol && c.z_min <= g.z_max + z_tol
                    } else {
                        c.z_min.abs() <= z_tol && c.z_max >= g.z_min - z_tol
                    }
            });
            if !has_pocket {
                continue;
            }
            (raw_hc, r_top, g.z_max - g.z_min)
        };
        let avail = (t - head_clearance).max(0.0);
        let depth = if (avail - raw_depth).abs() <= z_tol { avail } else { raw_depth.clamp(0.0, avail) };
        if depth <= z_tol {
            continue;
        }
        let inner_radius = outer_radius - depth * g.half_angle.det_tan();
        if inner_radius <= tol {
            continue;
        }
        out.countersinks
            .push((Countersink { panel: 0, center: g.center, far: g.far, outer_radius, half_angle: g.half_angle, depth, head_clearance }, g.faces));
    }
    Ok(out)
}

/// How a wall of a cut lies to a flat panel, read exactly from its surface (see [`lean`]).
enum Lean {
    /// Square to the panel all over: a plane square to it or a cylinder whose axis runs through
    /// the thickness.
    Square,
    /// A plane parallel to the panel, at its depth from the panel's surface.
    Parallel(f64),
    /// A surface with no analytic kind. The panel reader still compares both faces.
    Unclassified,
    /// On a cylinder lying along the panel, its axis square to the fibers: a point of its axis,
    /// the axis, and its radius.
    Lying(Vec3, Vec3, f64),
    /// A plane or a cylinder at a slant so slight that, across the panel's thickness, it moves
    /// no farther than ten times the body's tolerance, the distance a cut's outline is joined
    /// within.
    Slight,
    /// Leaning otherwise: a plane or a cylinder at a slant, a cone, a ball, a torus.
    Leaning,
}

/// How face `f` of `b` lies to a flat panel in `frame` (see [`Lean`]): a direction is
/// along the thickness, or square to it, within the body's tolerance across it, as
/// [`on_panel`] reads a face parallel to the panel.
fn lean(b: &Body, f: usize, frame: &Rigid3, t: f64, tol: f64) -> Lean {
    let z = frame.z;
    let (size, slight) = (b.size(), t / 10.0);
    let along = |v: Vec3, over: f64| v.cross(z).len() * over <= tol;
    let across = |v: Vec3, over: f64| v.dot(z).abs() * over <= tol;
    match face_surface(b, f) {
        Some(FaceSurface::Plane { normal, point }) if along(normal.vec(), size) => {
            Lean::Parallel(Plane { origin: frame.shift, x: frame.x, y: frame.y }.height(point))
        }
        Some(FaceSurface::Plane { normal, .. }) if across(normal.vec(), size) => Lean::Square,
        Some(FaceSurface::Cylinder { axis, .. }) if along(axis.vec(), size) => Lean::Square,
        Some(FaceSurface::Cylinder { origin, axis, radius }) if across(axis.vec(), size) => Lean::Lying(origin, axis.vec(), radius),
        Some(FaceSurface::Plane { normal, .. }) if across(normal.vec(), slight) => Lean::Slight,
        Some(FaceSurface::Cylinder { axis, .. }) if along(axis.vec(), slight) => Lean::Slight,
        Some(_) => Lean::Leaning,
        None => Lean::Unclassified,
    }
}

/// Whether the walls `group` of a cut are those of a flared hole with the conical faces `cone`, in
/// a flat panel's `frame`: they hold the cone, and no wall but cones leans. A tapered slot's round
/// ends are cones too, between flat walls that lean: it is no countersink, and is cut as its shadow.
fn flares_from(b: &Body, group: &[usize], cone: &[usize], frame: &Rigid3, t: f64, tol: f64) -> bool {
    group.iter().any(|f| cone.contains(f))
        && group.iter().all(|f| {
            matches!(face_surface(b, *f), Some(FaceSurface::Cone { .. }))
                || matches!(lean(b, *f, frame, t, tol), Lean::Square | Lean::Parallel(_) | Lean::Slight | Lean::Unclassified)
        })
}

/// Whether the walls `group` of `q`'s body lie where bends end: they `reach` only zones of bends
/// among the flat's `pieces`, and each of their edges runs along a tangent line of one, within
/// `near`, at its points and its middle.
fn ends_bends(
    q: &Query,
    folded: &Folded,
    dev: &Development,
    pieces: &[(Piece, Region2)],
    (group, reach): (&[usize], &BTreeSet<usize>),
    sag: f64,
    near: f64,
) -> bool {
    let mut lines: Vec<[Vec2; 2]> = Vec::new();
    for k in reach {
        let Some((Piece::Zone(z), _)) = pieces.get(*k) else { return false };
        let Some(zone) = dev.zones.get(*z) else { return false };
        lines.extend([zone.near, zone.far]);
    }
    // Walls that reach no piece (a ball's, with no edges to read) end nothing.
    if lines.is_empty() {
        return false;
    }
    let on_line = |p: Vec3| folded.read(p).is_some_and(|(_, d)| lines.iter().any(|&[a, b]| to_segment(d.at, a, b) <= near));
    let runs_on = |e: usize| {
        let (Some(points), Some([t0, t1])) = (q.edge_points(e, sag), q.edge_interval(e)) else { return false };
        let Some((middle, _)) = q.edge_at(e, 0.5 * (t0 + t1)) else { return false };
        on_line(middle) && points.iter().all(|(_, p)| on_line(*p))
    };
    group.iter().all(|f| {
        q.face_loops(*f).is_some_and(|loops| {
            loops.iter().all(|l| match l {
                TopoLoop::Edges(edges) => edges.iter().all(|&(e, _)| runs_on(e as usize)),
                TopoLoop::Vertex(_) => false,
            })
        })
    })
}

/// A round that gives a flat panel material back can grow both broad faces. The face comparison
/// includes these grown faces in `walls`, even though they are the rims of the round. Their
/// outlines can reach the bend. The other faces must run square through the panel, meeting one
/// of its broad faces or another square wall at each edge.
fn through_flat_panel(body: &Body, q: &Query, walls: &[usize], frame: &Rigid3, t: f64, tol: f64) -> bool {
    let mut through = false;
    for &wall in walls {
        let Some(face) = q.face_loops(wall) else { return false };
        match lean(body, wall, frame, t, tol) {
            Lean::Parallel(depth) if depth.abs() <= tol || (depth - t).abs() <= tol => continue,
            Lean::Square => {}
            _ => return false,
        }
        let (mut near, mut far) = (false, false);
        for bound in &face {
            let TopoLoop::Edges(edges) = bound else { return false };
            for edge in edges {
                let Some(other) = q.edge_faces(edge.0 as usize).into_iter().find(|&f| f != wall) else { return false };
                match lean(body, other, frame, t, tol) {
                    Lean::Parallel(depth) if depth.abs() <= tol => near = true,
                    Lean::Parallel(depth) if (depth - t).abs() <= tol => far = true,
                    Lean::Square => {}
                    _ => return false,
                }
            }
        }
        if !(near && far) {
            return false;
        }
        through = true;
    }
    through
}

/// Whether `group`'s walls come from cutting a single flat panel whose new wall face(s) merged
/// coplanarly with untouched faces of `was` (such as a bend or adjacent flange end wall).
/// Each wall must be square or flush on that panel, every point outside that panel's developed
/// region and thickness must already belong to a coplanar face of `was`, and at least one point
/// inside the panel must be newly cut.
#[allow(clippy::too_many_arguments)]
fn coplanar_flat_panel_wall(
    sk: &SurfaceSheet,
    dev: &Development,
    frames: &[Option<Rigid3>],
    pieces: &[(Piece, Region2)],
    (was, qa): (&Body, &Query),
    (now, qb): (&Body, &Query),
    group: &[usize],
    reach: &BTreeSet<usize>,
    t: f64,
    tol: f64,
    sag: f64,
) -> bool {
    let mut candidates: Vec<usize> = reach
        .iter()
        .filter_map(|&k| match pieces.get(k).map(|x| x.0) {
            Some(Piece::Panel(p))
                if sk.sheet.panels.get(p).is_some_and(|panel| matches!(panel.surface, Surface::Plane)) && matches!(frames.get(p), Some(Some(_))) =>
            {
                Some(p)
            }
            _ => None,
        })
        .collect();
    candidates.sort_unstable();
    candidates.dedup();
    if candidates.is_empty() {
        return false;
    }
    let bounds = |b: &Body| b.exact_bounds().unwrap_or_else(|_| b.outline_bounds());
    let region_bounds = bounds(was).union(&bounds(now));
    let (near, accept) = (tol * 100.0, tol * 10.0);
    let old_tol = sag.max(accept);
    let edges_of = |loops: &[TopoLoop]| -> Vec<usize> {
        loops
            .iter()
            .filter_map(|l| match l {
                TopoLoop::Edges(edges) => Some(edges),
                TopoLoop::Vertex(_) => None,
            })
            .flatten()
            .map(|&(e, _)| e as usize)
            .collect()
    };
    let was_faces: Vec<(usize, Option<FaceSurface>, Vec<usize>)> =
        (0..qa.face_count()).map(|o| (o, face_surface(was, o), edges_of(&qa.face_loops(o).unwrap_or_default()))).collect();

    let mut wall_info = Vec::with_capacity(group.len());
    for &wall in group {
        let Some(loops) = qb.face_loops(wall) else {
            return false;
        };
        let mut pts = Vec::new();
        for bound in &loops {
            let TopoLoop::Edges(edges) = bound else {
                return false;
            };
            for &(e, _) in edges {
                let e = e as usize;
                let Some(edge_pts) = qb.edge_points(e, sag) else {
                    return false;
                };
                pts.extend(edge_pts.into_iter().map(|(_, pt)| pt));
                if let Some([t0, t1]) = qb.edge_interval(e)
                    && let Some((mid, _)) = qb.edge_at(e, 0.5 * (t0 + t1))
                {
                    pts.push(mid);
                }
            }
        }
        if pts.is_empty() {
            return false;
        }
        let under: Vec<(usize, Vec<usize>)> = if let Some(here @ FaceSurface::Plane { normal: wall_n, .. }) = face_surface(now, wall) {
            was_faces
                .iter()
                .filter(|(_, old, _)| {
                    old.as_ref().is_some_and(|old| {
                        solidcraft_kernel::same_surface(&here, old, accept, &region_bounds)
                            && matches!(*old, FaceSurface::Plane { normal: old_n, .. } if wall_n.dot(old_n) > 0.5)
                    })
                })
                .map(|(o, _, edges)| (*o, edges.clone()))
                .collect()
        } else {
            Vec::new()
        };
        wall_info.push((wall, pts, under));
    }
    let in_under = |under: &[(usize, Vec<usize>)], pt: Vec3| -> bool {
        under.iter().any(|(o, edges)| {
            qa.face_contains(*o, pt, old_tol) || edges.iter().any(|&oe| qa.edge_distance(oe, pt, sag).is_some_and(|d| d <= old_tol))
        })
    };

    let mut matched = 0usize;
    for &p in &candidates {
        let Some(Some(frame)) = frames.get(p) else { continue };
        let Some(panel) = sk.sheet.panels.get(p) else { continue };
        let Some(back) = dev.placements.get(p).copied().flatten().map(|pl| pl.inverse()) else { continue };
        let flat_regions: Vec<Region2> = pieces.iter().filter(|(kind, _)| *kind == Piece::Panel(p)).map(|(_, r)| back.region(r)).collect();
        if flat_regions.is_empty() {
            continue;
        }
        let slab = Slab::new(&panel.surface, *frame, t);
        let on_region = |r: &Region2, p: Vec2| {
            let near_outline =
                r.loops().flat_map(|l| &l.segs).any(|s| solidcraft_kernel::affine::segment_distance(s, p).is_some_and(|dist| dist <= near));
            near_outline
                || (solidcraft_kernel::affine::loop_holds(&r.outer, p) != Some(false)
                    && !r.holes.iter().any(|h| solidcraft_kernel::affine::loop_holds(h, p) == Some(true)))
        };
        let in_panel = |pt: Vec3| slab.depth(pt).is_some_and(|d| d.w >= -near && d.w <= t + near && flat_regions.iter().any(|r| on_region(r, d.at)));
        let (mut any_coplanar, mut has_new_panel_part) = (false, false);
        let mut ok = true;
        for &(wall, ref pts, ref under) in &wall_info {
            match lean(now, wall, frame, t, tol) {
                Lean::Parallel(depth) if depth.abs() <= tol || (depth - t).abs() <= tol => {
                    if !pts.iter().all(|&pt| in_panel(pt)) {
                        ok = false;
                        break;
                    }
                }
                Lean::Square => {
                    if pts.iter().any(|&pt| in_panel(pt) && !in_under(under, pt)) {
                        has_new_panel_part = true;
                    }
                    if !under.is_empty() && pts.iter().any(|&pt| in_under(under, pt)) {
                        any_coplanar = true;
                    }
                    if !pts.iter().all(|&pt| in_panel(pt)) {
                        if under.is_empty() || !pts.iter().all(|&pt| in_panel(pt) || in_under(under, pt)) {
                            ok = false;
                            break;
                        }
                        any_coplanar = true;
                    }
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && any_coplanar && has_new_panel_part {
            matched += 1;
        }
    }
    matched == 1
}

/// Whether `u` and `v` run parallel within `tol` over a body of size `size`.
fn parallel(u: Vec3, v: Vec3, size: f64, tol: f64) -> bool {
    cad_geom::affine::lines_angle_deg(u.into(), v.into()).is_some_and(|a| a.to_radians() * size <= tol)
}

/// Which of the panel's two faces the walls `group` reach, and whether they reach any other face
/// but their own.
fn meets(now: &Body, q: &Query, frame: &Rigid3, t: f64, group: &[usize], tol: f64) -> (bool, bool, bool) {
    let size = now.size();
    let (mut near, mut far, mut stray) = (false, false, false);
    for &f in group {
        let Some(face) = q.face_loops(f) else { continue };
        for l in &face {
            let TopoLoop::Edges(edges) = l else { continue };
            for g in edges.iter().flat_map(|oe| q.edge_faces(oe.0 as usize)) {
                if g == f || group.contains(&g) {
                    continue;
                }
                let depth = match face_surface(now, g) {
                    Some(FaceSurface::Plane { normal, point }) if parallel(normal.vec(), frame.z, size, tol) => {
                        Some(cad_geom::vector::distance_along(point.into(), frame.shift.into(), frame.z.into()))
                    }
                    _ => None,
                };
                match depth {
                    Some(d) if d.abs() <= tol => near = true,
                    Some(d) if (d - t).abs() <= tol => far = true,
                    _ => stray = true,
                }
            }
        }
    }
    (near, far, stray)
}

/// The cut's walls as they are read: those joined to each other, each with the pieces of the flat
/// it reaches. An older cut can part the walls of one bore along a panel in two, one of them on
/// that panel alone. Where it runs to the sheet's edge, the outline closes only between the two,
/// so it is read with the walls that cross from that panel (#41033).
fn wall_groups(
    now: &Body,
    q: &Query,
    folded: &Folded<'_>,
    pieces: &[(Piece, Region2)],
    frames: &[Option<Rigid3>],
    walls: &[usize],
    t: f64,
    tol: f64,
    sag: f64,
) -> std::result::Result<Vec<(Vec<usize>, BTreeSet<usize>)>, String> {
    let (mut crossing, mut parted) = (Vec::new(), Vec::new());
    for group in components(q, walls).map_err(|e| e.to_string())? {
        let reach = reached(q, folded, &group, sag).map_err(|e| e.to_string())?;
        let alone = match reach.iter().map(|k| pieces.get(*k).map(|p| p.0)).collect::<Vec<_>>().as_slice() {
            [Some(Piece::Panel(p))] => frames.get(*p).copied().flatten(),
            _ => None,
        };
        let runs_off = alone.is_some_and(|frame| {
            group.iter().any(|f| matches!(lean(now, *f, &frame, t, tol), Lean::Lying(..))) && meets(now, q, &frame, t, &group, tol).2
        });
        if runs_off { &mut parted } else { &mut crossing }.push((group, reach));
    }
    for (group, reach) in parted {
        match crossing.iter_mut().find(|(_, r): &&mut (Vec<usize>, BTreeSet<usize>)| r.len() > 1 && !r.is_disjoint(&reach)) {
            Some((with, r)) => {
                with.extend(group);
                r.extend(reach);
            }
            None => crossing.push((group, reach)),
        }
    }
    Ok(crossing)
}

/// What the cut takes through flat panel `name` (its frame `frame`, `t` thick) with each bore
/// lying in it, and the walls of `here` (faces of `now`, the cut's in the panel) it is read from.
/// A bore lying in the panel is a cylinder along it, ended by planes square to its axis. Its walls
/// run from face to face but lean into the fibers, so what it takes is its shadow, not what the
/// panel's faces show of it: the section of its material through the thickness is widest at its
/// axis, or, where its axis lies past a face, at that face, and every fiber through that widest
/// section meets the bore. So its shadow is a band as wide as that, along its axis between its
/// ends, in closed form. Refused, where walls lie on a cylinder along the panel: walls that don't
/// run through the sheet (a bore that reaches one face or none, a rounded face edge), as the
/// shadow refuses them; and a bore that reaches the panel's edge or any face but its own and the
/// panel's two, or with walls of other kinds or ends not square to its axis (not supported yet).
fn lying(
    now: &Body,
    q: &Query,
    frame: &Rigid3,
    t: f64,
    here: &[usize],
    name: &str,
    tol: f64,
) -> std::result::Result<(Vec<Region2>, BTreeSet<usize>), String> {
    let (mut bands, mut read) = (Vec::new(), BTreeSet::new());
    if !here.iter().any(|f| matches!(lean(now, *f, frame, t, tol), Lean::Lying(..))) {
        return Ok((bands, read));
    }
    let size = now.size();
    let parallel = |u: Vec3, v: Vec3| parallel(u, v, size, tol);
    for group in components(q, here).map_err(|e| e.to_string())? {
        let Some((o, a, r)) = group.iter().find_map(|f| match lean(now, *f, frame, t, tol) {
            Lean::Lying(o, a, r) => Some((o, a, r)),
            _ => None,
        }) else {
            continue;
        };
        let (near, far, stray) = meets(now, q, frame, t, &group, tol);
        if !(near && far) {
            return Err(format!(
                "{NOT_SQUARE} and don't run through it on {name}: not supported yet (a rounded or chamfered face edge, a drill point)"
            ));
        }
        if stray {
            return Err(format!("reaches the edge of {name} along a bore lying in it: not supported yet"));
        }
        let other = || format!("leaves a bore lying in {name} with walls other than its own and two ends square to its axis: not supported yet");
        // Its walls: the one cylinder, and the planes square to its axis that end it, where they
        // lie along it.
        let mut ends: Vec<f64> = Vec::new();
        for &f in &group {
            match face_surface(now, f) {
                Some(FaceSurface::Cylinder { origin, axis, radius }) => {
                    let off = origin - o;
                    if !(parallel(axis.vec(), a) && (radius - r).abs() <= tol && (off - a * off.dot(a)).len() <= tol) {
                        return Err(other());
                    }
                }
                Some(FaceSurface::Plane { normal, point }) if parallel(normal.vec(), a) => {
                    let s = (point - o).dot(a);
                    if !ends.iter().any(|e| (e - s).abs() <= tol) {
                        ends.push(s);
                    }
                }
                _ => return Err(other()),
            }
        }
        let (lo, hi) = match ends.as_slice() {
            [x, y] => (x.min(*y), x.max(*y)),
            _ => return Err(other()),
        };
        // Where its section through the thickness is widest: at its axis, or at the face nearer
        // it where the axis lies past that face. Half as wide as that, either side of the axis.
        let h = (o - frame.shift).dot(frame.z);
        let off = h.clamp(0.0, t) - h;
        let half = (r * r - off * off).max(0.0).sqrt();
        let c = o - frame.shift;
        let at = Vec2::new(c.dot(frame.x), c.dot(frame.y));
        let Some(way) = Vec2::new(a.dot(frame.x), a.dot(frame.y)).normalized() else { return Err(other()) };
        let side = way.perp() * half;
        let corners = [at + way * lo - side, at + way * hi - side, at + way * hi + side, at + way * lo + side];
        bands.push(Region2 { outer: Loop2::polygon(&corners).ccw(), holes: Vec::new() });
        read.extend(group);
    }
    Ok((bands, read))
}

/// The regions' union, their loops closed within `tol`. The regions are faces of a body, which
/// never overlap: the same region twice (a panel's two faces) is once, and regions apart from
/// each other (a piece inside another's hole) are their own union.
fn union(regions: Vec<Region2>, tol: f64) -> Result<Vec<Region2>> {
    let mut kept: Vec<Region2> = Vec::new();
    for r in regions {
        if !kept.iter().any(|k| same_regions(std::slice::from_ref(k), std::slice::from_ref(&r), tol)) {
            kept.push(r);
        }
    }
    if kept.len() <= 1 || apart(&kept, tol) {
        return Ok(kept);
    }
    let mut it = kept.into_iter();
    let Some(first) = it.next() else { return Ok(Vec::new()) };
    let rest: Vec<Region2> = it.collect();
    Ok(planar_regions_boolean(&[first], &rest, BoolOp::Union, tol)?)
}

/// Whether no two of `regions` come within `tol` of each other by their boxes (see [`loop_box`]):
/// each pair's outlines' boxes, grown by `tol`, are apart, or one's grown box lies inside the box
/// of a hole of the other made of lines and arcs. The hole's box is not grown: a piece that fills
/// a hole to within `tol` (a pocket's floor in the hole it leaves in the face it is sunk from, the
/// same circle a rounding smaller) touches it all round. A hole with any other curve has a box
/// that may reach past it, which says nothing of what lies inside the hole.
fn apart(regions: &[Region2], tol: f64) -> bool {
    let bounds = |l: &Loop2| loop_box(l).inflated(tol);
    let hole = |l: &Loop2| l.segs.iter().all(|s| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. })).then(|| loop_box(l));
    let boxes: Vec<(solidcraft_geom::Aabb2, Vec<solidcraft_geom::Aabb2>)> =
        regions.iter().map(|r| (bounds(&r.outer), r.holes.iter().filter_map(hole).collect())).collect();
    let clear =
        |a: &solidcraft_geom::Aabb2, b: &solidcraft_geom::Aabb2| a.max.x < b.min.x || b.max.x < a.min.x || a.max.y < b.min.y || b.max.y < a.min.y;
    let within =
        |a: &solidcraft_geom::Aabb2, b: &solidcraft_geom::Aabb2| b.min.x < a.min.x && a.max.x < b.max.x && b.min.y < a.min.y && a.max.y < b.max.y;
    boxes
        .iter()
        .enumerate()
        .all(|(i, (a, ah))| boxes.iter().skip(i + 1).all(|(b, bh)| clear(a, b) || bh.iter().any(|h| within(a, h)) || ah.iter().any(|h| within(b, h))))
}

fn area(regions: &[Region2]) -> f64 {
    regions.iter().map(Region2::area).sum()
}

fn perimeter(regions: &[Region2]) -> f64 {
    regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).flat_map(|l| &l.segs).map(|s| s.length()).sum()
}

#[cfg(test)]
thread_local! {
    /// How many times [`same_loop`] ran on this thread.
    static LOOPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many pairs the matching below tested on this thread: a piece's start against another
    /// loop's piece in [`same_loop`], a recess or a countersink against another.
    static PAIRS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn count(counter: &'static std::thread::LocalKey<std::cell::Cell<u64>>) {
    counter.with(|n| n.set(n.get() + 1));
}

/// Below this many pieces, loops, recesses or countersinks to match against, the matching below
/// scans them all: an index would cost more than it saves.
const SCAN_BELOW: usize = 8;

/// How far out (in cells) [`Near`] numbers a point's cell: below 2⁴⁰ cells, a coordinate over a
/// cell's width is off by at most 2⁻¹³ of a cell, so two points within half a cell of each other
/// along an axis are in the same cell or in neighbouring ones.
const KEYED_BELOW: f64 = 1_099_511_627_776.0;

/// Items by points of theirs on a grid of square cells `2 tol` wide: an item with a point within
/// `tol` of a given point (by their distance, so within `tol` along each axis) has it in one of the
/// 3 × 3 cells round that point's. Only a pre-filter: the exact test still decides each item it
/// gives, and an item it leaves out has no point within `tol` of the one asked about.
struct Near {
    cell: f64,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
}

impl Near {
    /// The grid of `points`, each an item and a point of its; `None` where `tol` is no positive
    /// finite width, or a point won't take a cell number (not finite, or too far out): then scan
    /// every item.
    fn new(tol: f64, points: impl IntoIterator<Item = (usize, Vec2)>) -> Option<Near> {
        let cell = 2.0 * tol;
        if !(tol > 0.0 && cell.is_finite()) {
            return None;
        }
        let mut cells: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
        for (i, p) in points {
            let items = cells.entry(cell_of(p, cell)?).or_default();
            if items.last() != Some(&i) {
                items.push(i);
            }
        }
        Some(Near { cell, cells })
    }

    /// The items with a point in the 3 × 3 cells round `p`'s, in order, each once; `None` where
    /// `p` won't take a cell number.
    fn around(&self, p: Vec2) -> Option<Vec<usize>> {
        let (x, y) = cell_of(p, self.cell)?;
        let mut out: Vec<usize> = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                out.extend(self.cells.get(&(x + dx, y + dy)).into_iter().flatten());
            }
        }
        out.sort_unstable();
        out.dedup();
        Some(out)
    }
}

/// The number of the cell `cell` wide that `p` lies in, if it is below [`KEYED_BELOW`] along
/// each axis.
fn cell_of(p: Vec2, cell: f64) -> Option<(i64, i64)> {
    let (x, y) = (p.x / cell, p.y / cell);
    (x.abs() < KEYED_BELOW && y.abs() < KEYED_BELOW).then(|| (x.floor() as i64, y.floor() as i64))
}

/// Whether `test` holds for one of the items `0..n`: of those `near` gives round `at` where it can
/// (an item it leaves out fails `test`, which asks for a point within the grid's `tol` of `at`),
/// else of them all.
fn any_near(near: Option<&Near>, at: Option<Vec2>, n: usize, test: impl FnMut(usize) -> bool) -> bool {
    match near.zip(at).and_then(|(g, p)| g.around(p)) {
        Some(found) => found.into_iter().any(test),
        None => (0..n).any(test),
    }
}

/// [`Near`] over the ends of each of `loops`' pieces, item for loop, where there are enough loops
/// to be worth it.
fn by_ends<'a>(loops: impl ExactSizeIterator<Item = &'a Loop2>, tol: f64) -> Option<Near> {
    if loops.len() < SCAN_BELOW {
        return None;
    }
    Near::new(tol, loops.enumerate().flat_map(|(i, l)| l.segs.iter().flat_map(move |s| [(i, s.start()), (i, s.end())])))
}

/// Where loop `l` starts: its first piece's start, which [`same_loop`] asks to be within `tol` of
/// an end of a piece of the other loop.
fn first_start(l: &Loop2) -> Option<Vec2> {
    l.segs.first().map(|s| s.start())
}

/// Whether loops `a` and `b` are one loop, within `tol`: as many pieces, starting at the same
/// points, as long.
pub(crate) fn same_loop(a: &Loop2, b: &Loop2, tol: f64) -> bool {
    #[cfg(test)]
    count(&LOOPS);
    if a.segs.len() != b.segs.len() {
        return false;
    }
    let length = |l: &Loop2| l.segs.iter().map(|s| s.length()).sum::<f64>();
    (length(a) - length(b)).abs() <= tol * a.segs.len().max(1) as f64 && starts_on_ends(a, b, tol)
}

/// Whether each piece of `a` starts within `tol` of an end of a piece of `b`.
fn starts_on_ends(a: &Loop2, b: &Loop2, tol: f64) -> bool {
    let ends = || Near::new(tol, b.segs.iter().enumerate().flat_map(|(k, t)| [(k, t.start()), (k, t.end())]));
    let near = (b.segs.len() >= SCAN_BELOW).then(ends).flatten();
    a.segs.iter().all(|s| {
        let p = s.start();
        any_near(near.as_ref(), Some(p), b.segs.len(), |k| {
            #[cfg(test)]
            count(&PAIRS);
            b.segs.get(k).is_some_and(|t| t.start().dist(p) <= tol || t.end().dist(p) <= tol)
        })
    })
}

/// Whether each loop of `a` is one of `b`'s (see [`same_loop`]).
fn each_among(a: &[Loop2], b: &[Loop2], tol: f64) -> bool {
    let near = by_ends(b.iter(), tol);
    a.iter().all(|h| any_near(near.as_ref(), first_start(h), b.len(), |k| b.get(k).is_some_and(|l| same_loop(h, l, tol))))
}

/// Whether regions `a` and `b` are the same regions, loop for loop.
fn same_regions(a: &[Region2], b: &[Region2], tol: f64) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let same = |x: &Region2, y: &Region2| x.holes.len() == y.holes.len() && same_loop(&x.outer, &y.outer, tol) && each_among(&x.holes, &y.holes, tol);
    let near = by_ends(b.iter().map(|y| &y.outer), tol);
    a.iter().all(|x| any_near(near.as_ref(), first_start(&x.outer), b.len(), |k| b.get(k).is_some_and(|y| same(x, y))))
}

/// Whether the recesses `a` read from a panel are the ones `b` it has, to `tol`: as many, and each
/// from the same face, as deep, over the same region.
fn same_recesses(a: &[Recess], b: Vec<&Recess>, tol: f64) -> bool {
    if a.len() != b.len() {
        return false;
    }
    // The same region has the same outline (see [`same_regions`]).
    let near = by_ends(b.iter().map(|y| &y.region.outer), tol);
    a.iter().all(|x| {
        any_near(near.as_ref(), first_start(&x.region.outer), b.len(), |k| {
            #[cfg(test)]
            count(&PAIRS);
            b.get(k).is_some_and(|y| {
                x.far == y.far
                    && (x.depth - y.depth).abs() <= tol
                    && same_regions(std::slice::from_ref(&x.region), std::slice::from_ref(&y.region), tol)
            })
        })
    })
}

/// Whether the countersinks `a` read from a panel are the ones `b` it has, to `tol`.
fn same_countersinks(a: &[Countersink], b: Vec<&Countersink>, tol: f64) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let near = (b.len() >= SCAN_BELOW).then(|| Near::new(tol, b.iter().enumerate().map(|(k, y)| (k, y.center)))).flatten();
    a.iter().all(|x| {
        any_near(near.as_ref(), Some(x.center), b.len(), |k| {
            #[cfg(test)]
            count(&PAIRS);
            b.get(k).is_some_and(|y| {
                x.far == y.far
                    && x.center.dist(y.center) <= tol
                    && (x.outer_radius - y.outer_radius).abs() <= tol
                    && (x.half_angle - y.half_angle).abs() <= 1e-6
                    && (x.depth - y.depth).abs() <= tol
                    && (x.head_clearance - y.head_clearance).abs() <= tol
            })
        })
    })
}

/// `list` unioned whenever any two regions come near each other, so a boolean taking them as one
/// operand never sees overlapping pieces.
fn disjoint(list: Vec<Region2>, tol: f64) -> std::result::Result<Vec<Region2>, String> {
    if list.len() <= 1 || apart(&list, tol) {
        return Ok(list);
    }
    let mut out: Vec<Region2> = Vec::new();
    for r in list {
        out = if out.is_empty() {
            vec![r]
        } else {
            planar_regions_boolean(&out, std::slice::from_ref(&r), BoolOp::Union, tol).map_err(|e| e.to_string())?
        };
    }
    Ok(out)
}

/// The 2D region where a near-face countersink `a` (`!a.far`) and a far-face countersink `b`
/// (`b.far`) on the same panel of thickness `t` break through each other: every point where the
/// sum of their conical depths reaches `t`, `k_a |p - c_a| + k_b |p - c_b| <= k_a R_a + k_b R_b - t`
/// with `k = 1 / tan(half_angle)`. Exact circle when coaxial, exact 4-conic ellipse when their
/// half-angles match, and a smooth fitted closed oval otherwise.
fn opposing_breakthrough_pair(a: &Countersink, b: &Countersink, t: f64, tol: f64) -> std::result::Result<Vec<Region2>, String> {
    let (tan_a, tan_b) = (a.half_angle.det_tan(), b.half_angle.det_tan());
    if !(tan_a > 0.0 && tan_b > 0.0 && tan_a.is_finite() && tan_b.is_finite()) {
        return Ok(Vec::new());
    }
    if a.head_clearance + a.depth + b.head_clearance + b.depth <= t + tol {
        return Ok(Vec::new());
    }
    let d = a.center.dist(b.center);
    if d >= a.outer_radius + b.outer_radius - tol {
        return Ok(Vec::new());
    }
    let (ka, kb) = (1.0 / tan_a, 1.0 / tan_b);
    let rhs = ka * a.outer_radius + kb * b.outer_radius + a.head_clearance + b.head_clearance - t;
    if rhs <= tol {
        return Ok(Vec::new());
    }
    let clip = |mut regions: Vec<Region2>| -> std::result::Result<Vec<Region2>, String> {
        for c in [a, b] {
            if c.head_clearance > 0.0 && !regions.is_empty() {
                let disc = Region2 { outer: c.outer_loop(), holes: Vec::new() };
                regions = planar_regions_boolean(&regions, std::slice::from_ref(&disc), BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
            }
        }
        Ok(regions)
    };
    if d <= tol {
        let r = (rhs / (ka + kb)).min(if a.head_clearance > 0.0 { a.outer_radius } else { f64::INFINITY }).min(if b.head_clearance > 0.0 {
            b.outer_radius
        } else {
            f64::INFINITY
        });
        return Ok(if r > tol { vec![Region2 { outer: Loop2::circle(a.center, r), holes: Vec::new() }] } else { Vec::new() });
    }
    let u = (b.center - a.center) * (1.0 / d);
    let v = Vec2::new(-u.y, u.x);
    if (ka - kb).abs() <= 1e-9 * ka.max(kb) {
        let semi_major = rhs / (2.0 * ka);
        let semi_focal = 0.5 * d;
        if semi_major <= semi_focal + tol {
            return Ok(Vec::new());
        }
        let semi_minor = (semi_major * semi_major - semi_focal * semi_focal).max(0.0).sqrt();
        if semi_minor <= tol {
            return Ok(Vec::new());
        }
        let mid = (a.center + b.center) * 0.5;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (p0, p1, p2, p3) = (mid + u * semi_major, mid + v * semi_minor, mid - u * semi_major, mid - v * semi_minor);
        let (q0, q1, q2, q3) = (
            mid + u * semi_major + v * semi_minor,
            mid - u * semi_major + v * semi_minor,
            mid - u * semi_major - v * semi_minor,
            mid + u * semi_major - v * semi_minor,
        );
        let outer = Loop2 {
            segs: vec![
                Seg2::Conic { a: p0, apex: q0, b: p1, w },
                Seg2::Conic { a: p1, apex: q1, b: p2, w },
                Seg2::Conic { a: p2, apex: q2, b: p3, w },
                Seg2::Conic { a: p3, apex: q3, b: p0, w },
            ],
        }
        .ccw();
        return clip(vec![Region2 { outer, holes: Vec::new() }]);
    }
    // General Cartesian oval `ka |p - c_a| + kb |p - c_b| <= rhs`: strictly convex. Solve its
    // exact interval along the line joining `c_a` and `c_b`, then sample rays around the midpoint.
    let (f0, fd) = (kb * d, ka * d);
    if f0 >= rhs - tol && fd >= rhs - tol {
        return Ok(Vec::new());
    }
    let x_min = if f0 < rhs { (kb * d - rhs) / (ka + kb) } else { (kb * d - rhs) / (kb - ka) };
    let x_max = if fd < rhs { (rhs + kb * d) / (ka + kb) } else { (rhs - kb * d) / (ka - kb) };
    if !(x_max - x_min > tol) {
        return Ok(Vec::new());
    }
    let origin = a.center + u * (0.5 * (x_min + x_max));
    let r_hi = (x_max - x_min) + d + a.outer_radius + b.outer_radius;
    const N: usize = 64;
    let mut pts = Vec::with_capacity(N + 1);
    for k in 0..N {
        let (sin_t, cos_t) = (TAU * k as f64 / N as f64).det_sin_cos();
        let dir = u * cos_t + v * sin_t;
        let (mut lo, mut hi) = (0.0, r_hi);
        for _ in 0..52 {
            let mid = 0.5 * (lo + hi);
            let p = origin + dir * mid;
            if ka * p.dist(a.center) + kb * p.dist(b.center) <= rhs {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        pts.push(origin + dir * (0.5 * (lo + hi)));
    }
    let Some(first) = pts.first().copied() else { return Ok(Vec::new()) };
    pts.push(first);
    let (Some(head), Some(tail)) = (pts.get(..=N / 2), pts.get(N / 2..)) else { return Ok(Vec::new()) };
    let mut segs = curve_through(head);
    segs.extend(curve_through(tail));
    if segs.is_empty() { Ok(Vec::new()) } else { clip(vec![Region2 { outer: Loop2 { segs }.ccw(), holes: Vec::new() }]) }
}

/// Union of the 2D breakthrough regions where opposing countersinks on one panel of thickness `t`
/// remove more than `t` together.
pub(crate) fn opposing_breakthrough(countersinks: &[Countersink], t: f64, tol: f64) -> std::result::Result<Vec<Region2>, String> {
    let mut regions = Vec::new();
    for a in countersinks.iter().filter(|c| !c.far) {
        for b in countersinks.iter().filter(|c| c.far) {
            regions.extend(opposing_breakthrough_pair(a, b, t, tol)?);
        }
    }
    disjoint(regions, tol)
}

/// Where countersinks from both faces overlap on the same panel without breaking through, material
/// between them is seen on neither face; their common footprint less any breakthrough opening
/// (clipped to `own`) is still part of the panel's footprint before the cut.
fn double_countersink_footprint(
    countersinks: &[(Countersink, Vec<usize>)],
    own: &[Region2],
    t: f64,
    tol: f64,
) -> std::result::Result<Vec<Region2>, String> {
    let near: Vec<Region2> = countersinks.iter().filter(|(c, _)| !c.far).map(|(c, _)| c.footprint()).collect();
    let far: Vec<Region2> = countersinks.iter().filter(|(c, _)| c.far).map(|(c, _)| c.footprint()).collect();
    if near.is_empty() || far.is_empty() || own.is_empty() {
        return Ok(Vec::new());
    }
    let near = disjoint(near, tol)?;
    let far = disjoint(far, tol)?;
    let common = planar_regions_boolean(&near, &far, BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
    if common.is_empty() {
        return Ok(Vec::new());
    }
    let cs_only: Vec<Countersink> = countersinks.iter().map(|(c, _)| c.clone()).collect();
    let breakthrough = opposing_breakthrough(&cs_only, t, tol)?;
    let common =
        if breakthrough.is_empty() { common } else { planar_regions_boolean(&common, &breakthrough, BoolOp::Cut, tol).map_err(|e| e.to_string())? };
    if common.is_empty() {
        return Ok(Vec::new());
    }
    planar_regions_boolean(&common, own, BoolOp::Intersect, tol).map_err(|e| e.to_string())
}

/// Adds the 2D material behind `countersinks` back onto each side's seen regions (`near_raw`,
/// `far_raw`), clipped to `footprint` and to what the opposite side still holds (excluding any
/// region where opposing countersinks break through the thickness `t`), so that a countersunk hole
/// reads as its through-bore (or blind floor) rather than as unequal faces.
fn fill_countersinks(
    near_raw: Vec<Region2>,
    far_raw: Vec<Region2>,
    countersinks: &[(Countersink, Vec<usize>)],
    footprint: &[Region2],
    t: f64,
    tol: f64,
) -> std::result::Result<(Vec<Region2>, Vec<Region2>), String> {
    if countersinks.is_empty() {
        return Ok((near_raw, far_raw));
    }
    let has_near = countersinks.iter().any(|(c, _)| !c.far);
    let has_far = countersinks.iter().any(|(c, _)| c.far);
    let both = has_near && has_far;
    let breakthrough = if both {
        let cs_only: Vec<Countersink> = countersinks.iter().map(|(c, _)| c.clone()).collect();
        opposing_breakthrough(&cs_only, t, tol)?
    } else {
        Vec::new()
    };
    let side_regions = |far_side: bool| -> std::result::Result<Vec<Region2>, String> {
        let raw: Vec<Region2> = countersinks
            .iter()
            .filter(|(c, _)| c.far == far_side)
            .map(|(c, _)| if both { c.footprint() } else { Region2 { outer: c.outer_loop(), holes: Vec::new() } })
            .collect();
        if raw.is_empty() || footprint.is_empty() {
            return Ok(Vec::new());
        }
        let raw = disjoint(raw, tol)?;
        let clipped = planar_regions_boolean(&raw, footprint, BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
        if breakthrough.is_empty() || clipped.is_empty() {
            return Ok(clipped);
        }
        planar_regions_boolean(&clipped, &breakthrough, BoolOp::Cut, tol).map_err(|e| e.to_string())
    };
    let cs_near = side_regions(false)?;
    let cs_far = side_regions(true)?;
    let near = if cs_near.is_empty() {
        near_raw.clone()
    } else {
        let opp = if cs_far.is_empty() {
            far_raw.clone()
        } else if far_raw.is_empty() {
            cs_far.clone()
        } else {
            planar_regions_boolean(&far_raw, &cs_far, BoolOp::Union, tol).map_err(|e| e.to_string())?
        };
        let fill =
            if opp.is_empty() { Vec::new() } else { planar_regions_boolean(&cs_near, &opp, BoolOp::Intersect, tol).map_err(|e| e.to_string())? };
        if fill.is_empty() {
            near_raw.clone()
        } else if near_raw.is_empty() {
            fill
        } else {
            planar_regions_boolean(&near_raw, &fill, BoolOp::Union, tol).map_err(|e| e.to_string())?
        }
    };
    let far = if cs_far.is_empty() {
        far_raw
    } else {
        let opp = if cs_near.is_empty() {
            near_raw
        } else if near_raw.is_empty() {
            cs_near
        } else {
            planar_regions_boolean(&near_raw, &cs_near, BoolOp::Union, tol).map_err(|e| e.to_string())?
        };
        let fill =
            if opp.is_empty() { Vec::new() } else { planar_regions_boolean(&cs_far, &opp, BoolOp::Intersect, tol).map_err(|e| e.to_string())? };
        if fill.is_empty() {
            far_raw
        } else if far_raw.is_empty() {
            fill
        } else {
            planar_regions_boolean(&far_raw, &fill, BoolOp::Union, tol).map_err(|e| e.to_string())?
        }
    };
    Ok((near, far))
}

/// Whether every region of `a` lies in a region of `b` by their loops (so `a` ∩ `b` is `a`): its
/// outline is that region's and it has each of that region's holes, or it lies in a new hole of
/// one that does (a piece a cut left inside it, as faces of one body never overlap).
fn inside_by_loops(a: &[Region2], b: &[Region2], tol: f64) -> bool {
    let holds = |x: &Region2, y: &Region2| same_loop(&x.outer, &y.outer, tol) && y.holes.iter().all(|k| x.holes.iter().any(|h| same_loop(h, k, tol)));
    let new_hole_at = |p: Vec2| {
        a.iter().any(|x| b.iter().any(|y| holds(x, y) && x.holes.iter().any(|h| self::holds(h, p) && !y.holes.iter().any(|k| same_loop(h, k, tol)))))
    };
    a.iter().all(|x| b.iter().any(|y| holds(x, y)) || x.outer.segs.first().is_some_and(|s| new_hole_at(s.start())))
}

/// The innermost of `loops` round `at`, none where no loop goes round it. The loops of what a cut
/// took and left don't cross, so those round one point lie inside each other, and the innermost
/// is the one with the least area.
fn innermost(loops: &[Loop2], at: Vec2) -> Option<usize> {
    let round = loops.iter().enumerate().filter(|(_, l)| holds(l, at));
    round.map(|(k, l)| (k, l.signed_area().abs())).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(k, _)| k)
}

/// What `footprint` loses to `near` (`footprint` − `near`), read off their loops where `near` is
/// `footprint` with holes cut in it and pieces left inside them: each new hole is a region gone,
/// less the pieces inside it, and so is each hole of such a piece (a slot inside a cut frame,
/// #42939). None where the loops don't say so (a cut through an outline).
fn gone_by_loops(footprint: &[Region2], near: &[Region2], tol: f64) -> Option<Vec<Region2>> {
    let mut gone: Vec<Loop2> = Vec::new();
    let mut islands: Vec<&Region2> = Vec::new();
    let mut matched = vec![false; footprint.len()];
    for x in near {
        let Some(k) = footprint.iter().position(|y| same_loop(&x.outer, &y.outer, tol)) else {
            islands.push(x);
            continue;
        };
        let y = footprint.get(k)?;
        if !y.holes.iter().all(|k| x.holes.iter().any(|h| same_loop(h, k, tol))) {
            return None;
        }
        matched[k] = true;
        gone.extend(x.holes.iter().filter(|h| !y.holes.iter().any(|k| same_loop(h, k, tol))).map(Loop2::ccw));
    }
    if !matched.iter().all(|m| *m) {
        return None;
    }
    gone.extend(islands.iter().flat_map(|island| &island.holes).map(Loop2::ccw));
    // Each piece left inside a new hole is a hole of what is gone there.
    let mut left: Vec<Vec<Loop2>> = vec![Vec::new(); gone.len()];
    for island in islands {
        let at = island.outer.segs.first()?.start();
        left.get_mut(innermost(&gone, at)?)?.push(island.outer.ccw().reversed());
    }
    Some(gone.into_iter().zip(left).map(|(outer, holes)| Region2 { outer, holes }).collect())
}

/// Whether region `g` reaches within `near` of the outline of any of `of`.
fn touches(g: &Region2, of: &[Region2], near: f64) -> bool {
    let pts = g.outer.polyline(near.max(1e-6));
    of.iter().flat_map(|r| &r.outer.segs).any(|s| (&pts).into_iter().any(|p| s.point_at(s.closest_param(*p).clamp(0.0, 1.0)).dist(*p) <= near))
}

/// The edges the rips give panel `p` of the development `dev`, in the panel's chart, each with its
/// rip's joint: where a rip cut the panel back from its own edge along it (see
/// [`EdgeFrom::Rip`]), as a corner closed with a gap has it. None for a panel no rip cuts.
fn rip_edges(dev: &Development, p: usize) -> Vec<(usize, Seg2)> {
    let (Some(Some(laid)), Some(Some(at))) = (dev.panels.get(p), dev.placements.get(p)) else { return Vec::new() };
    let back = at.inverse();
    std::iter::once(&laid.region.outer)
        .chain(&laid.region.holes)
        .zip(&laid.origins)
        .flat_map(|(l, from)| l.segs.iter().zip(from))
        .filter_map(|(s, from)| match from {
            EdgeFrom::Rip(j) => Some((*j, back.seg(s))),
            EdgeFrom::Own(_) => None,
        })
        .collect()
}

/// `g`, a region a cut took through panel `p` of `sk` (in its chart), run on across the lap of
/// each rip whose new edge it reaches (`rips`, see [`rip_edges`]) to the rip's line: the band's
/// rectangle over the stretch where `g` reaches the band's inner line, from that line out to the
/// rip's (see [`crate::sheet_surface_features::reaches`]), joined to `g` by the planar booleans.
/// The lap is never material, so this takes no more of the panel than `g` does; it puts the cut
/// in the panel's outline as drawn. Where `g` only touches the edge, at a point, nothing runs on
/// (it stays a hole of the panel). Refused where the rip's edge on the panel isn't one straight
/// edge cut alike all along (see [`crate::sheet_surface_features::lap_band`]).
fn across_laps(sk: &SurfaceSheet, p: usize, g: Region2, rips: &[(usize, Seg2)], tol: f64) -> std::result::Result<Region2, String> {
    let t = sk.sheet.thickness;
    let mut laps: Vec<Region2> = Vec::new();
    for (j, joint) in sk.sheet.joints.iter().enumerate() {
        let JointKind::Rip(rip) = &joint.kind else { continue };
        let edges: Vec<Seg2> = rips.iter().filter(|(k, _)| *k == j).map(|(_, s)| *s).collect();
        if edges.is_empty() || !reaches(&g, &edges, tol)? {
            continue;
        }
        for (panel, on_a) in [(joint.a.panel, true), (joint.b.panel, false)] {
            if panel != p {
                continue;
            }
            let Some(band) = crate::sheet_surface_features::lap_band(rip, on_a, t) else {
                let name = sk.sheet.panels.get(p).map_or("a panel", |x| x.name.as_str());
                return Err(format!("reaches the edge a rip left on {name}, which isn't one straight edge cut alike all along: not supported yet"));
            };
            // An overlap's band is metal: the cut takes what it takes of it.
            if band.cut <= 0.0 {
                continue;
            }
            for (lo, hi) in crate::sheet_surface_features::reaches(&g, &band) {
                laps.push(band.stretch(lo, hi));
            }
        }
    }
    if laps.is_empty() {
        return Ok(g);
    }
    let joined = planar_regions_boolean(std::slice::from_ref(&g), &laps, BoolOp::Union, tol).map_err(|e| e.to_string())?;
    match <[Region2; 1]>::try_from(joined) {
        Ok([one]) => Ok(one),
        Err(_) => Err("can't be kept in the sheet yet: run on across a rip's lap, it doesn't join up".into()),
    }
}

/// Whether `rip`, an overlap at a corner, runs its `a` panel (`on_a`) or its `b` panel on past the
/// panel's outline (a cut below 0, see [`Lap::cuts`]) in a sheet `t` thick.
///
/// [`Lap::cuts`]: solidcraft_feature_sheet_metal::Lap::cuts
fn runs_past(rip: &Rip, on_a: bool, t: f64) -> bool {
    rip.turns.iter().map(|turn| rip.lap.cuts(*turn, t)).any(|(a, b)| if on_a { a < 0.0 } else { b < 0.0 })
}

/// `region`, the outline of panel `p` of `sk`, with the metal each overlap at a corner runs on past
/// it (see [`runs_past`]), as the development `dev` lays the panel out: where the panel's faces and
/// a cut's walls are looked for. `region` itself where no overlap does.
fn with_overlaps(sk: &SurfaceSheet, dev: &Development, p: usize, region: &Region2, tol: f64) -> std::result::Result<Region2, String> {
    let t = sk.sheet.thickness;
    let past = sk.sheet.joints.iter().any(
        |j| matches!(&j.kind, JointKind::Rip(rip) if (j.a.panel == p && runs_past(rip, true, t)) || (j.b.panel == p && runs_past(rip, false, t))),
    );
    let (true, Some(Some(laid)), Some(Some(at))) = (past, dev.panels.get(p), dev.placements.get(p)) else { return Ok(region.clone()) };
    let metal = at.inverse().region(&laid.region);
    let joined = planar_regions_boolean(std::slice::from_ref(region), &[metal], BoolOp::Union, tol).map_err(|e| e.to_string())?;
    <[Region2; 1]>::try_from(joined)
        .map(|[one]| one)
        .map_err(|_| "can't be kept in the sheet yet: a wall's outline and its overlap at a corner don't join up".into())
}

/// Whether panel `p`'s outline can't hold what a cut through `g` (in the panel's chart) takes of the
/// panel's `material`: some of it is, or lies along, metal that an overlap at a corner runs on past
/// the outline (see [`runs_past`]). The rip carries each stretch the outline
/// keeps of its edge out to the overlap's end, and nothing beside it. So the outline holds only a
/// cut that takes the overlap's whole width wherever it takes the rip's edge, and takes none of it
/// elsewhere. Any other cut is kept as a cut of the sheet's (see [`Cut`]), which is made after the
/// rips.
pub(crate) fn cuts_overlap(sk: &SurfaceSheet, p: usize, material: &[Region2], g: &Region2, tol: f64) -> std::result::Result<bool, String> {
    let t = sk.sheet.thickness;
    let both = |a: &[Region2], b: &[Region2], op: BoolOp| planar_regions_boolean(a, b, op, tol).map_err(|e| e.to_string());
    let cut = std::slice::from_ref(g);
    let slack = tol * 10.0 * perimeter(cut).max(1.0);
    for joint in &sk.sheet.joints {
        let JointKind::Rip(rip) = &joint.kind else { continue };
        for (panel, on_a) in [(joint.a.panel, true), (joint.b.panel, false)] {
            if panel != p || !runs_past(rip, on_a, t) {
                continue;
            }
            let Some(band) = crate::sheet_surface_features::lap_band(rip, on_a, t) else {
                // Not one straight edge run on alike: any cut that reaches the edge, or metal past
                // the outline, is the sheet's.
                let (edge, points) = if on_a { (&rip.curves.0, &rip.edges.0) } else { (&rip.curves.1, &rip.edges.1) };
                let edge = if edge.is_empty() { points.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect() } else { edge.clone() };
                if reaches(g, &edge, tol)? {
                    return Ok(true);
                }
                let Some(own) = sk.sheet.panels.get(p) else { continue };
                let beyond = both(cut, std::slice::from_ref(&own.region), BoolOp::Cut)?;
                if !beyond.is_empty() && area(&both(&beyond, material, BoolOp::Intersect)?) > slack {
                    return Ok(true);
                }
                continue;
            };
            let overlap = both(&[band.stretch(0.0, band.length)], material, BoolOp::Intersect)?;
            let taken = both(&overlap, cut, BoolOp::Intersect)?;
            // What the overlap loses beside the stretches of the rip's edge the outline loses.
            let edge = crate::sheet_surface_features::LapBand { cut: 0.0, ..band };
            let beside: Vec<Region2> = crate::sheet_surface_features::reaches(g, &edge).into_iter().map(|(lo, hi)| band.stretch(lo, hi)).collect();
            let lost = if beside.is_empty() { Vec::new() } else { both(&overlap, &beside, BoolOp::Intersect)? };
            let differ = |a: &[Region2], b: &[Region2]| -> std::result::Result<bool, String> {
                Ok(!a.is_empty() && if b.is_empty() { area(a) > slack } else { area(&both(a, b, BoolOp::Cut)?) > slack })
            };
            if differ(&taken, &lost)? || differ(&lost, &taken)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether region `g` reaches any of `edges`: its outline comes within `near` of one (crosses it,
/// runs along it or touches it, if only at a point), or it holds one. Points within `near` are
/// one point, as the body reads them; nothing else is close. Read exactly for each kind of curve
/// (see [`near_each_other`]), never from points along them; refused for a pair of curves no exact
/// form is known for.
fn reaches(g: &Region2, edges: &[Seg2], near: f64) -> std::result::Result<bool, String> {
    for e in edges {
        for s in &g.outer.segs {
            if near_each_other(e, s, near)? {
                return Ok(true);
            }
        }
    }
    // Clear of the outline, an edge lies all inside it or all outside it.
    Ok(edges.iter().any(|e| holds(&g.outer, e.start())))
}

/// What kind of curve `s` is, for a refusal.
fn kind(s: &Seg2) -> String {
    match s {
        Seg2::Line { .. } => "line".into(),
        Seg2::Arc { .. } => "arc".into(),
        Seg2::Cubic { .. } => "cubic".into(),
        Seg2::Conic { .. } => "conic".into(),
        Seg2::Bezier { n, .. } => format!("curve of degree {n}"),
    }
}

/// The points of segment `s` that reach furthest along each of `ways` and against it: a line's
/// ends; an arc's ends and each point of its circle furthest along a way or against it that lies
/// within its sweep (see [`on_arc`]); a Bézier's or a conic's control points, which hold the curve
/// (a conic's weight is above 0) but may lie off it. Read along any of `ways`, the least and the
/// greatest of them are the segment's own for a line and an arc, and reach at least as far as the
/// segment does for any other curve.
pub(crate) fn extremes(s: &Seg2, ways: &[Vec2]) -> Vec<Vec2> {
    match *s {
        Seg2::Line { a, b } => vec![a, b],
        Seg2::Arc { center, radius, start, sweep } => {
            let mut pts = vec![s.start(), s.end()];
            // Any way of some length, however small: along one of none, the ends answer.
            for w in ways.iter().filter(|w| w.len() > 0.0).map(|w| *w / w.len()) {
                pts.extend([w, -w].into_iter().filter(|d| on_arc(*d, start, sweep)).map(|d| center + d * radius));
            }
            pts
        }
        Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
        Seg2::Conic { a, apex, b, .. } => vec![a, apex, b],
        Seg2::Bezier { n, p } => p.iter().take(usize::from(n) + 1).copied().collect(),
    }
}

/// A box round `s` that holds it: a line's and an arc's own, exactly (an arc's ends and each of
/// its circle's four points center ± radius along x and along y that lies within its sweep, see
/// [`extremes`]); for a cubic, a conic or a Bézier the box of its control points, a sure box that
/// holds the curve and may reach past it.
pub(crate) fn seg_box(s: &Seg2) -> (Vec2, Vec2) {
    let pts = extremes(s, &[Vec2::X, Vec2::Y]);
    let lo = pts.iter().fold(Vec2::new(f64::INFINITY, f64::INFINITY), |m, q| Vec2::new(m.x.min(q.x), m.y.min(q.y)));
    let hi = pts.iter().fold(Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY), |m, q| Vec2::new(m.x.max(q.x), m.y.max(q.y)));
    (lo, hi)
}

/// The box of loop `l`, its segments' boxes joined (see [`seg_box`]): the loop's own where it is
/// made of lines and arcs, and a sure box that holds it where it has any other curve. Empty for a
/// loop of no segments.
pub(crate) fn loop_box(l: &Loop2) -> solidcraft_geom::Aabb2 {
    l.segs.iter().map(seg_box).fold(solidcraft_geom::Aabb2::EMPTY, |b, (min, max)| b.union(&solidcraft_geom::Aabb2 { min, max }))
}

/// The box of loop `l` carried into space by `to`, an affine map of its plane (a plane's or a
/// frame's placing, say): each segment's points furthest along each axis of space and against it
/// (see [`extremes`]), carried. The carried loop's own box where it is made of lines and arcs; a
/// sure box where it has any other curve, whose control points an affine map carries onto the
/// carried curve's.
pub(crate) fn loop_box_in(l: &Loop2, to: impl Fn(Vec2) -> Vec3) -> solidcraft_geom::Aabb3 {
    let o = to(Vec2::ZERO);
    let (x, y) = (to(Vec2::X) - o, to(Vec2::Y) - o);
    // Along each axis of space a carried point moves its x times that axis's share of `x`, and
    // its y times its share of `y`.
    let ways = [Vec2::new(x.x, y.x), Vec2::new(x.y, y.y), Vec2::new(x.z, y.z)];
    let mut b = solidcraft_geom::Aabb3::EMPTY;
    for p in l.segs.iter().flat_map(|s| extremes(s, &ways)) {
        b.add(to(p));
    }
    b
}

/// Whether segments `x` and `y` come within `near` of each other, exactly: a line with any curve
/// (see [`line_near`]), two arcs (see [`arcs_near`]). Two curves of other kinds whose boxes meet
/// are refused: no exact form is known for them here.
pub(crate) fn near_each_other(x: &Seg2, y: &Seg2, near: f64) -> std::result::Result<bool, String> {
    let ((xl, xh), (yl, yh)) = (seg_box(x), seg_box(y));
    if xl.x - yh.x > near || yl.x - xh.x > near || xl.y - yh.y > near || yl.y - xh.y > near {
        return Ok(false);
    }
    match (x, y) {
        (Seg2::Line { a, b }, other) | (other, Seg2::Line { a, b }) => Ok(line_near(*a, *b, other, near)),
        (Seg2::Arc { .. }, Seg2::Arc { .. }) => Ok(arcs_near(x, y, near)),
        _ => Err(format!("reaches the {} edge a rip left along a {} of its own: not supported yet", kind(x), kind(y))),
    }
}

/// How far point `p` lies from the segment from `a` to `b`.
pub(crate) fn to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let t = if d.dot(d) > 0.0 { ((p - a).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
    p.dist(a + d * t)
}

/// Whether the way `v` from an arc's center lies within the arc, from angle `start` round
/// `sweep` (counter-clockwise where above 0).
pub(crate) fn on_arc(v: Vec2, start: f64, sweep: f64) -> bool {
    sweep.abs() >= TAU || ((v.y.det_atan2(v.x) - start) * sweep.signum()).rem_euclid(TAU) <= sweep.abs()
}

/// How far point `p` lies from the arc round `center`, `radius` from it, from `start` round
/// `sweep`, which ends at `ends`: square to it where the way to `p` lies within it, else from an
/// end.
pub(crate) fn to_arc(p: Vec2, (center, radius, start, sweep): (Vec2, f64, f64, f64), ends: [Vec2; 2]) -> f64 {
    let v = p - center;
    let square = if v.len() > 0.0 && on_arc(v, start, sweep) { (v.len() - radius).abs() } else { f64::INFINITY };
    square.min(p.dist(ends[0])).min(p.dist(ends[1]))
}

/// Whether segment `s` comes within `near` of the segment from `a` to `b`: where it crosses the
/// line within the segment, or where it comes nearest the line, or the segment, or the line's
/// ends, at their ends. A line in closed form, an arc by its circle's center, any other curve by
/// the roots of polynomials in its own parameter (see [`curve_line_near`]).
fn line_near(a: Vec2, b: Vec2, s: &Seg2, near: f64) -> bool {
    match *s {
        Seg2::Line { a: c, b: d } => {
            let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
            let (s1, s2, s3, s4) = (side(a, b, c), side(a, b, d), side(c, d, a), side(c, d, b));
            let apart = |u: f64, v: f64| (u > 0.0 && v < 0.0) || (u < 0.0 && v > 0.0);
            // Crossing, or one's end within `near` of the other (which takes in lines that
            // overlap along one line).
            (apart(s1, s2) && apart(s3, s4))
                || to_segment(c, a, b) <= near
                || to_segment(d, a, b) <= near
                || to_segment(a, c, d) <= near
                || to_segment(b, c, d) <= near
        }
        Seg2::Arc { center, radius, start, sweep } => {
            let arc = (center, radius, start, sweep);
            let ends = [s.start(), s.end()];
            if ends.iter().any(|e| to_segment(*e, a, b) <= near) || [a, b].iter().any(|p| to_arc(*p, arc, ends) <= near) {
                return true;
            }
            let Some(u) = (b - a).normalized() else { return false };
            let (n, length) = (u.perp(), (b - a).len());
            let (along, across) = ((center - a).dot(u), (center - a).dot(n));
            if across.abs() >= radius {
                // Clear of the line: the circle's point nearest it, square to it from the center.
                return across.abs() - radius <= near && (0.0..=length).contains(&along) && on_arc(n * -across.signum(), start, sweep);
            }
            // The line cuts the circle: where.
            let half = (radius * radius - across * across).sqrt();
            [along - half, along + half].iter().any(|f| (0.0..=length).contains(f) && on_arc(a + u * *f - center, start, sweep))
        }
        _ => rational(s).is_some_and(|curve| curve_line_near(a, b, s, &curve, near)),
    }
}

/// Whether arcs `x` and `y` come within `near` of each other: where their circles cross, within
/// both; where they come nearest, on the line through their centers; or at their ends.
fn arcs_near(x: &Seg2, y: &Seg2, near: f64) -> bool {
    let (Seg2::Arc { center: c1, radius: r1, start: s1, sweep: w1 }, Seg2::Arc { center: c2, radius: r2, start: s2, sweep: w2 }) = (*x, *y) else {
        return false;
    };
    let (e1, e2) = ([x.start(), x.end()], [y.start(), y.end()]);
    if e1.iter().any(|p| to_arc(*p, (c2, r2, s2, w2), e2) <= near) || e2.iter().any(|p| to_arc(*p, (c1, r1, s1, w1), e1) <= near) {
        return true;
    }
    // About one center, every point of either is as far from the other: their ends answer.
    let Some(u) = (c2 - c1).normalized() else { return false };
    let d = (c2 - c1).len();
    if d <= r1 + r2 && d >= (r1 - r2).abs() {
        let along = (d * d + r1 * r1 - r2 * r2) / (2.0 * d);
        let half = (r1 * r1 - along * along).max(0.0).sqrt();
        for side in [-1.0, 1.0] {
            let p = c1 + u * along + u.perp() * (half * side);
            if on_arc(p - c1, s1, w1) && on_arc(p - c2, s2, w2) {
                return true;
            }
        }
    }
    [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
        .iter()
        .any(|(k1, k2)| (c1 + u * (r1 * k1)).dist(c2 + u * (r2 * k2)) <= near && on_arc(u * *k1, s1, w1) && on_arc(u * *k2, s2, w2))
}

/// A polynomial's coefficients, of 1, t, t², ….
type Poly = Vec<f64>;

fn eval(c: &[f64], t: f64) -> f64 {
    c.iter().rev().fold(0.0, |acc, k| acc * t + k)
}

/// `a` + `k` `b`.
fn plus(a: &[f64], b: &[f64], k: f64) -> Poly {
    (0..a.len().max(b.len())).map(|i| a.get(i).copied().unwrap_or(0.0) + k * b.get(i).copied().unwrap_or(0.0)).collect()
}

fn times(a: &[f64], b: &[f64]) -> Poly {
    let mut out = vec![0.0; (a.len() + b.len()).saturating_sub(1)];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            if let Some(o) = out.get_mut(i + j) {
                *o += x * y;
            }
        }
    }
    out
}

fn derivative(c: &[f64]) -> Poly {
    c.iter().enumerate().skip(1).map(|(i, k)| k * i as f64).collect()
}

/// The polynomial in t of a Bézier's coordinate, from its control values `ctrl`.
fn power_basis(ctrl: &[f64]) -> Poly {
    let choose = |n: usize, k: usize| (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64);
    let n = ctrl.len().saturating_sub(1);
    (0..=n)
        .map(|k| {
            let sign = |i: usize| if (k - i).is_multiple_of(2) { 1.0 } else { -1.0 };
            let sum: f64 = (0..=k).map(|i| sign(i) * choose(k, i) * ctrl.get(i).copied().unwrap_or(0.0)).sum();
            choose(n, k) * sum
        })
        .collect()
}

/// A Bézier or a conic as polynomials in its own parameter: its point is (x, y) / w, w being 1
/// but for a conic. None for an arc.
fn rational(s: &Seg2) -> Option<[Poly; 3]> {
    let (pts, weights): (Vec<Vec2>, Vec<f64>) = match *s {
        Seg2::Line { a, b } => (vec![a, b], vec![1.0; 2]),
        Seg2::Cubic { p0, p1, p2, p3 } => (vec![p0, p1, p2, p3], vec![1.0; 4]),
        Seg2::Conic { a, apex, b, w } => (vec![a, apex, b], vec![1.0, w, 1.0]),
        Seg2::Bezier { n, p } => {
            let pts: Vec<Vec2> = p.iter().take(usize::from(n) + 1).copied().collect();
            let k = pts.len();
            (pts, vec![1.0; k])
        }
        Seg2::Arc { .. } => return None,
    };
    let weighted = |f: fn(&Vec2) -> f64| power_basis(&pts.iter().zip(&weights).map(|(p, w)| f(p) * w).collect::<Vec<f64>>());
    Some([weighted(|p| p.x), weighted(|p| p.y), power_basis(&weights)])
}

/// The point of `curve` (see [`rational`]) at `t`, its ends exactly those of `s`.
fn curve_at(s: &Seg2, [x, y, w]: &[Poly; 3], t: f64) -> Vec2 {
    if t <= 0.0 {
        return s.start();
    }
    if t >= 1.0 {
        return s.end();
    }
    let k = eval(w, t);
    Vec2::new(eval(x, t) / k, eval(y, t) / k)
}

/// The real roots in [0, 1] of the polynomial `c`, each to the last bit: between the roots of its
/// derivative it only rises or only falls, so each stretch holds one root at most, found by
/// halving it where its ends differ in sign. A root where it touches 0 without crossing is a root
/// of its derivative, which callers read too.
fn roots01(c: &[f64]) -> Vec<f64> {
    let n = c.iter().rposition(|k| *k != 0.0).map_or(0, |i| i + 1);
    let c = c.get(..n).unwrap_or_default();
    match c {
        [] | [_] => Vec::new(),
        [c0, c1] => {
            let t = -c0 / c1;
            if (0.0..=1.0).contains(&t) { vec![t] } else { Vec::new() }
        }
        _ => {
            let mut stops = vec![0.0];
            stops.extend(roots01(&derivative(c)));
            stops.push(1.0);
            stops.sort_by(f64::total_cmp);
            let mut out = Vec::new();
            for w in stops.windows(2) {
                let &[mut lo, mut hi] = w else { continue };
                let (flo, fhi) = (eval(c, lo), eval(c, hi));
                if flo == 0.0 || fhi == 0.0 {
                    out.push(if flo == 0.0 { lo } else { hi });
                    continue;
                }
                if (flo < 0.0) == (fhi < 0.0) {
                    continue;
                }
                loop {
                    let mid = 0.5 * (lo + hi);
                    if mid <= lo || mid >= hi {
                        break;
                    }
                    let f = eval(c, mid);
                    if f == 0.0 {
                        (lo, hi) = (mid, mid);
                        break;
                    }
                    if (f < 0.0) == (flo < 0.0) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                out.push(0.5 * (lo + hi));
            }
            out
        }
    }
}

/// Whether the Bézier or conic `s`, as `curve` (see [`rational`]), comes within `near` of the
/// segment from `a` to `b`: at its ends; where it comes nearest either end of the segment (the
/// roots of its distance's derivative); where it crosses the segment's line within the segment,
/// or comes nearest the line there (the roots of its signed distance from the line, and of that
/// distance's derivative): every polynomial in the curve's own parameter.
fn curve_line_near(a: Vec2, b: Vec2, s: &Seg2, curve: &[Poly; 3], near: f64) -> bool {
    let [x, y, w] = curve;
    let at = |t: f64| curve_at(s, curve, t);
    if [0.0, 1.0].iter().any(|t| to_segment(at(*t), a, b) <= near) {
        return true;
    }
    for q in [a, b] {
        // |p − q|² is |m|² / w², m = (x − q.x w, y − q.y w): its derivative is 0 where
        // (m · m′) w − |m|² w′ is.
        let (mx, my) = (plus(x, w, -q.x), plus(y, w, -q.y));
        let dot = plus(&times(&mx, &derivative(&mx)), &times(&my, &derivative(&my)), 1.0);
        let square = plus(&times(&mx, &mx), &times(&my, &my), 1.0);
        let turns = plus(&times(&dot, w), &times(&square, &derivative(w)), -1.0);
        if roots01(&turns).into_iter().any(|t| at(t).dist(q) <= near) {
            return true;
        }
    }
    let Some(u) = (b - a).normalized() else { return false };
    let (n, length) = (u.perp(), (b - a).len());
    // The signed distance from the line is h / w, h = (x − a.x w) n.x + (y − a.y w) n.y; its
    // derivative is 0 where h′ w − h w′ is.
    let h = plus(&plus(x, w, -a.x).iter().map(|k| k * n.x).collect::<Poly>(), &plus(y, w, -a.y), n.y);
    let turns = plus(&times(&derivative(&h), w), &times(&h, &derivative(w)), -1.0);
    roots01(&h).into_iter().chain(roots01(&turns)).any(|t| {
        let p = at(t);
        (0.0..=length).contains(&(p - a).dot(u)) && (p - a).dot(n).abs() <= near
    })
}

/// Whether point `p` lies inside loop `l`, exactly: a ray from it toward +x crosses the loop an
/// odd number of times. Each segment is taken in pieces along which y only rises or only falls,
/// each holding its lower end and not its upper one, so that a ray through a corner counts once.
/// A corner is one point of the loop, read once: each segment ends where the next one starts (as
/// a loop's segments do), never at its own end reckoned again. An arc's end is reckoned from its
/// angle, and lies a rounding off the start it meets where the two angles differ by a turn (a
/// whole circle's end, at 2π, and its start, at 0): read twice, a ray level with that corner
/// would cross it on one side and not on the other.
pub(crate) fn holds(l: &Loop2, p: Vec2) -> bool {
    let ends = l.segs.iter().skip(1).chain(l.segs.first()).map(Seg2::start);
    l.segs.iter().zip(ends).map(|(s, end)| ray_crossings(s, end, p)).sum::<usize>() % 2 == 1
}

/// Whether point `p` lies in region `r`'s material, exactly: inside its outline and inside none
/// of its holes (see [`holds`]). A point on a loop of it lies inside or outside as the ray from
/// it reads that loop.
pub(crate) fn region_holds(r: &Region2, p: Vec2) -> bool {
    holds(&r.outer, p) && !r.holes.iter().any(|h| holds(h, p))
}

/// How many times a ray from `p` toward +x crosses segment `s`, which ends at `end`, the start of
/// the next segment of its loop (see [`holds`]).
fn ray_crossings(s: &Seg2, end: Vec2, p: Vec2) -> usize {
    let counts = |y0: f64, y1: f64| (y0 > p.y) != (y1 > p.y);
    match *s {
        Seg2::Line { a, .. } => usize::from(counts(a.y, end.y) && a.x + (p.y - a.y) * (end.x - a.x) / (end.y - a.y) > p.x),
        Seg2::Arc { center, radius, start, sweep } => {
            let start_y = s.start().y;
            if radius >= 0.0 && radius.is_finite() {
                let y_lo = (center.y - radius).min(start_y).min(end.y);
                let y_hi = (center.y + radius).max(start_y).max(end.y);
                let x_hi = center.x + radius * (1.0 + 1e-12) + 1e-12;
                if p.y < y_lo || p.y >= y_hi || p.x > x_hi {
                    return 0;
                }
            }
            // Pieces between the arc's ends and its circle's top and bottom.
            let (lo, hi) = (start.min(start + sweep), start.max(start + sweep));
            let y_at = |t: f64| match t {
                t if t <= 0.0 => start_y,
                t if t >= 1.0 => end.y,
                t => center.y + radius * (start + sweep * t).det_sin(),
            };
            let count_stops = |stops: &mut [f64]| {
                stops.sort_by(f64::total_cmp);
                stops
                    .windows(2)
                    .filter(|w| {
                        let &[t0, t1] = *w else { return false };
                        // Along a piece the way across from the center keeps its side: x is on it.
                        let side = (start + sweep * 0.5 * (t0 + t1)).det_cos().signum();
                        let x = center.x + side * (radius * radius - (p.y - center.y).det_powi(2)).max(0.0).sqrt();
                        counts(y_at(t0), y_at(t1)) && x > p.x
                    })
                    .count()
            };
            // A top or a bottom each half turn on. An arc whose angles are not finite has none
            // to stop at, nor one whose angles are so large that a half turn no longer moves
            // them: past either, the loop would never end.
            if sweep.abs() <= TAU {
                let mut buf = [0.0_f64; 6];
                let mut n = 1usize;
                let mut overflow = false;
                let mut turn = FRAC_PI_2 + PI * ((lo - FRAC_PI_2) / PI).ceil();
                while hi.is_finite() && turn < hi && turn + PI > turn {
                    if turn > lo {
                        if let Some(slot) = buf.get_mut(n) {
                            *slot = (turn - start) / sweep;
                            n += 1;
                        } else {
                            overflow = true;
                            break;
                        }
                    }
                    turn += PI;
                }
                if !overflow && let Some(slot) = buf.get_mut(n) {
                    *slot = 1.0;
                    n += 1;
                    if let Some(slice) = buf.get_mut(..n) {
                        return count_stops(slice);
                    }
                }
            }
            let mut stops = vec![0.0];
            let mut turn = FRAC_PI_2 + PI * ((lo - FRAC_PI_2) / PI).ceil();
            while hi.is_finite() && turn < hi && turn + PI > turn {
                if turn > lo {
                    stops.push((turn - start) / sweep);
                }
                turn += PI;
            }
            stops.push(1.0);
            count_stops(&mut stops)
        }
        _ => {
            let Some(curve) = rational(s) else { return 0 };
            let [x, y, w] = &curve;
            // Pieces between the curve's ends and where y turns: (y / w)′ is 0 where y′ w − y w′ is.
            let mut stops = vec![0.0];
            stops.extend(roots01(&plus(&times(&derivative(y), w), &times(y, &derivative(w)), -1.0)));
            stops.push(1.0);
            stops.sort_by(f64::total_cmp);
            let level = plus(y, w, -p.y);
            let at = |t: f64| if t >= 1.0 { end } else { curve_at(s, &curve, t) };
            stops
                .windows(2)
                .filter(|win| {
                    let &[t0, t1] = *win else { return false };
                    let (y0, y1) = (at(t0).y, at(t1).y);
                    if !counts(y0, y1) {
                        return false;
                    }
                    // y only rises or only falls along the piece: one root of y − p.y w in it, at
                    // its lower end where it holds that.
                    if eval(&level, t0) == 0.0 {
                        return at(t0).x > p.x;
                    }
                    let (mut lo, mut hi) = (t0, t1);
                    let below = eval(&level, lo) < 0.0;
                    loop {
                        let mid = 0.5 * (lo + hi);
                        if mid <= lo || mid >= hi {
                            break;
                        }
                        if (eval(&level, mid) < 0.0) == below {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    let t = 0.5 * (lo + hi);
                    eval(x, t) / eval(w, t) > p.x
                })
                .count()
        }
    }
}

/// A panel's frame in its body: where the fold puts it, or in the flat, where the development
/// lays its chart in the sheet's flat (see [`SurfaceSheet::flat`]).
pub(crate) fn frames(sk: &SurfaceSheet, dev: &Development) -> Result<Vec<Option<Rigid3>>> {
    if !sk.unfolded {
        // A panel with a place of its own (the face it was made from) is read where that face is:
        // folding reaches it only to within the body's tolerance (see `fold_onto`).
        let folded = crate::sheet_surface_convert::fold_onto(&sk.sheet, dev, &sk.places)?.places;
        return Ok(folded.into_iter().enumerate().map(|(i, got)| sk.places.get(i).copied().flatten().or(got)).collect());
    }
    Ok(dev.placements.iter().map(|p| p.map(|r| lift(&sk.flat, &r))).collect())
}

/// The frame `r` puts a chart in, within the plane of `base`.
pub(crate) fn lift(base: &Rigid3, r: &Rigid2) -> Rigid3 {
    let (cos, sin, shift) = (r.cos(), r.sin(), r.shift());
    let (x, y) = (base.x * cos + base.y * sin, base.y * cos - base.x * sin);
    Rigid3 { x, y, z: base.z, shift: base.shift + base.x * shift.x + base.y * shift.y }
}

/// What feature `f` cut from each sheet made from surfaces whose body it changed, read back onto
/// the sheet (see the module docs): the sheet's index, the sheet, and its body built again.
/// Features that are sheet metal build their sheets themselves, and moves leave a sheet as it is.
/// Checking each step (`weigh`), each body built again is weighed against the body cut.
/// How a refusal of walls a cut leaves not square to the sheet begins: walls that lean into the
/// fibers or don't run through the sheet from face to face. [`absorb`] words it for a fillet or a
/// chamfer, which leaves such walls only on an edge of the sheet's outline across the thickness.
pub(crate) const NOT_SQUARE: &str = "leaves walls that are not square to the sheet";

/// Why fillet or chamfer `f` can't be kept on sheet `body`, when what it cut leaves walls not
/// square to the sheet (#19688): it rounds or chamfers an edge of the sheet's outline across the
/// thickness, which a sheet has no place for yet; a round through the thickness it does keep.
fn outline_edge(body: &str, f: &Feature) -> Option<String> {
    let did = match f.kind {
        FeatureKind::Fillet { .. } => "rounds",
        FeatureKind::Chamfer { .. } => "chamfers",
        _ => return None,
    };
    Some(format!(
        "`{body}`: {} {did} an edge of the sheet's outline across the thickness: a rounded or chamfered outline edge can't be kept in sheet metal yet, so round the corner through the thickness instead",
        f.name
    ))
}

/// What [`absorb`] made of a sheet: the sheet read with its body built again and what to warn of,
/// or why the sheet can't hold the change.
pub(crate) enum Absorbed {
    Read(Box<(SurfaceSheet, Body, Vec<String>)>),
    Refused(String),
    /// The change stays on the body, which is kept as it was saved (see
    /// [`SurfaceSheet::kept_as_saved`]).
    OnSavedBody,
}

pub(crate) fn absorb(
    doc: &crate::Document,
    before: &ModelState,
    after: &ModelState,
    f: &Feature,
    weigh: bool,
    drawn: Option<&Drawn>,
    named: Option<&CutSketch>,
    sides: Option<&MovedSides>,
) -> Result<Vec<(usize, Absorbed)>> {
    if f.kind.is_sheet()
        || matches!(
            f.kind,
            FeatureKind::Move { .. }
                | FeatureKind::Align { .. }
                | FeatureKind::Rest { .. }
                | FeatureKind::BodyTransfer { .. }
                | FeatureKind::SplitFace { .. }
                // (a cosmetic thread only marks faces, unless it chamfers its ends)
                | FeatureKind::Thread { modeled: false, tip: crate::thread_forms::ThreadTip::None, .. }
        )
    {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (i, sk) in after.surface_sheets.iter().enumerate() {
        // A sheet the feature changed itself (a cut read straight into it) has its body already.
        if before
            .surface_sheets
            .iter()
            .any(|b| b.body == sk.body && (b.sheet != sk.sheet || b.loose != sk.loose || b.bores != sk.bores || b.countersinks != sk.countersinks))
        {
            continue;
        }
        let (Some(was), Some(now)) = (before.body(&sk.body), after.body(&sk.body)) else { continue };
        if was.body.same_shape(&now.body) {
            continue;
        }
        // A sheet's body that keeps a change the sheet can't hold has drifted from the sheet:
        // what later features change of it stays on it.
        if sk.altered_by.is_some() {
            if sk.kept_as_saved.is_some() {
                out.push((i, Absorbed::OnSavedBody));
            }
            continue;
        }
        // An end face moved across a bend stays on the body, one face as it was picked: built again
        // from the sheet, the end is in pieces, one per panel and bend, and later picks of it are lost.
        // The sheet takes the move for its flat pattern only (see `SurfaceSheet::side_moved`).
        // A rounded corner of the outline is no bend: the sheet takes a side moved beside it. So it
        // does where the move extended only such a corner, beside a bend that it cut shorter.
        let end = moved_a_bends_end(sk, &was.body, &now.body);
        if end && !crate::sheet_surface_sides::follows_moves(sk) {
            out.push((i, Absorbed::Refused(format!("`{}`: {} moved the end of a bend", sk.body, f.name))));
            continue;
        }
        // The chart used for naming is in the sheet body's component frame. The
        // profile's planar coordinates stay unchanged when its plane is placed there.
        let mapped = named
            .map(|named| {
                let sketch = crate::eval::sketch_in_feature_frame(doc, &named.sketch, now.component)?;
                Ok::<_, crate::DocError>(CutSketch { feature: named.feature, plane: sketch.plane, sketch, sides: named.sides.clone() })
            })
            .transpose()?;
        match cut(sk, &was.body, &now.body, weigh, drawn, mapped.as_ref()) {
            Ok((mut cut, built, noted)) => {
                cut.side_moved |= end;
                let drilled_tip = matches!(
                    &f.kind,
                    FeatureKind::Hole { hole: crate::HoleKind::Drilled { .. } | crate::HoleKind::Counterbore { tip_angle: Some(_), .. }, .. }
                ) && cut.countersinks.iter().filter(|c| c.head_clearance > 0.0).count()
                    > sk.countersinks.iter().filter(|c| c.head_clearance > 0.0).count();
                if drilled_tip {
                    out.push((i, Absorbed::Refused(format!("`{}`: what {} cut {NOT_SQUARE}: not supported yet (a drill point)", sk.body, f.name))));
                } else {
                    let notes = noted.notes(&sk.body, &f.name);
                    out.push((i, Absorbed::Read(Box::new((cut, built, notes)))));
                }
            }
            Err(e) => {
                // A side of the sheet moved in its plane, which no cut shows (it grew, or a bend
                // went with it), is moved in the sheet's own outlines.
                if let Some((moved, built)) = sides.map(|s| s.on_sheet(sk, &was.body, &now.body)).transpose()?.flatten() {
                    out.push((i, Absorbed::Read(Box::new((moved, built, Vec::new())))));
                    continue;
                }
                if end {
                    out.push((i, Absorbed::Refused(format!("`{}`: {} moved the end of a bend", sk.body, f.name))));
                    continue;
                }
                let why = e.starts_with(NOT_SQUARE).then(|| outline_edge(&sk.body, f)).flatten();
                out.push((i, Absorbed::Refused(why.unwrap_or_else(|| format!("`{}`: what {} cut {e}", sk.body, f.name)))));
            }
        }
    }
    Ok(out)
}

/// Whether an Offset Face that made `now` extended a bend or a roll of the folded sheet `sk`, and a
/// face about the axis of one it extended has an edge whose middle lies on no edge of such a face
/// of `was`, the sheet's body before.
fn moved_a_bends_end(sk: &SurfaceSheet, was: &Body, now: &Body) -> bool {
    let extended = solidcraft_kernel::extended_rounds(now);
    if sk.unfolded || extended.is_empty() {
        return false;
    }
    let Ok(dev) = sk.develop() else { return false };
    let Ok(fold) = crate::sheet_surface_convert::fold_onto(&sk.sheet, &dev, &sk.places) else { return false };
    let tol = 10.0 * tolerance(was);
    let about = |(o, d): (Vec3, Vec3), at: [f64; 3], axis: [f64; 3]| {
        bore_copies::along(axis, d.into()).is_some() && bore_copies::across(o.into(), d.into(), at) <= tol
    };
    let rolls = (0..sk.sheet.panels.len()).filter_map(|i| fold.axis(i));
    let axes: Vec<(Vec3, Vec3)> =
        fold.bends.iter().flatten().map(|b| b.axis()).chain(rolls).filter(|&bend| extended.iter().any(|&(at, axis)| about(bend, at, axis))).collect();
    if axes.is_empty() {
        return false;
    }
    let edges = |b: &Body| -> BTreeSet<usize> {
        let q = Query::of(b);
        (0..b.face_count())
            .filter(|&f| match face_surface(b, f) {
                Some(FaceSurface::Cylinder { origin: at, axis, .. } | FaceSurface::Cone { apex: at, axis, .. }) => {
                    axes.iter().any(|&bend| about(bend, at.into(), axis.vec().into()))
                }
                _ => false,
            })
            .flat_map(|f| q.face_loops(f).unwrap_or_default())
            .flat_map(|l| match l {
                TopoLoop::Edges(edges) => edges.iter().map(|&(e, _)| e as usize).collect(),
                TopoLoop::Vertex(_) => Vec::new(),
            })
            .collect()
    };
    let had = edges(was);
    edges(now).into_iter().any(|e| {
        let Ok(Some(middle)) = solidcraft_kernel::picks::edge_middle(now, e) else { return false };
        !had.iter().any(|&o| solidcraft_kernel::picks::edge_distance(was, o, middle).is_ok_and(|d| d.is_some_and(|d| d <= tol)))
    })
}

/// The sheet `sk` with what was cut from its body, `was` before and `now` after, read onto its
/// flat panels, and its body built again. Every face the cut made must lie in a panel or a piece
/// of the flat it was read in. Weighed (`weigh`), the body built again must also weigh what `now`
/// does: a check of the reading itself, which costs more than the rest of it. A cut that took part
/// of a bend where it leans out over its relief, or reached a bend's leaning end, is weighed
/// always, and closely (see [`weighed`]): the sheet holds some such cuts and not others, and only
/// their weight tells which. The extrude `drawn`
/// that made the cut, if one did, gives its pockets their depths. Also what is to be said
/// of it (see [`Noted`]).
pub(crate) fn cut(
    sk: &SurfaceSheet,
    was: &Body,
    now: &Body,
    weigh: bool,
    drawn: Option<&Drawn>,
    named: Option<&CutSketch>,
) -> std::result::Result<(SurfaceSheet, Body, Noted), String> {
    let walls = made(was, now, tolerance(was));
    let (mut out, read) = onto_panels(sk, was, now, Some(&walls), drawn, tolerance(was), None)?;
    if let Some(named) = named {
        name_cuts(sk, &mut out, named)?;
    }
    // Nothing else may have been cut: a bend's material, or anything the panels' faces don't show.
    if walls.iter().any(|f| !read.claimed.contains(f)) {
        return Err("can't be kept in the sheet yet: it reaches a bend or a seam".into());
    }
    let built = out.build().map_err(|e| e.to_string())?;
    kept_bends(&read.stretches, now, &built, &out.regions)?;
    let moved = bends_off(sk, &out, read.bend_gone);
    // A change that gave material back, or that left the sheet as it was though it made walls, is
    // weighed always: it must never be dropped without a word (#37307).
    let unread =
        !walls.is_empty() && out.sheet == sk.sheet && out.loose == sk.loose && out.recesses == sk.recesses && out.countersinks == sk.countersinks;
    let slack = if weigh || read.gave_back || unread {
        Some(0.0)
    } else if moved > 0.0 || read.joined {
        Some(moved)
    } else {
        None
    };
    if slack.is_some() || read.leans {
        weighed(sk, &out, &built, now, read.shadowed, slack, read.leans)?;
    }
    Ok((out, built, read.noted))
}

/// What the sheet holds of a change, but not without a word.
#[derive(Default)]
pub(crate) struct Noted {
    /// Of each recess the cut made that folding the sheet will lose a little of: how much, and how
    /// much the recess takes in the flat (mm³).
    lost: Vec<(f64, f64)>,
    /// Where on the body what the feature gave back overlaps the rest of the flat.
    over: Vec<Vec3>,
}

impl Noted {
    /// What to warn of for feature `name`, which changed `body`.
    fn notes(&self, body: &str, name: &str) -> Vec<String> {
        // The part exists all the same: only its flat runs over itself.
        let over = self
            .over
            .iter()
            .map(|p| format!("`{body}`: the flat pattern overlaps itself where {name} added material, at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z));
        lost_note(name, &self.lost).into_iter().chain(over).collect()
    }
}

/// The sketch of the extrude (the feature's id) that made a cut, for naming the walls the cut leaves: the sketch, its
/// plane, and the sides the extrude cut along, in the sketch's coordinates: each where the cut has
/// it and as it was drawn, which a Profile Offset moves it off.
pub(crate) struct CutSketch {
    pub feature: u64,
    pub sketch: crate::SolvedSketch,
    pub plane: Plane,
    pub sides: Vec<(Seg2, Seg2)>,
}

/// Keeps what names the walls of each cut of the sheet `out` that its reading of the cut added to
/// the cuts of `sk`: the sketch curves they lie on, as a hole's walls are named (see
/// `SurfaceSheet::name_hole`), so that a cut across a bend names its walls after its curves, in the
/// sheet unfolded and again once it is refolded, where the flat is the same. Only where the sheet
/// is unfolded and its panel lies parallel to the sketch, so the sketch's curves map straight into
/// the panel's chart; any other cut keeps the names the model gives from geometry.
fn name_cuts(sk: &SurfaceSheet, out: &mut SurfaceSheet, named: &CutSketch) -> std::result::Result<(), String> {
    if !sk.unfolded || out.sheet.cuts.len() <= sk.sheet.cuts.len() {
        return Ok(());
    }
    let dev = sk.develop().map_err(|e| e.to_string())?;
    let frames = frames(sk, &dev).map_err(|e| e.to_string())?;
    let n = named.plane.normal();
    let added: Vec<Cut> = out.sheet.cuts.iter().skip(sk.sheet.cuts.len()).cloned().collect();
    for cut in added {
        let (Some(Some(frame)), Some(panel)) = (frames.get(cut.panel), out.sheet.panels.get(cut.panel)) else { continue };
        if !cad_geom::affine::directions_parallel(frame.z.into(), n.into(), 1e-9) {
            continue;
        }
        let key = panel.name.clone();
        let inv = frame.inverse();
        let chart = |q: Vec2| {
            let w = inv.point(named.plane.to_world(q));
            Vec2::new(w.x, w.y)
        };
        let kept = out.holes.len();
        for l in std::iter::once(&cut.region.outer).chain(&cut.region.holes) {
            out.name_hole_sides(&key, l, named.feature, &named.sketch, named.sides.iter().copied(), &chart);
        }
        out.holes.iter_mut().skip(kept).for_each(|h| h.unnamed_before = true);
    }
    Ok(())
}

/// How far (mm³) the sheet `out` that a cut of `sk` was read into may weigh off the cut itself for
/// what its bends' ends make of the panels: 0 where no bend's end moved and none went whole (`gone`).
/// Where a bend ends is read off its panels' outlines again after a cut, and each panel's band stops
/// within a few thousandths of a millimetre of what bounds it there, so each end may be off by that
/// much of the bend's section. A bend's end that takes more than that, or leaves it behind, was read
/// wrong (a wedge lost beside a tear relief's slit, a relief's slot filled again once its bend is gone,
/// #36777), so such a cut is weighed whatever the checking asked for.
fn bends_off(sk: &SurfaceSheet, out: &SurfaceSheet, gone: bool) -> f64 {
    const OFF: f64 = 4e-3;
    let t = sk.sheet.thickness;
    sk.sheet
        .joints
        .iter()
        .zip(&out.sheet.joints)
        .filter_map(|(was, now)| match (&was.kind, &now.kind) {
            (JointKind::Bend(a), JointKind::Bend(b)) if gone || a.ends != b.ends || a.relief != b.relief => {
                Some(OFF * t * (b.allowance(t, sk.sheet.k_factor).abs() + 2.0 * (b.setback(t).abs() + t)))
            }
            _ => None,
        })
        .sum()
}

/// Why a cut that took part of a bend's leaning end is refused where the sheet can't hold it.
const LEANS: &str = "takes part of a bend where it leans out over its relief: not supported yet";

/// How far (mm³) the sheet built again may weigh off a cut that took part of a bend's leaning end
/// (see [`weighed`]), and what share of the cut's weight where that is more. By these the sheets
/// of #43134 were told apart in its review: those the sheet holds came out within them, and the
/// others 0.008 mm³ or more too light.
const LEAN_OFF: f64 = 3e-3;
const LEAN_SHARE: f64 = 2e-7;

/// Whether `built`, the sheet `out` that the cut of `sk` to `now` was read into, weighs what `now`
/// does, to a rounding and `slack` (mm³), where one is given. A shadow takes more than the cut did,
/// and all the cut made lies in panels read.
///
/// A cut that took part of a bend where it leans out over its relief, or reached a bend's leaning
/// end (`leans`), is held to the cut both ways, shadow or not, and more closely than a rounding of
/// a large sheet: the sheet built again came out 0.35 mm³ lighter than the cut, of 383181 mm³,
/// which a shadow is allowed and a millionth of the weight covers (#43134). It may be off by
/// [`LEAN_OFF`] or by [`LEAN_SHARE`] of the weight, whichever is more.
fn weighed(
    sk: &SurfaceSheet,
    out: &SurfaceSheet,
    built: &Body,
    now: &Body,
    shadowed: bool,
    slack: Option<f64>,
    leans: bool,
) -> std::result::Result<(), String> {
    let weigh = |b: &Body| solidcraft_kernel::measure_mass(b).map(|m| m.volume).map_err(|e| e.to_string());
    let (v, w) = (weigh(built)?, weigh(now)?);
    // What the cut's new tabs weigh more flat than they did bent. Unfolded, a tab lay flat
    // before the cut as it does after it.
    let (t, k) = (sk.sheet.thickness, sk.sheet.k_factor);
    let tabs = |b: &crate::SurfaceBendLine| b.tabs.iter().map(Region2::area).sum::<f64>();
    let flat_more: f64 = if sk.unfolded {
        0.0
    } else {
        out.bends
            .iter()
            .enumerate()
            .map(|(j, b)| (tabs(b) - sk.bends.get(j).map_or(0.0, tabs)) * (t - t * (b.radius + t / 2.0) / (b.radius + k * t)))
            .sum()
    };
    let v = v - flat_more;
    if leans && (v - w).abs() > LEAN_OFF.max(LEAN_SHARE * w.abs()) {
        return Err(LEANS.into());
    }
    let Some(slack) = slack else { return Ok(()) };
    let slack = slack + 1e-6 * w.abs().max(1.0);
    if shadowed {
        if v > w + slack {
            return Err(format!("can't be kept in the sheet yet: its shadow keeps {:.4} mm³ the cut took", v - w));
        }
    } else if (v - w).abs() > slack {
        return Err(format!("can't be kept in the sheet yet: it reaches a bend or a seam ({:.4} mm³ the sheet's panels don't show)", (v - w).abs()));
    }
    Ok(())
}

/// A converted sheet `sk`, built as `built`, with the recesses of the faces it was converted
/// from (of `body`) read onto its flat panels, and its body built again with them. Where the
/// body's two faces of a panel end apart at its outline (as a bent part drawn with sharp
/// corners has them), that is how it was drawn, not a cut. A face of `body` that Recognize read
/// as a panel's, within ten of its tolerances (a step of the sheet's side that small), is that
/// panel's face, no recess. Where the sheet has its panels a hair off the faces they were, `drawn`
/// says where the body has them.
pub(crate) fn engraved(sk: &SurfaceSheet, built: &Body, body: &Body, drawn: Option<&[Rigid3]>) -> Result<(SurfaceSheet, Body)> {
    let level = (body.size() * 1e-6).max(1e-6) * 10.0;
    let (mut out, _) = onto_panels(sk, built, body, None, None, level, drawn).map_err(DocError::Invalid)?;
    if out.recesses.is_empty() && out.countersinks.is_empty() && out.sheet == sk.sheet {
        return Ok((out, built.clone()));
    }
    let solid = out.build()?;
    Ok((out, solid))
}

/// What [`countersunk_face`] reads of a face Recognize makes a panel.
#[derive(Default)]
pub(crate) struct CountersunkFace {
    /// The face's region grown by the material behind its countersinks, each of its segments with
    /// its sources. None where the face has no countersink the sheet keeps.
    pub(crate) grown: Option<(Region2, crate::sheet_surface::RegionOrigins)>,
    /// For each opening of the face with slanted or rounded walls the sheet does not keep, a point
    /// on the edge of one of them, and what tells the opening from others: that wall's center (a
    /// cone's apex), or the same point.
    pub(crate) unkept: Vec<(Vec3, Vec3)>,
}

/// Face `f` of `b`, a plane of the side Recognize makes the sheet's surface, with the material
/// behind the countersinks that open from it (#38751): in `frame`, its material toward `z`, `t`
/// deep. A countersink takes the face's own material as wide as its opening, but the sheet is cut
/// through only as far as its far side is, so the panel is the face's `region` and what the far
/// side still has within each opening; [`engraved`] then reads the cone itself, as it reads one
/// that opens from the far side. `through` are the walls of each hole through the face, `sunk` the
/// faces of its recesses (the panel has that material already), `around` the faces each face
/// meets, and `side` the faces of the sheet's own side.
///
/// A countersink is kept only where all the walls of its hole are square to the face or are
/// countersinks too; any other opening stays as wide as the face shows it, and is named. With
/// `keep` false every one stays so.
#[allow(clippy::too_many_arguments)]
pub(crate) fn countersunk_face(
    b: &Body,
    q: &Query,
    f: usize,
    frame: &Rigid3,
    t: f64,
    (region, origins): (&Region2, &crate::sheet_surface::RegionOrigins),
    through: &[&BTreeSet<usize>],
    sunk: &BTreeSet<usize>,
    around: &[BTreeSet<usize>],
    side: &BTreeSet<usize>,
    keep: bool,
) -> std::result::Result<CountersunkFace, String> {
    let tol = tolerance(b);
    let sag = (b.size() * 1e-4).max(1e-4);
    // As far off the panel's faces as [`engraved`] takes a face for one of them.
    let level = (b.size() * 1e-6).max(1e-6) * 10.0;
    let inv = frame.inverse();
    let depth = |p: Vec3| inv.point(p).z;
    let beside = |g: usize| around.get(g).into_iter().flatten().copied();
    let cone = |g: usize| matches!(face_surface(b, g), Some(FaceSurface::Cone { .. }));
    // The cones that open from the face, straight or below a pocket for the screw's head.
    let mut opening: BTreeSet<usize> = BTreeSet::new();
    for g in beside(f) {
        match face_surface(b, g) {
            Some(FaceSurface::Cone { .. }) => {
                opening.insert(g);
            }
            Some(FaceSurface::Cylinder { .. }) => opening.extend(beside(g).filter(|h| cone(*h))),
            _ => {}
        }
    }
    opening.retain(|g| !sunk.contains(g) && !side.contains(g));
    let edge_points = |g: usize| -> Option<Vec<Vec3>> {
        let mut points = Vec::new();
        for l in q.face_loops(g)? {
            let TopoLoop::Edges(edges) = l else { continue };
            for e in edges {
                points.extend(q.edge_points(e.0 as usize, sag)?.into_iter().map(|x| x.1));
            }
        }
        Some(points)
    };
    // The walls of each hole that lean and lie within the sheet: a wall of the sheet's own bent up
    // round an opening is none.
    let in_sheet = |g: usize| edge_points(g).is_some_and(|points| points.iter().all(|p| depth(*p) > -level && depth(*p) < t + level));
    let slanted: Vec<Vec<usize>> = through
        .iter()
        .map(|walls| {
            walls.iter().copied().filter(|g| !side.contains(g) && matches!(lean(b, *g, frame, t, tol), Lean::Leaning) && in_sheet(*g)).collect()
        })
        .collect();
    if opening.is_empty() && slanted.iter().all(Vec::is_empty) {
        return Ok(CountersunkFace::default());
    }
    // Read past the face's outline, which a countersink near the sheet's edge has cut into.
    let bounds = loop_box(&region.outer).inflated(b.size());
    let (lo, hi) = (bounds.min, bounds.max);
    let whole = Region2 { outer: Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]).ccw(), holes: Vec::new() };
    let whole = std::slice::from_ref(&whole);
    // What can't be worked out leaves the face as it shows itself, and its openings are named.
    let seen = match shadow_step(on_panel(b, q, frame, t, whole, tol, level, None)) {
        Ok(seen) => seen,
        Err(ShadowStep::Keep) => OnPanel::default(),
        Err(ShadowStep::Cancel(why)) => return Err(why),
    };
    let OnPanel { far, far_floors, countersinks, .. } = seen;
    let cones: BTreeSet<usize> = countersinks.iter().flat_map(|(_, faces)| faces.iter().copied()).collect();
    let opens_here = |c: &Countersink, faces: &[usize]| !c.far && faces.iter().any(|g| opening.contains(g));
    // The countersinks of the face that run off its edge: in none of its holes.
    let off_edge: Vec<Vec<usize>> = countersinks
        .iter()
        .filter(|(c, faces)| opens_here(c, faces) && !through.iter().any(|walls| faces.iter().any(|g| walls.contains(g))))
        .map(|(_, faces)| faces.clone())
        .collect();
    // Whether the sheet keeps the whole hole countersink `c` is in, followed from its `faces`
    // along the cylinders on its axis: no other wall of it leans, and no other face of the
    // sheet's surface meets it (a countersink wider than the sheet parts the surface).
    let whole_hole = |c: &Countersink, faces: &[usize]| {
        let mut met: BTreeSet<usize> = faces.iter().copied().collect();
        let mut queue = faces.to_vec();
        while let Some(g) = queue.pop() {
            for h in beside(g) {
                if !met.insert(h) {
                    continue;
                }
                match lean(b, h, frame, t, tol) {
                    Lean::Parallel(depth) if h != f && depth.abs() <= level => return false,
                    Lean::Leaning | Lean::Lying(..) if !cones.contains(&h) => return false,
                    Lean::Square => {
                        if let Some(FaceSurface::Cylinder { origin, .. }) = face_surface(b, h) {
                            let at = inv.point(origin);
                            if Vec2::new(at.x, at.y).dist(c.center) <= tol * 10.0 {
                                queue.push(h);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        true
    };
    let kept: Vec<(Countersink, Vec<usize>)> =
        countersinks.into_iter().filter(|(c, faces)| (c.far || opens_here(c, faces)) && whole_hole(c, faces)).collect();
    let kept_faces: BTreeSet<usize> = kept.iter().flat_map(|(_, faces)| faces.iter().copied()).collect();
    let grown = (|| -> std::result::Result<Option<(Region2, crate::sheet_surface::RegionOrigins)>, ShadowStep> {
        if !keep || kept.iter().all(|(c, _)| c.far) {
            return Ok(None);
        }
        let far = shadow_step(union(far.into_iter().chain(far_floors.into_iter().map(|x| x.1)).collect(), tol))?;
        let (behind, _) = shadow_step(fill_countersinks(Vec::new(), far, &kept, whole, t, tol))?;
        if behind.is_empty() {
            return Ok(None);
        }
        let grown = crate::sheet_surface::compose_regions(
            shadow_step(solidcraft_kernel::planar_regions_boolean_with_history(std::slice::from_ref(region), &behind, BoolOp::Union, tol))?,
            std::slice::from_ref(origins),
            &[],
            &mut FlatWork::new(),
        );
        // In one piece, or the face is not the panel's whole surface there.
        let one = <[(Region2, crate::sheet_surface::RegionOrigins); 1]>::try_from(grown.geometry.into_iter().zip(grown.origins).collect::<Vec<_>>());
        Ok(one.ok().map(|[one]| one))
    })();
    let grown = match grown {
        Ok(grown) => grown,
        Err(ShadowStep::Keep) => None,
        Err(ShadowStep::Cancel(why)) => return Err(why),
    };
    // One that opens from the far side needs nothing grown: [`engraved`] reads it there.
    let from_here = |g: usize| kept.iter().any(|(c, faces)| !c.far && faces.contains(&g));
    let lost = |g: usize| !kept_faces.contains(&g) || (grown.is_none() && from_here(g));
    let unkept = slanted
        .iter()
        .chain(&off_edge)
        .filter_map(|walls| {
            // A wall that is no countersink at all, before one that is and was not kept.
            let g = walls.iter().copied().filter(|g| lost(*g)).min_by_key(|g| cones.contains(g))?;
            // Its edge's point nearest the face, the first of those as near.
            let p = edge_points(g)?.into_iter().reduce(|p, x| if depth(x) < depth(p) - level { x } else { p })?;
            let about = match face_surface(b, g) {
                Some(FaceSurface::Cone { apex, .. }) => apex,
                Some(FaceSurface::Sphere { center, .. } | FaceSurface::Torus { center, .. }) => center,
                _ => p,
            };
            Some((p, about))
        })
        .collect();
    Ok(CountersunkFace { grown, unkept })
}

/// How near two points of `b` are one: as near as the body's exact edges close its faces' loops.
pub(crate) fn tolerance(b: &Body) -> f64 {
    (b.size() * 1e-7).clamp(1e-7, 1e-3)
}

/// How far apart two workings of one length from the coordinates of body `b` can come out: 64
/// units in the last place of its largest coordinate and size. A folded panel's frame is where
/// its fold puts it, to a rounding, so a length measured in it differs by that much from the same
/// length worked out from the numbers a feature was given; two lengths any farther apart are
/// different lengths (far below the extrusion resolution, 1e-6 mm).
fn rounding(b: &Body) -> f64 {
    let o = b.outline_bounds();
    let far = [o.min.x, o.min.y, o.min.z, o.max.x, o.max.y, o.max.z].into_iter().map(f64::abs).fold(0.0, f64::max);
    64.0 * f64::EPSILON * (if far.is_finite() { far } else { 0.0 } + b.size())
}

/// A plane: the slab of a sheet laid out flat.
static FLAT: Surface = Surface::Plane;

/// The flat's `pieces` (of the development `dev` of the sheet `sk`) as `fold` carries them into
/// space, or, unfolded (no `fold`), as they lie in the sheet's flat (see [`SurfaceSheet::flat`]).
fn carriers<'a>(
    sk: &'a SurfaceSheet,
    dev: &Development,
    fold: Option<&'a Fold>,
    pieces: &[(Piece, Region2)],
) -> std::result::Result<Vec<(Carrier<'a>, Region2)>, String> {
    let t = sk.sheet.thickness;
    let lost = || "a piece of the sheet has no place".to_string();
    pieces
        .iter()
        .map(|(piece, region)| {
            let carrier = match (fold, *piece) {
                (None, _) => Carrier::Flat(Slab::new(&FLAT, sk.flat, t)),
                (Some(f), Piece::Panel(i) | Piece::Tab(_, i)) => {
                    let place = f.places.get(i).copied().flatten().ok_or_else(lost)?;
                    Carrier::Panel(i, Slab::new(&sk.sheet.panels.get(i).ok_or_else(lost)?.surface, place, t))
                }
                (Some(f), Piece::Zone(z)) => {
                    Carrier::Bend(dev.zones.get(z).and_then(|zone| f.bends.get(zone.joint)).and_then(Option::as_ref).ok_or_else(lost)?)
                }
            };
            Ok((carrier, region.clone()))
        })
        .collect()
}

/// The names of the panels and bends of `pieces` that `reach` takes: "Plate, bend 1 and Flange".
fn names(sk: &SurfaceSheet, pieces: &[(Piece, Region2)], reach: &BTreeSet<usize>) -> String {
    let mut names: Vec<String> = Vec::new();
    for k in reach {
        let name = match pieces.get(*k).map(|p| p.0) {
            Some(Piece::Panel(i) | Piece::Tab(_, i)) => sk.sheet.panels.get(i).map_or_else(|| format!("panel {i}"), |p| p.name.clone()),
            Some(Piece::Zone(z)) => format!("bend {}", z + 1),
            None => continue,
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    match names.as_slice() {
        [] => "the sheet".into(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What [`onto_panels`] read besides the sheet: whether it cut a panel's shadow, and the faces
/// the cut made that lie in the panels it read.
#[derive(Default)]
struct Read {
    shadowed: bool,
    /// Whether the feature gave a panel material back (see [`given_back`]).
    gave_back: bool,
    claimed: BTreeSet<usize>,
    /// The stretches of bends its cuts across joints reach.
    stretches: Vec<Stretch>,
    noted: Noted,
    /// Whether the cut took a stretch of a bend whole, with no wall of its own there.
    bend_gone: bool,
    /// Whether walls that an opening of the sheet parted were read together: such a reading is
    /// weighed whatever the checking asked for.
    joined: bool,
    /// Whether the cut took part, not all, of a bend where it leans out over its relief (see
    /// [`Slots::bend_over_in_part`]), or reached a bend's leaning end (see [`at_leaning_end`]): such
    /// a reading is weighed closely, both ways.
    leans: bool,
}

/// One reading of a cut's walls across joints: the walls, the cuts of the sheet it gives, and
/// their regions in the flat.
struct Crossed {
    walls: Vec<usize>,
    cuts: Vec<Cut>,
    across: Vec<Region2>,
    /// Whether the walls run through two panels lying face to face, read as one.
    lapped: bool,
}

/// A piece of a panel a cut parted from it, holding none of its joints: it stays where it was, in
/// the panel's chart (see the module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Loose {
    pub panel: usize,
    pub region: Region2,
}

/// What [`left`] leaves of a panel's region.
enum Left {
    /// The piece that holds the panel's joints, and the pieces parted from it, which hold none.
    Kept(Region2, crate::sheet_surface::RegionOrigins, Vec<Region2>),
    /// Pieces that each hold some of the panel's joints, or nothing at all: the panel stays whole
    /// and the cut is a cut of the sheet's, so that each piece folds and lies flat where the panel
    /// does, and a panel cut away keeps its record, its joints and its place.
    Apart,
}

/// What is left of a panel's `region` without `through`: the piece that holds the
/// panel's joints (the points `holders` on them; the largest piece where it has none), and the
/// pieces parted from it; or none, where pieces each hold some of them or nothing is left. A piece
/// with an edge along a joint (`on_joint`) holds it too: a cut down to a bend leaves some of the
/// bend on each side, and only one side has the bend's middle (#40451). What
/// goes through clear of the region's outline and holes is a hole of it as it is, its curves kept.
fn left(
    region: &Region2,
    origins: crate::sheet_surface::RegionOrigins,
    through: &[Region2],
    holders: &[Vec2],
    on_joint: &dyn Fn(Vec2, Vec2) -> bool,
    tol: f64,
) -> std::result::Result<Left, String> {
    let outline = |t: &Region2| Region2 { outer: t.outer.clone(), holes: Vec::new() };
    if !through.is_empty() && through.iter().all(|t| holds_clear(region, &outline(t))) {
        // What a cut goes round (a letter's counter) is parted from the panel, with any other
        // cut inside it a hole of it, and no hole of the panel's.
        let counters: Vec<Loop2> = through.iter().flat_map(|t| &t.holes).map(Loop2::ccw).collect();
        let mut parted: Vec<Region2> = counters.iter().map(|h| Region2 { outer: h.clone(), holes: Vec::new() }).collect();
        let mut out = region.clone();
        let mut own = Vec::with_capacity(through.len());
        for t in through {
            let hole = t.outer.ccw().reversed();
            let round = t.outer.segs.first().and_then(|g| innermost(&counters, g.start()));
            if let Some(piece) = round.and_then(|k| parted.get_mut(k)) {
                piece.holes.push(hole);
            } else {
                out.holes.push(hole);
                own.push(t);
            }
        }
        let mut origins = origins;
        let mut history_work = crate::sheet::FlatWork::new();
        for t in own {
            if history_work.charge_history(
                t.outer
                    .segs
                    .len()
                    .checked_mul(std::mem::size_of::<Option<Vec<crate::sheet_surface::ConvertedEdge>>>())
                    .and_then(|n| n.checked_add(std::mem::size_of::<Vec<Option<Vec<crate::sheet_surface::ConvertedEdge>>>>())),
            ) {
                origins.holes.push(vec![None; t.outer.segs.len()]);
            } else {
                origins = crate::sheet_surface::RegionOrigins::default();
                break;
            }
        }
        return Ok(Left::Kept(out, origins, parted));
    }
    let result = crate::sheet_surface::compose_regions(
        solidcraft_kernel::planar_regions_boolean_with_history(std::slice::from_ref(region), through, BoolOp::Cut, tol).map_err(|e| e.to_string())?,
        &[origins],
        &[],
        &mut crate::sheet::FlatWork::new(),
    );
    let mut left = result.geometry;
    let mut origins = result.origins;
    if left.len() <= 1 {
        return Ok(left.pop().zip(origins.pop()).map_or(Left::Apart, |(one, origin)| Left::Kept(one, origin, Vec::new())));
    }
    // The piece nearest each joint's point holds it.
    let gap = |r: &Region2, p: Vec2| {
        if region_holds(r, p) {
            return 0.0;
        }
        std::iter::once(&r.outer)
            .chain(&r.holes)
            .flat_map(|l| &l.segs)
            .map(|s| s.point_at(s.closest_param(p).clamp(0.0, 1.0)).dist(p))
            .fold(f64::MAX, f64::min)
    };
    let holder = |p: Vec2| (0..left.len()).min_by(|&i, &j| gap(&left[i], p).total_cmp(&gap(&left[j], p)));
    let runs_along =
        |r: &Region2| r.outer.segs.iter().any(|s| matches!(*s, Seg2::Line { a, b } if s.length() > crate::sheet_surface::SHARED && on_joint(a, b)));
    let held: BTreeSet<usize> =
        holders.iter().filter_map(|p| holder(*p)).chain((0..left.len()).filter(|&i| left.get(i).is_some_and(runs_along))).collect();
    let keep = match held.len() {
        0 => largest(&left, tol),
        1 => held.first().copied().unwrap_or(0),
        _ => return Ok(Left::Apart),
    };
    let kept = left.swap_remove(keep);
    let origin = origins.swap_remove(keep);
    Ok(Left::Kept(kept, origin, left))
}

/// The index of the largest of `pieces`. Of pieces as large to rounding (the halves a cut parts a
/// panel into down its middle), the one with the lowest left edge, then the lowest bottom edge,
/// then the first: what the cut leaves must not turn on the order the pieces come in, or on the
/// rounding of where the panel lies.
fn largest(pieces: &[Region2], tol: f64) -> usize {
    let areas: Vec<f64> = pieces.iter().map(Region2::area).collect();
    let corners: Vec<Vec2> = pieces.iter().map(|r| loop_box(&r.outer).min).collect();
    pick_largest(&areas, &corners, tol)
}

/// [`largest`] of pieces with these areas and lower left corners. Each tie is measured from the
/// largest area or the lowest edge still left, not from one piece to the next, so near ties in a
/// row can't carry the choice away from them.
fn pick_largest(areas: &[f64], corners: &[Vec2], tol: f64) -> usize {
    let top = areas.iter().copied().max_by(f64::total_cmp).unwrap_or(0.0);
    let mut left: Vec<(usize, Vec2)> =
        areas.iter().zip(corners).enumerate().filter(|(_, (a, _))| top - **a <= 1e-9 * top).map(|(i, (_, c))| (i, *c)).collect();
    for axis in [|c: Vec2| c.x, |c: Vec2| c.y] {
        let low = left.iter().map(|(_, c)| axis(*c)).min_by(f64::total_cmp).unwrap_or(0.0);
        left.retain(|(_, c)| axis(*c) - low <= tol);
    }
    left.first().map_or(0, |(i, _)| *i)
}

/// What a `cut` leaves of a panel, and what it took: `slotted`, the cut's own regions with the
/// slots that go with them, or `own`, those alone. A slot can be all that joins the outline of a
/// bend's band to the rest: parted there, the band would hold the panel's joints with no material
/// of its own. Where every piece has some (`metal`), the slot parts the panel as it parts the body:
/// it can end short of the panel's edge, past a flange that folds back over the panel.
fn joined_best(
    own: Vec<Region2>,
    slotted: Vec<Region2>,
    cut: impl Fn(&[Region2]) -> std::result::Result<Left, String>,
    metal: impl Fn(&[&Region2]) -> std::result::Result<bool, String>,
) -> std::result::Result<(Vec<Region2>, Left), String> {
    let parts = |left: &Left| match left {
        Left::Kept(_, _, parted) => parted.len(),
        Left::Apart => usize::MAX,
    };
    let left = cut(&slotted)?;
    if slotted == own {
        return Ok((own, left));
    }
    if let Left::Kept(kept, _, parted) = &left
        && !parted.is_empty()
        && metal(&std::iter::once(kept).chain(parted).collect::<Vec<_>>())?
    {
        return Ok((slotted, left));
    }
    Ok(match cut(&own)? {
        joined if parts(&joined) < parts(&left) => (own, joined),
        _ => (slotted, left),
    })
}

/// Whether each of `pieces` of panel `p`, in its chart, has metal in the flat `dev`: some of it lies
/// clear of the bands under the bends and of the slots, which the layout takes from the panel, and
/// of the cuts it takes from the flat.
fn each_has_metal(pieces: &[&Region2], p: usize, dev: &Development, tol: f64) -> std::result::Result<bool, String> {
    let Some(place) = dev.placements.get(p).copied().flatten() else { return Ok(false) };
    for piece in pieces {
        let mut left = vec![place.region(piece)];
        // One at a time: the planar booleans don't take several tools that share an edge.
        for tool in dev.trims.iter().filter(|trim| trim.panel == p).map(|trim| &trim.region).chain(&dev.cuts) {
            if left.is_empty() {
                break;
            }
            left = planar_regions_boolean(&left, std::slice::from_ref(tool), BoolOp::Cut, tol).map_err(|e| e.to_string())?;
        }
        if area(&left) <= perimeter(&left) * tol * 10.0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What a cut read straight into a panel's outline, not off its body, took of the panel.
struct Taken {
    /// The slots and corners of the sheet before the cut.
    slots: Slots,
    /// Where the panel lies in the flat, and what went of it there.
    place: Rigid2,
    gone: Vec<Region2>,
}

/// What such a cut took of panel `p` of `sk` with `through` (in the panel's chart), or none where the
/// panel has no slot of a bend's relief and no corner beside a bend. `was` is the sheet before the
/// cut, which may have taken other regions from the panel already: with all of them gone nothing may
/// be left past a slot that each alone leaves something past.
fn taken_of_panel(was: &SurfaceSheet, sk: &SurfaceSheet, p: usize, through: &[Region2], tol: f64) -> std::result::Result<Option<Taken>, String> {
    let bent = was.sheet.joints.iter().any(|j| (j.a.panel == p || j.b.panel == p) && matches!(j.kind, JointKind::Bend(_)));
    let (true, Some(before), Some(panel)) = (bent, was.sheet.panels.get(p), sk.sheet.panels.get(p)) else { return Ok(None) };
    let dev = was.develop().map_err(|e| e.to_string())?;
    let slots = slots(was, &dev, tol)?;
    let place = dev.placements.get(p).copied().flatten().filter(|_| !(slots.slots.is_empty() && slots.corners.is_empty()));
    let Some(place) = place else { return Ok(None) };
    let without = |a: &Region2, b: &[Region2]| planar_regions_boolean(std::slice::from_ref(a), b, BoolOp::Cut, tol).map_err(|e| e.to_string());
    let gone = without(&before.region, &without(&panel.region, through)?)?.iter().map(|g| place.region(g)).collect();
    Ok(Some(Taken { slots, place, gone }))
}

/// `through` (in the chart of panel `p`) with the slots of bends' reliefs that go with what the cut
/// `taken` took (see [`Slots::gone_with`]).
fn through_with_slots(taken: &Taken, p: usize, through: &[Region2], tol: f64) -> std::result::Result<Vec<Region2>, String> {
    let back = taken.place.inverse();
    let met: Vec<Region2> =
        taken.slots.gone_with(&taken.gone, Some(p), tol)?.into_iter().flat_map(|slot| &slot.outline).map(|g| back.region(g)).collect();
    if met.is_empty() {
        return Ok(through.to_vec());
    }
    union(through.iter().cloned().chain(met).collect(), tol).map_err(|e| e.to_string())
}

/// `left`, what a `cut` by `own` leaves of a panel, or what it leaves with the `corners` beside the
/// panel's bends taken too, where they part nothing more from the panel: taken with `own`, so that
/// the panel's new edge is one. The panel lies in the flat at `place`. With it the bends' ends where
/// nothing of a flange's set-back is left: a later flange closes the corner there as with a flange
/// that runs to the panel's end.
fn with_corners(
    left: Left,
    own: &[Region2],
    corners: &[GoneCorner],
    place: &Rigid2,
    cut: impl Fn(&[Region2]) -> std::result::Result<Left, String>,
    tol: f64,
) -> std::result::Result<(Left, Vec<(usize, bool)>), String> {
    let parted = match &left {
        Left::Kept(_, _, parted) if !corners.is_empty() => parted.len(),
        _ => return Ok((left, Vec::new())),
    };
    let back = place.inverse();
    let with = own.iter().cloned().chain(corners.iter().map(|corner| back.region(&corner.region))).collect();
    let without = or_as_before(union(with, tol).map_err(|e| e.to_string()).and_then(|own| cut(&own)))?;
    Ok(match without {
        Some(Left::Kept(kept, origins, apart)) if apart.len() <= parted => {
            (Left::Kept(kept, origins, apart), corners.iter().filter_map(|corner| corner.end).collect())
        }
        _ => (left, Vec::new()),
    })
}

/// What [`left_of_panel`] leaves of a panel: its region with where its edges come from, the pieces
/// parted from it, and the bends' ends where nothing of a flange's set-back is left.
pub(crate) type LeftOfPanel = (Region2, crate::sheet_surface::RegionOrigins, Vec<Region2>, Vec<(usize, bool)>);

/// What is left of panel `p` of `sk` without `through` (in the panel's chart) and the slots of
/// bends' reliefs and the corners beside bends that go with it: the piece that holds its joints, and
/// the pieces parted from it, as [`left`] reads them. Pieces that each hold some of its joints, or
/// nothing left, are an error here: the body's cut keeps that panel whole (see [`Left::Apart`]).
/// `was` is the sheet before the cut, `sk` with what the cut took so far.
pub(crate) fn left_of_panel(
    was: &SurfaceSheet,
    sk: &SurfaceSheet,
    p: usize,
    through: &[Region2],
    tol: f64,
) -> std::result::Result<LeftOfPanel, String> {
    let panel = sk.sheet.panels.get(p).ok_or_else(|| format!("the sheet has no panel {p}"))?;
    let taken = taken_of_panel(was, sk, p, through, tol)?;
    let slotted = match &taken {
        Some(taken) => through_with_slots(taken, p, through, tol)?,
        None => through.to_vec(),
    };
    let holders = holders(sk, p);
    let on_joint = |a, b| sk.joint_along(p, a, b, false).is_some();
    let cut = |own: &[Region2]| left(&panel.region, sk.panel_origins(p), own, &holders, &on_joint, tol);
    let metal = |pieces: &[&Region2]| each_has_metal(pieces, p, &was.develop().map_err(|e| e.to_string())?, tol);
    let (own, left) = joined_best(through.to_vec(), slotted, cut, metal)?;
    let (left, ended) = match &taken {
        Some(taken) => with_corners(left, &own, &taken.slots.corners_with(&taken.gone, Some(p), tol)?, &taken.place, cut, tol)?,
        None => (left, Vec::new()),
    };
    match left {
        Left::Kept(kept, origins, parted) => Ok((kept, origins, parted, ended)),
        Left::Apart => Err(format!("cuts {} apart into pieces that each hold a joint, or leaves nothing of it", panel.name)),
    }
}

/// The `pieces` parted from panel `p` (in its chart) without what the sheet's `cuts` took of them:
/// the panel's region still has that material, which those cuts take from the flat, and a loose
/// piece is no part of the flat they are taken from (#40451).
fn without_cuts(pieces: Vec<Region2>, cuts: &[Cut], dev: &Development, p: usize, tol: f64) -> std::result::Result<Vec<Region2>, String> {
    let place = |panel: usize| dev.placements.get(panel).copied().flatten();
    let Some(back) = place(p).map(|at| at.inverse()) else { return Ok(pieces) };
    let mut left = pieces;
    // One at a time: the planar booleans don't take several tools that share an edge.
    for cut in cuts {
        if left.is_empty() {
            break;
        }
        let Some(at) = place(cut.panel) else { continue };
        let tool = back.region(&at.region(&cut.region));
        if left.iter().all(|r| crate::sheet_surface::boxes_clear(&loop_box(&tool.outer), &[loop_box(&r.outer)])) {
            continue;
        }
        left = planar_regions_boolean(&left, &[tool], BoolOp::Cut, tol).map_err(|e| e.to_string())?;
    }
    Ok(left)
}

/// What the body `now` still has of the loose pieces of `sk`, which `was` had as the sheet has them.
/// A loose piece lies outside its panel's outline, so the panel's own reading never sees it: one
/// that a later cut took whole, with no wall left on it, would stay in the sheet (a piece parted
/// at a bend relief's slot, then cut off with the plate's side up to the flange's end, #43134). A
/// piece whose faces show what they showed stays as it is, and one of which neither face shows
/// anything is gone. What walls square to the panel left of one is the piece now; any other
/// change to one is refused. `frames` are the panels' frames in `was`, `at` those in `now` where
/// they differ.
fn loose_left(
    sk: &SurfaceSheet,
    frames: &[Option<Rigid3>],
    at: Option<&[Rigid3]>,
    (was, qa): (&Body, &Query),
    (now, qb): (&Body, &Query),
    tol: f64,
) -> std::result::Result<Vec<Loose>, String> {
    let t = sk.sheet.thickness;
    let mut out = Vec::with_capacity(sk.loose.len());
    for piece in &sk.loose {
        let panel = sk.sheet.panels.get(piece.panel).filter(|panel| matches!(panel.surface, Surface::Plane));
        let (Some(panel), Some(Some(frame))) = (panel, frames.get(piece.panel)) else {
            out.push(piece.clone());
            continue;
        };
        let own = std::slice::from_ref(&piece.region);
        let before = on_panel(was, qa, frame, t, own, tol, tol, None).map_err(|e| e.to_string())?;
        let after = on_panel(now, qb, at.and_then(|a| a.get(piece.panel)).unwrap_or(frame), t, own, tol, tol, None).map_err(|e| e.to_string())?;
        // A zero test on a computed area (a sliver the booleans leave along a shared edge), not a
        // geometric tolerance.
        let slack = tol * 10.0 * perimeter(own).max(1.0);
        let shown = |on: &OnPanel| area(&on.near) > slack || area(&on.far) > slack;
        let plain = |on: &OnPanel| on.near_floors.is_empty() && on.far_floors.is_empty() && on.countersinks.is_empty();
        if !shown(&before) || untouched(&before, &after, tol) {
            out.push(piece.clone());
        } else if !plain(&after) || (shown(&after) && !same_regions(&after.near, &after.far, tol)) {
            return Err(format!("cuts a loose piece of {} other than square through it: not supported yet", panel.name));
        } else if shown(&after) {
            out.extend(union(after.near, tol).map_err(|e| e.to_string())?.into_iter().map(|region| Loose { panel: piece.panel, region }));
        }
    }
    Ok(out)
}

/// Where joint `j` holds its `a` panel (`a`) or its `b` panel: the middle of a bend's zone along
/// the anchor, else the anchor's origin.
fn holds_at(j: &Joint, a: bool) -> Vec2 {
    let an = if a { &j.a } else { &j.b };
    let along = match &j.kind {
        JointKind::Bend(b) => {
            let (lo, hi) = if a { b.ends.near } else { b.ends.far };
            (lo + hi) / 2.0
        }
        _ => 0.0,
    };
    an.origin + an.dir * along
}

/// The points where the joints of `sk`'s panel `p` hold it (see [`holds_at`]).
fn holders(sk: &SurfaceSheet, p: usize) -> Vec<Vec2> {
    let mut out = Vec::new();
    for j in &sk.sheet.joints {
        if j.a.panel == p {
            out.push(holds_at(j, true));
        }
        if j.b.panel == p {
            out.push(holds_at(j, false));
        }
    }
    out
}

/// A step of [`without_surviving_panels`] or [`countersunk_face`] that could not be worked out. A
/// cancel still fails the cut or the reading. Any other miss keeps the shadow (or the face) as it
/// was, so the cut goes on as it did before the surviving-panel filter (#34075).
enum ShadowStep {
    Cancel(String),
    Keep,
}

fn shadow_step<T, E: std::fmt::Display>(r: std::result::Result<T, E>) -> std::result::Result<T, ShadowStep> {
    match r {
        Ok(v) => Ok(v),
        Err(e) if e.to_string().to_ascii_lowercase().contains("cancel") => Err(ShadowStep::Cancel(e.to_string())),
        Err(_) => Err(ShadowStep::Keep),
    }
}

/// A crossing cut's shadow is what it takes in the flat. A wall that lands exactly on a panel's
/// face merges with it, so the shadow includes that panel even though the panel is still there
/// (#34075). Where both faces still show a piece of the shadow, and that piece is the whole of
/// what they show, it is the panel, however narrow, and it goes. A bore along the panel is only
/// a thin band past either face, no wider than the sheet is thick, and that band stays. A loose
/// piece of the panel (a strip of a flange beside an older cut) can be as thin: it goes where
/// its metal stands through the thickness, which a bore's band never does. A bend the shadow
/// squared through is not a panel face, and stays. A panel the shadow only shares an
/// edge with is left alone: cutting it out would rewrite the shadow's loops. A region step that
/// cannot be worked out leaves the shadow as it was; a cancel still fails the cut.
#[allow(clippy::too_many_arguments)]
fn without_surviving_panels(
    sk: &SurfaceSheet,
    dev: &Development,
    frames: &[Option<Rigid3>],
    now: &Body,
    qb: &Query,
    through: &[Region2],
    t: f64,
    tol: f64,
) -> std::result::Result<Vec<Region2>, String> {
    let filtered = (|| -> std::result::Result<Vec<Region2>, ShadowStep> {
        let mut keep = Vec::new();
        for (p, panel) in sk.sheet.panels.iter().enumerate() {
            if !matches!(panel.surface, Surface::Plane) {
                continue;
            }
            let Some(Some(frame)) = frames.get(p) else { continue };
            let Some(place) = dev.placements.get(p).copied().flatten() else { continue };
            let after = shadow_step(on_panel(now, qb, frame, t, std::slice::from_ref(&panel.region), tol, tol, None))?;
            let seen = if after.near.is_empty() {
                after.far
            } else if after.far.is_empty() {
                after.near
            } else {
                shadow_step(planar_regions_boolean(&after.near, &after.far, BoolOp::Intersect, tol))?
            };
            let seen = shadow_step(union(seen, tol))?;
            let slack = tol * 10.0 * perimeter(&seen).max(1.0);
            if area(&seen) <= slack {
                continue;
            }
            let flat: Vec<Region2> = seen.iter().map(|r| place.region(r)).collect();
            let overlap = shadow_step(planar_regions_boolean(through, &flat, BoolOp::Intersect, tol))?;
            if area(&overlap) <= slack {
                continue;
            }
            // Both faces still show this. When the overlap is the whole of what they show, it is
            // the panel, even a flange no taller than the sheet: the width check would take that
            // panel for a bore's band. The width check is only for a piece of the panel. A bore's
            // shadow runs past either face in a band no wider than the sheet. For a long band,
            // twice the area over the perimeter is that width.
            let whole = area(&seen) - area(&overlap) <= slack;
            if !whole && 2.0 * area(&overlap) <= t * perimeter(&overlap).max(1.0) {
                for (piece, laid) in seen.iter().zip(flat) {
                    let beside = shadow_step(planar_regions_boolean(std::slice::from_ref(&laid), through, BoolOp::Cut, tol))?;
                    if area(&beside) <= tol * 10.0 * perimeter(std::slice::from_ref(piece)).max(1.0)
                        && stands(now, piece, frame, t).map_err(ShadowStep::Cancel)?
                    {
                        keep.push(laid);
                    }
                }
                continue;
            }
            keep.extend(flat);
        }
        if keep.is_empty() {
            return Ok(through.to_vec());
        }
        shadow_step(planar_regions_boolean(through, &keep, BoolOp::Cut, tol))
    })();
    match filtered {
        Ok(regions) => Ok(regions),
        Err(ShadowStep::Cancel(why)) => Err(why),
        Err(ShadowStep::Keep) => Ok(through.to_vec()),
    }
}

/// How deep a fiber of a bend is looked at, in thicknesses: just within both faces, and between.
const DEPTHS: [f64; 9] = [0.5, 0.001, 0.999, 0.125, 0.25, 0.375, 0.625, 0.75, 0.875];

/// The grid of fibers over a stretch: along the longer way of its box and across it.
const STRETCH_GRID: (u32, u32) = (64, 7);

/// A fiber of a bend: its place in the flat, and its points in the body before the cut, at
/// [`DEPTHS`].
type Fiber = (Vec2, [Vec3; DEPTHS.len()]);

/// A bend's stretch in the flat, on a grid: its name and its fibers.
struct Stretch {
    bend: String,
    fibers: Vec<Fiber>,
}

impl Stretch {
    /// Those of `fibers` that stand whole in `body`, through the full thickness; none returned
    /// where the body can't be looked at there. A cancel fails.
    fn standing<'a>(fibers: impl Iterator<Item = &'a Fiber>, body: &Body) -> std::result::Result<Option<Vec<&'a Fiber>>, String> {
        use solidcraft_kernel::PointClass::Inside;
        let look = |points: &[Vec3]| match shadow_step(body.classify_points(points)) {
            Ok(classes) => Ok(Some(classes)),
            Err(ShadowStep::Cancel(why)) => Err(why),
            Err(ShadowStep::Keep) => Ok(None),
        };
        let fibers: Vec<_> = fibers.collect();
        let middles: Vec<Vec3> = fibers.iter().map(|(_, [middle, ..])| *middle).collect();
        let Some(classes) = look(&middles)? else { return Ok(None) };
        let solid: Vec<_> = fibers.into_iter().zip(classes).filter(|(_, c)| *c == Inside).map(|(f, _)| f).collect();
        let deep: Vec<Vec3> = solid.iter().flat_map(|(_, points)| *points).collect();
        let Some(classes) = look(&deep)? else { return Ok(None) };
        let whole = solid.into_iter().zip(classes.chunks(DEPTHS.len())).filter(|(_, c)| c.iter().all(|c| *c == Inside));
        Ok(Some(whole.map(|(f, _)| f).collect()))
    }
}

/// Whether the metal of `region` of the flat panel in `frame` stands whole through its thickness
/// in `body`, by the fibers of a grid over it. A cancel fails.
fn stands(body: &Body, region: &Region2, frame: &Rigid3, t: f64) -> std::result::Result<bool, String> {
    let b = loop_box(&region.outer);
    let grid = cad_geom::sketch::points_over(b.min, b.max, STRETCH_GRID).into_iter().filter(|p| region_holds(region, *p));
    let fibers: Vec<Fiber> = grid.map(|p| (p, DEPTHS.map(|d| frame.point(Vec3::new(p.x, p.y, d * t))))).collect();
    Ok(!fibers.is_empty() && Stretch::standing(fibers.iter(), body)?.is_some_and(|whole| whole.len() == fibers.len()))
}

/// The stretches of bends among the flat's `pieces` that the regions `across` of the flat reach,
/// by their boxes.
fn stretches(sk: &SurfaceSheet, dev: &Development, fold: Option<&Fold>, pieces: &[(Piece, Region2)], across: &[Region2], t: f64) -> Vec<Stretch> {
    let boxes: Vec<_> = across.iter().map(|r| loop_box(&r.outer)).collect();
    let mut out = Vec::new();
    for (k, (piece, region)) in pieces.iter().enumerate() {
        let Piece::Zone(z) = *piece else { continue };
        let b = loop_box(&region.outer);
        if boxes.iter().all(|g| b.max.x < g.min.x || g.max.x < b.min.x || b.max.y < g.min.y || g.max.y < b.min.y) {
            continue;
        }
        let bent = match fold {
            Some(f) => match dev.zones.get(z).and_then(|zone| f.bends.get(zone.joint)).copied().flatten() {
                Some(bent) => Some(bent),
                None => continue,
            },
            None => None,
        };
        let at = |p: Vec2, w: f64| bent.map_or_else(|| sk.flat.point(Vec3::new(p.x, p.y, w)), |b| b.point(p, w));
        let grid = cad_geom::sketch::points_over(b.min, b.max, STRETCH_GRID).into_iter().filter(|p| region_holds(region, *p));
        out.push(Stretch { bend: names(sk, pieces, &BTreeSet::from([k])), fibers: grid.map(|p| (p, DEPTHS.map(|d| at(p, d * t)))).collect() });
    }
    out
}

/// Refuses a cut whose regions `across` of the flat take a bend's stretch that `now`, the body the
/// cut left, still has: an outline read inside out takes the sheet round the hole for the hole,
/// and the bend went without a message (#38758). A cut takes the fibers it meets, so one that
/// still stands whole is not its to take, unless it lies beside the outline, within the grain the
/// outline is drawn and a fiber is looked at in. Refused where the regions hold all of the stretch
/// and any fiber stands, or where several stand and are more than half of those the regions hold.
fn keeps_bends(stretches: &[Stretch], now: &Body, across: &[Region2]) -> std::result::Result<(), String> {
    // The grain (mm): a hole's outline held a fiber 0.01 from it that the hole left standing.
    const GRAIN: f64 = 0.05;
    // Fewer standing than this are no sign of a lost bend, but where all of the stretch goes: a
    // small hole holds one or two fibers in all.
    const SEVERAL: usize = 4;
    for s in stretches {
        let taken: Vec<_> = s.fibers.iter().filter(|(p, _)| across.iter().any(|r| region_holds(r, *p))).collect();
        let Some(whole) = Stretch::standing(taken.iter().copied(), now)? else { continue };
        let standing = whole.iter().filter(|(p, _)| across.iter().all(|r| outline_gap(r, *p) > GRAIN)).count();
        if standing > 0 && (taken.len() == s.fibers.len() || (standing >= SEVERAL && 2 * standing > taken.len())) {
            return Err(took(&s.bend));
        }
    }
    Ok(())
}

/// Refuses a cut that left a bend's stretch standing in `now`, where `built`, the sheet built again
/// with its flat `regions`, has none of it: cutting a right outline out of the flat can lose the
/// stretch as well (#38758).
fn kept_bends(stretches: &[Stretch], now: &Body, built: &Body, regions: &[Region2]) -> std::result::Result<(), String> {
    for s in stretches {
        if s.fibers.iter().any(|(p, _)| regions.iter().any(|r| region_holds(r, *p))) {
            continue;
        }
        let left = Stretch::standing(s.fibers.iter(), now)?.is_some_and(|f| !f.is_empty());
        if left && Stretch::standing(s.fibers.iter(), built)?.is_some_and(|f| f.is_empty()) {
            return Err(took(&s.bend));
        }
    }
    Ok(())
}

fn took(bend: &str) -> String {
    format!("would take {bend} away where the cut left it standing: not supported yet")
}

/// The sheet `sk` with what its body lost between `was` and `now` read onto its flat panels: what
/// went through is out of their outlines, and their recesses are the floors `now` has in them.
/// Reading a cut, `walls` are the faces of `now` it made, and where a panel's walls are not
/// square (by their surfaces, see [`lean`], or by what its faces show), or the panel is a roll,
/// what went through is the shadow they cast: of a bore lying in a flat panel, its band (see
/// [`lying`]). Reading a converted body's engravings (no `walls`), a panel's walls must be
/// square, away from its outline. The
/// extrude `drawn` that made the cut gives the floors it made their depths. A face of `now` within
/// `level` of a panel's face is that face (see [`on_panel`]). `now` has each panel where `at` says,
/// or where the sheet has it.
fn onto_panels(
    sk: &SurfaceSheet,
    was: &Body,
    now: &Body,
    walls: Option<&[usize]>,
    drawn: Option<&Drawn>,
    level: f64,
    at: Option<&[Rigid3]>,
) -> std::result::Result<(SurfaceSheet, Read), String> {
    let strict = walls.is_some();
    let dev = sk.develop().map_err(|e| e.to_string())?;
    let frames = frames(sk, &dev).map_err(|e| e.to_string())?;
    let (qa, qb) = (Query::of(was), Query::of(now));
    let t = sk.sheet.thickness;
    let tol = tolerance(was);
    let sag = (was.size() * 1e-4).max(1e-4);
    let mut out = sk.clone();
    let mut taken = Read::default();
    let mut recesses: Vec<Recess> = sk.recesses.clone();
    let mut countersinks: Vec<Countersink> = sk.countersinks.clone();
    let slots = slots(sk, &dev, tol)?;
    // How many of the sheet's cuts it had before this one: fewer, or more, where the feature gave
    // back material they took.
    let mut known = sk.sheet.cuts.len();
    // What the panels' own readings took of them, in the flat.
    let mut from_panels: Vec<Region2> = Vec::new();
    // The slots whose outlines went from their panels with what the cut took there.
    let mut with_slots: Vec<&Slot> = Vec::new();
    // A cut whose walls cross a joint is read once across every piece it reaches, its shadow in
    // the flat, and kept as a cut of the sheet's, drawn in the flat chart of a panel it reaches;
    // the panels' own reading leaves it be. Unfolded, where the cut's walls are square to the
    // flat, what it took is what the flat's faces lost (see [`flat_gone`]), and a region of that
    // crosses a joint where it takes material from a bend or from more than one panel (see
    // [`spans_joint`]), wherever its walls lie: a box over a panel, its bend and the next panel's
    // end has walls on that panel alone, and takes the bend whole.
    let mut crossing: BTreeSet<usize> = BTreeSet::new();
    let mut across: Vec<Region2> = Vec::new();
    // Folded, the fold and the flat's pieces, for the bends a cut may have taken whole (below),
    // and what each panel's own reading takes from it, in its chart.
    let mut whole: Option<(Fold, Vec<(Piece, Region2)>)> = None;
    let mut gone_from: Vec<(usize, Vec<Region2>)> = Vec::new();
    // Folded, the pieces of the flat (by their places in its list) that some wall of the cut
    // reaches.
    let mut touched: BTreeSet<usize> = BTreeSet::new();
    // Panels lying face to face that a cut took through both of at once.
    let mut through_laps: BTreeSet<usize> = BTreeSet::new();
    // Unfolded, the flat's pieces: what of a panel's chart lies on another's material there.
    let mut laid: Vec<(Piece, Region2)> = Vec::new();
    // Unfolded, each region of the flat the cut took from one panel alone, with that panel.
    let mut single: Vec<(usize, Region2)> = Vec::new();
    if let Some(walls) = walls.filter(|w| !w.is_empty()) {
        let fold =
            if sk.unfolded { None } else { Some(crate::sheet_surface_convert::fold_onto(&sk.sheet, &dev, &sk.places).map_err(|e| e.to_string())?) };
        let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut FlatWork::new()).map_err(|e| e.to_string())?.geometry;
        if sk.unfolded {
            taken.noted.lost.extend(floors_in_bends(sk, &dev, (now, &qb), walls, &pieces, tol)?);
        }
        let flat = if sk.unfolded { flat_gone(sk, (was, &qa), (now, &qb), walls, tol)? } else { None };
        if let Some(gone) = &flat {
            for g in gone {
                // A region within one flat panel is that panel's own, read below. One that lies
                // on a roll alone is kept here too: laid flat, the roll's surface has no slab
                // for a reading of its own.
                if !spans_joint(&pieces, g, tol)? && !holder(&pieces, g).is_some_and(|p| rolled(sk, p)) {
                    single.extend(holder(&pieces, g).map(|i| (i, g.clone())));
                    continue;
                }
                let anchor = holder(&pieces, g).ok_or("leaves no panel of the sheet any material: not supported yet")?;
                let back = dev.placements.get(anchor).copied().flatten().ok_or("a panel of the sheet has no place in the flat")?.inverse();
                out.sheet.cuts.push(Cut { panel: anchor, region: back.region(g) });
                across.push(g.clone());
                // Its walls are read with it.
                crossing.extend(walls.iter().copied().filter(|f| !bounded(&qb, &sk.flat, &[*f], std::slice::from_ref(g), tol * 100.0).is_empty()));
                taken.shadowed = true;
            }
            taken.claimed.extend(crossing.iter().copied());
        }
        // Unfolded, the countersinks of the whole flat, read as a panel's are: a panel's reading
        // sees only those within its own chart, which one lying in a bend can be outside of.
        let sunk = if sk.unfolded && flat.is_none() && walls.iter().any(|f| matches!(face_surface(now, *f), Some(FaceSurface::Cone { .. }))) {
            on_panel(now, &qb, &sk.flat, t, &sk.regions, tol, level, None).map_err(|e| e.to_string())?.countersinks
        } else {
            Vec::new()
        };
        let folded = Folded::new(carriers(sk, &dev, fold.as_ref(), &pieces)?, fold.as_ref(), t);
        let laps = match &fold {
            Some(fold) => face_to_face(&sk.sheet, fold, &dev, &pieces, t, &mut FlatWork::new()).map_err(|e| e.to_string())?,
            None => Vec::new(),
        };
        // The shadow `through` of `walls`, each region kept in the chart of the panel where it lies
        // (see `holder`).
        let crossed = |walls: Vec<usize>, through: &[Region2]| -> std::result::Result<Crossed, String> {
            // A wall that lands on a panel's face merges with it, so the shadow includes that
            // panel even though the panel is still there (#34075). The bend the shadow squared
            // through is not a panel face, and stays.
            let across = without_surviving_panels(sk, &dev, &frames, now, &qb, through, t, tol)?;
            let mut cuts = Vec::with_capacity(across.len());
            for r in &across {
                let anchor = holder(&pieces, r).ok_or("leaves no panel of the sheet any material: not supported yet")?;
                let back = dev.placements.get(anchor).copied().flatten().ok_or("a panel of the sheet has no place in the flat")?.inverse();
                cuts.push(Cut { panel: anchor, region: back.region(r) });
            }
            Ok(Crossed { walls, cuts, across, lapped: false })
        };
        let mut read: Vec<Crossed> = Vec::new();
        // Walls that don't close alone, with why, and those left to a panel's own reading.
        let mut parted: Vec<(Vec<usize>, String)> = Vec::new();
        let mut aside: Vec<Vec<usize>> = Vec::new();
        let groups = if flat.is_none() { wall_groups(now, &qb, &folded, &pieces, &frames, walls, t, tol, sag)? } else { Vec::new() };
        for (group, reach) in groups {
            let piece = |k: &usize| pieces.get(*k).map(|p| p.0);
            // Walls that lie where bends end are the ends of the panels beside them, whichever of
            // the two a rounding reads them in: the panels' own reading takes them, and whether
            // the cut took the bend is read below.
            if !sk.unfolded && ends_bends(&qb, &folded, &dev, &pieces, (group.as_slice(), &reach), sag, tol * 10.0) {
                taken.shadowed = true;
                continue;
            }
            let mut panels = reach.iter().map(|k| match piece(k) {
                Some(Piece::Panel(i)) => Some(i),
                _ => None,
            });
            let first = panels.next().flatten();
            if first.is_some() && panels.all(|i| i == first) {
                aside.push(group);
                continue;
            }
            // The shadow of a flared hole is a plain one as wide as its wide end: in a bend, which
            // has no place for the cone, the hole is refused instead (#37943).
            if sunk.iter().any(|(c, cone)| flares_from(now, &group, cone, &sk.flat, t, tol) && reaches_bend(&c.outer_loop(), &pieces)) {
                return Err(COUNTERSINK_IN_BEND.into());
            }
            // A round can grow the two panel faces whose outlines meet the bend. Let the
            // panel's own reader keep the round when its walls run between those faces.
            if !sk.unfolded
                && let Some(p) = first
                && reach.iter().all(|k| match piece(k) {
                    Some(Piece::Panel(i)) => i == p,
                    Some(Piece::Zone(_)) => true,
                    _ => false,
                })
                && sk.sheet.panels.get(p).is_some_and(|panel| matches!(panel.surface, Surface::Plane))
                && let Some(Some(frame)) = frames.get(p)
                && through_flat_panel(now, &qb, &group, frame, t, tol)
            {
                aside.push(group);
                continue;
            }
            if !sk.unfolded && coplanar_flat_panel_wall(sk, &dev, &frames, &pieces, (was, &qa), (now, &qb), &group, &reach, t, tol, sag) {
                crossing.extend(group.iter().copied());
                taken.claimed.extend(group);
                continue;
            }
            touched.extend(reach.iter().copied());
            // Where two panels lie face to face their bodies are one, and one wall runs through
            // both: it goes through neither panel's slab but through the two together.
            let reached_panels: Option<BTreeSet<usize>> = reach
                .iter()
                .map(|k| match piece(k) {
                    Some(Piece::Panel(i)) => Some(i),
                    _ => None,
                })
                .collect();
            let lap = laps.iter().find(|(i, j, _)| reached_panels.as_ref().is_some_and(|r| *r == BTreeSet::from([*i, *j])));
            if let (Some(&(i, j, [s0, s1])), Some(fold)) = (lap, &fold)
                && let (Some(Some(first)), Some(Some(second))) = (fold.places.get(i), fold.places.get(j))
            {
                let (lo, hi) = (s0.min(s1).min(0.0), s0.max(s1).max(t));
                let both = Rigid3 { shift: first.shift + first.z * lo, ..*first };
                let slab = Slab::new(&FLAT, both, hi - lo);
                // A cut that doesn't run through both is read as any other.
                if let Ok(through) = shadow(now, &qb, &slab, &group, &names(sk, &pieces, &reach), 0.0, tol, sag) {
                    let onto = second.inverse();
                    let mut lapped = Crossed { walls: group.clone(), cuts: Vec::new(), across: Vec::new(), lapped: true };
                    for r in through {
                        let other = crate::sheet_surface_convert::rigid_region(&r, |q| {
                            let w = onto.point(both.point(Vec3::new(q.x, q.y, 0.0)));
                            Vec2::new(w.x, w.y)
                        });
                        for (panel, region) in [(i, r), (j, other)] {
                            let at = dev.placements.get(panel).copied().flatten().ok_or("a panel of the sheet has no place in the flat")?;
                            lapped.across.push(at.region(&region));
                            lapped.cuts.push(Cut { panel, region });
                        }
                    }
                    read.push(lapped);
                    through_laps.extend([i, j]);
                    crossing.extend(group.iter().copied());
                    taken.claimed.extend(group);
                    taken.shadowed = true;
                    continue;
                }
            }
            let through = match read_shadow(now, &qb, &folded, &group, &names(sk, &pieces, &reach), 0.0, tol, sag) {
                Ok(through) => through,
                Err(Unread::Open(why)) => {
                    parted.push((group, why));
                    continue;
                }
                Err(Unread::Refused(why)) => return Err(why),
            };
            read.push(crossed(group.clone(), &through)?);
            crossing.extend(group.iter().copied());
            taken.claimed.extend(group);
            taken.shadowed = true;
        }
        // An opening the cut runs across parts its walls, and each stretch of them ends on another
        // outline than it starts on: the outer one and the opening's, or two openings' (#41519).
        // They close together, with every other wall of the cut that reaches an outline: along the
        // openings and the outer outline, on the side the cut took. A stretch between two openings
        // of one panel is one of them, though it crosses no joint.
        if let Some(why) = parted.first().map(|(_, why)| why.clone()) {
            let mut groups: Vec<Vec<usize>> = parted.into_iter().map(|(group, _)| group).collect();
            for group in aside {
                if opens(&qb, &folded, &group, tol, sag).map_err(|e| e.to_string())? {
                    groups.push(group);
                }
            }
            let mut kept = Vec::with_capacity(read.len());
            for c in read {
                if !c.lapped && opens(&qb, &folded, &c.walls, tol, sag).map_err(|e| e.to_string())? {
                    groups.push(c.walls);
                } else {
                    kept.push(c);
                }
            }
            read = kept;
            if groups.len() == 1 {
                return Err(why);
            }
            let group = groups.concat();
            let reach = reached(&qb, &folded, &group, sag).map_err(|e| e.to_string())?;
            let through = read_shadow(now, &qb, &folded, &group, &names(sk, &pieces, &reach), 0.0, tol, sag).map_err(|e| match e {
                Unread::Open(_) => why,
                Unread::Refused(reason) => reason,
            })?;
            read.push(crossed(group.clone(), &through)?);
            touched.extend(reach);
            crossing.extend(group.iter().copied());
            taken.claimed.extend(group);
            taken.shadowed = true;
            taken.joined = true;
        }
        for c in read {
            out.sheet.cuts.extend(c.cuts);
            across.extend(c.across);
        }
        drop(folded);
        taken.stretches = stretches(sk, &dev, fold.as_ref(), &pieces, &across, t);
        keeps_bends(&taken.stretches, now, &across)?;
        match fold {
            Some(f) => whole = Some((f, pieces)),
            None => laid = pieces,
        }
    }
    let rest: Option<Vec<usize>> = walls.map(|w| w.iter().copied().filter(|f| !crossing.contains(f)).collect());
    for (p, (panel, frame)) in sk.sheet.panels.iter().zip(&frames).enumerate() {
        let Some(frame) = frame else { continue };
        let plane = matches!(panel.surface, Surface::Plane);
        // Unfolded, a roll lies flat: its slab is not its surface's.
        if sk.unfolded && !plane {
            continue;
        }
        let slab = Slab::new(&panel.surface, *frame, t).within_outline(&panel.region);
        // Where the panel's metal is looked for: an overlap at a corner runs it on past its outline.
        let sight = if plane { with_overlaps(sk, &dev, p, &panel.region, tol)? } else { panel.region.clone() };
        let here =
            rest.as_deref().map(|w| within(&qb, &slab, &sight, w, tol * 100.0, sag)).transpose().map_err(|e| e.to_string())?.unwrap_or_default();
        // What the feature gave back to the panel (a round or a chamfer in an inside corner of a
        // cut-out or of its outline) is the panel's own: its region grows by it, the sheet's cuts
        // that took it before lose it, and its walls are read there.
        let (region, sight, origins, here) = match rest.as_deref() {
            Some(w) if plane => match given_back(sk, &dev, p, (was, &qa), (now, &qb), &slab, frame, w, &here, tol, sag)? {
                Some(given) => {
                    let sight = with_overlaps(sk, &dev, p, &given.region, tol)?;
                    let here = within(&qb, &slab, &sight, w, tol * 100.0, sag).map_err(|e| e.to_string())?;
                    known = fill_known_cuts(&mut out.sheet.cuts, known, &dev, p, &given.material, tol)?;
                    taken.gave_back = true;
                    taken.noted.over.extend(given.over);
                    (given.region, sight, given.origins, here)
                }
                None => (panel.region.clone(), sight, sk.panel_origins(p), here),
            },
            _ => (panel.region.clone(), sight, sk.panel_origins(p), here),
        };
        taken.claimed.extend(here.iter().copied());
        // What went through a lap is read above. A face of it that lies on the other panel is no
        // face of the body, so with no wall of its own here there is nothing more to read.
        if strict && here.is_empty() && through_laps.contains(&p) {
            continue;
        }
        if !plane {
            // A roll: what went through it is its walls' shadow.
            if here.is_empty() {
                continue;
            }
            let through = shadow(now, &qb, &slab, &here, &panel.name, around(&panel.region), tol, sag)?;
            taken.shadowed = true;
            let on_joint = |a, b| sk.joint_along(p, a, b, false).is_some();
            let Left::Kept(kept, origins, parted) = left(&panel.region, sk.panel_origins(p), &through, &holders(sk, p), &on_joint, tol)? else {
                return Err(format!("cuts {} apart: not supported yet on a roll", panel.name));
            };
            if !parted.is_empty() {
                return Err(format!("cuts {} apart: not supported yet on a roll", panel.name));
            }
            out.set_panel_region(p, kept, origins).map_err(|e| e.to_string())?;
            continue;
        }
        // A bore lying in the panel takes its shadow, read in closed form (see [`lying`]); the
        // cut's other walls here are read as before. Whether they are square is read from their
        // surfaces too: a wall that leans is not square to the panel, whatever its faces show,
        // except a conical countersink opening square from either face, which the panel keeps.
        let (bands, bored) = lying(now, &qb, frame, t, &here, &panel.name, tol)?;
        let read = |b: &Body, q: &Query, frame: &Rigid3| {
            on_panel(b, q, frame, t, std::slice::from_ref(&sight), tol, level, drawn).map_err(|e| e.to_string())
        };
        let (before, after) = (read(was, &qa, frame)?, read(now, &qb, at.and_then(|a| a.get(p)).unwrap_or(frame))?);
        // A panel the cut left as it was, none of its walls here and each of its faces showing
        // what it showed before, stays as it is (#32780): whatever its faces show unevenly was
        // there before the cut (the end of a flange beside it standing in its slab, say), and is
        // not the cut's to answer for.
        if strict && here.is_empty() && bands.is_empty() && untouched(&before, &after, tol) {
            continue;
        }
        let cs_faces: BTreeSet<usize> = after.countersinks.iter().flat_map(|(_, faces)| faces.iter().copied()).collect();
        let others: Vec<usize> = here.iter().copied().filter(|f| !bored.contains(f) && !cs_faces.contains(f)).collect();
        // A wall that leans by so little that it moves no farther across the thickness than the
        // outline's ends are joined within ([`Lean::Slight`]) is square, its faces' outlines one
        // within that: its shadow would step aside by less than that where its lean turns (a cut
        // drawn on a plane tilted 1e-7 rad, #23743).
        let leans: Vec<Lean> = others.iter().map(|f| lean(now, *f, frame, t, tol)).collect();
        let leaning = leans.iter().any(|l| !matches!(l, Lean::Square | Lean::Parallel(_) | Lean::Slight | Lean::Unclassified));
        let slight = leans.iter().any(|l| matches!(l, Lean::Slight));
        // The panel's flat material before the cut, and each face's after it (its own face, or
        // a floor seen from it).
        let all = |o: &OnPanel| {
            o.near.iter().chain(&o.far).cloned().chain(o.near_floors.iter().chain(&o.far_floors).map(|x| x.1.clone())).collect::<Vec<_>>()
        };
        let mut before_parts = all(&before);
        before_parts.extend(double_countersink_footprint(&before.countersinks, std::slice::from_ref(&sight), t, tol)?);
        let footprint = union(before_parts, tol).map_err(|e| e.to_string())?;
        // What the cuts across joints took here is theirs, read with them, not here: a region
        // that lies within theirs, by the planar booleans (none of its area left outside them).
        // So is what a bore lying in the panel took, which its band holds, whatever the panel's
        // faces show of it.
        let mut theirs: Vec<Region2> = dev
            .placements
            .get(p)
            .copied()
            .flatten()
            .map(|pl| pl.inverse())
            .map(|back| across.iter().map(|r| back.region(r)).collect())
            .unwrap_or_default();
        theirs.extend(bands.iter().cloned());
        let ours = |g: &Region2| -> std::result::Result<bool, String> {
            if theirs.is_empty() {
                return Ok(true);
            }
            let outside = planar_regions_boolean(std::slice::from_ref(g), &theirs, BoolOp::Cut, tol).map_err(|e| e.to_string())?;
            // A zero test on a computed area (a sliver the booleans leave along a shared edge),
            // not a geometric tolerance.
            Ok(area(&outside) > tol * 10.0 * perimeter(std::slice::from_ref(g)).max(1.0))
        };
        let seen = |own: &[Region2], floors: &[(f64, Region2)]| union(own.iter().cloned().chain(floors.iter().map(|x| x.1.clone())).collect(), tol);
        // Within the flat material only: past it (toward a sharp corner the body was drawn with)
        // the two faces of a bend's panels end apart.
        let within = |r: Vec<Region2>| {
            if inside_by_loops(&r, &footprint, tol) {
                return Ok(r);
            }
            planar_regions_boolean(&r, &footprint, BoolOp::Intersect, tol).map_err(|e| e.to_string())
        };
        let near_raw = within(seen(&after.near, &after.near_floors).map_err(|e| e.to_string())?)?;
        let far_raw = within(seen(&after.far, &after.far_floors).map_err(|e| e.to_string())?)?;
        let (near, far) = fill_countersinks(near_raw, far_raw, &after.countersinks, &footprint, t, tol)?;
        // Square walls: each face sees material wherever the other does.
        let apart = |a: &[Region2], b: &[Region2]| planar_regions_boolean(a, b, BoolOp::Cut, tol).map(|r| area(&r)).map_err(|e| e.to_string());
        let slack = tol * 10.0 * perimeter(&footprint).max(1.0);
        let off_outline = |a: &[Region2], b: &[Region2]| -> std::result::Result<f64, String> {
            let gaps = planar_regions_boolean(a, b, BoolOp::Cut, tol).map_err(|e| e.to_string())?;
            let mut off = 0.0;
            for g in &gaps {
                if ours(g)? && (strict || !touches(g, &footprint, tol * 100.0)) {
                    off += g.area();
                }
            }
            Ok(off)
        };
        // Unfolded, a panel's region runs on under each of its bends to the sharp, and where the
        // sharp lies farther than the bend is wide (folded past about 150°), that stretch of its
        // chart lies over the next panel's flat material. What the panel's reading sees there,
        // with none of it on the panel's own pieces, is another panel's cut: taken as its own it
        // would be left out under the bend, and carried into the bend as a slit (#37412). The
        // other pieces are the other panels and their tabs only: a bend is no one panel's, and
        // what lies on it alone is read by the panels beside it.
        let (own_pieces, other_pieces): (Vec<_>, Vec<_>) = laid
            .iter()
            .filter(|(piece, _)| !matches!(piece, Piece::Zone(_)))
            .partition(|(piece, _)| matches!(*piece, Piece::Panel(i) | Piece::Tab(_, i) if i == p));
        let placed = dev.placements.get(p).copied().flatten();
        let back = placed.map(|pl| pl.inverse());
        let elsewhere = |g: &Region2| -> std::result::Result<bool, String> {
            // What the cut took from one other panel alone is that panel's, also where this
            // panel's chart, which runs on under the bend, reaches a hair past the bend's far line.
            if placed.is_some_and(|place| {
                let x = place.point(g.interior_point());
                single.iter().any(|(i, r)| *i != p && region_holds(r, x))
            }) {
                return Ok(true);
            }
            let Some(back) = back else { return Ok(false) };
            let slack = tol * 10.0 * perimeter(std::slice::from_ref(g)).max(1.0);
            let on = |pieces: &[&(Piece, Region2)]| -> std::result::Result<bool, String> {
                for (_, r) in pieces {
                    let shared =
                        planar_regions_boolean(std::slice::from_ref(g), &[back.region(r)], BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
                    if area(&shared) > slack {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            Ok(on(&other_pieces)? && !on(&own_pieces)?)
        };
        // A recess's floor lies in the flat material: one reaching into a bend has no one place.
        let floors = |list: Vec<(f64, Region2)>| -> std::result::Result<Vec<(f64, Region2)>, String> {
            let mut kept = Vec::new();
            for (depth, r) in list {
                if elsewhere(&r)? {
                    continue;
                }
                if apart(std::slice::from_ref(&r), &footprint)? > slack {
                    return Err(format!("leaves a recess reaching into a bend from {}: not supported yet", panel.name));
                }
                kept.extend(within(vec![r])?.into_iter().map(|r| (depth, r)));
            }
            Ok(kept)
        };
        let (near_floors, far_floors) = (floors(after.near_floors)?, floors(after.far_floors)?);
        // Unfolded, a recess this cut made across a bend's edge is cut square to the panel when the
        // sheet is folded, where the bend turns away from it (#39913).
        if sk.unfolded && strict {
            for (far, list) in [(false, &near_floors), (true, &far_floors)] {
                for (depth, r) in list {
                    // A recess the panel had before, or what this cut left of one, is not its own.
                    let had: Vec<Region2> = recesses
                        .iter()
                        .filter(|o| o.panel == p && o.far == far && (o.depth - depth).abs() <= tol)
                        .map(|o| o.region.clone())
                        .collect();
                    if !had.is_empty() && apart(std::slice::from_ref(r), &had)? <= slack {
                        continue;
                    }
                    let recess = Recess { panel: p, region: r.clone(), far, depth: *depth };
                    let lost = lost_in_bends(sk, &dev, &laid, &recess, false, tol)?;
                    if lost > LOST_IN_BENDS {
                        return Err("can't be kept in the sheet yet: it reaches a bend or a seam".into());
                    }
                    if lost > LOST_UNSAID {
                        let whole = r.area() * depth;
                        taken.noted.lost.push((lost * whole, whole));
                    }
                }
            }
        }
        // Faces with the same loops see material at the same places: square walls, unless one
        // leans.
        let same_faces = !leaning && same_regions(&near, &far, if slight { tol * 10.0 } else { tol });
        let square = same_faces || (!leaning && off_outline(&near, &far)? <= slack && off_outline(&far, &near)? <= slack);
        // Through: the flat material no face sees any longer, or, where the walls are not
        // square, their shadow; and each bore's band.
        let through = if square {
            let gone = match gone_by_loops(&footprint, &near, tol) {
                Some(gone) => gone,
                None => planar_regions_boolean(&footprint, &near, BoolOp::Cut, tol).map_err(|e| e.to_string())?,
            };
            // When the faces agree only within the panel-wide slack, material still seen on the
            // far face is not a through-cut, however little of it remains.
            let gone = if !same_faces && !gone.is_empty() && !far.is_empty() {
                planar_regions_boolean(&gone, &far, BoolOp::Cut, tol).map_err(|e| e.to_string())?
            } else {
                gone
            };
            let mut kept = Vec::with_capacity(gone.len());
            for g in gone {
                if ours(&g)? {
                    kept.push(g);
                }
            }
            kept
        } else if strict && !others.is_empty() {
            taken.shadowed = true;
            shadow(now, &qb, &slab, &others, &panel.name, 0.0, tol, sag)?
        } else if strict {
            // Its walls here run on past the panel.
            return Err("can't be kept in the sheet yet: it reaches a bend or a seam".into());
        } else {
            return Err(format!(
                "{NOT_SQUARE} on {}: not supported yet (a rounded or chamfered face edge, a drill point, a hole at a slant)",
                panel.name
            ));
        };
        let through = if bands.is_empty() {
            through
        } else {
            taken.shadowed = true;
            union(through.into_iter().chain(bands.iter().cloned()).collect(), tol).map_err(|e| e.to_string())?
        };
        let mut mine = Vec::with_capacity(through.len());
        for g in through {
            if !elsewhere(&g)? {
                mine.push(g);
            }
        }
        let through = mine;
        if region != panel.region {
            out.set_panel_region(p, region.clone(), origins.clone()).map_err(|e| e.to_string())?;
        }
        // These regions are the material the cut removed. The slack for comparing whole faces
        // above can exceed a real corner round on a large panel.
        if !through.is_empty() {
            if whole.is_some() {
                gone_from.push((p, through.clone()));
            }
            // A panel's region runs on past its material to each rip's line, for the rip to cut
            // it back (a corner closed with a gap). What went through ends at the rip's new
            // edge, inside the region: taken from the region as it is, a cut that reaches that
            // edge would be a hole the rip leaves on the outline, or would leave a strip as wide
            // as the rip's cut, which the rip cuts back across along the region's own edges. The
            // strip is the rip's lap, never material: the cut runs on across it to the rip's line
            // (see [`across_laps`]), so that the panel's outline holds the cut as drawn, and the
            // rip cuts back what is left of its edge.
            //
            // An overlap runs the panel on past its region instead, so what a cut takes of that
            // metal is a cut of the sheet's where the region can't hold it (see [`cuts_overlap`]).
            let rips = rip_edges(&dev, p);
            let mut own = Vec::with_capacity(through.len());
            for g in through {
                if cuts_overlap(sk, p, &footprint, &g, tol)? {
                    out.sheet.cuts.push(Cut { panel: p, region: g });
                } else {
                    own.push(across_laps(sk, p, g, &rips, tol)?);
                }
            }
            let mut met_here: Vec<&Slot> = Vec::new();
            let slotted = match dev.placements.get(p).copied().flatten() {
                Some(place) if !own.is_empty() => {
                    let gone: Vec<Region2> = own.iter().map(|g| place.region(g)).collect();
                    let back = place.inverse();
                    from_panels.extend(gone.iter().cloned());
                    // A slot goes from the outline with what lies under its own bend, unless the cut
                    // took part of the bend there: what is left of the bend still leans out over
                    // the slot, and the outline keeps what lies under it (see [`Slot::outline`]).
                    // The cuts across joints are read by now, so what the cut took of the bend is
                    // known before anything is built.
                    let so_far = taken_in_flat(out.sheet.cuts.get(known..).unwrap_or_default(), &from_panels, &dev);
                    let mut met = Vec::new();
                    for slot in slots.gone_with(&gone, Some(p), tol)? {
                        if slots.bend_over_in_part(slot, &so_far, tol)? {
                            taken.leans = true;
                            met.push(back.region(&slot.region));
                        } else {
                            met.extend(slot.outline.iter().map(|g| back.region(g)));
                            met_here.push(slot);
                        }
                    }
                    match met.is_empty() {
                        true => own.clone(),
                        false => union(own.iter().cloned().chain(met).collect(), tol).map_err(|e| e.to_string())?,
                    }
                }
                _ => own.clone(),
            };
            let holders = holders(sk, p);
            let on_joint = |a, b| sk.joint_along(p, a, b, false).is_some();
            let cut = |own: &[Region2]| match own {
                [] => Ok(Left::Kept(region.clone(), origins.clone(), Vec::new())),
                own => left(&region, origins.clone(), own, &holders, &on_joint, tol),
            };
            let alone = own.len();
            let plain = area(&own);
            let (own, left) = joined_best(own, slotted, cut, |pieces| each_has_metal(pieces, p, &dev, tol))?;
            // The slots went with it unless the reading without them was the better one: that has
            // the regions that went through alone, which the slots add to or join.
            if own.len() != alone || area(&own) > plain {
                with_slots.extend(met_here);
            }
            let (left, ended) = match dev.placements.get(p).copied().flatten() {
                Some(place) => {
                    let gone: Vec<Region2> = own.iter().map(|g| place.region(g)).collect();
                    with_corners(left, &own, &slots.corners_with(&gone, Some(p), tol)?, &place, cut, tol)?
                }
                None => (left, Vec::new()),
            };
            out.kept_ends.retain(|end| !ended.contains(end));
            match left {
                Left::Kept(kept, origins, parted) => {
                    out.set_panel_region(p, kept, origins).map_err(|e| e.to_string())?;
                    let parted = match parted.is_empty() {
                        true => parted,
                        false => without_cuts(parted, &cuts_with_slots(&out.sheet.cuts, known, &slots, &from_panels, &dev, tol)?, &dev, p, tol)?,
                    };
                    out.loose.extend(parted.into_iter().map(|region| Loose { panel: p, region }));
                }
                Left::Apart => {
                    // The panel stays whole: what went through is a cut of the sheet's, in the
                    // panel's chart.
                    out.sheet.cuts.extend(own.into_iter().map(|region| Cut { panel: p, region }));
                }
            }
        }
        // The panel's recesses are its floors as they are now. Floors read again as they were (a
        // cut that changed nothing here), to the rounding of the body's numbers, keep their
        // records: each recess's depth stays as it was recorded, not as its floor's plane measures
        // now. A floor any farther off is another floor, and the panel's records are read anew.
        let fresh: Vec<Recess> = near_floors
            .into_iter()
            .map(|(depth, region)| Recess { panel: p, region, far: false, depth })
            .chain(far_floors.into_iter().map(|(depth, region)| Recess { panel: p, region, far: true, depth }))
            .collect();
        if !same_recesses(&fresh, recesses.iter().filter(|r| r.panel == p).collect(), rounding(now)) {
            recesses.retain(|r| r.panel != p);
            recesses.extend(fresh);
        }
        let mut fresh_cs: Vec<Countersink> = Vec::new();
        for (mut c, _) in after.countersinks {
            if !elsewhere(&Region2 { outer: Loop2::circle(c.center, c.outer_radius).ccw(), holes: Vec::new() })? {
                c.panel = p;
                fresh_cs.push(c);
            }
        }
        if !same_countersinks(&fresh_cs, countersinks.iter().filter(|c| c.panel == p).collect(), tol * 10.0) {
            countersinks.retain(|c| c.panel != p);
            countersinks.extend(fresh_cs);
        }
    }
    out.recesses = recesses;
    out.countersinks = countersinks;
    // The loose pieces the sheet had lie outside their panels' outlines, where no panel's reading
    // looks: what the body still has of each is read on its own. Those this cut parted come after.
    if strict && !sk.loose.is_empty() {
        let fresh = out.loose.split_off(sk.loose.len().min(out.loose.len()));
        out.loose = loose_left(sk, &frames, at, (was, &qa), (now, &qb), tol)?;
        out.loose.extend(fresh);
    }
    // Folded, a stretch of a bend beside which the cut took both panels' material, with no wall
    // of its own (the cut went through it whole), would come back with the sheet. A stretch that
    // a wall of the cut reaches was read with its walls (above). Whether a panel still holds one
    // that no wall reaches is read by region (see [`held`]), and whether the body still has it at
    // one point of it; where it has not, the stretch is a cut of the sheet's. A cut that ends
    // where the bend does takes the stretch and nothing of the panel beside it, which by region
    // holds it still (#39520): there it went if the body had the bend's faces before the cut and
    // has none of them after. So is what is left of a bend that lies flat with one panel, gone with
    // that panel's material beside it: read in the panel alone, a sliver of it stays, joined to
    // nothing (#40451).
    if let Some((fold, pieces)) = &whole {
        for (k, (piece, region)) in pieces.iter().enumerate() {
            if region.outer.segs.is_empty() || touched.contains(&k) {
                continue;
            }
            // One point answers for the whole stretch, exactly: no wall of the cut reaches it, so
            // no face of the body runs through its material, which the cut took all of or none of.
            // The point is inside it by construction, not by a chosen offset: halfway through the
            // thickness, at the region's inner point (its centroid, or the middle of a span across
            // it), so no face of the body lies at it.
            let inner = region.interior_point();
            let (middle, held_skins) = match *piece {
                Piece::Zone(z) => {
                    let Some(zone) = dev.zones.get(z) else { continue };
                    let holds = held(&dev, zone, region, pieces, &gone_from, 0, tol)? || held(&dev, zone, region, pieces, &gone_from, 1, tol)?;
                    let Some(bent) = fold.bends.get(zone.joint).copied().flatten() else { continue };
                    (bent.point(inner, t / 2.0), holds.then(|| [bent.point(inner, 0.0), bent.point(inner, t)]))
                }
                Piece::Tab(_, p) if gone_from.iter().any(|(q, _)| *q == p) => {
                    let (Some(at), Some(frame)) = (dev.placements.get(p).copied().flatten(), fold.places.get(p).copied().flatten()) else { continue };
                    (frame.point(at.inverse().point(inner).extend(t / 2.0)), None)
                }
                Piece::Tab(..) | Piece::Panel(_) => continue,
            };
            if let Some(skins) = held_skins {
                // Read already with a cut across it, or not there to take. Asked of the bend's own
                // faces over the inner point, one of which a bend that stands has there, and not of
                // a point between them: the end of a bend at a torn relief lies on the side of the
                // plate beside it, and a ray along the bend meets both at once, so which side of
                // the material the point is on came out by chance (#43023).
                let stands = |q: &Query| skins.iter().any(|p| !q.faces_at(*p, tol * 10.0).is_empty());
                if across.iter().any(|r| region_holds(r, inner)) || stands(&qb) || !stands(&qa) {
                    continue;
                }
            } else if now.classify_point(middle).map_err(|e| e.to_string())? != solidcraft_kernel::PointClass::Outside {
                continue;
            }
            let anchor = holder(pieces, region).ok_or("leaves no panel of the sheet any material: not supported yet")?;
            let back = dev.placements.get(anchor).copied().flatten().ok_or("a panel of the sheet has no place in the flat")?.inverse();
            out.sheet.cuts.push(Cut { panel: anchor, region: back.region(region) });
            taken.bend_gone = true;
        }
    }
    if strict {
        let all = taken_in_flat(out.sheet.cuts.get(known..).unwrap_or_default(), &from_panels, &dev);
        taken.leans |= !bends_over_slots_whole(&slots, &with_slots, &all, tol)? || at_leaning_end(sk, &dev, &all, tol);
    }
    out.sheet.cuts = cuts_with_slots(&out.sheet.cuts, known, &slots, &from_panels, &dev, tol)?;
    if strict {
        keep_overhangs(sk, &mut out, tol).map_err(|e| e.to_string())?;
    }
    Ok((out, taken))
}

/// A bend's relief in the flat.
struct Slot {
    panel: usize,
    /// What the slot takes of the sheet's metal: of the panel's outline, clear of the bends.
    region: Region2,
    /// What it takes of the panel's outline alone, with what lies under its own bend where that
    /// leans out over the slot: left there, it would hang on by the corner where the bend starts.
    /// A cut that takes part of the bend there leaves it to the outline (see
    /// [`Slots::bend_over_in_part`]).
    outline: Vec<Region2>,
    /// What of the panel runs on past the slot in the bend's band: with nothing there, the slot is
    /// not cut.
    past: Vec<Region2>,
    /// The way the bend's joint runs.
    along: Vec2,
}

/// A corner of a panel past a bend's end, where the panel runs on by too little for a relief's slot
/// and the bend's band takes it whole ([`Development::corners`]), in the flat.
struct TakenCorner {
    panel: usize,
    /// The bend's end it lies past: the joint, and whether that is the end at its anchors' length.
    end: (usize, bool),
    /// What the band takes there of the panel's outline.
    region: Region2,
    /// What of the panel lies beside it, across the bend's tangent line, and holds it.
    holds: Vec<Region2>,
    /// The way the bend's joint runs.
    along: Vec2,
    /// The flat, turned so that the bend's tangent line between the two runs along x, from the
    /// bend's end at the origin out.
    turned: Rigid2,
    /// Whether `holds` lies above that line there.
    above: bool,
}

/// What of a [`TakenCorner`] goes with a cut (see [`Slots::corners_with`]).
struct GoneCorner {
    region: Region2,
    /// The bend's end, where all of the corner goes: the panel ends with the bend there now.
    end: Option<(usize, bool)>,
}

/// The slots of the bends' reliefs in the flat, and the corners the bends take (see [`slots`]).
#[derive(Default)]
struct Slots {
    slots: Vec<Slot>,
    corners: Vec<TakenCorner>,
    /// The sides of the slots and of the panels: an edge along one of them is not a cut's own.
    sides: Vec<Seg2>,
}

/// What a relief's slot `trim` takes of its panel's outline `own`, in the flat `dev`. It is cut into
/// the panel alone: where it runs on into another bend, that has its material.
fn slot_of(dev: &Development, trim: &Trim, own: &[Region2], tol: f64) -> std::result::Result<Vec<Region2>, String> {
    slot_clear_of(dev, trim, own, |_| true, tol)
}

/// What a relief's slot `trim` covers of its panel's outline `own`, in the flat `dev`, without what
/// lies in the bands of the panel's bends that `clear` picks by their joints.
fn slot_clear_of(
    dev: &Development,
    trim: &Trim,
    own: &[Region2],
    clear: impl Fn(usize) -> bool,
    tol: f64,
) -> std::result::Result<Vec<Region2>, String> {
    let slot = planar_regions_boolean(own, std::slice::from_ref(&trim.region), BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
    let bends: Vec<Region2> = dev.zones.iter().filter(|z| z.panels.contains(&trim.panel) && clear(z.joint)).map(|z| z.region.clone()).collect();
    if bends.is_empty() {
        return Ok(slot);
    }
    planar_regions_boolean(&slot, &bends, BoolOp::Cut, tol).map_err(|e| e.to_string())
}

/// What the slots of the bends' reliefs take from the panels' outlines, in the flat `dev`, and the
/// corners beside the bends' ends that get none. The outlines run on across them, and they are cut
/// when the sheet is built.
fn slots(sk: &SurfaceSheet, dev: &Development, tol: f64) -> std::result::Result<Slots, String> {
    let mut out = Slots::default();
    for trim in &dev.trims {
        let Some(beyond) = &trim.slot else { continue };
        let (Some(panel), Some(place)) = (sk.sheet.panels.get(trim.panel), dev.placements.get(trim.panel).copied().flatten()) else { continue };
        let own = [place.region(&panel.region)];
        let slot = slot_of(dev, trim, &own, tol)?;
        let past = planar_regions_boolean(&own, std::slice::from_ref(beyond), BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
        // Its own bend, where that leans out over the slot, has its material there too, but the panel
        // has none under it.
        let outline = slot_clear_of(dev, trim, &own, |joint| joint != trim.joint, tol)?;
        let along = trim.line[1] - trim.line[0];
        out.slots.extend(slot.into_iter().map(|region| Slot { panel: trim.panel, region, outline: outline.clone(), past: past.clone(), along }));
    }
    for trim in &dev.corners {
        out.corners.extend(or_as_before(taken_corner(sk, dev, trim, tol))?.unwrap_or_default());
    }
    if !(out.slots.is_empty() && out.corners.is_empty()) {
        let panels = sk.sheet.panels.iter().zip(&dev.placements).filter_map(|(panel, place)| Some(place.as_ref()?.region(&panel.region)));
        let sides = panels.chain(out.slots.iter().map(|slot| slot.region.clone()));
        out.sides = sides.flat_map(|r| r.loops().flat_map(|l| l.segs.clone()).collect::<Vec<_>>()).collect();
    }
    Ok(out)
}

/// The corner `trim` of [`Development::corners`], less what the sheet's cuts took there already: none
/// where nothing is left of it.
fn taken_corner(sk: &SurfaceSheet, dev: &Development, trim: &Trim, tol: f64) -> std::result::Result<Vec<TakenCorner>, String> {
    let (Some(beside), Some(panel), Some(joint)) = (&trim.slot, sk.sheet.panels.get(trim.panel), sk.sheet.joints.get(trim.joint)) else {
        return Ok(Vec::new());
    };
    let along = trim.line[1] - trim.line[0];
    let (Some(place), Some(turned)) = (dev.placements.get(trim.panel).copied().flatten(), Rigid2::onto(trim.line[0], along, Vec2::ZERO, Vec2::X))
    else {
        return Ok(Vec::new());
    };
    let own = [place.region(&panel.region)];
    let of = |tool: &Region2| planar_regions_boolean(&own, std::slice::from_ref(tool), BoolOp::Intersect, tol).map_err(|e| e.to_string());
    // Where the band reaches into another bend, that has its material.
    let bends = dev.zones.iter().filter(|z| z.panels.contains(&trim.panel)).map(|z| z.region.clone());
    let region = past_cut(&of(&trim.region)?, &bends.chain(dev.cuts.iter().cloned()).collect::<Vec<_>>(), tol)?;
    let holds = past_cut(&of(beside)?, &dev.cuts, tol)?;
    let anchor = if joint.a.panel == trim.panel { &joint.a } else { &joint.b };
    let end = (trim.joint, turned.vector(place.vector(anchor.dir)).x > 0.0);
    let above = turned.point(beside.interior_point()).y > 0.0;
    Ok(region.into_iter().map(|region| TakenCorner { panel: trim.panel, end, region, holds: holds.clone(), along, turned, above }).collect())
}

/// `r`, or none where it could not be worked out: the cut then goes on as it did without it. A cancel
/// still fails (see [`shadow_step`]).
fn or_as_before<T>(r: std::result::Result<T, String>) -> std::result::Result<Option<T>, String> {
    match shadow_step(r) {
        Ok(value) => Ok(Some(value)),
        Err(ShadowStep::Keep) => Ok(None),
        Err(ShadowStep::Cancel(why)) => Err(why),
    }
}

impl TakenCorner {
    /// What of the corner goes with a cut that took `gone`, in the flat: what lies past the last of
    /// the panel beside it. A corner has no material, so its far part would stay in the outline past
    /// the cut. Where the cut runs through the bend too, it would be a piece of its own there, and a
    /// flange added later would run on to it; where the cut stays within the set-back, a flange on
    /// the new end would start beside it (#42857). A cut that takes nothing of the panel at the far
    /// end of the corner leaves it as it was.
    fn gone_with(&self, gone: &[Region2], tol: f64) -> std::result::Result<Vec<GoneCorner>, String> {
        let (before, reach) = (self.reach(&self.holds, tol), self.reach(&past_cut(&self.holds, gone, tol)?, tol));
        if before - reach <= tol * 10.0 {
            return Ok(Vec::new());
        }
        if reach <= tol * 10.0 {
            return Ok(vec![GoneCorner { region: self.region.clone(), end: Some(self.end) }]);
        }
        let around = loop_box(&self.turned.region(&self.region).outer).inflated(before);
        let (lo, hi) = (Vec2::new(reach, around.min.y), around.max);
        let outer = Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]).ccw();
        let past = self.turned.inverse().region(&Region2 { outer, holes: Vec::new() });
        let part = planar_regions_boolean(std::slice::from_ref(&self.region), &[past], BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
        Ok(part.into_iter().map(|region| GoneCorner { region, end: None }).collect())
    }

    /// How far out from the bend's end `pieces` of the panel lie along the tangent line, read just
    /// inside them.
    fn reach(&self, pieces: &[Region2], tol: f64) -> f64 {
        let inside = if self.above { tol } else { -tol } * 10.0;
        let line = (Vec2::new(0.0, inside), Vec2::X);
        pieces.iter().flat_map(|r| crate::sheet_surface_convert::crossings_across(&self.turned.region(r), line)).fold(0.0, f64::max)
    }
}

impl Slots {
    /// The slots (of panel `of` alone, if given) that go with what a cut took, `gone`, in the flat:
    /// those the panel no longer runs on past. A slot has no material, so the cut takes none there
    /// and its regions stop at the slot's sides. With nothing left past it the slot is no longer
    /// cut, and its far part would come back as a strip past the cut's edge.
    ///
    /// One the panel still runs on past stays as it is, however the cut runs into it: the bend cuts
    /// it, and in the outline too it would be there twice once a later flange moves that outline.
    ///
    /// A cut that reaches the slot and runs at a slant to the bend is left without it. A flange on such an end takes
    /// its set-back from the bend beside it, not from the sheet's corner (#42768), so with nothing
    /// past the cut in its way it would be built too short.
    fn gone_with(&self, gone: &[Region2], of: Option<usize>, tol: f64) -> std::result::Result<Vec<&Slot>, String> {
        let own: Vec<Vec<(Vec2, Vec2)>> = gone.iter().map(|g| self.cut_edges(std::slice::from_ref(g), tol)).collect();
        let slants = |slot: &Slot| {
            let around: Vec<Seg2> = slot.past.iter().chain([&slot.region]).flat_map(|r| r.outer.segs.clone()).collect();
            // What the cut took elsewhere has no say, whichever way its edges run. Where it can't be
            // told, it has.
            gone.iter().zip(&own).any(|(g, own)| slanted(own, slot.along) && reaches(g, &around, tol * 10.0).unwrap_or(true))
        };
        let mut out = Vec::new();
        for slot in self.slots.iter().filter(|slot| of.is_none_or(|p| p == slot.panel) && !slot.past.is_empty()) {
            if slants(slot) {
                continue;
            }
            if past_cut(&slot.past, gone, tol)?.is_empty() {
                out.push(slot);
            }
        }
        Ok(out)
    }

    /// What of the corners that bends take (of panel `of` alone, if given) goes with what a cut took,
    /// `gone`, in the flat (see [`TakenCorner::gone_with`]).
    ///
    /// A cut that runs at a slant to the bend is left without it, as in [`Slots::gone_with`].
    fn corners_with(&self, gone: &[Region2], of: Option<usize>, tol: f64) -> std::result::Result<Vec<GoneCorner>, String> {
        let own = self.cut_edges(gone, tol);
        let mut out = Vec::new();
        for corner in self.corners.iter().filter(|corner| of.is_none_or(|p| p == corner.panel)) {
            if !slanted(&own, corner.along) {
                out.extend(or_as_before(corner.gone_with(gone, tol))?.unwrap_or_default());
            }
        }
        Ok(out)
    }

    /// The straight edges of `gone` that a cut made: those along no side of a slot, a corner or a panel.
    fn cut_edges(&self, gone: &[Region2], tol: f64) -> Vec<(Vec2, Vec2)> {
        let old = |a: Vec2, b: Vec2| {
            let on = |side: &Seg2, p: Vec2| solidcraft_kernel::affine::segment_distance(side, p).is_some_and(|d| d <= tol * 10.0);
            self.sides.iter().any(|side| on(side, a) && on(side, b))
        };
        (gone.iter().flat_map(|g| g.loops().flat_map(|l| l.segs.clone()).collect::<Vec<_>>()))
            .filter_map(|s| if let Seg2::Line { a, b } = s { Some((a, b)) } else { None })
            .filter(|(a, b)| a.dist(*b) > tol * 100.0 && !old(*a, *b))
            .collect()
    }
}

/// Whether one of a cut's `edges` runs at a slant to a bend that runs `along`.
fn slanted(edges: &[(Vec2, Vec2)], along: Vec2) -> bool {
    let flat = |v: Vec2| [v.x, v.y, 0.0];
    edges.iter().any(|(a, b)| !cad_geom::vector::square_or_parallel_to_any(flat(*b - *a), &[flat(along)], 1e-6))
}

/// What a cut that took `gone` leaves of `regions`: nothing where only a sliver is left, as wide as
/// the rounding of the cut's edge.
fn past_cut(regions: &[Region2], gone: &[Region2], tol: f64) -> std::result::Result<Vec<Region2>, String> {
    let mut left = regions.to_vec();
    // One at a time: the planar booleans don't take several tools that share an edge.
    for g in gone {
        if !left.is_empty() {
            left = planar_regions_boolean(&left, std::slice::from_ref(g), BoolOp::Cut, tol).map_err(|e| e.to_string())?;
        }
    }
    if area(&left) <= perimeter(&left) * tol * 10.0 {
        left.clear();
    }
    Ok(left)
}

/// What a cut took, in the flat `dev`: the sheet's `cuts` it made, in their panels' charts, and
/// what it took of the panels themselves (`from_panels`, in the flat already).
fn taken_in_flat(cuts: &[Cut], from_panels: &[Region2], dev: &Development) -> Vec<Region2> {
    let placed = cuts.iter().filter_map(|cut| Some(dev.placements.get(cut.panel).copied().flatten()?.region(&cut.region)));
    from_panels.iter().cloned().chain(placed).collect()
}

impl Slots {
    /// Whether a cut that took `taken` (in the flat) took part, not all, of the bend of `slot` (one
    /// of these) where it leans out over the slot: of what lies under the bend in the slot's
    /// outline (see [`Slot::outline`]).
    ///
    /// The panel has no material under the bend. Where the cut took none of the bend there, or all
    /// of it, the slot's outline goes from the panel's whole, and the bend stays or goes. Where it
    /// took some of it, the rest of the bend still stands over the slot: the outline keeps what
    /// lies under the bend, as it did before the slots' outlines went whole, and the sheet's cuts
    /// across the bend take what the cut took of it. With the outline gone whole there, a cut up to
    /// the flange's end but lower than the bend stands left the sheet 0.35 mm³ lighter than the cut
    /// body, of 383181 mm³; kept, as the 0.78.0 release reads it, the sheet weighed what the cut
    /// body does (#43134). Either way such a cut is weighed (see [`weighed`]): the sheet holds some
    /// of them and not others, and how high the cut goes doesn't tell which.
    fn bend_over_in_part(&self, slot: &Slot, taken: &[Region2], tol: f64) -> std::result::Result<bool, String> {
        let without = |of: Vec<Region2>, tool: &Region2| match of.is_empty() {
            true => Ok(of),
            false => planar_regions_boolean(&of, std::slice::from_ref(tool), BoolOp::Cut, tol).map_err(|e| e.to_string()),
        };
        // What of the slot's outline lies under its own bend. One tool at a time: the planar
        // booleans don't take several that share an edge.
        let mut under = slot.outline.clone();
        for other in self.slots.iter().filter(|other| other.panel == slot.panel) {
            under = without(under, &other.region)?;
        }
        // A sliver as wide as the rounding of an edge is nothing.
        let (whole, some) = (area(&under), perimeter(&under) * tol * 10.0);
        if whole <= some {
            return Ok(false);
        }
        let mut rest = under;
        for tool in taken {
            rest = without(rest, tool)?;
        }
        let left = area(&rest);
        Ok(whole - left > some && left > perimeter(&rest) * tol * 10.0)
    }
}

/// Whether a cut that took `taken` (in the flat) took all or nothing of each bend where it leans out
/// over its relief's slot, for the slots `with` (of `slots`) that went from their panels' outlines
/// whole, with what lies under their bends (see [`Slots::bend_over_in_part`]). That is asked of each
/// slot before it goes, with what the cut is known to have taken by then; this asks again once all
/// of the cut is read, a bend's stretch that went whole among it.
fn bends_over_slots_whole(slots: &Slots, with: &[&Slot], taken: &[Region2], tol: f64) -> std::result::Result<bool, String> {
    for slot in with {
        if slots.bend_over_in_part(slot, taken, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a cut reached an end of a bend of `sk` where a flange's side leans across the bend (see
/// [`SurfaceSheet::leaning`]): what it took (`taken`, in the flat `dev`) comes up to the zone's end
/// there, or holds it.
///
/// Such a cut takes part of the bend's leaning end wherever it takes any of the bend, with or
/// without a relief's slot beside it. Once an earlier cut has taken the panel past the slot, the
/// flat has no slot there and the sheet no record that it had one, so [`bends_over_slots_whole`] is
/// not asked: a second cut up to the flange's end, lower than the bend stands, then came out lighter
/// than the cut body without a message, as the first would have alone (#43134). An end drawn with
/// nothing of the panel past it is the same to the sheet. So such a cut is weighed as closely as
/// one beside a slot (see [`weighed`]). Where it can't be told, it has reached one.
fn at_leaning_end(sk: &SurfaceSheet, dev: &Development, taken: &[Region2], tol: f64) -> bool {
    let ends: Vec<Seg2> = sk
        .leaning
        .iter()
        .flat_map(|&(joint, at_end)| {
            dev.zones.iter().filter(move |zone| zone.joint == joint).map(move |zone| {
                let ([n0, n1], [f0, f1]) = (zone.near, zone.far);
                if at_end { Seg2::Line { a: n1, b: f1 } } else { Seg2::Line { a: n0, b: f0 } }
            })
        })
        .collect();
    if ends.is_empty() {
        return false;
    }
    taken.iter().any(|g| reaches(g, &ends, tol * 10.0).unwrap_or(true))
}

/// The sheet's `cuts`, those past the first `known` with the slots and the corners that go with them
/// (see [`Slots::gone_with`] and [`Slots::corners_with`]), each slot with every cut that runs into it:
/// a slot can lie between two of them, and the flat's booleans take no two cuts that only share an
/// edge. `from_panels`: what the same cut took of the panels themselves, in the flat. A cut that takes
/// a whole flange off takes its bend as a cut of the sheet's, and what the panel runs on past the
/// bend's ends from the panel.
fn cuts_with_slots(
    cuts: &[Cut],
    known: usize,
    slots: &Slots,
    from_panels: &[Region2],
    dev: &Development,
    tol: f64,
) -> std::result::Result<Vec<Cut>, String> {
    let place = |cut: &Cut| dev.placements.get(cut.panel).copied().flatten();
    let read = cuts.get(known..).unwrap_or_default();
    if (slots.slots.is_empty() && slots.corners.is_empty()) || read.is_empty() {
        return Ok(cuts.to_vec());
    }
    let gone: Vec<Region2> = from_panels.iter().cloned().chain(read.iter().filter_map(|cut| Some(place(cut)?.region(&cut.region)))).collect();
    let mut out = cuts.to_vec();
    let with: Vec<&Region2> = slots.gone_with(&gone, None, tol)?.into_iter().map(|slot| &slot.region).collect();
    join_cuts(&mut out, known, &with, dev, tol)?;
    // The corners beside bends that go with them, or none where they can't be joined.
    let corners = slots.corners_with(&gone, None, tol)?;
    let corners: Vec<&Region2> = corners.iter().map(|corner| &corner.region).collect();
    let mut with_corners = out.clone();
    Ok(match or_as_before(join_cuts(&mut with_corners, known, &corners, dev, tol))? {
        Some(()) => with_corners,
        None => out,
    })
}

/// Joins each of the regions `with` of the flat to every one of the sheet's `cuts` past the first
/// `known` that it meets.
fn join_cuts(cuts: &mut Vec<Cut>, known: usize, with: &[&Region2], dev: &Development, tol: f64) -> std::result::Result<(), String> {
    if with.is_empty() {
        return Ok(());
    }
    // Two regions that share a stretch of edge, or overlap, lose length of outline when joined.
    let meet = |g: &Region2, s: &Region2| -> std::result::Result<bool, String> {
        let apart = perimeter(std::slice::from_ref(g)) + perimeter(std::slice::from_ref(s));
        let joined = union(vec![g.clone(), s.clone()], tol).map_err(|e| e.to_string())?;
        Ok(apart - perimeter(&joined) > tol * 100.0)
    };
    let read = cuts.split_off(known.min(cuts.len()));
    for cut in read {
        let Some(place) = dev.placements.get(cut.panel).copied().flatten() else {
            cuts.push(cut);
            continue;
        };
        let back = place.inverse();
        let mut met = vec![cut.region.clone()];
        for slot in with {
            let here = back.region(slot);
            if meet(&cut.region, &here)? {
                met.push(here);
            }
        }
        if met.len() == 1 {
            cuts.push(cut);
        } else {
            cuts.extend(union(met, tol).map_err(|e| e.to_string())?.into_iter().map(|region| Cut { panel: cut.panel, region }));
        }
    }
    Ok(())
}

/// Marks where the cut that made `out` of `sk` left material past a bend's
/// end with nothing of the panel beyond the bend's band: the panel keeps it, where the layout
/// would trim it as a corner the bend itself parts from the panel (#37295). An end whose overhang
/// was already trimmed before the cut stays trimmed.
///
/// So are the slivers beside an obround relief's half round, where the cut took what the panel ran
/// on past the relief and the outline lost the relief with it: they are narrower than the relief,
/// which the layout would trim. They are what the layout before the cut left standing there, outside
/// its bands and the relief's slot (see [`stood`]). Where the outline still has the relief's material, keeping what runs
/// on there would fill the relief, so it is trimmed.
///
/// A cut that ends on the bend's line takes the relief from the outline and leaves the panel's edge
/// along that line, past the relief: the layout reads the panel as running on there and the slivers
/// stand, with no mark. A later cut that takes the edge leaves them with nothing beyond, and they are
/// kept then (#46825).
pub(crate) fn keep_overhangs(
    sk: &SurfaceSheet,
    out: &mut SurfaceSheet,
    tol: f64,
) -> std::result::Result<(), solidcraft_feature_sheet_metal::DevelopError> {
    let bends = out.sheet.joints.iter().any(|j| matches!(j.kind, JointKind::Bend(_)));
    if !bends || out.sheet.panels.iter().map(|p| &p.region.outer).eq(sk.sheet.panels.iter().map(|p| &p.region.outer)) {
        return Ok(());
    }
    let mut left = out.develop()?;
    if left.overhangs.is_empty() && left.narrow.is_empty() {
        return Ok(());
    }
    let before = sk.develop()?;
    let (overhangs, narrow) = (std::mem::take(&mut left.overhangs), std::mem::take(&mut left.narrow));
    let mut marks: Vec<((usize, usize, usize), bool)> =
        overhangs.into_iter().filter(|end| !before.overhangs.contains(end)).map(|end| (end, true)).collect();
    // An end with no slot before the cut stays as it was: trimmed, its slivers kept already, or
    // standing without a mark. Only what stood beside the relief is kept: of the relief itself the
    // outline may still have what lies under a bend that leans out over it, which is the bend's, so a
    // cut through the relief leaves the plate nothing there (#43134).
    marks.extend(narrow.into_iter().filter_map(|end| match lost_slot(sk, &before, out, end, tol) {
        Some(lost) => Some((end, lost && stood(&before, &left, out, end, tol))),
        None => stood(&before, &left, out, end, tol).then_some((end, true)),
    }));
    for ((joint, side, end), keep) in marks {
        let Some(JointKind::Bend(bend)) = out.sheet.joints.get_mut(joint).map(|j| &mut j.kind) else { continue };
        if let Some(keeps) = bend.keeps_overhang.get_mut(side).and_then(|ends| ends.get_mut(end)) {
            *keeps = keep;
        }
    }
    Ok(())
}

/// Whether the outline of `out`'s panel on `side` of `joint` has nothing left of the relief's slot
/// that `sk`, laid out as `dev`, has at that `end` of the bend. None where `sk` has no slot there.
fn lost_slot(sk: &SurfaceSheet, dev: &Development, out: &SurfaceSheet, (joint, side, end): (usize, usize, usize), tol: f64) -> Option<bool> {
    let j = sk.sheet.joints.get(joint)?;
    let JointKind::Bend(bend) = &j.kind else { return None };
    let p = if side == 0 { j.a.panel } else { j.b.panel };
    let (from, place) = (dev.placements.get(j.a.panel).copied().flatten()?, dev.placements.get(p).copied().flatten()?);
    let (start, stop) = (from.point(j.a.origin + j.a.dir * bend.ends.near.0), from.point(j.a.origin + j.a.dir * bend.ends.near.1));
    let at_end = |trim: &&Trim| {
        let [a, b] = trim.line;
        let at = (a + b) * 0.5;
        trim.slot.is_some() && trim.joint == joint && trim.panel == p && usize::from(at.dist(start) > at.dist(stop)) == end
    };
    let trims: Vec<&Trim> = dev.trims.iter().filter(at_end).collect();
    if trims.is_empty() {
        return None;
    }
    let was = [place.region(&sk.sheet.panels.get(p)?.region)];
    let now = [place.region(&out.sheet.panels.get(p)?.region)];
    // A slot the booleans can't read is taken as still there, so what runs on is trimmed.
    let gone = |trim: &&Trim| {
        slot_of(dev, trim, &was, tol).is_ok_and(|slot| {
            // A sliver as wide as the rounding of the cut's edge is nothing left.
            planar_regions_boolean(&now, &slot, BoolOp::Intersect, tol).is_ok_and(|rest| area(&rest) <= perimeter(&rest) * tol * 10.0)
        })
    };
    Some(trims.iter().all(gone))
}

/// Whether `left`, the layout of `out`, trims material past that `end` of the bend `joint`, from the
/// panel on its `side`, that `before`, the layout before the cut, left standing: none of its bands
/// or slots took it. All in the flat of `left`, by the planar booleans.
fn stood(before: &Development, left: &Development, out: &SurfaceSheet, (joint, side, end): (usize, usize, usize), tol: f64) -> bool {
    let Some(j) = out.sheet.joints.get(joint) else { return false };
    let JointKind::Bend(bend) = &j.kind else { return false };
    let p = if side == 0 { j.a.panel } else { j.b.panel };
    let place = |dev: &Development, panel: usize| dev.placements.get(panel).copied().flatten();
    let (Some(panel), Some(from)) = (out.sheet.panels.get(p), place(left, j.a.panel)) else { return false };
    let (Some(at), Some(was_at)) = (place(left, p), place(before, p)) else { return false };
    let (start, stop) = (from.point(j.a.origin + j.a.dir * bend.ends.near.0), from.point(j.a.origin + j.a.dir * bend.ends.near.1));
    let now = [at.region(&panel.region)];
    // The panel's chart lies in the flat before the cut as it did then.
    let carried = was_at.inverse().then(&at);
    let taken: Vec<Region2> = before.trims.iter().filter(|trim| trim.panel == p).map(|trim| carried.region(&trim.region)).collect();
    // A band the booleans can't read is taken as trimmed before too, so the end stays as it was.
    left.trims.iter().filter(|trim| trim.slot.is_none() && trim.joint == joint && trim.panel == p).any(|band| {
        planar_regions_boolean(&now, std::slice::from_ref(&band.region), BoolOp::Intersect, tol)
            .map_err(|e| e.to_string())
            .and_then(|trimmed| past_cut(&trimmed, &taken, tol))
            .is_ok_and(|rest| {
                // Each piece by its own width: a sliver the booleans leave along a shared edge is
                // none, beside a piece that is.
                rest.iter().filter(|r| area(std::slice::from_ref(*r)) > perimeter(std::slice::from_ref(*r)) * tol * 10.0).any(|r| {
                    let inner = r.interior_point();
                    usize::from(inner.dist(start) > inner.dist(stop)) == end
                })
            })
    })
}

/// What a feature gave back to a panel (see [`given_back`]): the panel's region grown by it, where
/// its edges come from, and the material itself, in the panel's chart.
struct Given {
    region: Region2,
    origins: crate::sheet_surface::RegionOrigins,
    material: Vec<Region2>,
    /// Where on the panel it lies on another piece of the sheet once both are laid flat.
    over: Option<Vec3>,
}

/// Panel `p` of `sk` (laid out as `dev`) grown by the material `now` has in its slab that `was` had
/// not, when the feature's `walls` bound such: material through the panel with square walls, joined
/// to the panel, in one of its holes, in a corner of its outline, or where a cut of the sheet's
/// across a joint took it (a round or a chamfer in an inside corner). `here` are the walls read in
/// the panel's region as it is. None where no wall lies in what the panel lacks, or where what is
/// there is anything else (a recess, a piece apart from the panel, material on one of the panel's own
/// bends or beside one past its tangent line): that is read, or refused, as before.
#[allow(clippy::too_many_arguments)]
fn given_back(
    sk: &SurfaceSheet,
    dev: &Development,
    p: usize,
    (was, qa): (&Body, &Query),
    (now, qb): (&Body, &Query),
    slab: &Slab,
    frame: &Rigid3,
    walls: &[usize],
    here: &[usize],
    tol: f64,
    sag: f64,
) -> std::result::Result<Option<Given>, String> {
    let (Some(panel), Some(at)) = (sk.sheet.panels.get(p), dev.placements.get(p).copied().flatten()) else { return Ok(None) };
    // An inside corner lies in the box of the panel's outline, and so does what fills it.
    let bounds = loop_box(&panel.region.outer);
    let (lo, hi) = (bounds.min, bounds.max);
    let space = Region2 { outer: Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]).ccw(), holes: Vec::new() };
    let near = tol * 100.0;
    let others: Vec<usize> = walls.iter().copied().filter(|f| !here.contains(f)).collect();
    let beyond = !others.is_empty() && !within(qb, slab, &space, &others, near, sag).map_err(|e| e.to_string())?.is_empty();
    // A wall in the panel's region lies in what the panel lacks only where a cut of the sheet's
    // took it.
    let in_a_cut = || {
        !here.is_empty()
            && sk.sheet.cuts.iter().any(|c| {
                dev.placements.get(c.panel).copied().flatten().is_some_and(|from| {
                    let region = from.region(&c.region);
                    here.iter().any(|f| {
                        wall_middles(qb, *f, frame).iter().any(|m| region_holds(&region, at.point(*m)) && outline_gap(&region, at.point(*m)) > near)
                    })
                })
            })
    };
    if !beyond && !in_a_cut() {
        return Ok(None);
    }
    let t = sk.sheet.thickness;
    let read = |b: &Body, q: &Query| on_panel(b, q, frame, t, std::slice::from_ref(&space), tol, tol, None).map_err(|e| e.to_string());
    let (before, after) = (read(was, qa)?, read(now, qb)?);
    let cut = |a: &[Region2], b: &[Region2]| planar_regions_boolean(a, b, BoolOp::Cut, tol).map_err(|e| e.to_string());
    // Slivers the booleans leave along shared edges are no material. They are told by their width
    // alone, so that a tiny corner still counts.
    let solid = |list: Vec<Region2>| -> Vec<Region2> {
        list.into_iter().filter(|r| area(std::slice::from_ref(r)) > tol * 10.0 * perimeter(std::slice::from_ref(r))).collect()
    };
    let had = |own: &[Region2], floors: &[(f64, Region2)]| own.iter().cloned().chain(floors.iter().map(|x| x.1.clone())).collect::<Vec<_>>();
    let gained = solid(cut(&after.near, &had(&before.near, &before.near_floors))?);
    let far = solid(cut(&after.far, &had(&before.far, &before.far_floors))?);
    if gained.is_empty() {
        return Ok(None);
    }
    // Square walls: each face sees the new material wherever the other does.
    let slack = tol * 10.0 * perimeter(&gained);
    if area(&cut(&gained, &far)?) > slack || area(&cut(&far, &gained)?) > slack {
        return Ok(None);
    }
    // It must fold with the panel alone: it can't lie on the panel's own bends. Folded, what it lies
    // on of the rest of the flat is somewhere else in space: the part builds, and the overlap is
    // only said. Unfolded, that is metal in the same place.
    let flat: Vec<Region2> = gained.iter().map(|r| at.region(r)).collect();
    let pieces = crate::sheet_surface::pieces(dev, &[], &[], &mut FlatWork::new()).map_err(|e| e.to_string())?.geometry;
    let mut over = None;
    for (piece, region) in &pieces {
        if *piece == Piece::Panel(p) || !flat.iter().any(|g| loop_box(&g.outer).inflated(near).meets(&loop_box(&region.outer))) {
            continue;
        }
        let one = std::slice::from_ref(region);
        let own = matches!(*piece, Piece::Zone(z) | Piece::Tab(z, _) if dev.zones.get(z).is_some_and(|zone| zone.panels.contains(&p)));
        let shared = planar_regions_boolean(&flat, one, BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
        if area(&shared) > slack {
            if own || sk.unfolded {
                return Ok(None);
            }
            let largest = shared.iter().max_by(|a, b| a.area().total_cmp(&b.area()));
            over = over.or(largest.map(|r| {
                let x = at.inverse().point(r.interior_point());
                frame.point(Vec3::new(x.x, x.y, 0.0))
            }));
            continue;
        }
        if !own && !sk.unfolded {
            continue;
        }
        let (Piece::Zone(z) | Piece::Tab(z, _)) = *piece else { continue };
        let Some(zone) = dev.zones.get(z) else { continue };
        let joined = planar_regions_boolean(&flat, one, BoolOp::Union, tol).map_err(|e| e.to_string())?;
        let shared = (perimeter(&flat) + perimeter(one) - perimeter(&joined)) / 2.0;
        if shared <= tol * 10.0 {
            continue;
        }
        // Beside the bend, it may run along the panel's tangent line, never along the bend's end.
        let line = if zone.panels.first() == Some(&p) {
            Some((zone.near, zone.far))
        } else {
            (zone.panels.get(1) == Some(&p)).then_some((zone.far, zone.near))
        };
        let Some(([a, b], [c, _])) = line else { return Ok(None) };
        // How far a point lies past the tangent line, on the bend's side.
        let length = a.dist(b);
        if length <= tol {
            return Ok(None);
        }
        let along = (b - a) / length;
        let bend_side = off_line(a, along, c).signum();
        let past = |x: Vec2| off_line(a, along, x) * bend_side;
        if flat.iter().flat_map(|g| &g.outer.segs).flat_map(|s| extremes(s, &[along.perp()])).any(|x| past(x) > near) {
            return Ok(None);
        }
    }
    // Not [`union`]: what was given back in a hole lies in the hole's box, which that reads as apart.
    let grown = crate::sheet_surface::compose_regions(
        solidcraft_kernel::planar_regions_boolean_with_history(std::slice::from_ref(&panel.region), &gained, BoolOp::Union, tol)
            .map_err(|e| e.to_string())?,
        &[sk.panel_origins(p)],
        &[],
        &mut crate::sheet::FlatWork::new(),
    );
    Ok(match <[(Region2, crate::sheet_surface::RegionOrigins); 1]>::try_from(grown.geometry.into_iter().zip(grown.origins).collect::<Vec<_>>()) {
        Ok([(region, origins)]) => Some(Given { region, origins, material: gained, over }),
        Err(_) => None,
    })
}

/// The middles of the edges of `q`'s face `f`, in the chart of `frame`.
fn wall_middles(q: &Query, f: usize, frame: &Rigid3) -> Vec<Vec2> {
    let from = frame.inverse();
    q.face_loops(f)
        .into_iter()
        .flatten()
        .filter_map(|l| match l {
            TopoLoop::Edges(edges) => Some(edges),
            TopoLoop::Vertex(_) => None,
        })
        .flatten()
        .filter_map(|(edge, _)| {
            let e = edge as usize;
            let [t0, t1] = q.edge_interval(e)?;
            let (p, _) = q.edge_at(e, 0.5 * (t0 + t1))?;
            let c = from.point(p);
            Some(Vec2::new(c.x, c.y))
        })
        .collect()
}

/// Takes `material` (in panel `p`'s chart), given back to the panel, out of the sheet's `cuts` that
/// took it before; a cut left with nothing goes.
fn fill_cuts(cuts: &mut Vec<Cut>, dev: &Development, p: usize, material: &[Region2], tol: f64) -> std::result::Result<(), String> {
    let Some(at) = dev.placements.get(p).copied().flatten() else { return Ok(()) };
    let flat: Vec<Region2> = material.iter().map(|r| at.region(r)).collect();
    let mut kept = Vec::with_capacity(cuts.len());
    for c in cuts.drain(..) {
        let Some(from) = dev.placements.get(c.panel).copied().flatten() else {
            kept.push(c);
            continue;
        };
        let (place, back) = (loop_box(&from.region(&c.region).outer), from.inverse());
        let mine: Vec<Region2> = flat.iter().filter(|g| loop_box(&g.outer).meets(&place)).map(|g| back.region(g)).collect();
        let one = std::slice::from_ref(&c.region);
        if mine.is_empty() || area(&planar_regions_boolean(one, &mine, BoolOp::Intersect, tol).map_err(|e| e.to_string())?) <= tol * 10.0 {
            kept.push(c);
            continue;
        }
        let left = planar_regions_boolean(one, &mine, BoolOp::Cut, tol).map_err(|e| e.to_string())?;
        kept.extend(left.into_iter().map(|region| Cut { panel: c.panel, region }));
    }
    *cuts = kept;
    Ok(())
}

/// [`fill_cuts`], where the first `known` of the `cuts` are those the sheet had before: how many of
/// them there are now that one may have gone, or be in pieces. The others still come after them.
fn fill_known_cuts(
    cuts: &mut Vec<Cut>,
    known: usize,
    dev: &Development,
    p: usize,
    material: &[Region2],
    tol: f64,
) -> std::result::Result<usize, String> {
    let mut read = cuts.split_off(known.min(cuts.len()));
    fill_cuts(cuts, dev, p, material, tol)?;
    let known = cuts.len();
    fill_cuts(&mut read, dev, p, material, tol)?;
    cuts.extend(read);
    Ok(known)
}

/// Whether the panel on side `k` of a bend's `zone` (0 its `a` panel, 1 its `b` one) still holds
/// the zone's piece `zr`, of the flat's `pieces` (both as the development `dev` lays them out),
/// once its own reading took `gone` (each panel's, in its chart) from it. Read by region, exactly:
/// the panel's pieces less what was taken, on its side of its tangent line, are joined to the
/// zone's piece by the planar booleans, as the flat joins its pieces; the panel holds it where
/// they share a stretch of the line, half of what the two outlines lose to the join. A panel
/// nothing was taken from holds it as it did.
#[allow(clippy::too_many_arguments)]
fn held(
    dev: &Development,
    zone: &solidcraft_feature_sheet_metal::Zone,
    zr: &Region2,
    pieces: &[(Piece, Region2)],
    gone: &[(usize, Vec<Region2>)],
    k: usize,
    tol: f64,
) -> std::result::Result<bool, String> {
    let (Some(&p), Some(&[a, b]), Some(&[c, _])) = (zone.panels.get(k), [zone.near, zone.far].get(k), [zone.far, zone.near].get(k)) else {
        return Ok(false);
    };
    let taken = gone.iter().find(|(i, _)| *i == p).map(|(_, g)| g);
    let (Some(taken), Some(at)) = (taken, dev.placements.get(p).copied().flatten()) else { return Ok(true) };
    let own: Vec<Region2> = pieces.iter().filter(|(piece, _)| *piece == Piece::Panel(p)).map(|(_, r)| r.clone()).collect();
    let Some(d) = (b - a).normalized() else { return Ok(false) };
    // The panel's side of its tangent line: away from the zone's other line. What lies past the
    // line, beyond the zone's end, is no hold of the bend's.
    let across = Vec2::new(-d.y, d.x);
    let outward = if (c - a).dot(across) > 0.0 { across * -1.0 } else { across };
    // The zone lies on the line's other side, so the panel can share only a stretch of the line
    // with it: what the panel keeps within a strip along the line, as wide as the zone (a
    // millimetre at least), shares all the line it does. Long enough that the strip runs past
    // all of the panel's pieces and the zone's along the line.
    let bounds = std::iter::once(zr).chain(&own).map(|r| loop_box(&r.outer)).reduce(|x, y| x.union(&y));
    let reach = bounds.map_or(0.0, |x| x.size().len()) + (b - a).len() + (c - a).len() + 1.0;
    let width = (c - a).dot(across).abs().max(1.0);
    let strip = Region2 {
        outer: Loop2::polygon(&[a - d * reach, b + d * reach, b + d * reach + outward * width, a - d * reach + outward * width]).ccw(),
        holes: Vec::new(),
    };
    // A loop whose box (which holds it, see [`loop_box`]) lies clear of the strip's changes
    // nothing of what is kept in the strip: left out of the booleans, the panel's holes and what
    // was taken from it far from the line no longer cost them their time (a pattern of hundreds
    // of cuts in a panel).
    let window = loop_box(&strip.outer).inflated(tol * 100.0);
    let reaches = |l: &Loop2| loop_box(l).meets(&window);
    let own: Vec<Region2> = own
        .into_iter()
        .filter(|r| reaches(&r.outer))
        .map(|mut r| {
            r.holes.retain(|h| reaches(h));
            r
        })
        .collect();
    let taken: Vec<Region2> = taken.iter().map(|r| at.region(r)).filter(|r| reaches(&r.outer)).collect();
    let kept = planar_regions_boolean(&own, &taken, BoolOp::Cut, tol).map_err(|e| e.to_string())?;
    let kept = planar_regions_boolean(&kept, std::slice::from_ref(&strip), BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
    if kept.is_empty() {
        return Ok(false);
    }
    let joined = planar_regions_boolean(std::slice::from_ref(zr), &kept, BoolOp::Union, tol).map_err(|e| e.to_string())?;
    let shared = (perimeter(std::slice::from_ref(zr)) + perimeter(&kept) - perimeter(&joined)) / 2.0;
    // A zero test on a computed length, not a geometric tolerance.
    Ok(shared > tol * 10.0)
}

/// Whether region `g` of the flat takes material from a bend's zone (or a tab of one) or from more
/// than one panel, of the flat's `pieces`: a cut across a joint.
fn spans_joint(pieces: &[(Piece, Region2)], g: &Region2, tol: f64) -> std::result::Result<bool, String> {
    // Boxes that hold the loops (see [`loop_box`]): a pair whose boxes are apart has nothing in
    // common.
    let gb = loop_box(&g.outer);
    let mut panels = BTreeSet::new();
    for (piece, region) in pieces {
        let b = loop_box(&region.outer);
        if b.max.x < gb.min.x || gb.max.x < b.min.x || b.max.y < gb.min.y || gb.max.y < b.min.y {
            continue;
        }
        let shared =
            planar_regions_boolean(std::slice::from_ref(g), std::slice::from_ref(region), BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
        // Only a strip as thin as the booleans leave along a shared edge is nothing. Judged by the
        // outline of the whole cut instead, a wide hole could run 0.01 mm into a bend unseen.
        if area(&shared) <= tol * 10.0 * perimeter(&shared) {
            continue;
        }
        match *piece {
            Piece::Zone(_) | Piece::Tab(..) => return Ok(true),
            Piece::Panel(i) => {
                panels.insert(i);
            }
        }
    }
    Ok(panels.len() > 1)
}

/// Unfolded, what folding the sheet will lose of the recesses the cut made on bends alone, as
/// [`Noted::lost`] has them: those whose floor (one of its `walls`, parallel to the flat within the
/// thickness) lies on none of the flat's `pieces` that stay flat when it is folded (#37942). Such a
/// recess is cut square to the panel nearer to it, so what of it lies past that panel's region is
/// lost too. Refused where more is lost than [`LOST_IN_BENDS`]. Read here from the whole floor: a
/// panel's own reading sees it only as far as the panel's region runs on under its bend, to the
/// sharp, R tan(angle / 2) past its tangent line.
fn floors_in_bends(
    sk: &SurfaceSheet,
    dev: &Development,
    (now, qb): (&Body, &Query),
    walls: &[usize],
    pieces: &[(Piece, Region2)],
    tol: f64,
) -> std::result::Result<Vec<(f64, f64)>, String> {
    let t = sk.sheet.thickness;
    let both = |a: &Region2, b: &Region2, op| {
        planar_regions_boolean(std::slice::from_ref(a), std::slice::from_ref(b), op, tol).map(|r| area(&r)).map_err(|e| e.to_string())
    };
    let mut said = Vec::new();
    for &f in walls {
        let Lean::Parallel(height) = lean(now, f, &sk.flat, t, tol) else { continue };
        if height <= tol || height >= t - tol {
            continue;
        }
        let floor = crate::sheet_surface_convert::planar_face(now, qb, f, tol).and_then(|(_, out)| {
            let at = Plane::new(sk.flat.shift + sk.flat.z * height, sk.flat.x, sk.flat.y)?;
            Some((crate::sheet_surface_convert::face_region(now, qb, &at, out, f, tol)?, !cad_geom::facing::opposed(out, sk.flat.z)))
        });
        let Some((floor, far)) = floor else { return Err(format!("a face of the sheet's body at depth {height:.3} can't be read")) };
        let depth = if far { t - height } else { height };
        // A zero test on a computed area, not a geometric tolerance.
        let slack = tol * 10.0 * perimeter(std::slice::from_ref(&floor)).max(1.0);
        let (mut bent, mut flat) = (false, false);
        for (piece, region) in pieces {
            if both(&floor, region, BoolOp::Intersect)? > slack {
                match piece {
                    Piece::Zone(_) => bent = true,
                    Piece::Panel(_) | Piece::Tab(..) => flat = true,
                }
            }
        }
        if !bent || flat {
            continue;
        }
        // What this cut left of a recess the sheet had before is not its own.
        let mut had = false;
        for r in sk.recesses.iter().filter(|r| r.far == far && (r.depth - depth).abs() <= tol) {
            let Some(at) = dev.placements.get(r.panel).copied().flatten() else { continue };
            had = had || both(&floor, &at.region(&r.region), BoolOp::Cut)? <= slack;
        }
        if had {
            continue;
        }
        let refused = || "can't be kept in the sheet yet: it reaches a bend or a seam".to_string();
        let panel = holder(pieces, &floor).filter(|p| !rolled(sk, *p)).ok_or_else(refused)?;
        let (Some(at), Some(own)) = (dev.placements.get(panel).copied().flatten(), sk.sheet.panels.get(panel)) else { return Err(refused()) };
        let recess = Recess { panel, region: at.inverse().region(&floor), far, depth };
        let whole = floor.area();
        let past = both(&recess.region, &own.region, BoolOp::Cut)? / whole;
        let lost = (past + lost_in_bends(sk, dev, pieces, &recess, true, tol)?).min(1.0);
        if lost > LOST_IN_BENDS {
            return Err(refused());
        }
        if lost > LOST_UNSAID {
            said.push((lost * whole * depth, whole * depth));
        }
    }
    Ok(said)
}

/// Whether panel `p` of `sk` is a roll: a panel of a curved surface.
fn rolled(sk: &SurfaceSheet, p: usize) -> bool {
    sk.sheet.panels.get(p).is_some_and(|panel| !matches!(panel.surface, Surface::Plane))
}

/// Unfolded, what went through the sheet, read over the whole flat at once in its chart (see
/// [`SurfaceSheet::flat`]): the flat material that no face of `now` sees any
/// longer, as a panel's is read (see [`onto_panels`]), through bends and up to the sheet's outline.
/// None where its two faces don't see material alike, or where one of the cut's `walls` leans or
/// bores along the flat, whatever the faces show of it (walls not square to the flat, see
/// [`lean`]): there their shadow is read instead.
fn flat_gone(
    sk: &SurfaceSheet,
    (was, qa): (&Body, &Query),
    (now, qb): (&Body, &Query),
    walls: &[usize],
    tol: f64,
) -> std::result::Result<Option<Vec<Region2>>, String> {
    if walls.iter().any(|f| !matches!(lean(now, *f, &sk.flat, sk.sheet.thickness, tol), Lean::Square | Lean::Parallel(_) | Lean::Unclassified)) {
        return Ok(None);
    }
    let t = sk.sheet.thickness;
    let read = |b: &Body, q: &Query| on_panel(b, q, &sk.flat, t, &sk.regions, tol, tol, None).map_err(|e| e.to_string());
    let (before, after) = (read(was, qa)?, read(now, qb)?);
    let seen = |own: &[Region2], floors: &[(f64, Region2)]| {
        union(own.iter().cloned().chain(floors.iter().map(|x| x.1.clone())).collect(), tol).map_err(|e| e.to_string())
    };
    let mut before_parts = [before.near, before.far].concat();
    before_parts.extend(double_countersink_footprint(&before.countersinks, &sk.regions, t, tol)?);
    let footprint = seen(&before_parts, &[before.near_floors, before.far_floors].concat())?;
    let (near_raw, far_raw) = (seen(&after.near, &after.near_floors)?, seen(&after.far, &after.far_floors)?);
    let (near, far) = fill_countersinks(near_raw, far_raw, &after.countersinks, &footprint, t, tol)?;
    // Square walls: each face sees material wherever the other does.
    let apart = |a: &[Region2], b: &[Region2]| planar_regions_boolean(a, b, BoolOp::Cut, tol).map(|r| area(&r)).map_err(|e| e.to_string());
    let slack = tol * 10.0 * perimeter(&footprint).max(1.0);
    if !(same_regions(&near, &far, tol) || (apart(&near, &far)? <= slack && apart(&far, &near)? <= slack)) {
        return Ok(None);
    }
    Ok(Some(match gone_by_loops(&footprint, &near, tol) {
        Some(gone) => gone,
        None => planar_regions_boolean(&footprint, &near, BoolOp::Cut, tol).map_err(|e| e.to_string())?,
    }))
}

/// The share of a recess that folding the sheet may lose before the recess is refused. A recess
/// that just reaches past a bend's edge loses next to nothing there, the bend having hardly turned.
const LOST_IN_BENDS: f64 = 0.05;

/// How many points [`lost_in_bends`] looks at along and across what of a recess lies on a bend.
const LOST_GRID: u32 = 32;

/// The share of a recess that folding may lose without a word: what one point of the grid stands
/// for, at most.
const LOST_UNSAID: f64 = 1.0 / (LOST_GRID * LOST_GRID) as f64;

/// What to warn of when Refold will lose a little of the recesses feature `name` made, `lost` as
/// [`Noted::lost`] has them. What is lost is given to two digits, being read on a grid.
fn lost_note(name: &str, lost: &[(f64, f64)]) -> Option<String> {
    let (gone, whole) = lost.iter().fold((0.0, 0.0), |(g, w), x| (g + x.0, w + x.1));
    let mut unit = 1.0;
    while gone * unit < 10.0 && unit < 1e6 {
        unit *= 10.0;
    }
    let (gone, whole) = ((gone * unit).round() / unit, (whole * 100.0).round() / 100.0);
    match lost.len() {
        0 => None,
        1 => Some(format!("the recess {name} made reaches into a bend: Refold will lose about {gone} of its {whole} mm³, where the bend turns away")),
        n => {
            Some(format!("{n} recesses {name} made reach into a bend: Refold will lose about {gone} of their {whole} mm³, where the bend turns away"))
        }
    }
}

/// The share of the unfolded sheet `sk`'s `recess`, lying across a bend's edge, that folding the
/// sheet loses: it is cut square to its panel (see `SurfaceSheet::recessed`), and where the bend has
/// turned away the cut runs past the metal. Read on a grid over what of the recess lies on each
/// bend of the flat's `pieces` (as the development `dev` lays them out): at each point, by how much
/// of the cut's straight way through its depth lies outside the folded bend's thickness. None
/// is lost of a recess on no bend, nor said of one on bends alone unless `alone`, when it is read
/// from the whole of its floor ([`floors_in_bends`]). All of such a one is lost where the bend's
/// metal closes over it: on the side the bend turns to, its inner face rises past the one the recess
/// opens from, and the fold would leave a hollow under a skin (#37942).
fn lost_in_bends(
    sk: &SurfaceSheet,
    dev: &Development,
    pieces: &[(Piece, Region2)],
    recess: &Recess,
    alone: bool,
    tol: f64,
) -> std::result::Result<f64, String> {
    // Halvings of the depth, to 1/4096 of it.
    const HALVINGS: u32 = 12;
    let Some(at) = dev.placements.get(recess.panel).copied().flatten() else { return Ok(0.0) };
    let (flat, back) = (at.region(&recess.region), at.inverse());
    let mut on_bends: Vec<(usize, Region2)> = Vec::new();
    for (piece, region) in pieces {
        let Piece::Zone(z) = *piece else { continue };
        let Some(zone) = dev.zones.get(z) else { continue };
        let shared =
            planar_regions_boolean(std::slice::from_ref(&flat), std::slice::from_ref(region), BoolOp::Intersect, tol).map_err(|e| e.to_string())?;
        on_bends.extend(shared.into_iter().map(|g| (zone.joint, g)));
    }
    // A zero test on a computed area, not a geometric tolerance.
    let slack = tol * 10.0 * perimeter(std::slice::from_ref(&flat)).max(1.0);
    let whole = flat.area();
    let bent: f64 = on_bends.iter().map(|(_, g)| g.area()).sum();
    if bent <= slack || (!alone && whole - bent <= slack) {
        return Ok(0.0);
    }
    let fold = crate::sheet_surface_convert::fold_onto(&sk.sheet, dev, &sk.places).map_err(|e| e.to_string())?;
    let Some(frame) = fold.places.get(recess.panel).copied().flatten() else { return Ok(0.0) };
    let t = sk.sheet.thickness;
    let from = if recess.far { t - recess.depth } else { 0.0 };
    // Just past the face the recess opens from, about as far as its cut runs (`SurfaceSheet::recessed`).
    let hair = t * 1e-3 + 2.0 * tol;
    let opening = if recess.far { t + hair } else { -hair };
    let mut lost = 0.0;
    for (joint, g) in &on_bends {
        let Some(bend) = fold.bends.get(*joint).and_then(Option::as_ref) else { continue };
        let b = loop_box(&g.outer);
        let (mut looked, mut missed) = (0_u32, 0.0);
        for q in cad_geom::sketch::points_over(b.min, b.max, (LOST_GRID, LOST_GRID)).into_iter().filter(|q| region_holds(g, *q)) {
            let c = back.point(q);
            // Whether the cut, `share` of the way through its depth, is in the bend's metal. The way
            // crosses the bend's outer face once at most, and never the inner one: from the inner
            // side it starts there and runs away from the axis, from the outer it ends short of it.
            let metal = |share: f64| {
                let p = frame.point(Vec3::new(c.x, c.y, from + recess.depth * share));
                bend.unwrapped(p).is_some_and(|(_, depth, _)| (0.0..=t).contains(&depth))
            };
            looked += 1;
            let above = || bend.unwrapped(frame.point(Vec3::new(c.x, c.y, opening)));
            if alone && above().is_some_and(|(_, depth, _)| (0.0..=t).contains(&depth)) {
                missed += 1.0;
                continue;
            }
            missed += match (metal(0.0), metal(1.0)) {
                (true, true) => 0.0,
                (false, false) => 1.0,
                (starts_in, _) => {
                    let (mut lo, mut hi) = (0.0, 1.0);
                    for _ in 0..HALVINGS {
                        let mid = (lo + hi) / 2.0;
                        if metal(mid) == starts_in { lo = mid } else { hi = mid }
                    }
                    let crossing = (lo + hi) / 2.0;
                    if starts_in { 1.0 - crossing } else { crossing }
                }
            };
        }
        if looked > 0 {
            lost += g.area() * missed / f64::from(looked);
        }
    }
    Ok(lost / whole)
}

/// The panel a region `r` of the flat a cut took (the development's `pieces` lying as the flat has
/// them) is kept in: the one whose material lies nearest the region's middle, so that a bend's zone
/// goes with the panel across its nearer tangent line; between two as near, the one whose material
/// lies lower in the flat, then more to the left. Taken from where the cut and the material lie,
/// never from the order of the panels or the pieces. None where no panel has material left.
fn holder(pieces: &[(Piece, Region2)], r: &Region2) -> Option<usize> {
    let x = r.interior_point();
    let near = |g: &Region2| if region_holds(g, x) { 0.0 } else { outline_gap(g, x) };
    pieces
        .iter()
        .filter_map(|(p, g)| match *p {
            Piece::Panel(i) | Piece::Tab(_, i) => Some((i, near(g), g.interior_point())),
            Piece::Zone(_) => None,
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.y.total_cmp(&b.2.y)).then(a.2.x.total_cmp(&b.2.x)))
        .map(|(i, ..)| i)
}

/// How far point `p` lies from the outline of region `g`, its holes' too.
fn outline_gap(g: &Region2, p: Vec2) -> f64 {
    std::iter::once(&g.outer)
        .chain(&g.holes)
        .flat_map(|l| &l.segs)
        .map(|s| s.point_at(s.closest_param(p).clamp(0.0, 1.0)).dist(p))
        .fold(f64::INFINITY, f64::min)
}

/// Those of `gone` (regions in the chart of `frame`, the flat's) that the walls `group` of `q`'s
/// body run round: the middle of an edge of theirs lies on its outline, within `near`.
fn bounded(q: &Query, frame: &Rigid3, group: &[usize], gone: &[Region2], near: f64) -> Vec<usize> {
    let middles: Vec<Vec2> = group.iter().flat_map(|f| wall_middles(q, *f, frame)).collect();
    (0..gone.len()).filter(|k| gone.get(*k).is_some_and(|g| middles.iter().any(|m| outline_gap(g, *m) <= near))).collect()
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use std::f64::consts::{FRAC_PI_2, PI, SQRT_2, TAU};

    use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
    use solidcraft_geom::prelude::*;

    use super::{
        Cut, Development, Left, Rigid2, Slot, Slots, cuts_with_slots, each_has_metal, fill_known_cuts, holds, left, loop_box_in, pick_largest,
        ray_crossings, reaches, seg_box,
    };

    /// How near points are one, as a body reads them.
    const NEAR: f64 = 1e-6;

    /// A rip's edge as a wall's end has it in the wall's chart: x = 1, y 0..−34.
    fn edge() -> Seg2 {
        Seg2::Line { a: Vec2::new(1.0, 0.0), b: Vec2::new(1.0, -34.0) }
    }

    fn reached(g: &Region2) -> bool {
        match reaches(g, &[edge()], NEAR) {
            Ok(r) => r,
            Err(e) => panic!("{e}"),
        }
    }

    fn region(segs: Vec<Seg2>) -> Region2 {
        Region2 { outer: Loop2 { segs }.ccw(), holes: Vec::new() }
    }

    fn polygon(pts: &[(f64, f64)]) -> Region2 {
        let pts: Vec<Vec2> = pts.iter().map(|(x, y)| Vec2::new(*x, *y)).collect();
        Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
    }

    /// A piece of a panel has no metal where a cut the sheet already has took it from the flat.
    #[test]
    fn a_piece_inside_an_older_cut_has_no_metal() {
        let rect = |x0: f64, x1: f64| polygon(&[(x0, 0.0), (x1, 0.0), (x1, 5.0), (x0, 5.0)]);
        let dev = Development { placements: vec![Some(Rigid2::IDENTITY)], cuts: vec![rect(20.0, 30.0)], ..Development::default() };
        let metal = |pieces: &[&Region2]| each_has_metal(pieces, 0, &dev, NEAR).unwrap();
        assert!(metal(&[&rect(0.0, 10.0), &rect(18.0, 25.0)]));
        assert!(!metal(&[&rect(0.0, 10.0), &rect(22.0, 28.0)]));
    }

    /// A cut of 20 × 10 the sheet had, and a new one of 10 × 10 with it, each beside a bend relief's
    /// slot of 2 × 4 whose far side it takes. Only the new one takes its slot (100 + 8 mm²), also
    /// where the feature gave back material that fills the old cut, or parts it into two of 8 × 10:
    /// by the number of cuts the sheet had before, the new one would get no slot in the first case,
    /// and a piece of the old one would get one in the second.
    #[test]
    fn a_new_cut_alone_takes_its_slot_where_an_old_one_is_filled_or_parted() {
        let rect = |x0: f64, x1: f64, y0: f64, y1: f64| polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
        let slot = |x: f64, past: Region2| Slot {
            panel: 0,
            region: rect(x, x + 2.0, 2.0, 6.0),
            outline: vec![rect(x, x + 2.0, 2.0, 6.0)],
            past: vec![past],
            along: Vec2::new(1.0, 0.0),
        };
        let slots = Slots { slots: vec![slot(20.0, rect(14.0, 16.0, 3.0, 5.0)), slot(110.0, rect(104.0, 106.0, 3.0, 5.0))], ..Slots::default() };
        let dev = Development { placements: vec![Some(Rigid2::IDENTITY)], ..Development::default() };
        let untouched = (rect(50.0, 60.0, 0.0, 10.0), vec![200.0]);
        let filled = (rect(-1.0, 21.0, -1.0, 11.0), vec![]);
        let parted = (rect(8.0, 12.0, -1.0, 11.0), vec![80.0, 80.0]);
        for (given, old) in [untouched, filled, parted] {
            let mut cuts = [rect(0.0, 20.0, 0.0, 10.0), rect(100.0, 110.0, 0.0, 10.0)].map(|region| Cut { panel: 0, region }).to_vec();
            let known = fill_known_cuts(&mut cuts, 1, &dev, 0, &[given], NEAR).unwrap();
            assert_eq!((known, cuts.len()), (old.len(), old.len() + 1));
            let with = cuts_with_slots(&cuts, known, &slots, &[], &dev, NEAR).unwrap();
            let areas: Vec<f64> = with.iter().map(|c| c.region.area()).collect();
            let want: Vec<f64> = old.into_iter().chain([108.0]).collect();
            assert!(areas.len() == want.len() && areas.iter().zip(&want).all(|(a, w)| (a - w).abs() < 1e-6), "{areas:?} against {want:?}");
        }
    }

    /// A panel 20 x 10 x 2 cut back to x = 16, beside a neighbour (y 10 to 20) of the same body. Where
    /// the neighbour ended at x = 16 already, the new wall and its end are one face, and that face is
    /// the panel's cut wall. Where it ended at x = 18, it was cut too, and the wall is not the panel's.
    #[test]
    fn a_cut_wall_that_merges_with_a_neighbours_end_is_the_panels() {
        use solidcraft_feature_sheet_metal::{Development, Query, Rigid2, Rigid3};
        use solidcraft_kernel::{BoolOp, FaceSurface, boolean, box_solid, face_surface};
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 1.0,
            gap: 0.1,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 0.0,
            relief_depth: 0.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let region = polygon(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)]);
        let sheet = crate::SurfaceSheet::base("Plate", "Rule", &rule, cad_values::Plane::XY, region.clone(), &[], 1).unwrap().0;
        assert_eq!(sheet.sheet.panels.len(), 1);
        let flat = Development { placements: vec![Some(Rigid2::IDENTITY)], ..Development::default() };
        let block = |y0: f64, x1: f64, y1: f64| box_solid(Vec3::new(0.0, y0, 0.0), Vec3::new(x1, y1, 2.0)).unwrap();
        let now = block(0.0, 16.0, 20.0);
        let wall = (0..now.face_count()).find(|f| matches!(face_surface(&now, *f), Some(FaceSurface::Plane { normal, .. }) if normal.vec().x > 0.5));
        let is_panels = |neighbour: f64| {
            let was = boolean(&block(0.0, 20.0, 10.0), &block(10.0, neighbour, 20.0), BoolOp::Union).unwrap().unwrap();
            super::coplanar_flat_panel_wall(
                &sheet,
                &flat,
                &[Some(Rigid3::IDENTITY)],
                &[(super::Piece::Panel(0), region.clone())],
                (&was, &Query::of(&was)),
                (&now, &Query::of(&now)),
                &[wall.unwrap()],
                &std::collections::BTreeSet::from([0]),
                2.0,
                1e-6,
                1e-3,
            )
        };
        assert!(is_panels(16.0));
        assert!(!is_panels(18.0));
    }

    /// Lines: along the edge, across it, touching it at a corner, or round it whole, a region
    /// reaches it; 0.01 short of it, it does not.
    #[test]
    fn lines_reach_an_edge_along_it_across_it_at_a_corner_or_round_it() {
        assert!(reached(&polygon(&[(1.0, -11.0), (50.0, -11.0), (50.0, -24.0), (1.0, -24.0)])));
        assert!(!reached(&polygon(&[(1.01, -11.0), (50.0, -11.0), (50.0, -24.0), (1.01, -24.0)])));
        assert!(reached(&polygon(&[(0.5, -11.0), (50.0, -11.0), (50.0, -24.0), (0.5, -24.0)])));
        assert!(reached(&polygon(&[(1.0, -10.0), (5.0, -8.0), (5.0, -12.0)])));
        assert!(reached(&polygon(&[(-5.0, 5.0), (5.0, 5.0), (5.0, -40.0), (-5.0, -40.0)])));
        assert!(!reached(&polygon(&[(2.0, 5.0), (5.0, 5.0), (5.0, -40.0), (2.0, -40.0)])));
    }

    /// A circle of radius 4 whose center lies 4 from the edge touches it at one point, as one arc
    /// or two; 4.01 from it, it is clear. Half of it turned away from the edge is clear too.
    #[test]
    fn an_arc_reaches_an_edge_where_it_touches_it() {
        let arc = |x: f64, start: f64, sweep: f64| Seg2::Arc { center: Vec2::new(x, -19.0), radius: 4.0, start, sweep };
        for x in [5.0, 5.01] {
            let whole = region(vec![arc(x, 0.0, 2.0 * PI)]);
            let halves = region(vec![arc(x, 0.5 * PI, PI), arc(x, 1.5 * PI, PI)]);
            assert_eq!((reached(&whole), reached(&halves)), (x == 5.0, x == 5.0), "center {x}");
        }
        let away = region(vec![arc(5.0, -0.5 * PI, PI), Seg2::Line { a: Vec2::new(5.0, -15.0), b: Vec2::new(5.0, -23.0) }]);
        assert!(!reached(&away));
    }

    /// A cubic that dips to the edge, x = 1 + (2t − 1)² (its control values 2, 2/3, 2/3, 2), and a
    /// conic that is a quarter of a circle of radius 4 about (5, −19) round its point nearest the
    /// edge: each touches it at one point, inside the curve; moved 0.01 away, each is clear.
    #[test]
    fn a_cubic_and_a_conic_reach_an_edge_where_they_touch_it() {
        for off in [0.0, 0.01] {
            let p = |x: f64, y: f64| Vec2::new(x + off, y);
            let dip = Seg2::Cubic { p0: p(2.0, -10.0), p1: p(2.0 / 3.0, -10.0 - 4.0 / 3.0), p2: p(2.0 / 3.0, -10.0 - 8.0 / 3.0), p3: p(2.0, -14.0) };
            let lines = [p(2.0, -14.0), p(6.0, -14.0), p(6.0, -10.0), p(2.0, -10.0)];
            let mut segs = vec![dip];
            segs.extend(lines.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }));
            assert_eq!(reached(&region(segs)), off == 0.0, "cubic {off}");
            let r = 4.0 / SQRT_2;
            let (a, b) = (p(5.0 - r, -19.0 + r), p(5.0 - r, -19.0 - r));
            let quarter = Seg2::Conic { a, apex: p(5.0 - 4.0 * SQRT_2, -19.0), b, w: 0.5 * SQRT_2 };
            assert_eq!(reached(&region(vec![quarter, Seg2::Line { a: b, b: a }])), off == 0.0, "conic {off}");
        }
    }

    /// A curved cut that comes near a rip's curved edge has no exact reading here: refused.
    #[test]
    fn a_curve_near_a_curved_rip_edge_is_refused() {
        let curved = Seg2::Cubic { p0: Vec2::new(1.0, 0.0), p1: Vec2::new(0.5, -10.0), p2: Vec2::new(0.5, -24.0), p3: Vec2::new(1.0, -34.0) };
        let g = region(vec![
            Seg2::Cubic { p0: Vec2::new(2.0, -10.0), p1: Vec2::new(0.0, -11.0), p2: Vec2::new(0.0, -13.0), p3: Vec2::new(2.0, -14.0) },
            Seg2::Line { a: Vec2::new(2.0, -14.0), b: Vec2::new(2.0, -10.0) },
        ]);
        let e = reaches(&g, &[curved], NEAR).err().unwrap_or_default();
        assert!(e.contains("not supported yet"), "{e}");
    }

    /// A circle of radius 2 round (15, 6), as one arc and as two halves, each either way round (a
    /// hole runs clockwise): a point is held only inside it, level with its arcs' ends too. A whole
    /// turn's end, at 2π, can read a rounding off its start, at 0; a corner read at two heights let
    /// a ray level with it cross the circle's left side and not its right, so a point left of the
    /// circle was inside it (a carried cut-out of the flat lost its piece, beside another in the
    /// same row). Each corner is now read once, from the next edge's start.
    #[test]
    fn a_point_level_with_a_circles_ends_is_held_only_inside_it() {
        let c = Vec2::new(15.0, 6.0);
        let one = Loop2::circle(c, 2.0);
        let arc = |start: f64| Seg2::Arc { center: c, radius: 2.0, start, sweep: PI };
        let halves = Loop2 { segs: vec![arc(0.0), arc(PI)] };
        for l in [one.clone(), one.reversed(), halves.clone(), halves.reversed()] {
            let levels: Vec<f64> = l.segs.iter().flat_map(|s| [s.start().y, s.end().y]).chain([6.0]).collect();
            for y in levels {
                for (x, inside) in [(8.0, false), (15.0, true), (20.0, false)] {
                    assert_eq!(holds(&l, Vec2::new(x, y)), inside, "({x}, {y:e}) in {l:?}");
                }
            }
        }
    }

    /// An arc whose angles are not finite, or so large that a half turn no longer moves them, has
    /// no top or bottom of its circle to stop at, and is read to an end. Each arc round (15, 6),
    /// radius 2, is a loop of its own, so its end is its start: the ray from the center, level or
    /// not with them, crosses it nowhere between them, and the loop holds no point. A sweep of +∞
    /// stepped toward its end forever; one of −∞ put its first stop at −∞, which a half turn left
    /// there; and from 1e17 (where a double's step is 16) the half turns past it, 1e3 on, rounded
    /// back to where they were.
    #[test]
    fn an_arc_whose_angles_are_not_finite_is_read_to_an_end() {
        let c = Vec2::new(15.0, 6.0);
        for (start, sweep) in [(0.0, f64::INFINITY), (0.0, f64::NEG_INFINITY), (1e17, 1e3)] {
            let l = Loop2 { segs: vec![Seg2::Arc { center: c, radius: 2.0, start, sweep }] };
            assert!(!holds(&l, c), "start {start}, sweep {sweep}");
        }
    }

    /// An arc's box is its own: its ends, and each of its circle's points center ± radius along x
    /// and along y that it passes. Round (1, 1), radius 1, a quarter turn clockwise from 0 runs
    /// from (2, 1) to (1, 0) past neither (1, 2) nor (0, 1): x 1..2, y 0..1, a quarter of its
    /// circle's box (x 0..2, y 0..2, what the box was before). Round the origin, radius 2, a
    /// quarter turn counter-clockwise from −π/4 runs from (√2, −√2) to (√2, √2) past (2, 0):
    /// x √2..2, y −√2..√2. A line's box is its ends' (3, −1) and (−2, 4): x −2..3, y −1..4. A
    /// cubic's is its control points' (0, 0), (0, 3), (4, 3), (4, 0): x 0..4, y 0..3, which holds
    /// the curve, whose top is 9 t (1 − t) = 2.25 at t = ½.
    #[test]
    fn a_segments_box_is_its_own_for_a_line_or_an_arc_and_holds_any_other_curve() {
        let near = |a: Vec2, b: Vec2| a.dist(b) < 1e-12;
        let quarter = Seg2::Arc { center: Vec2::new(1.0, 1.0), radius: 1.0, start: 0.0, sweep: -PI / 2.0 };
        let (lo, hi) = seg_box(&quarter);
        assert!(near(lo, Vec2::new(1.0, 0.0)) && near(hi, Vec2::new(2.0, 1.0)), "{lo:?} {hi:?}");
        let across = Seg2::Arc { center: Vec2::ZERO, radius: 2.0, start: -PI / 4.0, sweep: PI / 2.0 };
        let (lo, hi) = seg_box(&across);
        assert!(near(lo, Vec2::new(SQRT_2, -SQRT_2)) && near(hi, Vec2::new(2.0, SQRT_2)), "{lo:?} {hi:?}");
        let line = Seg2::Line { a: Vec2::new(3.0, -1.0), b: Vec2::new(-2.0, 4.0) };
        assert_eq!(seg_box(&line), (Vec2::new(-2.0, -1.0), Vec2::new(3.0, 4.0)));
        let cubic = Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::new(0.0, 3.0), p2: Vec2::new(4.0, 3.0), p3: Vec2::new(4.0, 0.0) };
        assert_eq!(seg_box(&cubic), (Vec2::ZERO, Vec2::new(4.0, 3.0)));
    }

    /// A circle of radius 1 round the origin, as two halves, carried into space with its x along
    /// (√3/2, 0, ½) (tilted 30° about y), its y along y, and moved 5 along x. Its box in space is
    /// the tilted circle's own: x 5 ± √3/2 (4.1340…, 5.8660…), y −1..1, z −½..½. Its chords'
    /// box would be smaller wherever no chord ends at those points.
    #[test]
    fn a_loops_box_in_space_is_the_carried_loops_own() {
        let half = 3f64.sqrt() / 2.0;
        let arc = |start: f64| Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start, sweep: PI };
        let circle = Loop2 { segs: vec![arc(0.0), arc(PI)] };
        let b = loop_box_in(&circle, |q| Vec3::new(5.0 + q.x * half, q.y, q.x * 0.5));
        let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-12;
        assert!(near(b.min, Vec3::new(5.0 - half, -1.0, -0.5)) && near(b.max, Vec3::new(5.0 + half, 1.0, 0.5)), "{b:?}");
    }

    #[test]
    fn ray_crossings_arc_matches_reference_across_bands_and_multiturn() {
        fn ref_arc_crossings(s: &Seg2, end: Vec2, p: Vec2) -> usize {
            let counts = |y0: f64, y1: f64| (y0 > p.y) != (y1 > p.y);
            let Seg2::Arc { center, radius, start, sweep } = *s else { return 0 };
            let (lo, hi) = (start.min(start + sweep), start.max(start + sweep));
            let mut stops = vec![0.0];
            let mut turn = FRAC_PI_2 + PI * ((lo - FRAC_PI_2) / PI).ceil();
            while hi.is_finite() && turn < hi && turn + PI > turn {
                if turn > lo {
                    stops.push((turn - start) / sweep);
                }
                turn += PI;
            }
            stops.push(1.0);
            stops.sort_by(f64::total_cmp);
            let y_at = |t: f64| match t {
                t if t <= 0.0 => s.start().y,
                t if t >= 1.0 => end.y,
                t => center.y + radius * (start + sweep * t).det_sin(),
            };
            stops
                .windows(2)
                .filter(|w| {
                    let &[t0, t1] = *w else { return false };
                    let side = (start + sweep * 0.5 * (t0 + t1)).det_cos().signum();
                    let x = center.x + side * (radius * radius - (p.y - center.y).det_powi(2)).max(0.0).sqrt();
                    counts(y_at(t0), y_at(t1)) && x > p.x
                })
                .count()
        }

        let c = Vec2::new(10.0, 20.0);
        let r = 4.0;
        let arcs = [
            Seg2::Arc { center: c, radius: r, start: 0.0, sweep: TAU },
            Seg2::Arc { center: c, radius: r, start: 0.3, sweep: -TAU },
            Seg2::Arc { center: c, radius: r, start: -0.5 * PI, sweep: PI },
            Seg2::Arc { center: c, radius: r, start: 0.25 * PI, sweep: 0.5 * PI },
            Seg2::Arc { center: c, radius: r, start: 0.1, sweep: 3.0 * TAU },
            Seg2::Arc { center: c, radius: r, start: 0.0, sweep: f64::INFINITY },
            Seg2::Arc { center: c, radius: r, start: 1e17, sweep: 1e3 },
        ];
        let xs = [2.0, 6.0, 8.0, 10.0, 12.0, 14.0, 14.0 + 1e-13, 18.0];
        let ys = [14.0, 16.0 - 1e-12, 16.0, 18.0, 20.0, 22.0, 24.0, 24.0 + 1e-12, 26.0];
        for s in arcs {
            let end = s.end();
            for &x in &xs {
                for &y in &ys {
                    let p = Vec2::new(x, y);
                    assert_eq!(ray_crossings(&s, end, p), ref_arc_crossings(&s, end, p), "arc={s:?} p={p:?}");
                }
            }
        }
    }

    /// Which half of a lone 20 by 10 panel a slot across its middle leaves, as the left edge of
    /// the kept piece from the panel's own: the panel at `dx`, its outline starting at corner `turn`.
    fn kept_half(dx: f64, turn: usize) -> f64 {
        let corners = [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)];
        let pts: Vec<(f64, f64)> = (0..4).map(|k| (corners[(k + turn) % 4].0 + dx, corners[(k + turn) % 4].1)).collect();
        let panel = polygon(&pts);
        let slot = polygon(&[(9.9 + dx, -1.0), (10.1 + dx, -1.0), (10.1 + dx, 11.0), (9.9 + dx, 11.0)]);
        let origins = crate::sheet_surface::RegionOrigins::unknown(&panel);
        match left(&panel, origins, &[slot], &[], &|_, _| false, 1e-7) {
            Ok(Left::Kept(kept, _, _)) => loop_box_in(&kept.outer, |p| Vec3::new(p.x, p.y, 0.0)).min.x - dx,
            _ => panic!("the cut left no piece"),
        }
    }

    /// Areas each within rounding of the next, the ends not: the largest and the one as large as
    /// it are tied, the third is not, in any order.
    #[test]
    fn near_ties_in_a_row_do_not_carry_the_choice_away_from_the_largest() {
        let pieces = [(1_000_000.0, 0.0), (1_000_000.000_75, 2000.0), (1_000_000.001_5, 4000.0)];
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let areas: Vec<f64> = order.iter().map(|&i| pieces[i].0).collect();
            let corners: Vec<Vec2> = order.iter().map(|&i| Vec2::new(pieces[i].1, 0.0)).collect();
            assert_eq!(order[pick_largest(&areas, &corners, 1e-7)], 1, "{order:?}");
        }
    }

    /// A slot across the middle of a lone panel leaves two equal halves, and the panel keeps one.
    /// Which it keeps used to follow where the panel lay (on main, the right half with the panel
    /// at x = 0, 0.1 and 1234.567, the left at 1/3 and 7.7): the kept half is now the left one,
    /// wherever the panel is and whichever corner its outline begins at.
    #[test]
    fn of_two_equal_halves_a_lone_panel_keeps_the_left_one_wherever_it_lies() {
        for dx in [0.0, 0.1, 1.0 / 3.0, 7.7, 1234.567] {
            for turn in 0..4 {
                let edge = kept_half(dx, turn);
                assert!(edge.abs() < 1e-6, "panel at {dx}, outline from corner {turn}: kept the half from {edge}");
            }
        }
    }
}

#[cfg(test)]
#[path = "sheet_surface_cuts_match_tests.rs"]
mod match_tests;

//! Midsurface: the sheets halfway between the faces of a thin-walled solid that face each other
//! across material, for a shell model (FEA). Two steps: [`analyze`] is read-only and proposes
//! pairs of faces with the evidence for each (thickness, overlap, aspect, confidence, notes) and
//! says why every other face is in no pair; a caller (a person, an agent, or [`confident`]) then
//! chooses the pairs, and [`sheets`] and [`surface_body`] build them.
//!
//! Flat walls (two planes) and round walls (two coaxial cylinders) pair. A round wall whose two
//! faces differ only in how far they run along the axis (a tube's outside standing on a plate,
//! its bore running on through the plate) is built from the shorter face. Where a flat wall
//! square to a round wall's axis meets it (a tube on a plate, a ring round a tube, a cup's
//! bottom), the sheets are joined on the circle the halfway plane and the halfway cylinder meet
//! in: the round sheet's end is carried along its axis to the plane and the flat sheet ends on the
//! circle ([`JointKind::Circle`]). A straight bore through a flat wall at a slant is carried as
//! the exact ellipse it cuts the halfway plane in. Not joined yet, and said so
//! ([`JointKind::Open`]): a flat wall along a round wall's axis (a rib on a tube) or across it at
//! a slant, a flat wall square to a round wall that does not go all the way round its axis (half
//! a tube: the joint is an arc), and round walls meeting round walls. Flat walls are joined on the
//! line their halfway planes meet in; [`flat_joints`] lists those joints (a corner, a T, an X) as
//! the build's own joining makes them, with each line's ends, and the ones it does not make, with
//! why (walls meeting at a slant are not always joined yet). Every decision is made on
//! the exact faces: the overlap is an exact region boolean, "is anything in between?" an exact
//! ray, a rim's width the exact points of its edges against the wall (solidcore's
//! `mid_sheet::wall_holds`). The geometry itself (facing faces, joints and the curves they lie on,
//! areas, projections) is
//! solidcore's (`solidcraft_kernel::services::{face_pair, mid_joint, mid_sheet}`); this module chooses and
//! sequences.

use solidcore_record::brep::Loop as Bounds;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::services::face_pair::{
    CylinderFace, OutwardPlane, axial_range_in, facing_cylinders, facing_planes, material_toward_axis, round_directions,
};
pub use solidcraft_kernel::services::mid_joint::WallsMeet;
use solidcraft_kernel::services::mid_joint::{
    JointCircle, Line, Meeting, PlaneCylinder, SheetOnPlane, along_axis_to_plane, ellipse_in_frame, join_on_circles, joint_lines,
    move_edge_onto_line, onto_cylinder, plane_meets_cylinder, planes_angle, planes_meeting, rim_on_plane,
};
use solidcraft_kernel::services::mid_sheet::{self as ms, Frame, Wall};
use solidcraft_kernel::{
    Body, BoolOp, ExtendLimit, ExtendMode, ExtendOptions, FaceSurface, extend_surface, face_surface, offset_surface, patch_region,
    planar_regions_boolean, smooth_picks, stitch,
};

use crate::sheet_surface_convert::{cylinder_chart, cylinder_chart_in, face_region, planar_face};
use crate::{DocError, Result};
use solidcraft_develop::Query;

/// The most faces a body may have to be analysed.
pub const MAX_FACES: usize = 20_000;

/// What to look for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Smallest and largest thickness to pair across (mm).
    pub min_thickness: f64,
    pub max_thickness: f64,
    /// Pairs whose in-plane span over thickness is below this are flagged for review: a chunky
    /// region is not shell-like, and a shell model of it is a judgement call.
    pub min_aspect: f64,
    /// Slack on distances (mm); 0 picks one from the body's size.
    pub tolerance: f64,
}

impl Default for Options {
    /// The recommended limits: any thickness up to 10 mm, aspect 5, tolerance from the body.
    fn default() -> Options {
        Options { min_thickness: 0.0, max_thickness: 10.0, min_aspect: 5.0, tolerance: 0.0 }
    }
}

/// How far a pair can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    /// Shell-like, the faces overlapping on half the smaller one or more, nothing in between.
    High,
    /// Needs a decision: see the pair's notes.
    Review,
}

/// Two faces facing each other across material.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    /// The two faces, as indices into the analysed body's faces.
    pub faces: [usize; 2],
    /// A point inside each face (on it, off its edges): how a design stores the pair, so that a
    /// rebuild finds the same faces without pairing again.
    pub points: [[f64; 3]; 2],
    /// Distance between the faces (mm): the shell's thickness.
    pub thickness: f64,
    /// Area of the sheet the pair gives before its joints are made (mm²).
    pub overlap_area: f64,
    /// Share of the smaller face the overlap covers (0…1).
    pub coverage: f64,
    /// Square root of the overlap area over the thickness: how thin the wall is for its size.
    pub aspect: f64,
    /// [`Confidence::High`]: nothing in the evidence needs a decision, and [`confident`] builds
    /// it. [`Confidence::Review`]: `notes` say what needs a decision; it is built only when a
    /// caller chooses it.
    pub confidence: Confidence,
    /// Why a pair needs review, in words an analyst or an agent can act on.
    pub notes: Vec<String>,
    /// Area of openings in only one of the two faces (a boss's foot, a blind pocket's mouth)
    /// that the sheet is filled over (mm²): the material there is not this wall's to model.
    pub filled_over: f64,
    /// Where the sheet is filled over, in `frame`'s coordinates: a round wall joined to this one
    /// takes back its foot.
    filled: Vec<Region2>,
    /// The `stepped` and `blocked` notes, each with what made it: a round wall joined to this one
    /// that holds the edge point, or is the face the ray met, is the joint (a tube through a
    /// ring), no step and no blockage.
    marks: Vec<(Mark, String)>,
    /// The `stepped` and `blocked` notes a round wall joined to this one on a circle explains,
    /// each with that round pair's faces: dropped from `notes` because the joint accounts for
    /// them, and said again by [`report_chosen`] for a build that leaves the round wall out or
    /// does not make the joint.
    explained: Vec<([usize; 2], String)>,
    /// The exact points of the edges of the slanted bores the sheet carries: the wall's own
    /// boundary, never something between its faces.
    bore_points: Vec<[f64; 3]>,
    /// The plane halfway between the faces, its normal toward the first face.
    mid: OutwardPlane,
    /// The first face's plane frame, and its outward normal: what `shared` is read in.
    frame: Plane,
    out: Vec3,
    /// What the sheet covers, in `frame`'s coordinates.
    shared: Vec<Region2>,
    /// The material between the two faces.
    wall: Wall,
    /// For a round wall (two coaxial cylinders): what the sheet is built from. `None` for flat.
    round: Option<Round>,
}

impl Pair {
    /// Whether the wall is round (two coaxial cylinders).
    pub fn is_round(&self) -> bool {
        self.round.is_some()
    }
}

/// What made a flat pair's `stepped` or `blocked` note.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    /// An edge of the body at this point inside an opening through both faces.
    Step([f64; 3]),
    /// An edge of the body at this point between the faces, inside the sheet.
    EdgeBlock([f64; 3]),
    /// This face, met by the ray between the faces.
    FaceBlock(usize),
}

/// A round wall: one of its cylinder faces is offset by half the wall into the material to make
/// the sheet.
#[derive(Clone, Debug, PartialEq)]
struct Round {
    /// The face whose offset is the sheet: the outer face of a wall whose two faces cover the
    /// same part of it; of a wall whose faces differ only in how far they run along the axis (a
    /// tube standing on a plate, its bore running on through the plate), the shorter, all of
    /// which the other faces across the wall.
    sheet_face: usize,
    /// Whether the sheet face's offset is the wall's sheet: the two faces cover the same part of
    /// the wall, or one covers all of the other's and runs on only past its ends along the axis.
    whole: bool,
    /// Whether the sheet face goes all the way round the axis (its chart sweeps a whole turn): a
    /// tube, not a bend or another arc of a cylinder. Only such a wall meets a flat one on a
    /// whole circle.
    full: bool,
    /// How many holes the sheet face has (openings in its chart): the offset carries them all.
    holes: usize,
}

/// Why a face is in no pair.
#[derive(Clone, Debug, PartialEq)]
pub enum Reason {
    /// Neither a plane nor a cylinder: no wall is paired across it.
    NotPlanar,
    /// A face looks back at it, but farther than `max_thickness` (mm).
    OutOfRange { gap: f64 },
    /// A face looks back at it, but nearer than `min_thickness` (mm).
    TooThin { gap: f64 },
    /// A face looks back at it within the thickness limits (`gap` mm away), but the two share no
    /// area seen across the wall: their outlines do not overlap.
    NoOverlap { gap: f64 },
    /// Nothing looks back at it.
    NoFacingFace,
    /// The thin end of a wall: it borders the pairs listed (indices into [`Analysis::pairs`]) and
    /// lies within their walls, so their sheets account for it. Not a gap.
    Rim { pairs: Vec<usize> },
}

/// A face in no pair, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Leftover {
    /// The face, as an index into the analysed body's faces.
    pub face: usize,
    /// Why it is in no pair.
    pub reason: Reason,
    /// For a rim: for the points of its edges, the sets of pairs (indices into
    /// [`Analysis::pairs`]) whose walls hold them, each set once. The rim is covered when every
    /// set has a built pair: a rim two walls share is not covered by one of them alone.
    held_by: Vec<Vec<usize>>,
}

/// What [`analyze`] found: every face of the body is in at least one pair or in exactly one
/// leftover, never both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Analysis {
    /// The proposed pairs (a face may be in more than one: a flange split by its web).
    pub pairs: Vec<Pair>,
    /// The faces in no pair, each with its reason.
    pub leftovers: Vec<Leftover>,
    /// How many faces the body has.
    pub faces: usize,
    /// The slack the distances were decided with (mm): two thicknesses closer than this are one.
    pub tolerance: f64,
    /// The smallest distance (mm) between two faces facing each other across material past the
    /// largest thickness looked for: the thinnest wall the analysis saw but left out. A suggested
    /// limit stays short of it.
    pub beyond: Option<f64>,
    /// Where a flat wall meets a round one, or two round walls meet (an edge of the body between
    /// their faces), each pair of walls once: the proposed joint, read before any sheet is built
    /// (how their sheets would be joined, or why they are not). A [`JointKind::Circle`] is a
    /// proposal: whether a build made it is in that build's report ([`report_chosen`] of the
    /// sheets [`sheets_with`] built), which names each joint not made and why (no loop of the
    /// flat sheet runs round the wall, the flat wall does not reach all the way round it, the
    /// round sheet's end could not be carried to the plane).
    pub joints: Vec<Joint>,
}

/// Where a flat wall meets a round wall, or two round walls meet, as [`Analysis::joints`] and the
/// build read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    /// The flat wall's pair and the round wall's, as indices into the pairs read; for two round
    /// walls, their two pairs, the lower index first.
    pub pairs: [usize; 2],
    /// How their sheets meet.
    pub kind: JointKind,
}

/// How the sheets of a flat wall and a round wall meet.
#[derive(Clone, Debug, PartialEq)]
pub enum JointKind {
    /// The flat wall is square to the round wall's axis (a tube standing on a plate, a ring
    /// round a tube; the kernel's `square`: the round sheet's end, a circle square to the axis,
    /// lies within its zone tolerance of the halfway plane all round): the sheets are to be
    /// joined (a proposal, see [`Analysis::joints`]) on the circle where the flat wall's halfway plane
    /// meets the round wall's halfway cylinder, `centre` on the axis, of the halfway `radius`.
    /// The round sheet's end is carried along the axis to the plane, and the flat sheet's loop
    /// round the wall (a hole or its outline) moved onto the circle.
    Circle { centre: [f64; 3], radius: f64 },
    /// The faces meet tangentially (a bend and its leg): the sheets meet on the tangent line, no
    /// joint to make.
    Tangent,
    /// Not joined: why, in words.
    Open(String),
}

/// Where flat walls meet, as a build of every analysed pair joins them ([`flat_joints`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FlatJoint {
    /// The pairs, as indices into the analysis's pairs. For a joint made: every pair with a sheet
    /// on the joint line (a wall split by the others is several pairs), in increasing order. For
    /// one not made: two pairs; when the build names it in its warning, the pair whose sheet it
    /// names first, then the pair it meets; when the build would fail, the joints cannot be read,
    /// or the two sheets share no stretch of the line, the lower index first.
    pub pairs: Vec<usize>,
    /// How their sheets meet.
    pub kind: FlatJointKind,
}

/// How the sheets of flat walls meet ([`FlatJoint`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FlatJointKind {
    /// Joined on the line the walls' halfway planes meet in, from `ends[0]` to `ends[1]` (mm):
    /// the sheets' edges there were moved onto it, or the line runs across a sheet that goes on
    /// past it on both sides. `meet` says how the walls meet: a corner (L), a wall ending on
    /// another (T), two walls crossing (X), or three walls or more. `warning` is what the build's
    /// warning still says about it (a sheet the line runs across has no edge of its own there, and
    /// the build names the joint not made on that sheet), when it says anything: "on the sheet of
    /// faces [a, b]: " and then the build's note on that sheet word for word, several joined by
    /// "; ". Every joint made that holds both pairs the note names carries it.
    Made { meet: WallsMeet, ends: [[f64; 3]; 2], warning: Option<String> },
    /// Not joined: why, in words (when the build's warning names it, it does on the first pair's
    /// sheet).
    Open(String),
}

/// A round sheet's end at a [`JointKind::Circle`] joint: the round pair and the flat one (indices
/// into the pairs read), a point on the end's edge of the sheet (its face's edge carried onto the
/// halfway radius) and how far along the axis the joint's plane lies from it. An edge between a
/// face two flat pairs share and the round wall gives one end for each flat pair.
#[derive(Clone, Copy, Debug)]
struct RoundEnd {
    round: usize,
    flat: usize,
    at: [f64; 3],
    distance: f64,
}

/// The joints between the flat and the round walls of `pairs`, and between two round walls,
/// read on the body's edges between their faces, and the ends of the round sheets that the
/// circle joints carry to their planes.
/// The kernel decides every geometric question: whether the faces meet tangentially, where the
/// halfway plane meets the halfway cylinder, how far an end lies from it.
fn round_joints(body: &Body, q: &Query, pairs: &[Pair]) -> (Vec<Joint>, Vec<RoundEnd>) {
    let mut joints: Vec<Joint> = Vec::new();
    let mut ends: Vec<RoundEnd> = Vec::new();
    let tol = (body.size() * 1e-6).max(1e-6);
    for e in 0..body.record().edges.len() {
        let on = q.edge_faces(e);
        let [fa, fb] = on.as_slice() else { continue };
        let middle = q.edge_interval(e).and_then(|[t0, t1]| q.edge_at(e, 0.5 * (t0 + t1))).map(|(m, _)| m);
        for (flat_face, round_face) in [(*fa, *fb), (*fb, *fa)] {
            for (fi, pf) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(&flat_face)) {
                for (ri, pr) in pairs.iter().enumerate().filter(|(_, p)| p.faces.contains(&round_face)) {
                    let (Some(round), Wall::Round { axis_point, axis, inner, outer }) = (&pr.round, pr.wall) else { continue };
                    // The kernel decides whether the two faces meet tangentially along the edge.
                    let tangent = middle.is_some_and(|m| smooth_picks(body, &[m]).is_ok_and(|s| s.first() == Some(&true)));
                    let radius = 0.5 * (inner + outer);
                    let met = plane_meets_cylinder(&pf.mid, axis_point, axis, radius);
                    let kind = match (&met, tangent) {
                        (_, true) => JointKind::Tangent,
                        // A circle joint needs a wall that goes all the way round: `whole` says
                        // only that its two faces cover the same part of it.
                        (Ok(Some(PlaneCylinder::Ellipse { ellipse, square: true, .. })), false) if round.whole && round.full => {
                            JointKind::Circle { centre: ellipse.centre, radius }
                        }
                        (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) if round.whole => JointKind::Open(
                            "the round wall does not go all the way round its axis (the joint is an arc of a circle): not joined yet".to_string(),
                        ),
                        (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) => {
                            JointKind::Open("the round wall is not built (see its pair's notes)".to_string())
                        }
                        (Ok(Some(PlaneCylinder::Ellipse { .. })), false) => JointKind::Open(
                            "they meet at an angle, the flat wall across the round wall's axis at a slant (the joint is an ellipse): not joined yet".to_string(),
                        ),
                        (Ok(Some(PlaneCylinder::Lines(_))), false) => JointKind::Open(
                            "they meet at an angle, the flat wall along the round wall's axis (the joint is a straight line on the round sheet): not joined yet".to_string(),
                        ),
                        (Ok(None), false) => JointKind::Open("they meet at an angle, and their halfway surfaces do not meet".to_string()),
                        (Err(err), false) => JointKind::Open(format!("they meet at an angle, and where their halfway surfaces meet could not be read: {err}")),
                    };
                    // The sheet face's edge on the flat wall is an end of the round sheet: carried
                    // along the axis to the flat wall's halfway plane.
                    if let (JointKind::Circle { .. }, Some(m)) = (&kind, middle)
                        && round_face == round.sheet_face
                    {
                        let distance = along_axis_to_plane(&pf.mid, array(m), axis).ok().flatten();
                        let at = onto_cylinder(axis_point, axis, radius, array(m)).ok();
                        // One end per flat wall: two flat pairs sharing the face on this edge (a
                        // plate stepped underneath) each keep theirs, and the build carries the
                        // end only to the one its sheet is joined to.
                        if let (Some(distance), Some(at)) = (distance, at)
                            && distance.abs() > tol
                            && !ends.iter().any(|x| x.round == ri && x.flat == fi && near(x.at, at, tol * 100.0))
                        {
                            ends.push(RoundEnd { round: ri, flat: fi, at, distance: distance.abs() });
                        }
                    }
                    record(&mut joints, [fi, ri], kind);
                }
            }
        }
        // Two round walls meeting on this edge (a branch pipe on a tube): not joined yet, and
        // said so, each two walls once (the lower index first). Pairs sharing a face are one wall
        // split along it (a tube's outside cut in two by a ring), not two walls meeting.
        if fa == fb {
            continue;
        }
        for (ia, pa) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_some() && p.faces.contains(fa)) {
            for (ib, pb) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_some() && p.faces.contains(fb)) {
                if ia == ib || pa.faces.iter().any(|f| pb.faces.contains(f)) {
                    continue;
                }
                // The kernel decides whether the two faces meet tangentially along the edge.
                let tangent = middle.is_some_and(|m| smooth_picks(body, &[m]).is_ok_and(|s| s.first() == Some(&true)));
                let kind = if tangent {
                    JointKind::Tangent
                } else {
                    JointKind::Open("two round walls meet (the joint is a curve on both round sheets): not joined yet".to_string())
                };
                record(&mut joints, [ia.min(ib), ia.max(ib)], kind);
            }
        }
    }
    (joints, ends)
}

/// Records the joint of `pairs` read on one edge. A joint read on several edges keeps the first
/// reading, unless a later edge finds the faces at an angle where the first found them tangent.
fn record(joints: &mut Vec<Joint>, pairs: [usize; 2], kind: JointKind) {
    match joints.iter_mut().find(|j| j.pairs == pairs) {
        Some(j) => {
            if j.kind == JointKind::Tangent && kind != JointKind::Tangent {
                j.kind = kind;
            }
        }
        None => joints.push(Joint { pairs, kind }),
    }
}

/// What every pairing step looks at: the body, a query on its record, the options and the
/// distance under which two points count as one.
#[derive(Clone, Copy)]
struct Look<'a> {
    body: &'a Body,
    q: &'a Query<'a>,
    opts: &'a Options,
    tol: f64,
    /// The exact points of every edge of the body (each edge's ends and seven between).
    samples: &'a [[f64; 3]],
}

/// The nearest face looking back at a face, by how it failed: nearer than the thinnest wall
/// asked for, farther than the thickest, or within the limits with no area shared.
#[derive(Clone, Copy, Default)]
struct Nearest {
    too_thin: Option<f64>,
    too_far: Option<f64>,
    no_overlap: Option<f64>,
}

fn nearer(slot: &mut Option<f64>, gap: f64) {
    *slot = Some(slot.map_or(gap, |x| x.min(gap)));
}

/// A planar face as the analysis sees it.
struct Flat {
    plane: Plane,
    out: Vec3,
    region: Region2,
}

/// A cylindrical face as the analysis sees it: its cylinder, with the side its material lies on
/// read from the record (the kernel's `face_surface` does not say which side).
struct RoundFace {
    cylinder: CylinderFace,
    axis: Vec3,
}

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn vec3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn frame_of(p: &Plane) -> Frame {
    Frame { origin: array(p.origin), x: array(p.x), y: array(p.y) }
}

fn ops_err(what: &str) -> impl Fn(solidcraft_kernel::services::Error) -> DocError + '_ {
    move |e| DocError::Invalid(format!("midsurface: {what}: {e}"))
}

/// The faces' edges of face `f`, in its loops' order.
fn face_edges(q: &Query, f: usize) -> Vec<usize> {
    let Some(face) = q.record().faces.get(f) else { return Vec::new() };
    face.loops
        .iter()
        .flat_map(|l| match l {
            Bounds::Edges { edges } => edges.iter().map(|u| u.edge as usize).collect::<Vec<_>>(),
            Bounds::Vertex { .. } => Vec::new(),
        })
        .collect()
}

fn round_face(body: &Body, q: &Query, f: usize, tol: f64) -> Option<RoundFace> {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, f) else { return None };
    let axis: Vec3 = *axis;
    // A point of the face (halfway along its first edge), and the face's outward normal there.
    let e = *face_edges(q, f).first()?;
    let [t0, t1] = q.edge_interval(e)?;
    let (p, _) = q.edge_at(e, 0.5 * (t0 + t1))?;
    let n = q.face_normal(f, q.face_uv(f, p, tol)?)?;
    let cylinder = CylinderFace {
        axis_point: array(origin),
        axis: array(axis),
        radius,
        // The kernel reads the side from the outward normal there: pointing away from the axis,
        // the material is toward it.
        material_toward_axis: material_toward_axis(array(origin), array(axis), array(p), array(n)).ok()?,
    };
    Some(RoundFace { cylinder, axis })
}

/// A point inside face `f`, decided on the face by the kernel: a flat face's region's inner
/// point; a round face's first edge's middle, moved a little along the axis or round it, onto
/// whichever side the face lies.
fn inside_point(body: &Body, q: &Query, f: usize, flat: Option<&Flat>, axis: Option<Vec3>, tol: f64) -> Option<[f64; 3]> {
    if let Some(flat) = flat {
        let p = flat.region.interior_point();
        return ms::from_frame(&frame_of(&flat.plane), [p.x, p.y]).ok();
    }
    let axis = axis?;
    let e = *face_edges(q, f).first()?;
    let [t0, t1] = q.edge_interval(e)?;
    let (p, tangent) = q.edge_at(e, 0.5 * (t0 + t1))?;
    let directions = round_directions(array(axis), array(tangent)).ok()?;
    // A narrow wall (a short band, a small radius in a large body) holds no probe a thousandth of
    // the body out: each failed round tries a quarter as far, down to ten times the slack.
    let floor = tol * 10.0;
    std::iter::successors(Some((body.size() * 1e-3).max(floor)), |s| Some(s * 0.25).filter(|s| *s >= floor))
        .find_map(|step| directions.iter().find_map(|d| body.point_lies_on_face(f, p + vec3(*d) * step, step * 0.5).ok().flatten()))
        .map(array)
}

/// The exact points of face `f`'s edges: each edge's ends and seven points between (an arc's
/// bulge shows). `None` when an edge cannot be read.
fn edge_points(q: &Query, f: usize) -> Option<Vec<[f64; 3]>> {
    let mut points = Vec::new();
    for e in face_edges(q, f) {
        let [t0, t1] = q.edge_interval(e)?;
        for k in 0..=8 {
            let t = t0 + (t1 - t0) * (f64::from(k) / 8.0);
            points.push(array(q.edge_at(e, t)?.0));
        }
    }
    Some(points)
}

/// The area regions `x` and `y` (outlines without holes, charted on one cylinder chart) have in
/// common round the axis. The charts unwrap each outline on its own turn, so `y` is also compared
/// a turn either way; the three turned copies do not overlap, so their shares add up.
fn common_round(x: &[Region2], y: &[Region2], slack: f64, what: &str) -> Result<f64> {
    use solidcraft_develop::prelude::*;
    if x.is_empty() || y.is_empty() {
        return Ok(0.0);
    }
    let mut common = 0.0;
    for turns in [-1.0, 0.0, 1.0] {
        let turned = solidcraft_develop::Rigid2 { cos: 1.0, sin: 0.0, shift: Vec2::new(0.0, turns * std::f64::consts::TAU) };
        let moved: Vec<Region2> = y.iter().map(|r| Region2 { outer: turned.loop2(&r.outer), holes: Vec::new() }).collect();
        let shared = planar_regions_boolean(x, &moved, BoolOp::Intersect, slack)
            .map_err(|e| DocError::Invalid(format!("midsurface: {what} compared round their axis: {e}")))?;
        common += shared.iter().map(|r| r.area()).sum::<f64>();
    }
    Ok(common)
}

/// Whether every loop of each of the two faces `faces` reaches the other face, read on the
/// body's topology (no geometry): some edge of the loop is shared with the other face, or with a
/// face that borders it. A hole drilled through the wall has its bore's face on both; a blind
/// pocket's mouth (or a boss's foot) leads only to its own side and floor, so it is an opening in
/// one face only, which the outer face's offset would carry as a hole the wall has not. (A chart
/// cannot be used here: a hole a drill cuts in a cylinder is a curve no chart loop holds.)
///
/// A loop whose every edge borders a plane square to the wall's axis is the wall's end where it
/// stands on a flat face (a tube on a plate, a bore's floor, a ring round it): no opening either.
fn openings_match(look: &Look, faces: [usize; 2], axis_point: [f64; 3], axis: [f64; 3]) -> bool {
    let q = look.q;
    let borders = |g: usize, other: usize| face_edges(q, g).into_iter().any(|e| q.edge_faces(e).contains(&other));
    let reaches = |f: usize, other: usize| {
        let Some(face) = q.record().faces.get(f) else { return false };
        face.loops.iter().all(|l| match l {
            Bounds::Edges { edges } => {
                edges.iter().any(|u| q.edge_faces(u.edge as usize).into_iter().any(|g| g == other || (g != f && borders(g, other))))
                    || edges.iter().all(|u| q.edge_faces(u.edge as usize).into_iter().any(|g| g != f && square_plane(look, g, axis_point, axis)))
            }
            Bounds::Vertex { .. } => true,
        })
    };
    reaches(faces[0], faces[1]) && reaches(faces[1], faces[0])
}

/// Whether face `g` is a plane square to the axis through `axis_point` along `axis` (the
/// kernel decides, within its angular tolerance).
fn square_plane(look: &Look, g: usize, axis_point: [f64; 3], axis: [f64; 3]) -> bool {
    let Some((plane, out)) = planar_face(look.body, look.q, g, look.tol) else { return false };
    let on = OutwardPlane { point: array(plane.origin), outward: array(out) };
    matches!(plane_meets_cylinder(&on, axis_point, axis, 1.0), Ok(Some(PlaneCylinder::Ellipse { square: true, .. })))
}

/// The body's round faces: each face's cylinder (`None` for the others), and the round ones as
/// (radius, index) sorted by radius, so that "is anything between these two radii?" looks only
/// between them.
struct Rounds {
    faces: Vec<Option<RoundFace>>,
    radii: Vec<(f64, usize)>,
}

impl Rounds {
    fn new(faces: Vec<Option<RoundFace>>) -> Rounds {
        let mut radii: Vec<(f64, usize)> = faces.iter().enumerate().filter_map(|(g, c)| c.as_ref().map(|c| (c.cylinder.radius, g))).collect();
        radii.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        Rounds { faces, radii }
    }
}

/// A face among `rounds` (not one of `faces`) on the wall's axis whose radius lies strictly
/// between the wall's `inner` and `outer` and whose outline overlaps the first face's `chart`
/// (its outline, holes filled) round the axis: a gap or another wall between the two faces, not
/// material. Its index and radius. Only the faces between the two radii are looked at, nearest
/// the inner first: nested tubes do not make every pair read every cylinder.
fn round_between(look: &Look, rounds: &Rounds, faces: [usize; 2], chart: &Region2, inner: f64, outer: f64) -> Result<Option<(usize, f64)>> {
    let Look { body, q, tol, .. } = *look;
    let Some(Some(a)) = rounds.faces.get(faces[0]) else { return Ok(None) };
    // The kernel decides "on the same axis": `c` taken as an outer face faces the inner one.
    let inside = CylinderFace { radius: inner, material_toward_axis: false, ..a.cylinder };
    let slack = tol.clamp(1e-9, 1e-4);
    let from = rounds.radii.partition_point(|(r, _)| *r <= inner + tol);
    let candidates = rounds.radii.iter().skip(from).take_while(|(r, _)| *r < outer - tol);
    for (g, c) in candidates.filter_map(|(_, g)| rounds.faces.get(*g).and_then(Option::as_ref).map(|c| (*g, c))) {
        if faces.contains(&g) {
            continue;
        }
        let probe = CylinderFace { material_toward_axis: true, ..c.cylinder };
        if facing_cylinders(&inside, &probe).map_err(|e| ops_err(&format!("faces {} and {g}", faces[0]))(e))?.is_none() {
            continue;
        }
        let Some(chart_c) = cylinder_chart_in(body, q, g, faces[0], tol) else { continue };
        let what = format!("faces {} and {g}", faces[0]);
        if common_round(std::slice::from_ref(chart), &[filled(&chart_c)], slack, &what)? > tol * tol {
            return Ok(Some((g, c.cylinder.radius)));
        }
    }
    Ok(None)
}

/// A chart region's extent: its x range and its y range.
fn extent(r: &Region2, tol: f64) -> Option<([f64; 2], [f64; 2])> {
    let poly = r.outer.polyline(tol);
    let mut it = poly.iter();
    let first = it.next()?;
    let (mut x, mut y) = ([first.x, first.x], [first.y, first.y]);
    for p in it {
        x = [x[0].min(p.x), x[1].max(p.x)];
        y = [y[0].min(p.y), y[1].max(p.y)];
    }
    Some((x, y))
}

/// The pair of two coaxial cylinders `a` and `b`, or `None` when their outlines, read on one
/// chart, share no area. The sheet is the outer face offset half the wall inward, so only faces
/// with the same extent along the axis and the same sweep round it (a tube, a bend) are trusted:
/// others are listed for review, not built.
fn round_pair(
    look: &Look,
    rounds: &Rounds,
    faces: [usize; 2],
    a: &RoundFace,
    b: &RoundFace,
    thickness: f64,
    mid_radius: f64,
) -> Result<Option<Pair>> {
    let Look { body, q, opts, tol, .. } = *look;
    let outer_face = if a.cylinder.material_toward_axis { faces[0] } else { faces[1] };
    let mut notes = Vec::new();
    let len_tol = (body.size() * 1e-5).max(1e-6);
    let slack = tol.clamp(1e-9, 1e-4);
    let (inner, outer) = (a.cylinder.radius.min(b.cylinder.radius), a.cylinder.radius.max(b.cylinder.radius));
    let (ca, cb) = (cylinder_chart(body, q, faces[0], tol), cylinder_chart(body, q, faces[1], tol));
    let mut area = 0.0;
    let mut coverage = 0.0;
    let mut whole = false;
    let mut full = false;
    let mut sheet_face = outer_face;
    let mut holes = 0;
    let outline_a = ca.as_ref().and_then(|r| extent(r, tol).map(|e| (r, e)));
    // `b`'s axial range read in `a`'s coordinates (its origin may differ, and its axis run the
    // other way), by the kernel.
    let outline_b = cb
        .as_ref()
        .and_then(|r| extent(r, tol).map(|e| (r, e)))
        .and_then(|(r, (x, y))| axial_range_in(&a.cylinder, &b.cylinder, x).ok().map(|x| (r, (x, y))));
    match (outline_a, outline_b) {
        (Some((ra, (xa, ya))), Some((rb, (xb, yb)))) => {
            // The outlines (holes filled: an opening through both does not change which part of
            // the wall they cover), both on the first face's chart: the share of the smaller the
            // two have in common. The same sweep is not the same angles (0 to 90 degrees against
            // 45 to 135), and a whole turn's extent along the axis may differ from angle to
            // angle, so every pair is compared on the chart.
            let b_in_a = cylinder_chart_in(body, q, faces[1], faces[0], tol);
            let (fa, fb) = (filled(ra), filled(rb));
            let common = match &b_in_a {
                Some(r) => common_round(std::slice::from_ref(&fa), &[filled(r)], slack, &format!("the round faces {faces:?}"))?,
                None => 0.0,
            };
            // Both outlines read and nothing in common (a bore and an outside at different
            // places along the axis): no wall between them, as for two flat faces.
            if b_in_a.is_some() && common * mid_radius <= tol * tol {
                return Ok(None);
            }
            let (smaller, larger) = (fa.area().min(fb.area()), fa.area().max(fb.area()));
            coverage = (common / smaller.max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
            let (sweep_a, sweep_b) = (ya[1] - ya[0], yb[1] - yb[0]);
            let same_axial = (xa[0] - xb[0]).abs() <= len_tol && (xa[1] - xb[1]).abs() <= len_tol;
            let same_sweep = (sweep_a - sweep_b).abs() <= 1e-4;
            let same_angles = larger > 0.0 && common >= larger * (1.0 - 1e-3);
            let aligned = same_axial && same_sweep && same_angles;
            // One face's length along the axis within the other's, the same angles round it, and
            // all of the shorter one faced by the other: the wall is the shorter face's, and the
            // longer runs on past its ends only (a bore on through the plate a tube stands on).
            let within = |x: [f64; 2], y: [f64; 2]| x[0] >= y[0] - len_tol && x[1] <= y[1] + len_tol;
            let shorter = if within(xa, xb) {
                Some(faces[0])
            } else if within(xb, xa) {
                Some(faces[1])
            } else {
                None
            };
            let contained = !aligned && same_sweep && smaller > 0.0 && common >= smaller * (1.0 - 1e-3);
            let shorter = shorter.filter(|_| contained);
            // An opening in one face only has no partner across the wall: the sheet face's offset
            // would carry it as a hole the wall does not have (or miss one it has).
            let matched = openings_match(look, faces, a.cylinder.axis_point, a.cylinder.axis);
            whole = (aligned || shorter.is_some()) && matched;
            if let Some(f) = shorter {
                sheet_face = f;
            }
            let sheet_chart = if sheet_face == faces[0] { ca.as_ref() } else { cb.as_ref() };
            holes = sheet_chart.map_or(0, |r| r.holes.len());
            // The chart's angles: a whole turn, to the same 1e-4 rad the sweeps are compared to.
            let sheet_sweep = if sheet_face == faces[0] { sweep_a } else { sweep_b };
            full = whole && (sheet_sweep - std::f64::consts::TAU).abs() <= 1e-4;
            // A whole wall's sheet is the sheet face's offset, holes and all; of any other pair,
            // what the two outlines share (it is not built, and no more of the wall is in it).
            area = if whole { sheet_chart.map_or(0.0, |r| r.area()) } else { common };
            if (aligned || shorter.is_some()) && !matched {
                notes.push(format!(
                    "opening: faces {faces:?} have openings that do not match across the wall (a blind pocket or a boss in one face); a round wall with one is not built yet"
                ));
            }
            if let Some((g, r)) = round_between(look, rounds, faces, &fa, inner, outer)? {
                notes.push(format!(
                    "blocked: face {g}, round at radius {r:.3} on the same axis, lies between radii {inner:.3} and {outer:.3}: the two faces may be separate walls with a gap between"
                ));
            }
            if !aligned && shorter.is_none() {
                notes.push(format!(
                    "partial: the two faces differ in length along the axis ({:.3} to {:.3} against {:.3} to {:.3}), in the angles they sweep ({:.4} against {:.4} rad) or in how much of the wall they cover ({:.2}% in common); a sheet for part of a round wall is not built yet",
                    xa[0],
                    xa[1],
                    xb[0],
                    xb[1],
                    sweep_a,
                    sweep_b,
                    coverage * 100.0
                ));
            }
        }
        _ => notes.push("the faces' outlines could not be read round the axis".to_string()),
    }
    let overlap_area = area * mid_radius;
    let aspect = overlap_area.sqrt() / thickness;
    if aspect < opts.min_aspect {
        notes.push(format!(
            "chunky: spans about {:.1} times its thickness ({:.3} mm), below {:.1}; a shell may not represent it",
            aspect, thickness, opts.min_aspect
        ));
    }
    let confidence = if notes.is_empty() { Confidence::High } else { Confidence::Review };
    let (pa, pb) = (inside_point(body, q, faces[0], None, Some(a.axis), tol), inside_point(body, q, faces[1], None, Some(b.axis), tol));
    // As for two flat faces: a pair that cannot be named is left out, and the scan goes on.
    let (Some(pa), Some(pb)) = (pa, pb) else { return Ok(None) };
    Ok(Some(Pair {
        faces,
        points: [pa, pb],
        thickness,
        overlap_area,
        coverage,
        aspect,
        confidence,
        notes,
        filled_over: 0.0,
        filled: Vec::new(),
        marks: Vec::new(),
        explained: Vec::new(),
        bore_points: Vec::new(),
        mid: OutwardPlane { point: a.cylinder.axis_point, outward: a.cylinder.axis },
        frame: Plane::XY,
        out: Vec3::new(0.0, 0.0, 0.0),
        shared: Vec::new(),
        wall: Wall::Round { axis_point: a.cylinder.axis_point, axis: a.cylinder.axis, inner, outer },
        round: Some(Round { sheet_face, whole, full, holes }),
    }))
}

/// The face's plane as the kernel's pairing takes it.
fn outward(f: &Flat) -> OutwardPlane {
    OutwardPlane { point: array(f.plane.origin), outward: array(f.out) }
}

fn check(opts: &Options) -> Result<()> {
    let bad = |m: &str| DocError::Invalid(format!("midsurface: {m}"));
    if !(opts.min_thickness.is_finite() && opts.max_thickness.is_finite() && opts.min_aspect.is_finite() && opts.tolerance.is_finite()) {
        return Err(bad("every limit must be a finite number"));
    }
    if opts.min_thickness < 0.0 || opts.max_thickness <= opts.min_thickness || opts.min_aspect < 0.0 || opts.tolerance < 0.0 {
        return Err(bad("thickness must run from 0 or more up to a larger value, and the other limits cannot be negative"));
    }
    Ok(())
}

/// The slack the analysis decides distances with.
fn slack_of(body: &Body, opts: &Options) -> f64 {
    if opts.tolerance > 0.0 { opts.tolerance } else { (body.size() * 1e-6).max(1e-6) }
}

/// The pairs and leftovers of `body`. Errors only for a hostile request or a body that cannot be
/// read; a body with nothing to pair gives an `Analysis` of leftovers.
pub fn analyze(body: &Body, opts: &Options) -> Result<Analysis> {
    let bad = |m: &str| DocError::Invalid(format!("midsurface: {m}"));
    check(opts)?;
    if body.is_mesh() {
        return Err(bad("a mesh body has no exact faces to pair"));
    }
    let n = body.face_count();
    if n > MAX_FACES {
        return Err(bad("too many faces to pair"));
    }
    let tol = slack_of(body, opts);
    let q = Query::new(body.record());
    // Every edge's exact points, read once: what the blocking test looks for between two faces.
    let mut samples: Vec<[f64; 3]> = Vec::new();
    for e in 0..body.record().edges.len() {
        let Some([t0, t1]) = q.edge_interval(e) else { continue };
        for k in 0..=8 {
            if let Some((p, _)) = q.edge_at(e, t0 + (t1 - t0) * (f64::from(k) / 8.0)) {
                samples.push(array(p));
            }
        }
    }
    let look = Look { body, q: &q, opts, tol, samples: &samples };
    let flats: Vec<Option<Flat>> = (0..n)
        .map(|f| {
            let (plane, out) = planar_face(body, &q, f, tol)?;
            let region = face_region(body, &q, &plane, out, f, tol)?;
            Some(Flat { plane, out, region })
        })
        .collect();

    let mut pairs: Vec<Pair> = Vec::new();
    let mut nearest: Vec<Nearest> = vec![Nearest::default(); n];
    let mut beyond: Option<f64> = None;
    // Records, for faces `f` and `g`, a face looking back `gap` away that made no pair.
    let mut missed = |f: usize, g: usize, gap: f64| {
        if gap > opts.max_thickness + tol {
            nearer(&mut beyond, gap);
        }
        for slot in [f, g] {
            if let Some(near) = nearest.get_mut(slot) {
                let which = if gap < opts.min_thickness - tol {
                    &mut near.too_thin
                } else if gap > opts.max_thickness + tol {
                    &mut near.too_far
                } else {
                    &mut near.no_overlap
                };
                nearer(which, gap);
            }
        }
    };
    for (f, a) in flats.iter().enumerate() {
        let Some(a) = a else { continue };
        for (g, b) in flats.iter().enumerate().skip(f + 1) {
            let Some(b) = b else { continue };
            // The kernel decides whether the two planes face each other across material, and
            // how far apart they are.
            // The message is made only on an error: this runs for every two flat faces.
            let facing = facing_planes(&outward(a), &outward(b)).map_err(|e| ops_err(&format!("faces {f} and {g}"))(e))?;
            let Some(facing) = facing else { continue };
            let gap = facing.thickness;
            if gap < opts.min_thickness - tol || gap > opts.max_thickness + tol {
                missed(f, g, gap);
                continue;
            }
            let mid = OutwardPlane { point: facing.mid_point, outward: facing.toward_first };
            match pair_of(&look, [f, g], a, b, gap, mid)? {
                Some(p) => pairs.push(p),
                None => missed(f, g, gap),
            }
        }
    }
    // Round walls: two coaxial cylinders, the outer's material toward the axis, the inner's away.
    let rounds = Rounds::new((0..n).map(|f| if flats.get(f).is_some_and(Option::is_some) { None } else { round_face(body, &q, f, tol) }).collect());
    for (f, a) in rounds.faces.iter().enumerate() {
        let Some(a) = a else { continue };
        for (g, b) in rounds.faces.iter().enumerate().skip(f + 1) {
            let Some(b) = b else { continue };
            let facing = facing_cylinders(&a.cylinder, &b.cylinder).map_err(|e| ops_err(&format!("faces {f} and {g}"))(e))?;
            let Some(facing) = facing else { continue };
            if facing.thickness < opts.min_thickness - tol || facing.thickness > opts.max_thickness + tol {
                missed(f, g, facing.thickness);
                continue;
            }
            match round_pair(&look, &rounds, [f, g], a, b, facing.thickness, facing.mid_radius)? {
                Some(p) => pairs.push(p),
                None => missed(f, g, facing.thickness),
            }
        }
    }
    rivalries(&mut pairs, tol)?;
    let in_pair = |f: usize| pairs.iter().any(|p| p.faces.contains(&f));
    let mut leftovers = Vec::new();
    for face in (0..n).filter(|f| !in_pair(*f)) {
        let flat = flats.get(face).and_then(Option::as_ref);
        let round = rounds.faces.get(face).and_then(Option::as_ref);
        let (rim, held_by) = if flat.is_some() || round.is_some() { rim_of(&q, face, &pairs, tol)? } else { (Vec::new(), Vec::new()) };
        let reason = if !rim.is_empty() {
            Reason::Rim { pairs: rim }
        } else if flat.is_none() && round.is_none() {
            Reason::NotPlanar
        } else {
            // Within the limits but sharing nothing says most; then too far, then too thin.
            match nearest.get(face).copied().unwrap_or_default() {
                Nearest { no_overlap: Some(gap), .. } => Reason::NoOverlap { gap },
                Nearest { too_far: Some(gap), .. } => Reason::OutOfRange { gap },
                Nearest { too_thin: Some(gap), .. } => Reason::TooThin { gap },
                Nearest { .. } => Reason::NoFacingFace,
            }
        };
        leftovers.push(Leftover { face, reason, held_by });
    }
    let (joints, _) = round_joints(body, &q, &pairs);
    // A round wall joined to a flat one on a circle runs into it (a tube through a ring, on a
    // plate): its edges and faces between the flat wall's faces are the joint's, no step or
    // blockage to review. Notes they made are dropped, and the edge test is made again without
    // them, so that anything else between the faces is still seen.
    for flat in 0..pairs.len() {
        let joined: Vec<usize> =
            joints.iter().filter(|j| j.pairs[0] == flat && matches!(j.kind, JointKind::Circle { .. })).map(|j| j.pairs[1]).collect();
        if joined.is_empty() {
            continue;
        }
        let walls: Vec<(Wall, [usize; 2])> = joined.iter().filter_map(|r| pairs.get(*r)).map(|r| (r.wall, r.faces)).collect();
        // The faces of the joined round wall that holds the point, if one does.
        let holder = |at: [f64; 3]| -> Result<Option<[usize; 2]>> {
            for (wall, faces) in &walls {
                if ms::wall_holds(wall, &[at], tol * 100.0).map_err(ops_err(&format!("the joints of pair {flat}")))? {
                    return Ok(Some(*faces));
                }
            }
            Ok(None)
        };
        let Some(p) = pairs.get(flat) else { continue };
        let mut kept = Vec::new();
        let mut dropped: Vec<String> = Vec::new();
        // The notes dropped, with the round wall whose joint accounts for each: a build without
        // that joint says them again.
        let mut explained_by: Vec<([usize; 2], String)> = Vec::new();
        let mut recheck = false;
        for (mark, note) in &p.marks {
            let by = match mark {
                Mark::Step(at) => holder(*at)?,
                Mark::EdgeBlock(at) => holder(*at)?,
                Mark::FaceBlock(f) => walls.iter().find(|(_, faces)| faces.contains(f)).map(|(_, faces)| *faces),
            };
            if let Some(by) = by {
                recheck |= !matches!(mark, Mark::Step(_));
                dropped.push(note.clone());
                explained_by.push((by, note.clone()));
            } else {
                kept.push((*mark, note.clone()));
            }
        }
        if dropped.is_empty() {
            continue;
        }
        let mut found = None;
        if recheck && let Some(a) = p.faces.first().and_then(|f| flats.get(*f)).and_then(Option::as_ref) {
            let mut pool = Vec::new();
            for s in &samples {
                if !p.bore_points.contains(s) && holder(*s)?.is_none() {
                    pool.push(*s);
                }
            }
            found = edge_block(&pool, a, &p.mid, p.thickness, &p.shared, p.faces, tol);
        }
        let Some(p) = pairs.get_mut(flat) else { continue };
        p.notes.retain(|n| !dropped.contains(n));
        p.explained.extend(explained_by);
        if let Some((at, note)) = found {
            kept.push((Mark::EdgeBlock(at), note.clone()));
            p.notes.push(note);
        }
        p.marks = kept;
        p.confidence = if p.notes.is_empty() { Confidence::High } else { Confidence::Review };
    }
    Ok(Analysis { pairs, leftovers, faces: n, tolerance: tol, beyond, joints })
}

/// Pairs that share a face are fine when they cover different parts of it (a flange split by its
/// web); they compete when what they share overlaps (a stepped wall): that is a decision.
fn rivalries(pairs: &mut [Pair], tol: f64) -> Result<()> {
    let slack = tol.clamp(1e-9, 1e-4);
    let mut rivalry: Vec<Vec<String>> = vec![Vec::new(); pairs.len()];
    // Only pairs that share a face can compete: the flat pairs of each face, compared within.
    let mut by_face: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, p) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none()) {
        for f in p.faces {
            by_face.entry(f).or_default().push(i);
        }
    }
    // Each comparison is an exact region boolean: past this many, the pairs of a crowded face
    // (a stack of plates within one thickness limit) are left for a decision, not compared.
    let mut budget: usize = 200_000;
    let mut checks: Vec<(usize, usize)> = Vec::new();
    for (f, list) in &by_face {
        let count = list.len().saturating_sub(1).saturating_mul(list.len()) / 2;
        if count > budget {
            for i in list {
                if let Some(slot) = rivalry.get_mut(*i) {
                    slot.push(format!(
                        "shares face {f} with {} other pairs, too many to compare: choose which to build",
                        list.len().saturating_sub(1)
                    ));
                }
            }
            continue;
        }
        budget -= count;
        for (k, i) in list.iter().enumerate() {
            for j in list.iter().skip(k + 1) {
                // Two pairs sharing both faces meet in two lists: compared once, in the first.
                let (Some(p), Some(r)) = (pairs.get(*i), pairs.get(*j)) else { continue };
                if p.faces.iter().filter(|g| r.faces.contains(g)).min() == Some(f) {
                    checks.push((*i, *j));
                }
            }
        }
    }
    checks.sort_unstable();
    for (i, j) in checks {
        let (Some(p), Some(r)) = (pairs.get(i), pairs.get(j)) else { continue };
        let note = match shared_overlap(p, r, slack)? {
            Some(area) if area <= tol * tol => continue,
            Some(area) => {
                format!("competes with the pair of faces {:?}: they share {area:.1} mm² of the same wall; choose which to build", r.faces)
            }
            None => format!("could not be compared with the pair of faces {:?} (curved edges)", r.faces),
        };
        let back = note.replace(&format!("{:?}", r.faces), &format!("{:?}", p.faces));
        if let Some(slot) = rivalry.get_mut(i) {
            slot.push(note);
        }
        if let Some(slot) = rivalry.get_mut(j) {
            slot.push(back);
        }
    }
    for (p, notes) in pairs.iter_mut().zip(rivalry) {
        if !notes.is_empty() {
            p.confidence = Confidence::Review;
            p.notes.extend(notes);
        }
    }
    Ok(())
}

/// The pairs (indices) whose walls hold face `face`, when it borders them and every point of its
/// edges lies in one of them: the face is no wider than those walls, their rim. With them, the
/// distinct sets of those pairs that hold each point (see [`Leftover`]). Empty otherwise.
fn rim_of(q: &Query, face: usize, pairs: &[Pair], tol: f64) -> Result<(Vec<usize>, Vec<Vec<usize>>)> {
    let none = || (Vec::new(), Vec::new());
    let edges = face_edges(q, face);
    let mut near: Vec<usize> = Vec::new();
    for e in &edges {
        for g in q.edge_faces(*e) {
            for (i, p) in pairs.iter().enumerate() {
                if g != face && p.faces.contains(&g) && !near.contains(&i) {
                    near.push(i);
                }
            }
        }
    }
    if near.is_empty() {
        return Ok(none());
    }
    // The edges' exact points: their ends and seven between (an arc's bulge shows).
    let Some(points) = edge_points(q, face) else { return Ok(none()) };
    if points.is_empty() {
        return Ok(none());
    }
    let slack = tol * 100.0;
    let mut held_by: Vec<Vec<usize>> = Vec::new();
    for p in &points {
        let mut holders = Vec::new();
        for i in &near {
            let Some(pair) = pairs.get(*i) else { continue };
            if ms::wall_holds(&pair.wall, std::slice::from_ref(p), slack).map_err(ops_err(&format!("the rim test of face {face}")))? {
                holders.push(*i);
            }
        }
        if holders.is_empty() {
            return Ok(none());
        }
        if !held_by.contains(&holders) {
            held_by.push(holders);
        }
    }
    Ok((near, held_by))
}

/// What `q` shares, read in `to`'s coordinates; `None` when it has a curved edge.
fn in_frame(q: &Pair, to: &Plane) -> Option<Vec<Region2>> {
    let (from, to) = (frame_of(&q.frame), frame_of(to));
    let map = |lp: &Loop2| -> Option<Loop2> {
        let pts: Option<Vec<Vec2>> = lp
            .segs
            .iter()
            .map(|s| match s {
                Seg2::Line { a, .. } => {
                    let p = ms::from_frame(&from, [a.x, a.y]).ok()?;
                    let [u, v] = ms::in_frame(&to, p).ok()?;
                    Some(Vec2::new(u, v))
                }
                _ => None,
            })
            .collect();
        pts.map(|v| Loop2::polygon(&v))
    };
    q.shared
        .iter()
        .map(|r| {
            let outer = map(&r.outer)?.ccw();
            let holes = r.holes.iter().map(|h| map(h).map(|l| l.ccw().reversed())).collect::<Option<Vec<_>>>()?;
            Some(Region2 { outer, holes })
        })
        .collect()
}

/// The area two pairs' shared regions have in common (`None` when they cannot be compared).
fn shared_overlap(p: &Pair, q: &Pair, slack: f64) -> Result<Option<f64>> {
    let Some(theirs) = in_frame(q, &p.frame) else { return Ok(None) };
    let Some(ours) = in_frame(p, &p.frame) else { return Ok(None) };
    let cut = planar_regions_boolean(&ours, &theirs, BoolOp::Intersect, slack)
        .map_err(|e| DocError::Invalid(format!("midsurface: overlap of pairs {:?} and {:?}: {e}", p.faces, q.faces)))?;
    Ok(Some(cut.iter().map(|r| r.area()).sum()))
}

/// A region's outline alone, its holes filled.
fn filled(r: &Region2) -> Region2 {
    Region2 { outer: r.outer.clone(), holes: Vec::new() }
}

/// A region's holes, each as a region of its own.
fn openings(r: &Region2) -> Vec<Region2> {
    r.holes.iter().map(|h| Region2 { outer: h.ccw(), holes: Vec::new() }).collect()
}

/// Whether `p` lies in `r` and at least `margin` from each of its edges (not on its outline or a
/// hole's, where a wall's own rim and bores have their edges).
fn well_inside(r: &Region2, p: Vec2, margin: f64) -> bool {
    r.contains(p) && r.loops().flat_map(|l| l.segs.iter()).all(|s| s.point_at(s.closest_param(p)).dist(p) >= margin)
}

/// The first of `samples` (exact points of the body's edges) that lies strictly between the two
/// faces of a wall `gap` thick, more than `margin` from either, and well inside `shared` (in face
/// `a`'s frame). `mid` is the plane halfway between them; the kernel's wall test reads the two
/// halves of the wall either side of it, each `margin` short of its face. `None` when there is
/// none.
fn edge_between(samples: &[[f64; 3]], a: &Flat, mid: &OutwardPlane, gap: f64, shared: &[Region2], margin: f64) -> Option<[f64; 3]> {
    let margin = margin.min(gap * 0.25);
    let half = gap * 0.5 - margin;
    let [x, y, z] = mid.outward;
    let halves =
        [Wall::Flat { face: *mid, thickness: half }, Wall::Flat { face: OutwardPlane { point: mid.point, outward: [-x, -y, -z] }, thickness: half }];
    let frame = frame_of(&a.plane);
    samples.iter().copied().find(|s| {
        let inside = halves.iter().any(|w| ms::wall_holds(w, std::slice::from_ref(s), 0.0).unwrap_or(false));
        if !inside {
            return false;
        }
        let Ok([u, v]) = ms::in_frame(&frame, *s) else { return false };
        shared.iter().any(|r| well_inside(r, Vec2::new(u, v), margin))
    })
}

/// The pair of `a` (face `faces[0]`) and `b`, or `None` when they share no area. The sheet covers
/// what the two faces' outlines share, less the openings through both (a hole); an opening in one
/// face only (a boss's foot, a blind pocket), or in both with material between, is filled over
/// and counted in `filled_over`.
fn pair_of(look: &Look, faces: [usize; 2], a: &Flat, b: &Flat, gap: f64, mid: OutwardPlane) -> Result<Option<Pair>> {
    let Look { body, q, opts, tol, samples } = *look;
    // `b` in `a`'s coordinates.
    let Some(b_in_a) = face_region(body, q, &a.plane, b.out, faces[1], tol) else { return Ok(None) };
    let slack = tol.clamp(1e-9, 1e-4);
    let boolean = |x: &[Region2], y: &[Region2], op: BoolOp| {
        planar_regions_boolean(x, y, op, slack)
            .map_err(|e| DocError::Invalid(format!("midsurface: overlap of faces {} and {}: {e}", faces[0], faces[1])))
    };
    // The first face (not the pair's own, nor one of `skip`: the slanted bores' own faces, the
    // wall's boundary) the kernel's exact ray from `a`'s plane at `p` (in its frame) meets before
    // the partner: its depth and index, or the face it could not test.
    let between = |p: Vec2, skip: &[usize]| -> std::result::Result<Option<(f64, usize)>, usize> {
        let Ok(on_a) = ms::from_frame(&frame_of(&a.plane), [p.x, p.y]) else { return Ok(None) };
        let hits = q.ray(vec3(on_a), -a.out, tol.max(1e-6))?;
        Ok(hits
            .iter()
            .find(|(s, f, _)| *s > tol && *s < gap - tol && *f != faces[0] && *f != faces[1] && !skip.contains(f))
            .map(|(s, f, _)| (*s, *f)))
    };
    let mut notes = Vec::new();
    let outline = boolean(&[filled(&a.region)], &[filled(&b_in_a)], BoolOp::Intersect)?;
    let (holes_a, holes_b) = (openings(&a.region), openings(&b_in_a));
    let mouths = if holes_a.is_empty() || holes_b.is_empty() { Vec::new() } else { boolean(&holes_a, &holes_b, BoolOp::Intersect)? };
    // Openings in both faces are a hole only where nothing lies between them: two blind pockets
    // facing each other across a floor of material are filled over, not cut out. One ray sees one
    // point: an opening that narrows between the faces (counterbores either side of a smaller
    // bore) has edges of the body strictly between the faces well inside the mouth; it is filled
    // over and listed for review rather than cut out whole.
    //
    // A straight bore through the wall at a slant opens the two faces in two ellipses side by
    // side: what they share is not the hole the halfway plane has. The bore's own section there
    // (the exact ellipse the kernel finds) is cut out instead, and the openings it explains are
    // no openings filled over. A steep bore's two mouths may share nothing at all (a radius-1
    // bore at 60 degrees through 4 mm opens the faces about 6.9 apart, each mouth 4 long): the
    // bore is found from the faces it borders, not from its mouths.
    let mut through = Vec::new();
    let mut marks: Vec<(Mark, String)> = Vec::new();
    // Points inside the faces' openings a slanted bore explains (those openings are closed, and
    // the bore's section cut out instead).
    let mut bored: Vec<Vec2> = Vec::new();
    // The exact points of the edges of the slanted bores cut out: the wall's own boundary.
    let mut bore_points: Vec<[f64; 3]> = Vec::new();
    // The faces of the slanted bores cut out: the wall's own boundary, never between its faces.
    let mut bore_faces: Vec<usize> = Vec::new();
    let mut sections: Vec<Region2> = Vec::new();
    let (bores, unplaced) = slanted_bores(look, faces, a, b, &mid);
    for g in unplaced {
        notes.push(format!(
            "unchecked: the bore of face {g} through faces {} and {} could not be placed exactly in their halfway plane; its openings are filled over",
            faces[0], faces[1]
        ));
    }
    // A bore's own edges' exact points (its seam runs between the faces: no step in it).
    let own_points = |gs: &[usize]| -> Vec<[f64; 3]> { gs.iter().filter_map(|g| edge_points(q, *g)).flatten().collect() };
    let step_note = |at: [f64; 3]| {
        format!(
            "stepped: an opening through faces {} and {} narrows between them (an edge of the body at ({:.3}, {:.3}, {:.3})); it is filled over, not cut out",
            faces[0], faces[1], at[0], at[1], at[2]
        )
    };
    for r in &mouths {
        // The one bore behind the mouth (its section's centre in it), if just one.
        let behind: Vec<&Bore> = bores.iter().filter(|x| r.contains(x.centre)).collect();
        let bore = if let [one] = behind.as_slice() { Some(*one) } else { None };
        let cut = bore.map_or(r, |x| &x.section);
        let own = bore.map(|x| own_points(&x.faces)).unwrap_or_default();
        let others: Vec<[f64; 3]>;
        let pool = if own.is_empty() {
            samples
        } else {
            others = samples.iter().filter(|s| !own.contains(s)).copied().collect();
            others.as_slice()
        };
        match between(r.interior_point(), &[]) {
            Ok(None) => match edge_between(pool, a, &mid, gap, std::slice::from_ref(cut), tol * 100.0) {
                None => {
                    if let Some(x) = bore {
                        bored.push(r.interior_point());
                        sections.push(x.section.clone());
                        through.push(x.section.clone());
                        bore_points.extend(own);
                        bore_faces.extend(&x.faces);
                    } else {
                        through.push(r.clone());
                    }
                }
                Some(at) => {
                    let note = step_note(at);
                    marks.push((Mark::Step(at), note.clone()));
                    notes.push(note);
                }
            },
            Ok(Some(_)) => {}
            Err(f) => notes.push(format!("unchecked: face {f} could not be tested exactly for whether an opening goes through; it is filled over")),
        }
    }
    // Steep bores: no mouth shares their section's centre, and it lies within the wall. Nothing
    // but the bore itself between the faces there, and no edge of the body inside its section
    // between them: a hole, cut out as its section.
    for x in bores.iter().filter(|x| !mouths.iter().any(|r| r.contains(x.centre)) && outline.iter().any(|o| o.contains(x.centre))) {
        let own = own_points(&x.faces);
        let pool: Vec<[f64; 3]> = samples.iter().filter(|s| !own.contains(s)).copied().collect();
        match between(x.centre, &x.faces) {
            Ok(None) => match edge_between(&pool, a, &mid, gap, std::slice::from_ref(&x.section), tol * 100.0) {
                None => {
                    bored.extend(x.mouths);
                    sections.push(x.section.clone());
                    through.push(x.section.clone());
                    bore_points.extend(own);
                    bore_faces.extend(&x.faces);
                }
                Some(at) => {
                    let note = step_note(at);
                    marks.push((Mark::Step(at), note.clone()));
                    notes.push(note);
                }
            },
            // Something else lies between the faces in the bore: its openings are filled over
            // (and counted as such).
            Ok(Some(_)) => {}
            Err(f) => {
                notes.push(format!("unchecked: face {f} could not be tested exactly for whether a slanted bore goes through; it is filled over"))
            }
        }
    }
    let shared = if through.is_empty() || outline.is_empty() { outline } else { boolean(&outline, &through, BoolOp::Cut)? };
    let overlap_area: f64 = shared.iter().map(|r| r.area()).sum();
    if overlap_area <= tol * tol {
        return Ok(None);
    }
    // What both faces cover: the faces' own regions in common, or with a slanted bore's openings
    // closed and its section cut out instead.
    let both = if bored.is_empty() {
        boolean(std::slice::from_ref(&a.region), std::slice::from_ref(&b_in_a), BoolOp::Intersect)?
    } else {
        let unbored = |reg: &Region2| Region2 {
            outer: reg.outer.clone(),
            holes: reg.holes.iter().filter(|h| !bored.iter().any(|p| Region2 { outer: h.ccw(), holes: Vec::new() }.contains(*p))).cloned().collect(),
        };
        let closed = boolean(&[unbored(&a.region)], &[unbored(&b_in_a)], BoolOp::Intersect)?;
        if closed.is_empty() { closed } else { boolean(&closed, &sections, BoolOp::Cut)? }
    };
    let exact: f64 = both.iter().map(|r| r.area()).sum();
    let filled_over = if overlap_area - exact > tol * tol { overlap_area - exact } else { 0.0 };
    // Where the sheet is filled over, for a joint to take its share back (a tube's foot).
    let filled_regions = if filled_over > 0.0 && !both.is_empty() { boolean(&shared, &both, BoolOp::Cut)? } else { Vec::new() };
    let smaller = a.region.area().min(b_in_a.area()).max(f64::MIN_POSITIVE);
    let coverage = (exact / smaller).clamp(0.0, 1.0);
    let aspect = overlap_area.sqrt() / gap;
    if aspect < opts.min_aspect {
        notes.push(format!(
            "chunky: spans about {:.1} times its thickness ({:.3} mm), below {:.1}; a shell may not represent it",
            aspect, gap, opts.min_aspect
        ));
    }
    if coverage < 0.5 {
        notes.push(format!("partial: the faces overlap on only {:.0}% of the smaller one", coverage * 100.0));
    }
    // Anything solid-side between the two faces, seen from the middle of the biggest overlap?
    let biggest = shared.iter().max_by(|x, y| x.area().total_cmp(&y.area()));
    let mut blocked = false;
    if let Some(r) = biggest {
        match between(r.interior_point(), &bore_faces) {
            Ok(Some((s, f))) => {
                blocked = true;
                let note = format!("blocked: face {f} lies {s:.3} mm below face {} before the partner is reached", faces[0]);
                marks.push((Mark::FaceBlock(f), note.clone()));
                notes.push(note);
            }
            Ok(None) => {}
            Err(f) => notes.push(format!("unchecked: face {f} could not be tested for blocking exactly")),
        }
    }
    // One ray sees one point. Any other face between the two (a web under one point, a skin
    // inside) has edges there: an exact point of the body's edges strictly between the two
    // planes and well inside the shared region is material, or a void, the sheet would span. A
    // slanted bore's own edges are the wall's boundary.
    let others: Vec<[f64; 3]>;
    let pool = if bore_points.is_empty() {
        samples
    } else {
        others = samples.iter().filter(|s| !bore_points.contains(s)).copied().collect();
        others.as_slice()
    };
    if !blocked && let Some((at, note)) = edge_block(pool, a, &mid, gap, &shared, faces, tol) {
        marks.push((Mark::EdgeBlock(at), note.clone()));
        notes.push(note);
    }
    let confidence = if notes.is_empty() { Confidence::High } else { Confidence::Review };
    let point_b = face_region(body, q, &b.plane, b.out, faces[1], tol)
        .and_then(|r| ms::from_frame(&frame_of(&b.plane), [r.interior_point().x, r.interior_point().y]).ok());
    let point_a = inside_point(body, q, faces[0], Some(a), None, tol);
    let (Some(pa), Some(pb)) = (point_a, point_b) else { return Ok(None) };
    let wall = Wall::Flat { face: outward(a), thickness: gap };
    Ok(Some(Pair {
        faces,
        points: [pa, pb],
        thickness: gap,
        overlap_area,
        coverage,
        aspect,
        confidence,
        notes,
        filled_over,
        filled: filled_regions,
        marks,
        explained: Vec::new(),
        bore_points,
        mid,
        frame: a.plane,
        out: a.out,
        shared,
        wall,
        round: None,
    }))
}

/// The first of `samples` between the faces of flat pair `faces` (first face `a`, `gap` apart,
/// halfway plane `mid`) well inside `shared`, and the `blocked` note it makes.
fn edge_block(
    samples: &[[f64; 3]],
    a: &Flat,
    mid: &OutwardPlane,
    gap: f64,
    shared: &[Region2],
    faces: [usize; 2],
    tol: f64,
) -> Option<([f64; 3], String)> {
    let at = edge_between(samples, a, mid, gap, shared, tol * 100.0)?;
    let note = format!(
        "blocked: an edge of the body runs between faces {} and {} at ({:.3}, {:.3}, {:.3}), inside the wall the sheet would span",
        faces[0], faces[1], at[0], at[1], at[2]
    );
    Some((at, note))
}

/// The faces of the body that share an edge with face `f`.
fn neighbours(q: &Query, f: usize) -> Vec<usize> {
    let mut out: Vec<usize> = face_edges(q, f).into_iter().flat_map(|e| q.edge_faces(e)).filter(|g| *g != f).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A straight bore through a flat pair at a slant ([`slanted_bores`]), read in the first face's
/// frame.
struct Bore {
    /// Its section in the halfway plane: four exact conic quarters.
    section: Region2,
    /// The section's centre, on the bore's axis.
    centre: Vec2,
    /// The bore's faces (one cylinder may be split in several).
    faces: Vec<usize>,
    /// The centres of its mouths in the two faces (where its axis crosses their planes): each
    /// lies in the opening the bore makes in that face.
    mouths: [Vec2; 2],
    /// Its cylinder (of its first face), which tells its other faces.
    cylinder: CylinderFace,
}

/// The bores of straight holes through the flat pair `faces` (first face `a`, second `b`) at a
/// slant: each a cylinder face bordering both faces, its material away from its axis, that
/// crosses the halfway plane `mid` tilted from square to its axis at all (the kernel's exact
/// section; a bore square to the wall opens both faces in its own section, and keeps their
/// openings). However slight the tilt, the two mouths lie apart and what they share is not the
/// section: the circle-joint tolerance does not decide this. Found from the faces they border,
/// whether or not their two mouths share anything. The faces of one cylinder (split in several,
/// as a STEP file often keeps it: two halves along its axis, or two pieces stacked across it,
/// each bordering one face) are one bore: the same radius and axis, and so the same section
/// centre. A bore is the faces of one cylinder that together border both faces. Also the
/// cylinder faces whose section could not be placed and that border both faces, alone or with
/// a face of a cylinder of the same radius and axis direction: a refusal to say, never taken for
/// no bore.
fn slanted_bores(look: &Look, faces: [usize; 2], a: &Flat, b: &Flat, mid: &OutwardPlane) -> (Vec<Bore>, Vec<usize>) {
    let Look { body, q, tol, .. } = *look;
    let frame = frame_of(&a.plane);
    let (first, second) = (neighbours(q, faces[0]), neighbours(q, faces[1]));
    let mut candidates: Vec<usize> = first.iter().chain(&second).copied().filter(|g| !faces.contains(g)).collect();
    candidates.sort_unstable();
    candidates.dedup();
    // Each cylinder found, with which of the two faces its faces border.
    let mut found: Vec<(Bore, [bool; 2])> = Vec::new();
    // The faces whose section could not be placed, with their cylinder and the faces they border.
    let mut refused: Vec<(usize, CylinderFace, [bool; 2])> = Vec::new();
    let same = (body.size() * 1e-9).max(1e-12);
    // The same radius and axis direction (either way along it): a comparison of the faces' own
    // numbers.
    let alike = |x: &CylinderFace, c: &CylinderFace| {
        (x.radius - c.radius).abs() <= same && (near(x.axis, c.axis, 1e-9) || near(x.axis, c.axis.map(|v| -v), 1e-9))
    };
    // Where the bore's axis crosses `plane`, in `a`'s frame.
    let centre_in = |plane: &OutwardPlane, c: &CylinderFace| -> Option<Vec2> {
        let Ok(Some(PlaneCylinder::Ellipse { ellipse, .. })) = plane_meets_cylinder(plane, c.axis_point, c.axis, c.radius) else { return None };
        ms::in_frame(&frame, ellipse.centre).ok().map(|[u, v]| Vec2::new(u, v))
    };
    for g in candidates {
        let borders = [first.contains(&g), second.contains(&g)];
        let Some(bore) = round_face(body, q, g, tol) else { continue };
        let c = bore.cylinder;
        // A bore's material lies away from its axis (the kernel decided it): a slanted round
        // outline of the wall, its material toward the axis, is no hole.
        if c.material_toward_axis {
            continue;
        }
        let ellipse = match plane_meets_cylinder(mid, c.axis_point, c.axis, c.radius) {
            Ok(Some(PlaneCylinder::Ellipse { ellipse, tilted: true, .. })) => ellipse,
            Err(_) => {
                refused.push((g, c, borders));
                continue;
            }
            Ok(_) => continue,
        };
        let Ok([u, v]) = ms::in_frame(&frame, ellipse.centre) else {
            refused.push((g, c, borders));
            continue;
        };
        let centre = Vec2::new(u, v);
        // The same cylinder split in faces: the same radius and axis (either way along it), so
        // the same section, read to rounding. Two cylinders whose sections lie close are two
        // bores, whatever the tolerance asked for.
        if let Some((x, seen)) = found.iter_mut().find(|(x, _)| alike(&x.cylinder, &c) && near([x.centre.x, x.centre.y, 0.0], [u, v, 0.0], same)) {
            x.faces.push(g);
            seen[0] |= borders[0];
            seen[1] |= borders[1];
            continue;
        }
        let (Ok(quarters), Some(ma), Some(mb)) = (ellipse_in_frame(&frame, &ellipse), centre_in(&outward(a), &c), centre_in(&outward(b), &c)) else {
            refused.push((g, c, borders));
            continue;
        };
        let segs = quarters
            .iter()
            .map(|k| Seg2::Conic { a: Vec2::new(k.a[0], k.a[1]), apex: Vec2::new(k.apex[0], k.apex[1]), b: Vec2::new(k.b[0], k.b[1]), w: k.w })
            .collect();
        found.push((
            Bore { section: Region2 { outer: Loop2 { segs }, holes: Vec::new() }, centre, faces: vec![g], mouths: [ma, mb], cylinder: c },
            borders,
        ));
    }
    // A face that could not be placed is said when it borders both faces, or one while another
    // face of a cylinder like its own borders the other (the same cylinder, perhaps: not known
    // without its section, so said rather than dropped).
    let unplaced = refused
        .iter()
        .filter(|(g, c, borders)| {
            let others = found.iter().filter(|(x, _)| alike(&x.cylinder, c)).map(|(_, s)| *s);
            let more = refused.iter().filter(|(h, d, _)| h != g && alike(d, c)).map(|(_, _, s)| *s);
            let all = others.chain(more).fold(*borders, |acc, s| [acc[0] || s[0], acc[1] || s[1]]);
            all[0] && all[1]
        })
        .map(|(g, _, _)| *g)
        .collect();
    (found.into_iter().filter(|(_, [x, y])| *x && *y).map(|(bore, _)| bore).collect(), unplaced)
}

/// A mid-sheet: the part of the plane halfway between a pair of faces that the pair shares, as a
/// polygon, with its edges at the joints with other walls' sheets moved onto the line the two
/// halfway planes meet in.
#[derive(Clone, Debug)]
pub struct Sheet {
    /// The sheet already built as a body: a round wall's own face, offset to halfway. Flat sheets
    /// are built from their outline when the surface body is made.
    pub body: Option<Body>,
    /// The pair of faces it lies between.
    pub faces: [usize; 2],
    /// The wall's thickness (mm), for the shell's property.
    pub thickness: f64,
    /// The polygon's corners, in order (a curved outline's segments' start points).
    pub corners: Vec<[f64; 3]>,
    /// The outline as the shared region has it, in `frame`'s coordinates.
    pub outline: Loop2,
    /// Whether the outline has curved edges. Such a sheet is built as it is: its joints with other
    /// sheets are not extended or trimmed, and the sheet says so in its notes.
    pub curved: bool,
    /// Whether the joints left nothing of the sheet (a wall no taller than the plate it stands
    /// in): it is not built, and the walls it joins hold its material.
    pub collapsed: bool,
    /// The sheet's unit normal: toward the first face of its pair.
    pub normal: [f64; 3],
    /// The sheet's plane frame: the halfway plane, in the coordinates `holes` are read in.
    pub frame: Plane,
    /// The holes through the sheet (an opening through both faces of the pair), in `frame`'s
    /// coordinates: round ones stay round.
    pub holes: Vec<Loop2>,
    /// What the analyst should know: what was left out.
    pub notes: Vec<String>,
}

/// Whether two points agree within `tol` in every coordinate (a comparison, no geometry).
fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
}

/// The side of a polygon (`corners`, in order) that runs from `e0` to `e1`, either way, each end
/// within `tol`: its first corner's index (a comparison, no geometry).
fn edge_along(corners: &[[f64; 3]], e0: [f64; 3], e1: [f64; 3], tol: f64) -> Option<usize> {
    let count = corners.len();
    (0..count).find(|k| {
        let (Some(c0), Some(c1)) = (corners.get(*k).copied(), corners.get((*k + 1) % count).copied()) else { return false };
        (near(c0, e0, tol) && near(c1, e1, tol)) || (near(c0, e1, tol) && near(c1, e0, tol))
    })
}

/// The circle joints of flat pair `i` among `pairs`, read in its frame: each the round pair (an
/// index into the pairs read) and the circle (its centre, the halfway radius, the round wall's
/// inner and outer radii).
fn joint_circles(pairs: &[Pair], joints: &[Joint], i: usize) -> Result<Vec<(usize, JointCircle)>> {
    let Some(p) = pairs.get(i) else { return Ok(Vec::new()) };
    let frame = frame_of(&p.frame);
    let mut out = Vec::new();
    for j in joints.iter().filter(|j| j.pairs[0] == i) {
        let (JointKind::Circle { centre, radius }, Some(Wall::Round { inner, outer, .. })) = (&j.kind, pairs.get(j.pairs[1]).map(|r| r.wall)) else {
            continue;
        };
        // The halfway plane has the frame's axes: a point on it reads the same in both.
        let [u, v] = ms::in_frame(&frame, *centre).map_err(ops_err("a joint's centre"))?;
        out.push((j.pairs[1], JointCircle { centre: Vec2::new(u, v), radius: *radius, inner, outer }));
    }
    Ok(out)
}

/// A flat pair's sheet with its circle joints made: what it covers, what of it is still filled
/// over openings, the round pairs it was joined to, and those it was not joined to because the
/// flat wall does not reach all the way round them.
struct Joined {
    shared: Vec<Region2>,
    filled_over: f64,
    rounds: Vec<usize>,
    partial: Vec<usize>,
}

/// Flat pair `p`'s sheet ended on each of `circles` (each with its round pair), on the side the
/// flat wall lies: solidcore's construction (`mid_joint::join_on_circles`: a plate reaches in to
/// the circle from outside, a bore's floor out to it from inside, and only a flat wall that
/// reaches all the way round the round wall is joined to it). This names the round pairs back
/// from the circles' places.
fn joined(p: &Pair, circles: &[(usize, JointCircle)], tol: f64) -> Result<Joined> {
    let only: Vec<JointCircle> = circles.iter().map(|(_, c)| *c).collect();
    let made = join_on_circles(&p.shared, &p.filled, p.filled_over, &only, tol)
        .map_err(|e| DocError::Invalid(format!("midsurface: the joints of the sheet of faces {:?}: {e}", p.faces)))?;
    let rounds_of = |at: &[usize]| at.iter().filter_map(|k| circles.get(*k).map(|(r, _)| *r)).collect();
    Ok(Joined { rounds: rounds_of(&made.joined), partial: rounds_of(&made.partial), shared: made.shared, filled_over: made.filled_over })
}

/// Whether loop `lp` runs whole round `c`: arcs about it alone (their stored centres agreeing
/// with `c` within `slack` in each coordinate), of stored radii from `inner` to `outer`, turning
/// once in all (a comparison of the loop's own numbers, no distance or other geometry).
fn round_about(lp: &Loop2, c: Vec2, inner: f64, outer: f64, slack: f64) -> bool {
    let mut turn = 0.0;
    for s in &lp.segs {
        match s {
            Seg2::Arc { center, radius, sweep, .. }
                if (center.x - c.x).abs() <= slack && (center.y - c.y).abs() <= slack && *radius >= inner - slack && *radius <= outer + slack =>
            {
                turn += sweep.abs();
            }
            _ => return false,
        }
    }
    !lp.segs.is_empty() && (turn - std::f64::consts::TAU).abs() <= 1e-6
}

/// What a caller may ask of the sheets beyond the pairs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Build {
    /// Carry holes through both faces into the sheets (off: every sheet is filled).
    pub carry_holes: bool,
    /// Holes no larger across than this (mm) are filled over; 0 keeps all.
    pub suppress_holes_below: f64,
}

impl Default for Build {
    fn default() -> Build {
        Build { carry_holes: true, suppress_holes_below: 0.0 }
    }
}

/// [`sheets_with`] with the default [`Build`]: holes carried, none suppressed.
pub fn sheets(body: &Body, pairs: &[Pair]) -> Result<Vec<Sheet>> {
    sheets_with(body, pairs, &Build::default())
}

/// A round sheet's ends `ends` in the groups one extension each carries: a distance and the
/// points on the edges it moves. The edges of one end (and of both ends, when as far) go
/// together, but only when their distances agree within `tol`, the joint tolerance, so each end
/// reaches its own plane to within it (ends 2 and 2.001 mm short of theirs are carried apart).
fn carried_together(mut ends: Vec<RoundEnd>, tol: f64) -> Vec<(f64, Vec<[f64; 3]>)> {
    let mut groups = Vec::new();
    while let Some(first) = ends.first().copied() {
        let (now, rest): (Vec<RoundEnd>, Vec<RoundEnd>) = ends.into_iter().partition(|x| (x.distance - first.distance).abs() <= tol);
        ends = rest;
        groups.push((first.distance, now.iter().map(|x| x.at).collect()));
    }
    groups
}

/// Round pair `round`'s sheet `made` with its ends (among `ends`) carried along its axis to the
/// halfway planes of the flat walls they meet, one extension per distance
/// ([`carried_together`]): the sheet, its notes, and the flat pairs whose joint with it was not
/// made on the round side, with why (in words, for the flat sheet's note).
///
/// The flat wall an end meets is the one whose sheet was joined to the round wall (`joined_to`:
/// (flat pair, round pair), the kernel's `join_on_circles` found a loop of that sheet running
/// round it), never merely the first pair holding the face the wall stands on: a plate stepped
/// underneath is two flat pairs sharing its top, and only the one under the wall reaches round
/// it. An end two joined flat walls both claim is carried to neither. An extension is kept only
/// when the kernel finds a rim of the extended sheet lying whole on each flat wall's halfway plane
/// ([`rim_on`]); otherwise the sheet keeps its end and the joint is reported not made, and
/// [`sheets_with`] then builds that flat sheet without the joint too.
fn carry_ends(
    mut made: Body,
    ends: &[RoundEnd],
    pairs: &[Pair],
    round: usize,
    joined_to: &[(usize, usize)],
    tol: f64,
) -> (Body, Vec<String>, Vec<(usize, String)>) {
    let mut notes = Vec::new();
    let mut missed: Vec<(usize, String)> = Vec::new();
    if !matches!(pairs.get(round).map(|p| p.wall), Some(Wall::Round { .. })) {
        return (made, notes, missed);
    }
    let candidates: Vec<RoundEnd> = ends.iter().filter(|x| x.round == round && joined_to.contains(&(x.flat, round))).copied().collect();
    let (clear, torn): (Vec<RoundEnd>, Vec<RoundEnd>) =
        candidates.iter().copied().partition(|x| !candidates.iter().any(|y| y.flat != x.flat && near(y.at, x.at, tol * 100.0)));
    let mut miss = |flat: usize, why: String| {
        if !missed.iter().any(|(f, _)| *f == flat) {
            missed.push((flat, why));
        }
    };
    for x in &torn {
        miss(
            x.flat,
            "the sheets of two flat walls run round the round wall at the same end, so which halfway plane its sheet ends on is not decided (it keeps its own end)".to_string(),
        );
    }
    for (distance, at) in carried_together(clear.clone(), tol) {
        let mut flats: Vec<usize> = Vec::new();
        for x in clear.iter().filter(|x| at.contains(&x.at)) {
            if !flats.contains(&x.flat) {
                flats.push(x.flat);
            }
        }
        let points: Vec<Vec3> = at.into_iter().map(vec3).collect();
        let opts = ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::Distance(distance), neighbours: true, angle: 0.0 };
        match extend_surface(&made, &points, &opts) {
            Ok(longer) if flats.iter().all(|f| pairs.get(*f).is_some_and(|p| rim_on(&longer, &p.mid, tol))) => made = longer,
            Ok(_) => {
                notes.push(format!(
                    "a joint with a flat wall was not made: the end carried {distance:.3} mm along the axis does not lie on the flat wall's halfway plane, so it keeps its own end"
                ));
                for f in &flats {
                    miss(
                        *f,
                        format!(
                            "the round sheet's end, carried {distance:.3} mm along its axis, does not lie on this sheet's halfway plane (it keeps its own end)"
                        ),
                    );
                }
            }
            Err(e) => {
                notes.push(format!(
                    "a joint with a flat wall was not made: the end could not be carried {distance:.3} mm along the axis to the flat wall's halfway plane ({e})"
                ));
                for f in &flats {
                    miss(
                        *f,
                        format!("the round sheet's end could not be carried {distance:.3} mm along its axis to this sheet's halfway plane ({e})"),
                    );
                }
            }
        }
    }
    (made, notes, missed)
}

/// Whether an open edge of sheet `sheet` (its rim) is a circle lying whole within `tol` of
/// `plane`: the kernel's exact bound (`mid_joint::rim_on_plane`), no points sampled. A rim the
/// kernel cannot read (input it refuses) does not count as on the plane: the end is not carried.
fn rim_on(sheet: &Body, plane: &OutwardPlane, tol: f64) -> bool {
    rim_on_plane(sheet.record(), plane, tol).is_ok_and(|on| on)
}

/// The widest a hole is: the largest distance between two points of its outline, whatever way
/// it is turned (a slot at 45 degrees is as long as the same slot along an axis). Straight edges
/// are exact; arcs are read at a ten-thousandth of the hole's size.
fn hole_size(h: &Loop2, tol: f64) -> f64 {
    let rough = extent(&Region2 { outer: h.clone(), holes: Vec::new() }, tol).map_or(0.0, |(x, y)| (x[1] - x[0]).max(y[1] - y[0]));
    let pts = h.polyline((rough * 1e-4).max(tol));
    let pts: Vec<Vec2> = pts.iter().copied().collect();
    pts.iter().enumerate().flat_map(|(i, p)| pts.iter().skip(i + 1).map(move |q| p.dist(*q))).fold(0.0, f64::max)
}

/// The mid-sheets of `pairs` (a choice among an [`Analysis`]'s pairs), joined: where a solid edge
/// joins faces of two different pairs and lies along one of the sheets' edges, that edge is moved
/// onto the line the two halfway planes meet in (the sheet grows at an inside corner, and is
/// trimmed where it ran past). Where a flat wall square to a round wall's axis meets it, the two
/// are joined on the circle their halfway surfaces meet in ([`JointKind::Circle`]).
pub fn sheets_with(body: &Body, pairs: &[Pair], build: &Build) -> Result<Vec<Sheet>> {
    sheets_carried(body, pairs, build, carry_ends)
}

/// The type of [`carry_ends`].
type Carry = fn(Body, &[RoundEnd], &[Pair], usize, &[(usize, usize)], f64) -> (Body, Vec<String>, Vec<(usize, String)>);

/// [`sheets_with`], the round sheets' ends carried by `carry` ([`carry_ends`]; a test gives one
/// that misses the plane, to see both sheets keep their own edges).
fn sheets_carried(body: &Body, pairs: &[Pair], build: &Build, carry: Carry) -> Result<Vec<Sheet>> {
    Ok(make_sheets(body, pairs, build, Run::Build(carry))?.0.into_iter().map(|(_, s)| s).collect())
}

/// How [`make_sheets`] runs.
#[derive(Clone, Copy)]
enum Run {
    /// A build: the round sheets made and their ends carried by the [`Carry`] given, and the first
    /// refusal ends it.
    Build(Carry),
    /// A survey for [`flat_joints`]: no round sheet is made (a round sheet is never moved by a
    /// flat joint), and a flat joint the kernel refuses to make is recorded with why while the
    /// others are made.
    Survey,
}

/// What the joints between flat walls did ([`join_flat`]).
#[derive(Default)]
struct FlatJoining {
    /// For each two flat pairs that meet (owner, other): whether the owner's sheet was joined to
    /// the other's along some edge.
    meets: Vec<(usize, usize, bool)>,
    /// Each two flat pairs whose sheets were tried on an edge, once, with the line their halfway
    /// planes meet in.
    tried: Vec<(Line, usize, usize)>,
    /// In a survey: the joints the kernel refused, (pair, pair, why), the lower index first, each
    /// two pairs once, in the order the survey met them (a build fails at the first instead).
    failed: Vec<(usize, usize, String)>,
    /// The flat pairs whose sheet is said not to be joined to another flat pair it meets, (owner,
    /// other), each once ([`unjoined`]): the build's note on the owner's sheet.
    unjoined: Vec<(usize, usize)>,
}

impl FlatJoining {
    /// The kernel refused the joint of pairs `a` and `b` (`why`): recorded the lower index first,
    /// unless those two pairs are recorded already (seen on another edge, either way round).
    fn refused(&mut self, a: usize, b: usize, why: String) {
        let (lo, hi) = (a.min(b), a.max(b));
        if !self.failed.iter().any(|(x, y, _)| (*x, *y) == (lo, hi)) {
            self.failed.push((lo, hi, why));
        }
    }
}

/// The sheets of `pairs`, each with its pair (an index into `pairs`), and what their flat joints
/// did: the build ([`Run::Build`]) or the survey [`flat_joints`] reads ([`Run::Survey`]).
fn make_sheets(body: &Body, pairs: &[Pair], build: &Build, run: Run) -> Result<(Vec<(usize, Sheet)>, FlatJoining)> {
    let bad = |m: String| DocError::Invalid(format!("midsurface: {m}"));
    if body.is_mesh() {
        return Err(bad("a mesh body has no exact faces to join".into()));
    }
    if !(build.suppress_holes_below.is_finite() && build.suppress_holes_below >= 0.0) {
        return Err(bad("the size below which holes are filled must be a finite number, zero or more".into()));
    }
    let n = body.face_count();
    if let Some(p) = pairs.iter().find(|p| p.faces.iter().any(|f| *f >= n) || p.faces[0] == p.faces[1]) {
        return Err(bad(format!("the pair of faces {:?} is not a pair of this body's {n} faces", p.faces)));
    }
    let tol = (body.size() * 1e-6).max(1e-6);
    let matching = tol * 100.0;
    let q = Query::new(body.record());
    // Where flat walls meet round ones: the circles their sheets are joined on, and the round
    // sheets' ends carried there.
    let (joints, ends) = round_joints(body, &q, pairs);
    // The circle joints each flat sheet's loops were moved onto: (flat pair, round pair).
    let mut circled: Vec<(usize, usize)> = Vec::new();
    // The joints whose round side was not made, with why: (flat pair, round pair, why). The round
    // sheet's end was not carried to the flat wall's halfway plane, so the flat sheet is built
    // without that joint too: both keep their own edges there, as the report says.
    let mut missed: Vec<(usize, usize, String)> = Vec::new();
    // The flat sheets' circle joints are made before any round sheet is built: a round sheet's
    // end is not carried to a flat wall that does not reach all the way round it (those are
    // `partial`: (flat pair, round pair)), nor to one whose sheet has no loop round it (two flat
    // pairs sharing the face the round wall stands on: only the one under the wall is joined).
    // `joined_to` are the joints made on the flat side: (flat pair, round pair). Then the round
    // sheets are built and their ends carried. A joint whose end was not carried is taken out of
    // the flat sheet's circles and both are made again; each time round at least one more joint
    // is left out, so this ends (at the latest when no circle joint is left). A round sheet's
    // notes are kept from every time round: once its end is left out, it is not tried again.
    let mut round_notes: Vec<Vec<String>> = vec![Vec::new(); pairs.len()];
    let (mut joins, partial, mut rounds) = loop {
        let mut joins: Vec<Option<(Vec<(usize, JointCircle)>, Joined)>> = Vec::with_capacity(pairs.len());
        let mut partial: Vec<(usize, usize)> = Vec::new();
        let mut joined_to: Vec<(usize, usize)> = Vec::new();
        for (i, p) in pairs.iter().enumerate() {
            if p.round.is_some() {
                joins.push(None);
                continue;
            }
            let mut circles = joint_circles(pairs, &joints, i)?;
            circles.retain(|(r, _)| !missed.iter().any(|(f, m, _)| *f == i && m == r));
            let made = joined(p, &circles, tol)?;
            partial.extend(made.partial.iter().map(|r| (i, *r)));
            joined_to.extend(made.rounds.iter().map(|r| (i, *r)));
            joins.push(Some((circles, made)));
        }
        let mut rounds: Vec<Option<Sheet>> = (0..pairs.len()).map(|_| None).collect();
        let mut fresh: Vec<(usize, usize, String)> = Vec::new();
        for (i, p) in pairs.iter().enumerate() {
            let Some(round) = &p.round else { continue };
            let Run::Build(carry) = run else { continue };
            // The faces cover different parts of the wall: the outer face's offset would add the
            // parts with no inner face. Not built (`report` names its faces), even when accepted.
            if !round.whole {
                continue;
            }
            // The offset carries every hole of the sheet face: holes cannot be filled over yet.
            if round.holes > 0 && (!build.carry_holes || build.suppress_holes_below > 0.0) {
                return Err(bad(format!(
                    "the round wall of faces {:?} has {} holes, and holes in a round wall cannot be filled over yet: build it with holes carried and none suppressed, or leave the pair out",
                    p.faces, round.holes
                )));
            }
            // The sheet face of the round wall, taken halfway into the material: a cylinder stays
            // a cylinder.
            let made = offset_surface(body, &[round.sheet_face], -(p.thickness * 0.5), 1e-3)
                .map_err(|e| bad(format!("the round wall of faces {:?}: {e}", p.faces)))?;
            // Its ends at flat walls square to its axis, carried along the axis (the cylinder
            // continued, exactly) to their halfway planes ([`carry_ends`]).
            let (made, notes, not_reached) = carry(made, &ends, pairs, i, &joined_to, tol);
            fresh.extend(
                not_reached.into_iter().filter(|(flat, _)| !missed.iter().any(|(f, r, _)| f == flat && *r == i)).map(|(flat, why)| (flat, i, why)),
            );
            let notes = match round_notes.get_mut(i) {
                Some(kept) => {
                    for n in notes {
                        if !kept.contains(&n) {
                            kept.push(n);
                        }
                    }
                    kept.clone()
                }
                None => notes,
            };
            if let Some(slot) = rounds.get_mut(i) {
                *slot = Some(Sheet {
                    body: Some(made),
                    faces: p.faces,
                    thickness: p.thickness,
                    corners: Vec::new(),
                    outline: Loop2::default(),
                    curved: true,
                    collapsed: false,
                    normal: [0.0, 0.0, 0.0],
                    frame: Plane::XY,
                    holes: Vec::new(),
                    notes,
                });
            }
        }
        if fresh.is_empty() {
            break (joins, partial, rounds);
        }
        missed.extend(fresh);
    };
    // One polygon per piece a pair shares.
    let mut built: Vec<(usize, Sheet)> = Vec::new();
    for (i, p) in pairs.iter().enumerate() {
        if p.round.is_some() {
            if let Some(sheet) = rounds.get_mut(i).and_then(Option::take) {
                built.push((i, sheet));
            }
            continue;
        }
        // The halfway plane has the first face's axes; its origin is the first face's dropped
        // onto it, so the holes' and the outline's coordinates are the same there.
        let origin = ms::onto_plane(&p.mid, array(p.frame.origin)).map_err(ops_err("the halfway plane"))?;
        let frame = Plane { origin: vec3(origin), x: p.frame.x, y: p.frame.y };
        let sheet_frame = frame_of(&frame);
        let Some((circles, Joined { shared, filled_over, rounds, .. })) = joins.get_mut(i).and_then(Option::take) else { continue };
        circled.extend(rounds.into_iter().map(|r| (i, r)));
        for region in &shared {
            let mut corners = Vec::new();
            let mut curved = false;
            for seg in &region.outer.segs {
                curved |= !matches!(seg, Seg2::Line { .. });
                let a = seg.start();
                corners.push(ms::from_frame(&sheet_frame, [a.x, a.y]).map_err(ops_err("a sheet's corner"))?);
            }
            let mut notes = Vec::new();
            // A round outline about a joined wall (a bore's floor, a cup's bottom) is the joint.
            let joined_outline = circles.iter().any(|(_, c)| round_about(&region.outer, c.centre, c.radius, c.radius, matching));
            if curved && !joined_outline {
                notes.push("its outline has curved edges: its joints with other sheets are not extended or trimmed".to_string());
            }
            let mut holes = Vec::new();
            let mut dropped = 0;
            for h in &region.holes {
                // A hole round a joined wall is the joint, never filled.
                if circles.iter().any(|(_, c)| round_about(h, c.centre, c.radius, c.radius, matching)) {
                    holes.push(h.clone());
                    continue;
                }
                // With no size asked for, every hole is kept without measuring it.
                if build.carry_holes && (build.suppress_holes_below <= 0.0 || hole_size(h, tol) > build.suppress_holes_below) {
                    holes.push(h.clone());
                } else {
                    dropped += 1;
                }
            }
            if dropped > 0 {
                notes.push(format!("{dropped} holes were filled over, as asked"));
            }
            if filled_over > 0.0 {
                notes.push(format!(
                    "filled over {:.1} mm² of openings that do not go straight through (in one face only, or closed or narrowing between the faces: a boss, rib, pocket or counterbore stands there): model that part separately",
                    filled_over
                ));
            }
            built.push((
                i,
                Sheet {
                    body: None,
                    faces: p.faces,
                    thickness: p.thickness,
                    corners,
                    normal: p.mid.outward,
                    frame,
                    outline: region.outer.clone(),
                    curved,
                    collapsed: false,
                    holes,
                    notes,
                },
            ));
        }
    }
    // The joints: solid edges between faces of two pairs. Each edge is matched against the
    // sheets' corners as they were before any joint moved them (at a corner where three walls
    // meet, the first joint moves the corner the second's edge ends at); the move is made on the
    // corners as they are now, at the same place (a move keeps the number of corners).
    let FlatPass { original, mut joining } = join_flat(body, &q, pairs, &mut built, matching, matches!(run, Run::Survey))?;
    // A wall no taller than the plate it stands in (a rib between slots) has both its edges moved
    // onto the plate's halfway line: nothing is left of it, and the plate already holds that
    // material. Only a sheet a joint moved: a small plate no joint touched keeps its sheet.
    for ((_, sheet), before) in built.iter_mut().zip(&original) {
        if !sheet.curved && sheet.corners != *before && ms::polygon_area(&sheet.corners).map_err(ops_err("a sheet's area"))? <= matching * matching {
            sheet.collapsed = true;
            sheet.notes.push("its edges met on the joint lines: it lies within the walls it joins and is absorbed into them".to_string());
        }
    }
    // Never silent: a flat wall meeting a round one at an angle that is not joined keeps its own
    // edge there, and says why; so does the first of two round walls that meet.
    for j in &joints {
        let [flat, round] = j.pairs;
        // A flat pair sharing its face with another flat pair that was joined to this round wall
        // (a plate stepped underneath, the wall standing over the other step): the wall stands on
        // the other pair's part of the face, not on this one's.
        let elsewhere = || {
            let Some(mine) = pairs.get(flat) else { return false };
            circled
                .iter()
                .any(|(o, r)| *r == round && *o != flat && pairs.get(*o).is_some_and(|other| other.faces.iter().any(|f| mine.faces.contains(f))))
        };
        let why = match &j.kind {
            JointKind::Tangent => continue,
            // Made on both sides only when the round sheet's end reached the flat wall's plane.
            JointKind::Circle { .. } => match missed.iter().find(|(f, r, _)| *f == flat && *r == round) {
                Some((_, _, why)) => why.clone(),
                None if circled.contains(&(flat, round)) => continue,
                None if partial.contains(&(flat, round)) => {
                    "the flat wall does not reach all the way round the round wall, so joining would carry this sheet past its own outline (each sheet keeps its own edge there)".to_string()
                }
                None if elsewhere() => continue,
                None => "no loop of this sheet runs whole round the round wall (only a hole or an outline all the way round it is moved onto the joint's circle yet)".to_string(),
            },
            JointKind::Open(why) => why.clone(),
        };
        let Some(round_faces) = pairs.get(round).map(|p| p.faces) else { continue };
        for (_, sheet) in built.iter_mut().filter(|(i, s)| *i == flat && !s.collapsed) {
            sheet.notes.push(format!("a joint with the round wall of faces {round_faces:?} was not made: {why}"));
        }
    }
    // Never silent: a wall that meets another but whose sheet was joined to it along no edge (a
    // wall absorbed into the other needs no joint of its own).
    joining.unjoined = unjoined(&joining.meets, &built);
    for (owner, other) in &joining.unjoined {
        let Some(theirs) = pairs.get(*other).map(|p| p.faces) else { continue };
        if let Some((_, sheet)) = built.iter_mut().find(|(i, s)| i == owner && !s.curved && !s.collapsed) {
            sheet.notes.push(unjoined_note(theirs));
        }
    }
    Ok((built, joining))
}

/// The build's note on a flat sheet joined along no edge to the sheet of faces `theirs` it meets
/// ([`unjoined`]); [`flat_joints`] gives the same words as a joint's warning.
fn unjoined_note(theirs: [usize; 2]) -> String {
    format!("a joint with the sheet of faces {theirs:?} was not made: no edge of this sheet lies along it, so the two sheets may not meet")
}

/// Why [`flat_joints`] lists two flat pairs not joined when the build moved their sheets onto the
/// line their halfway planes meet in, or tried to, and gives no warning, but the sheets share no
/// stretch of that line.
const NO_STRETCH: &str = "the two sheets share no stretch of the line their halfway planes meet in, so no joint is made there";

/// Puts the build's note of each joint not made in `unjoined` (owner, other) on every joint made
/// in `out` that holds both pairs, as its warning: the note word for word, after the faces of the
/// owner's sheet it is on (`faces` gives a pair's faces). Returns the ones no joint made holds.
fn warn_unjoined(out: &mut [FlatJoint], unjoined: &[(usize, usize)], faces: impl Fn(usize) -> Option<[usize; 2]>) -> Vec<(usize, usize)> {
    let mut lone = Vec::new();
    for (owner, other) in unjoined {
        let (Some(mine), Some(theirs)) = (faces(*owner), faces(*other)) else {
            lone.push((*owner, *other));
            continue;
        };
        let said = format!("on the sheet of faces {mine:?}: {}", unjoined_note(theirs));
        let mut on_line = false;
        for j in out.iter_mut().filter(|j| j.pairs.contains(owner) && j.pairs.contains(other)) {
            if let FlatJointKind::Made { warning, .. } = &mut j.kind {
                on_line = true;
                *warning = Some(match warning.take() {
                    Some(before) => format!("{before}; {said}"),
                    None => said.clone(),
                });
            }
        }
        if !on_line {
            lone.push((*owner, *other));
        }
    }
    lone
}

/// The two pairs of each joint in `tried`, the lower index first, each two once, whose sheets
/// both stand (`stands`) but that no entry of `listed` holds both of: their sheets share no
/// stretch of the line, and the build says nothing about them.
fn unlisted(tried: &[(Line, usize, usize)], listed: &[FlatJoint], stands: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (_, a, b) in tried {
        let (lo, hi) = ((*a).min(*b), (*a).max(*b));
        if stands(lo) && stands(hi) && !out.contains(&(lo, hi)) && !listed.iter().any(|j| j.pairs.contains(&lo) && j.pairs.contains(&hi)) {
            out.push((lo, hi));
        }
    }
    out
}

/// The pairs whose sheets stand (a flat sheet the joints did not absorb) among `built`.
fn standing(built: &[(usize, Sheet)], i: usize) -> bool {
    built.iter().any(|(j, s)| *j == i && !s.curved && !s.collapsed)
}

/// The flat pairs `meets` (owner, other, joined) says are not joined to another flat pair they
/// meet, (owner, other), each once: both sheets stand ([`standing`]; a wall absorbed into the
/// other needs no joint of its own) and the owner's sheet was joined to the other's along no
/// edge. The build names each on the owner's sheet.
fn unjoined(meets: &[(usize, usize, bool)], built: &[(usize, Sheet)]) -> Vec<(usize, usize)> {
    meets.iter().filter(|(o, w, joined)| !joined && standing(built, *o) && standing(built, *w)).map(|(o, w, _)| (*o, *w)).collect()
}

/// What [`join_flat`] did: the sheets' corners as they were before any flat joint moved them,
/// and what the joints did.
struct FlatPass {
    original: Vec<Vec<[f64; 3]>>,
    joining: FlatJoining,
}

/// Edge `k` of the sheet `sheet` (its corners `before` any joint moved it) moved onto `joint`,
/// unless an earlier joint closed the sheet up; whether the sheet is joined there.
fn join_side(sheet: &mut Sheet, before: &[[f64; 3]], k: usize, joint: &Line, matching: f64) -> Result<bool> {
    let bad = |m: String| DocError::Invalid(format!("midsurface: {m}"));
    // A sheet its earlier joints already closed up (a rib as tall as the plate) has no edge left
    // to move: it is absorbed, and needs no more joints.
    if sheet.corners != *before && ms::polygon_area(&sheet.corners).map_err(ops_err("a sheet's area"))? <= matching * matching {
        return Ok(true);
    }
    let moved =
        move_edge_onto_line(&sheet.corners, k, joint).map_err(|e| bad(format!("moving an edge of the sheet of faces {:?}: {e}", sheet.faces)))?;
    Ok(match moved {
        Some(moved) => {
            sheet.corners = moved;
            true
        }
        None => false,
    })
}

/// The joints between flat walls: solid edges between faces of two flat pairs. Each edge is
/// matched against the sheets' corners as they were before any joint moved them (at a corner
/// where three walls meet, the first joint moves the corner the second's edge ends at); the move
/// is made on the corners as they are now, at the same place (a move keeps the number of
/// corners). In a `survey` a joint the kernel refuses is recorded and the others are made; in a
/// build the refusal is the error.
fn join_flat(body: &Body, q: &Query, pairs: &[Pair], built: &mut [(usize, Sheet)], matching: f64, survey: bool) -> Result<FlatPass> {
    let bad = |m: String| DocError::Invalid(format!("midsurface: {m}"));
    let original: Vec<Vec<[f64; 3]>> = built.iter().map(|(_, s)| s.corners.clone()).collect();
    let mut out = FlatJoining::default();
    for e in 0..body.record().edges.len() {
        let on = q.edge_faces(e);
        let [fa, fb] = on.as_slice() else { continue };
        let ends = q.edge_interval(e).and_then(|[t0, t1]| Some((q.edge_at(e, t0)?.0, q.edge_at(e, t1)?.0)));
        // Whether flat pair `i`'s sheet, as it was before any joint, has an edge along this one
        // seen on its halfway plane.
        let runs_along = |i: usize| {
            let (Some(p), Some((p0, p1))) = (pairs.get(i), ends) else { return false };
            let (Ok(e0), Ok(e1)) = (ms::onto_plane(&p.mid, array(p0)), ms::onto_plane(&p.mid, array(p1))) else { return false };
            p.round.is_none()
                && built.iter().zip(&original).any(|((j, s), before)| *j == i && !s.curved && edge_along(before, e0, e1, matching).is_some())
        };
        // The pairs holding a face. A face in several (a skin split by the walls behind it): the
        // ones whose sheets run along the edge meet there, whatever the pairs' order; the others
        // cover another part of the face. When none does, each is tried, and says so.
        let owners = |f: &usize| -> Vec<usize> {
            let all: Vec<usize> = pairs.iter().enumerate().filter(|(_, p)| p.faces.contains(f)).map(|(i, _)| i).collect();
            if all.len() < 2 {
                return all;
            }
            let along: Vec<usize> = all.iter().copied().filter(|i| runs_along(*i)).collect();
            if along.is_empty() { all } else { along }
        };
        let (side_a, side_b) = (owners(fa), owners(fb));
        for (ia, ib) in side_a.iter().flat_map(|ia| side_b.iter().map(move |ib| (*ia, *ib))) {
            if ia == ib {
                continue;
            }
            let (Some(pa), Some(pb)) = (pairs.get(ia), pairs.get(ib)) else { continue };
            // A flat wall meeting a round one is joined (or said not to be) by its joint above.
            if pa.round.is_some() || pb.round.is_some() {
                continue;
            }
            let joint = match planes_meeting(&pa.mid, &pb.mid) {
                Ok(joint) => joint,
                Err(e) if survey => {
                    out.refused(ia, ib, format!("where their halfway planes meet could not be read: {e}"));
                    continue;
                }
                Err(e) => return Err(bad(format!("joint of pairs {ia} and {ib}: {e}"))),
            };
            let Some(joint) = joint else { continue };
            let Some((p0, p1)) = ends else { continue };
            if !out.tried.iter().any(|(_, x, y)| (*x, *y) == (ia, ib) || (*x, *y) == (ib, ia)) {
                out.tried.push((joint, ia, ib));
            }
            for (owner_index, other, plane) in [(ia, ib, &pa.mid), (ib, ia, &pb.mid)] {
                let mut joined = false;
                // The edge seen on this pair's halfway plane.
                if let (Ok(e0), Ok(e1)) = (ms::onto_plane(plane, array(p0)), ms::onto_plane(plane, array(p1))) {
                    for ((_, sheet), before) in built.iter_mut().zip(&original).filter(|((i, s), _)| *i == owner_index && !s.curved) {
                        if before.len() != sheet.corners.len() {
                            continue;
                        }
                        let Some(k) = edge_along(before, e0, e1, matching) else { continue };
                        match join_side(sheet, before, k, &joint, matching) {
                            Ok(made) => joined |= made,
                            Err(e) if survey => out.refused(ia, ib, e.to_string()),
                            Err(e) => return Err(e),
                        }
                    }
                }
                match out.meets.iter_mut().find(|(o, w, _)| *o == owner_index && *w == other) {
                    Some(slot) => slot.2 |= joined,
                    None => out.meets.push((owner_index, other, joined)),
                }
            }
        }
    }
    Ok(FlatPass { original, joining: out })
}

/// The joints a build of every pair of `analysis` (as `include_review_pairs` builds) makes
/// between flat walls, and those it does not make, with why. They are read from the build's own
/// joining ([`make_sheets`] as a survey: the same sheets, the same edges moved onto the same
/// lines; no round sheet is made, as no flat joint moves one), and each joint line from the sheets
/// the build leaves (the kernel's `mid_joint::joint_lines`: its two ends and how the walls meet).
/// A joint the kernel refuses to make fails the whole build: then every flat joint is listed not
/// made, each two pairs once with the lower index first, the first refusal with the build's
/// error. A joint the build makes is listed made whatever the angle between the walls; one it
/// does not make between walls not square to each other says they meet at a slant (the build
/// does not make every such joint yet, issue #24285). The build's note of a joint not made is
/// the warning of every joint made that holds both its pairs. Two standing sheets the build
/// moved onto a line but that share no stretch of it are listed not made. A build of fewer pairs makes only the
/// joints between the pairs it builds, and their ends may then lie elsewhere.
pub fn flat_joints(body: &Body, analysis: &Analysis) -> Vec<FlatJoint> {
    let pairs = &analysis.pairs;
    let (built, joining) = match make_sheets(body, pairs, &Build::default(), Run::Survey) {
        Ok(made) => made,
        Err(e) => {
            return meeting_anywhere(body, pairs, &format!("the build fails before it joins flat walls ({e}), so no joint between them is made"));
        }
    };
    // A joint not made, `a` and `b` in the order given. Walls not square to each other: the build
    // does not make every joint of walls meeting at a slant yet (#24285), and the entry says so.
    let open = |a: usize, b: usize, why: String| {
        let slant = pairs.get(a).zip(pairs.get(b)).map(|(pa, pb)| planes_angle(&pa.mid, &pb.mid));
        let why = match slant {
            Some(Ok(angle)) if !angle.square => format!(
                "the walls meet at a slant ({:.1} degrees, not square), where the build does not make every joint yet (issue #24285); {why}",
                angle.angle.to_degrees()
            ),
            Some(Err(e)) => format!("the angle between the walls could not be read ({e}); {why}"),
            _ => why,
        };
        FlatJoint { pairs: vec![a, b], kind: FlatJointKind::Open(why) }
    };
    // The build stops at the first joint the kernel refuses: no joint is made at all. Each two
    // pairs once, the lower index first; the first holds the build's error.
    if let Some((fa, fb, _)) = joining.failed.first() {
        let stops = format!("not made: the build fails at the joint of pairs {fa} and {fb}, so no joint is made");
        let mut out: Vec<FlatJoint> = joining
            .failed
            .iter()
            .enumerate()
            .map(|(n, (a, b, why))| match n {
                0 => open(*a, *b, format!("the build fails here: {why}")),
                _ => open(*a, *b, format!("{stops} (this joint is refused too: {why})")),
            })
            .collect();
        for (_, a, b) in &joining.tried {
            let (lo, hi) = (*a.min(b), *a.max(b));
            if !out.iter().any(|j| j.pairs == [lo, hi]) {
                out.push(open(lo, hi, stops.clone()));
            }
        }
        return out;
    }
    // The flat sheets the joints left standing, each with its pair, as the kernel reads them.
    let mut on: Vec<SheetOnPlane> = Vec::new();
    let mut of_pair: Vec<usize> = Vec::new();
    let mut index: Vec<Option<usize>> = Vec::with_capacity(built.len());
    for (i, s) in &built {
        match pairs.get(*i) {
            Some(p) if !s.curved && !s.collapsed && s.corners.len() >= 3 => {
                index.push(Some(on.len()));
                on.push(SheetOnPlane { corners: s.corners.clone(), plane: p.mid });
                of_pair.push(*i);
            }
            _ => index.push(None),
        }
    }
    let meetings: Vec<Meeting> = joining
        .tried
        .iter()
        .map(|(line, a, b)| Meeting {
            line: *line,
            sheets: built.iter().zip(&index).filter(|((i, _), _)| i == a || i == b).filter_map(|(_, k)| *k).collect(),
        })
        .collect();
    let lines = match joint_lines(&on, &meetings) {
        Ok(lines) => lines,
        Err(e) => return meeting_anywhere(body, pairs, &format!("where the sheets meet could not be read ({e})")),
    };
    let mut out: Vec<FlatJoint> = lines
        .into_iter()
        .map(|l| {
            let mut on_line: Vec<usize> = l.sheets.iter().filter_map(|s| of_pair.get(*s).copied()).collect();
            on_line.sort_unstable();
            on_line.dedup();
            FlatJoint { pairs: on_line, kind: FlatJointKind::Made { meet: l.meet, ends: l.ends, warning: None } }
        })
        .collect();
    // The build's notes of joints not made: on every joint line both pairs are on (a floor the
    // line runs across, whose sheet has no edge there), the build's warning about it, word for
    // word; otherwise a joint not made.
    for (owner, other) in warn_unjoined(&mut out, &joining.unjoined, |i| pairs.get(i).map(|p| p.faces)) {
        out.push(open(
            owner,
            other,
            "no edge of the first pair's sheet lies along the second's, so the build leaves it its own edge there and says the joint was not made (the two sheets may not meet)".to_string(),
        ));
    }
    // Two walls the build joined on both sides whose sheets share no stretch of the line: not
    // joined, though the build says nothing.
    for (a, b) in unlisted(&joining.tried, &out, |i| standing(&built, i)) {
        out.push(open(a, b, NO_STRETCH.to_string()));
    }
    out
}

/// Every two flat pairs of `pairs` whose faces meet on an edge of `body` (pairs sharing a face
/// are one wall split by others, not two meeting), each once, lower index first, not joined for
/// `why`: what [`flat_joints`] lists when it cannot read the build's joints.
fn meeting_anywhere(body: &Body, pairs: &[Pair], why: &str) -> Vec<FlatJoint> {
    let q = Query::new(body.record());
    let mut out: Vec<FlatJoint> = Vec::new();
    for e in 0..body.record().edges.len() {
        let on = q.edge_faces(e);
        let [fa, fb] = on.as_slice() else { continue };
        for (ia, pa) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(fa)) {
            for (ib, pb) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(fb)) {
                let key = vec![ia.min(ib), ia.max(ib)];
                if ia == ib || pa.faces.iter().any(|f| pb.faces.contains(f)) || out.iter().any(|j| j.pairs == key) {
                    continue;
                }
                out.push(FlatJoint { pairs: key, kind: FlatJointKind::Open(why.to_string()) });
            }
        }
    }
    out
}

/// The pairs that need no decision: what to build when nobody has chosen. The ones for review
/// (a chunky rib, a competing pair) wait for a person or an agent to accept them.
pub fn confident(analysis: &Analysis) -> Vec<Pair> {
    analysis.pairs.iter().filter(|p| p.confidence == Confidence::High).cloned().collect()
}

/// The face of `body` at `p` (within a hundred-thousandth of its size), decided by the kernel
/// on the exact faces; the nearest when `p` lies on an edge. `None` off the body.
pub fn face_at(body: &Body, p: [f64; 3]) -> Option<usize> {
    let tol = (body.size() * 1e-5).max(1e-5);
    (0..body.face_count())
        .filter_map(|f| body.point_lies_on_face(f, vec3(p), tol).ok().flatten().map(|on| ((on - vec3(p)).len(), f)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, f)| f)
}

/// The pairs of `analysis` whose faces hold `points` (one pair of points per pair, as a design
/// stores them): the pairs a feature built, found again without the heuristics. A pair is matched
/// by its faces whatever its confidence.
///
/// # Errors
/// A point on no face, or two faces that are no pair of the analysis (the design changed so that
/// they no longer face each other within the limits).
pub fn pairs_at(body: &Body, analysis: &Analysis, points: &[[[f64; 3]; 2]]) -> Result<Vec<Pair>> {
    let face_at = |p: [f64; 3]| face_at(body, p);
    let mut out: Vec<Pair> = Vec::new();
    for [a, b] in points {
        let (Some(fa), Some(fb)) = (face_at(*a), face_at(*b)) else {
            return Err(DocError::Invalid(format!("midsurface: no face of the body at {a:?} or {b:?}")));
        };
        let found = analysis.pairs.iter().find(|p| p.faces.contains(&fa) && p.faces.contains(&fb) && fa != fb);
        let Some(found) = found else {
            return Err(DocError::Invalid(format!(
                "midsurface: faces {fa} and {fb} (at {a:?} and {b:?}) no longer face each other within the thickness limits"
            )));
        };
        if !out.iter().any(|p| p.faces == found.faces) {
            out.push(found.clone());
        }
    }
    Ok(out)
}

/// Where every face of the body went: in a built pair, the rim of a built wall, or reported.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completeness {
    /// How many faces the body has: `paired`, `rims` and `reported` together hold each once.
    pub faces: usize,
    /// Faces of the pairs built.
    pub paired: Vec<usize>,
    /// Faces that are the thin ends of built walls.
    pub rims: Vec<usize>,
    /// Every other face, with the reason it is not covered.
    pub reported: Vec<(usize, String)>,
}

impl Completeness {
    /// Whether every face is accounted for: paired, a rim, or reported (always true by
    /// construction; the count check guards it).
    pub fn accounts_for_every_face(&self) -> bool {
        self.paired.len() + self.rims.len() + self.reported.len() == self.faces
    }
}

/// Where each face of the analysed body went when `built` (pairs of `analysis`) are built.
pub fn completeness(analysis: &Analysis, built: &[Pair]) -> Completeness {
    let built_index = |i: &usize| analysis.pairs.get(*i).is_some_and(|p| built.iter().any(|b| b.faces == p.faces));
    // A rim is covered when every point of its edges lies in a built wall: a rim two walls share
    // (an L bracket's end) is not covered by one of them alone.
    let rim_covered = |l: &Leftover| !l.held_by.is_empty() && l.held_by.iter().all(|set| set.iter().any(built_index));
    let mut c = Completeness { faces: analysis.faces, ..Completeness::default() };
    for f in 0..analysis.faces {
        if built.iter().any(|p| p.faces.contains(&f)) {
            c.paired.push(f);
            continue;
        }
        if let Some(p) = analysis.pairs.iter().find(|p| p.faces.contains(&f)) {
            let why = if p.confidence == Confidence::Review {
                format!("in a pair that needs a decision and was not built (the pair of faces {:?})", p.faces)
            } else {
                format!("in a pair that was not chosen (the pair of faces {:?})", p.faces)
            };
            c.reported.push((f, why));
            continue;
        }
        let leftover = analysis.leftovers.iter().find(|l| l.face == f);
        match leftover.map(|l| &l.reason) {
            Some(Reason::Rim { .. }) if leftover.is_some_and(rim_covered) => c.rims.push(f),
            Some(Reason::Rim { pairs }) if pairs.iter().any(built_index) => {
                c.reported.push((f, "the rim of walls only some of which were built: part of it lies outside them".to_string()));
            }
            Some(Reason::Rim { .. }) => c.reported.push((f, "the rim of a wall that was not built".to_string())),
            Some(Reason::NotPlanar) => c.reported.push((f, "curved, neither a plane nor a cylinder: not covered".to_string())),
            Some(Reason::OutOfRange { gap }) => c.reported.push((f, format!("its facing face is past the thickness limit ({gap:.3} mm away)"))),
            Some(Reason::TooThin { gap }) => {
                c.reported.push((f, format!("its facing face is nearer than the thinnest wall asked for ({gap:.3} mm away)")));
            }
            Some(Reason::NoOverlap { gap }) => {
                c.reported.push((f, format!("its facing face is within the thickness limits but they do not overlap ({gap:.3} mm away)")));
            }
            Some(Reason::NoFacingFace) => c.reported.push((f, "nothing faces it across material".to_string())),
            None => c.reported.push((f, "not analysed".to_string())),
        }
    }
    c
}

/// A wall thickness found among the confident pairs, and how much sheet it gives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cluster {
    /// The thickness (mm): the smallest of the cluster's pairs.
    pub thickness: f64,
    /// The largest thickness in the cluster (mm).
    pub up_to: f64,
    /// The pairs' total overlap area (mm²).
    pub area: f64,
    /// How many pairs.
    pub pairs: usize,
    /// A thickness limit that takes this cluster and the thinner ones and no thicker one: half
    /// as much again as the cluster, but no further than the middle to the next thicker pair (the
    /// next cluster's, one that needs a decision, or a wall past the analysis's limit). That pair lies more than twice the
    /// analysis's slack past the cluster, so the scan (which takes a wall up to the limit plus
    /// that slack) still leaves it out.
    pub suggested_limit: f64,
}

/// The distinct wall thicknesses among `analysis`'s confident pairs, thinnest first. Thicknesses
/// within 1% of the cluster's first, or within twice the analysis's slack of its thickest, are
/// one cluster: no limit could tell them apart.
pub fn thickness_clusters(analysis: &Analysis) -> Vec<Cluster> {
    let slack = analysis.tolerance.max(0.0);
    let mut ts: Vec<(f64, f64)> = analysis.pairs.iter().filter(|p| p.confidence == Confidence::High).map(|p| (p.thickness, p.overlap_area)).collect();
    ts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Cluster> = Vec::new();
    for (t, area) in ts {
        match out.last_mut() {
            Some(c) if t <= c.thickness * 1.01 + 1e-6 || t <= c.up_to + 2.0 * slack => {
                c.up_to = t;
                c.area += area;
                c.pairs += 1;
            }
            _ => out.push(Cluster { thickness: t, up_to: t, area, pairs: 1, suggested_limit: 0.0 }),
        }
    }
    for c in &mut out {
        let own = c.up_to * 1.5;
        // The next thicker pair of any confidence: the next cluster's, or one that needs a
        // decision (chunky, competing, blocked) and could become confident at a lower limit (its
        // rival left out). Only one a limit can tell apart from this cluster: past 1% of its first
        // and more than twice the slack past its thickest, so the middle plus the slack (what the
        // scan takes) stops short of it. A wall past the analysis's own limit is no pair, but a
        // larger limit would take it: the thinnest one it saw counts too.
        let next = analysis
            .pairs
            .iter()
            .map(|p| p.thickness)
            .chain(analysis.beyond)
            .filter(|t| *t > c.thickness * 1.01 + 1e-6 && *t > c.up_to + 2.0 * slack)
            .min_by(f64::total_cmp);
        c.suggested_limit = next.map_or(own, |n| own.min(0.5 * (c.up_to + n)));
    }
    out
}

/// The largest thickness [`suggested_max_thickness`] probes for: a fifth of the body's size.
/// Also the limit to fall back on when the probe finds no confident pair, so the two searches
/// look as far.
pub fn probe_max_thickness(body: &Body) -> f64 {
    (body.size() * 0.2).max(1e-3)
}

/// The limit to use when none is given: probe the body with a generous limit (a fifth of its
/// size, past which no wall is shell-like at the default aspect) and take the thickest confident
/// cluster's suggestion. `None` when the probe finds no confident pair.
pub fn suggested_max_thickness(body: &Body) -> Result<Option<f64>> {
    let probe = Options { max_thickness: probe_max_thickness(body), ..Options::default() };
    let a = analyze(body, &probe)?;
    Ok(thickness_clusters(&a).last().map(|c| c.suggested_limit))
}

/// What a result leaves out or leaves to the analyst, in words: faces it does not cover, pairs
/// that need a decision, sheets built though something lies between their faces, and sheets whose
/// joints were not made. Empty when nothing is missing.
pub fn report(analysis: &Analysis, sheets: &[Sheet]) -> Vec<String> {
    report_chosen(analysis, &[], sheets)
}

/// [`report`] of a build of `chosen` (pairs of `analysis`): a chosen pair that was not built (a
/// round wall whose faces cover different parts of it) is named with the reason, a pair
/// built though something lies between its faces keeps its `blocked` note (and one filled over a
/// bore that narrows between its faces its `stepped` note, one whose faces overlap on only part
/// of them its `partial` note, and one a face of which could not be tested exactly its
/// `unchecked` note), and only the pairs neither chosen nor
/// built are counted as needing a decision.
pub fn report_chosen(analysis: &Analysis, chosen: &[Pair], sheets: &[Sheet]) -> Vec<String> {
    let mut out = Vec::new();
    for p in chosen.iter().filter(|p| !sheets.iter().any(|s| s.faces == p.faces)) {
        let why: Vec<&str> = p.notes.iter().filter(|n| n.starts_with("partial") || n.starts_with("opening")).map(String::as_str).collect();
        let why = if why.is_empty() { "its faces do not cover the same part of the wall".to_string() } else { why.join("; ") };
        out.push(format!("the pair of faces {:?} was chosen but not built: {why}", p.faces));
    }
    let built: Vec<Pair> = analysis.pairs.iter().filter(|p| sheets.iter().any(|s| s.faces == p.faces)).cloned().collect();
    // Building a blocked pair builds it, but its sheet still spans what lies between its faces
    // (air beside a web, another wall): said for each one built, chosen or not (the pairs are
    // found from the sheets, so [`report`] says it too). So is a bore through both faces that
    // narrows between them (counterbores either side): the sheet fills it.
    let chosen_built = chosen.iter().filter(|p| sheets.iter().any(|s| s.faces == p.faces) && !built.iter().any(|b| b.faces == p.faces));
    for p in built.iter().chain(chosen_built) {
        for note in p.notes.iter().filter(|n| n.starts_with("blocked")) {
            out.push(format!("the sheet of faces {:?} was built though it is {note}", p.faces));
        }
        for note in p.notes.iter().filter(|n| n.starts_with("stepped")) {
            out.push(format!("the sheet of faces {:?} was built over a bore: {note}", p.faces));
        }
        // Faces that overlap on only part of the smaller one: the sheet covers that part alone,
        // and the rest of each face is in no sheet.
        for note in p.notes.iter().filter(|n| n.starts_with("partial")) {
            out.push(format!("the sheet of faces {:?} covers only part of them: {note}", p.faces));
        }
        // A face the exact tests could not read: nothing found between is no proof of nothing.
        for note in p.notes.iter().filter(|n| n.starts_with("unchecked")) {
            out.push(format!("the sheet of faces {:?} was built, but {note}", p.faces));
        }
        // A step or blockage the joint with a round wall accounts for: said again when this build
        // leaves that round wall out, or does not make this joint. Whether this joint was made is
        // read on this flat sheet, which names every joint with a round wall not made (an end of
        // the round sheet not carried to it included). The round sheet's own notes are not read:
        // they do not say which flat wall an end was not carried to, and a round sheet with two
        // ends may be joined to one flat wall and not the other.
        for (by, note) in &p.explained {
            let not_made = format!("a joint with the round wall of faces {by:?} was not made");
            let round_built = sheets.iter().any(|s| s.faces == *by && !s.collapsed);
            let flat_says_not = sheets.iter().any(|s| s.faces == p.faces && s.notes.iter().any(|n| n.starts_with(&not_made)));
            if round_built && !flat_says_not {
                continue;
            }
            let how = if note.starts_with("stepped") { "was built over a bore:" } else { "was built though it is" };
            out.push(format!(
                "the sheet of faces {:?} {how} {note} (the joint with the round wall of faces {by:?} that accounts for it is not made)",
                p.faces
            ));
        }
    }
    let c = completeness(analysis, &built);
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (f, why) in &c.reported {
        // One line per kind of reason: the kind is the text before the face's own details in brackets.
        let kind = why.split(" (").next().unwrap_or(why).to_string();
        match groups.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, faces)) => faces.push(*f),
            None => groups.push((kind, vec![*f])),
        }
    }
    for (kind, faces) in groups {
        let what = if kind.starts_with("curved") { format!("{kind} (bends, bores, bosses: the surface has gaps there)") } else { kind };
        out.push(format!("{} faces {:?}: {what}", faces.len(), faces));
    }
    let review = analysis
        .pairs
        .iter()
        .filter(|p| p.confidence == Confidence::Review && !chosen.iter().any(|c| c.faces == p.faces) && !built.iter().any(|b| b.faces == p.faces))
        .count();
    if review > 0 {
        out.push(format!("{review} pairs need a decision (see their notes)"));
    }
    let absorbed = sheets.iter().filter(|s| s.collapsed).count();
    if absorbed > 0 {
        out.push(format!("{absorbed} short walls lie within the plate they join and were absorbed into it (no sheet of their own)"));
    }
    let loose = sheets.iter().filter(|s| s.notes.iter().any(|n| n.starts_with("its outline has curved edges"))).count();
    if loose > 0 {
        out.push(format!("{loose} sheets have curved outlines: where they meet other sheets they are not extended or trimmed"));
    }
    for s in sheets.iter().filter(|s| !s.collapsed) {
        for note in s.notes.iter().filter(|n| n.starts_with("filled over")) {
            out.push(format!("the sheet of faces {:?} {note}", s.faces));
        }
        for note in s.notes.iter().filter(|n| n.starts_with("a joint")) {
            out.push(format!("the sheet of faces {:?}: {note}", s.faces));
        }
    }
    out
}

/// Fails when `sheets` hold no sheet to build (each pair chosen is one not built yet, such as a
/// partial round wall), with `notes` (the build's [`report_chosen`]) saying why, rather than only
/// that there is no sheet.
pub fn something_built(sheets: &[Sheet], notes: &[String]) -> Result<()> {
    if sheets.iter().any(|s| !s.collapsed) {
        return Ok(());
    }
    let why = if notes.is_empty() { "no sheet could be made".to_string() } else { notes.join("; ") };
    Err(DocError::Invalid(format!("Midsurface: nothing to build: {why}")))
}

/// One surface body for `sheets`: each sheet a planar patch at its own corners, sewn where they
/// share an edge. Sheets that meet nowhere stay separate faces of the one body; edges that more
/// than two sheets meet along are left open (a T junction), which an FEA pre-processor merges.
pub fn surface_body(sheets: &[Sheet]) -> Result<Body> {
    let mut bodies = surface_bodies(sheets, true)?;
    match (bodies.pop(), bodies.is_empty()) {
        (Some(b), true) => Ok(b),
        _ => Err(DocError::Invalid("midsurface: the sheets did not make one body".into())),
    }
}

/// A flat sheet's region with its holes inside its outline. A joint that trims a sheet where it
/// ran past the joint line can cut across a hole the pair carried: the kernel's exact boolean then
/// cuts the holes out of the outline (the sheet is notched there, or in pieces), rather than a
/// patch with a hole outside its outline. A region whose holes all lie inside is kept as it is.
fn holes_within(region: Region2, faces: [usize; 2]) -> Result<Vec<Region2>> {
    let slack = 1e-7;
    let what = |e| DocError::Invalid(format!("midsurface: the holes of the sheet of faces {faces:?}: {e}"));
    let outline = Region2 { outer: region.outer.ccw(), holes: Vec::new() };
    let holes = openings(&region);
    let outside: f64 =
        planar_regions_boolean(&holes, std::slice::from_ref(&outline), BoolOp::Cut, slack).map_err(what)?.iter().map(|r| r.area()).sum();
    if outside <= slack * slack {
        return Ok(vec![region]);
    }
    planar_regions_boolean(std::slice::from_ref(&outline), &holes, BoolOp::Cut, slack).map_err(what)
}

/// The surface bodies of `sheets`: one, sewn where they meet, when `sew`; otherwise a body per
/// sheet, joined to none. Sheets that close up when sewn (a sealed hollow box's six walls) give a
/// solid, as every sewing does (`surface.stitch`): the same faces, with the side they bound.
pub fn surface_bodies(sheets: &[Sheet], sew: bool) -> Result<Vec<Body>> {
    let bad = |m: String| DocError::Invalid(format!("midsurface: {m}"));
    let mut patches: Vec<Body> = Vec::with_capacity(sheets.len());
    for sheet in sheets.iter().filter(|s| !s.collapsed) {
        if let Some(made) = &sheet.body {
            patches.push(made.clone());
            continue;
        }
        // A polygon has three corners at least; a curved outline may be one arc (a full circle).
        if (sheet.curved && sheet.outline.segs.is_empty()) || (!sheet.curved && sheet.corners.len() < 3) {
            return Err(bad("a sheet needs an outline: three corners at least, or a curved edge".into()));
        }
        // The sheet's own frame: its corners and holes are read in it.
        let plane = sheet.frame;
        let frame = frame_of(&plane);
        let mut pts: Vec<Vec2> = Vec::with_capacity(sheet.corners.len());
        for c in &sheet.corners {
            let [u, v] = ms::in_frame(&frame, *c).map_err(ops_err("a sheet's corner"))?;
            pts.push(Vec2::new(u, v));
        }
        // Corners the joints brought together are one corner.
        pts.dedup_by(|a, b| a.dist(*b) <= 1e-7);
        if pts.len() > 1 && pts.first().zip(pts.last()).is_some_and(|(f, l)| f.dist(*l) <= 1e-7) {
            pts.pop();
        }
        if !sheet.curved && pts.len() < 3 {
            return Err(bad(format!("the sheet of faces {:?} has fewer than three distinct corners", sheet.faces)));
        }
        let outer = if sheet.curved { sheet.outline.clone() } else { Loop2::polygon(&pts) };
        let region = Region2 { outer, holes: sheet.holes.clone() };
        // A curved outline is never moved by a joint: its holes stay where the pair put them.
        let regions = if sheet.curved || sheet.holes.is_empty() { vec![region] } else { holes_within(region, sheet.faces)? };
        for r in &regions {
            patches.push(patch_region(&plane, r).map_err(|e| bad(format!("sheet of faces {:?}: {e}", sheet.faces)))?);
        }
    }
    match patches.as_slice() {
        [] => Err(bad("no sheets to make a body of".into())),
        [_] => Ok(patches),
        _ if !sew => Ok(patches),
        many => {
            let refs: Vec<&Body> = many.iter().collect();
            Ok(vec![stitch(&refs, 0.0).map_err(|e| bad(format!("sewing the sheets: {e}")))?])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::{Loop2, Vec2};
    use solidcraft_kernel::extrude;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn rect(w: f64, h: f64) -> Region2 {
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)]), holes: vec![] }
    }

    fn block(w: f64, h: f64, t: f64) -> Body {
        extrude(&Plane::XY, &[rect(w, h)], 0.0, t).unwrap().pop().unwrap()
    }

    fn opts(max: f64) -> Options {
        Options { min_thickness: 0.0, max_thickness: max, min_aspect: 5.0, tolerance: 0.0 }
    }

    fn rims(a: &Analysis) -> usize {
        a.leftovers.iter().filter(|l| matches!(l.reason, Reason::Rim { .. })).count()
    }

    #[test]
    fn a_plate_pairs_its_two_faces() {
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        let p = &a.pairs[0];
        assert!((p.thickness - 2.0).abs() < 1e-6, "{p:?}");
        assert!((p.overlap_area - 1200.0).abs() < 1e-3, "{p:?}");
        assert!((p.coverage - 1.0).abs() < 1e-6);
        assert_eq!(p.confidence, Confidence::High, "{p:?}");
        assert_eq!(p.filled_over, 0.0);
        // The four end faces are 2 wide, as thick as the wall they end: rims, not gaps.
        assert_eq!(a.leftovers.len(), 4, "{a:?}");
        assert_eq!(rims(&a), 4, "{a:?}");
        // The pick points lie on the pair's own faces: z = 2 and z = 0, inside 40 x 30.
        for (pt, f) in p.points.iter().zip(p.faces) {
            assert!(pt[2].abs() < 1e-9 || (pt[2] - 2.0).abs() < 1e-9, "{pt:?}");
            assert!(pt[0] > 0.0 && pt[0] < 40.0 && pt[1] > 0.0 && pt[1] < 30.0, "{pt:?} of face {f}");
        }
        let c = completeness(&a, &confident(&a));
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (2, 4, 0), "{c:?}");
        assert!(c.accounts_for_every_face());
        let built = sheets(&block(40.0, 30.0, 2.0), &a.pairs).unwrap();
        assert!(report(&a, &built).is_empty());
        // A pair built though a face could not be tested for blocking says so: the build is no
        // warning-free proof that nothing lies between its faces.
        let mut untested = a.clone();
        let note = "unchecked: face 7 could not be tested for blocking exactly".to_string();
        untested.pairs[0].notes.push(note.clone());
        for notes in [report(&untested, &built), report_chosen(&untested, &untested.pairs, &built)] {
            assert_eq!(notes.iter().filter(|n| n.ends_with(&note)).count(), 1, "{notes:?}");
        }
        // So does a pair built though its faces overlap on only part of the smaller one (two
        // skins shifted along each other): the rest of each face is in no sheet. The whole plate
        // above (coverage 1) has no such note and its report is empty.
        let mut shifted = a.clone();
        let note = "partial: the faces overlap on only 25% of the smaller one".to_string();
        shifted.pairs[0].notes.push(note.clone());
        for notes in [report(&shifted, &built), report_chosen(&shifted, &shifted.pairs, &built)] {
            assert_eq!(notes.iter().filter(|n| n.contains("covers only part") && n.ends_with(&note)).count(), 1, "{notes:?}");
        }
    }

    #[test]
    fn a_chunky_block_is_offered_for_review() {
        let a = analyze(&block(40.0, 30.0, 20.0), &opts(25.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        assert_eq!(a.pairs[0].confidence, Confidence::Review);
        assert!(a.pairs[0].notes.iter().any(|n| n.starts_with("chunky")), "{a:?}");
        // Not built, so its faces and rims are reported, each with a reason.
        let c = completeness(&a, &confident(&a));
        assert_eq!(c.reported.len(), 6, "{c:?}");
        assert!(c.accounts_for_every_face());
    }

    #[test]
    fn nothing_in_range_pairs_nothing() {
        let a = analyze(&block(40.0, 30.0, 20.0), &opts(5.0)).unwrap();
        assert!(a.pairs.is_empty());
        assert_eq!(a.leftovers.len(), 6);
        assert!(a.leftovers.iter().all(|l| matches!(l.reason, Reason::OutOfRange { .. })), "{a:?}");
    }

    /// The area of a planar polygon of 3D corners.
    fn area(corners: &[[f64; 3]]) -> f64 {
        let v = |c: [f64; 3]| Vec3::new(c[0], c[1], c[2]);
        let mut sum = Vec3::new(0.0, 0.0, 0.0);
        for i in 0..corners.len() {
            sum += v(corners[i]).cross(v(corners[(i + 1) % corners.len()]));
        }
        sum.len() * 0.5
    }

    fn l_bracket() -> Body {
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 2.0), Vec2::new(2.0, 2.0), Vec2::new(2.0, 30.0), Vec2::new(0.0, 30.0)];
        extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
    }

    #[test]
    fn a_plates_sheet_is_its_faces_shared_area_halfway_between() {
        let a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        let s = sheets(&block(40.0, 30.0, 2.0), &a.pairs).unwrap();
        assert_eq!(s.len(), 1, "{s:?}");
        assert!((area(&s[0].corners) - 1200.0).abs() < 1e-6, "{s:?}");
        assert!(s[0].corners.iter().all(|c| (c[2] - 1.0).abs() < 1e-9), "{s:?}");
        assert!((s[0].thickness - 2.0).abs() < 1e-9);
    }

    #[test]
    fn an_l_brackets_sheets_meet_on_the_joint_and_total_the_closed_form() {
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{a:?}");
        // Before joining: 38 x 20 and 28 x 20.
        let mut areas: Vec<f64> = a.pairs.iter().map(|p| p.overlap_area).collect();
        areas.sort_by(f64::total_cmp);
        assert!((areas[0] - 560.0).abs() < 1e-6 && (areas[1] - 760.0).abs() < 1e-6, "{areas:?}");
        // Joined: 39 x 20 and 29 x 20 = w (L1 + L2 - t) = 20 x 68 = 1360.
        let s = sheets(&bracket, &a.pairs).unwrap();
        assert_eq!(s.len(), 2, "{s:?}");
        let total: f64 = s.iter().map(|x| area(&x.corners)).sum();
        assert!((total - 1360.0).abs() < 1e-6, "{total} {s:?}");
        // Both sheets reach the line x = 1, y = 1.
        for sheet in &s {
            assert!(sheet.corners.iter().any(|c| (c[0] - 1.0).abs() < 1e-9 && (c[1] - 1.0).abs() < 1e-9), "{sheet:?}");
        }
        // Listed as an L on that line, the bracket's full depth.
        let listed = flat_joints_as_built(&bracket, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(made_between(&listed, [1.0, 1.0, 0.0], [1.0, 1.0, 20.0]), (WallsMeet::Corner, vec![0, 1]));
    }

    #[test]
    fn an_l_brackets_rims_are_its_leg_ends_and_its_two_l_shaped_ends() {
        // 6 profile sides and 2 ends: 4 faces in the two pairs; the two leg tips (2 wide) and the
        // two L-shaped ends (2 wide all along) lie within the legs' walls.
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        assert_eq!(a.faces, 8);
        assert_eq!(rims(&a), 4, "{:?}", a.leftovers);
        let c = completeness(&a, &a.pairs);
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (4, 4, 0), "{c:?}");
    }

    #[test]
    fn a_plates_sheet_becomes_a_surface_body_that_exports() {
        let plate = block(40.0, 30.0, 2.0);
        let a = analyze(&plate, &opts(5.0)).unwrap();
        let body = surface_body(&sheets(&plate, &a.pairs).unwrap()).unwrap();
        assert!(body.is_surface());
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 1200.0).abs() < 1e-6, "{m:?}");
        assert_eq!(m.faces, 1);
        let step = solidcraft_kernel::step_export(&[&body], "SolidCraft").unwrap();
        assert!(step.contains("FACE"), "{}", &step[..step.len().min(400)]);
    }

    #[test]
    fn a_small_plate_no_joint_moved_keeps_its_sheet_in_a_large_body() {
        // A strip 20000 x 20 x 0.2 and, apart from it, a plate 1 x 1 x 0.1 at (0..1, 100..101):
        // one body about 20000 across, so the matching distance is 100 x 20000e-6 = 2 mm and the
        // collapse cutoff 4 mm². The plate's 1 mm² sheet is under it, but no joint moved it (it
        // meets nothing): it is no rib absorbed into a wall and stays. With a 0.5 limit the two
        // plates are the only pairs (the rims face each other 1 and 20 mm apart): 400000 + 1 mm².
        let strip = block(20000.0, 20.0, 0.2);
        let square = Loop2::polygon(&[Vec2::new(0.0, 100.0), Vec2::new(1.0, 100.0), Vec2::new(1.0, 101.0), Vec2::new(0.0, 101.0)]);
        let small = extrude(&Plane::XY, &[Region2 { outer: square, holes: vec![] }], 0.0, 0.1).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&strip, &small, BoolOp::Union).unwrap().unwrap();
        let a = analyze(&part, &opts(0.5)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        let s = sheets(&part, &a.pairs).unwrap();
        let plate = s.iter().find(|x| (x.thickness - 0.1).abs() < 1e-9).unwrap_or_else(|| panic!("{s:?}"));
        assert!(!plate.collapsed, "{plate:?}");
        let total: f64 = surface_bodies(&s, false).unwrap().iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum();
        assert!((total - 400_001.0).abs() < 1e-6, "{total}");
    }

    #[test]
    fn an_l_brackets_sheets_sew_into_one_surface_body() {
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        let s = sheets(&bracket, &a.pairs).unwrap();
        let body = surface_body(&s).unwrap();
        assert!(body.is_surface());
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 1360.0).abs() < 1e-6, "{m:?}");
        assert_eq!(m.faces, 2, "{m:?}");
        // Two sheets of four edges share one: seven edges, six on the boundary.
        assert_eq!(m.edges, 7, "{m:?}");
        assert_eq!(body.open_edge_count().unwrap(), 6);
        // Not sewn: a body per sheet, the same area.
        let apart = surface_bodies(&s, false).unwrap();
        assert_eq!(apart.len(), 2);
        let total: f64 = apart.iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum();
        assert!((total - 1360.0).abs() < 1e-6, "{total}");
    }

    #[test]
    fn a_hole_through_a_plate_is_carried_to_its_surface_round() {
        let hole = Loop2::circle(Vec2::new(20.0, 15.0), 5.0);
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![hole] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&plate, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        assert_eq!(a.pairs[0].confidence, Confidence::High, "{a:?}");
        let expected = 1200.0 - PI * 25.0;
        assert!((a.pairs[0].overlap_area - expected).abs() < 1e-6, "{:?}", a.pairs[0]);
        assert_eq!(a.pairs[0].filled_over, 0.0, "a hole through both faces is no one-sided opening");
        // The bore (2 tall) is a rim of the plate, as its four ends are.
        let c = completeness(&a, &a.pairs);
        assert!(c.reported.is_empty() && c.accounts_for_every_face(), "{c:?} {:?}", a.leftovers);
        let s = sheets(&plate, &a.pairs).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].holes.len(), 1);
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert_eq!(m.faces, 1);
        assert!((m.area - expected).abs() < 0.05, "{} vs {expected}", m.area);
        let open = body.open_edge_count().unwrap();
        assert_eq!(open, m.edges);
        assert!(open >= 5, "{open}");
        // Holes up to 10 across filled over on request (the hole is 10 across): the full 1200.
        let filled = sheets_with(&plate, &a.pairs, &Build { carry_holes: true, suppress_holes_below: 10.5 }).unwrap();
        assert!(filled[0].holes.is_empty());
        let m = solidcraft_kernel::measure(&surface_body(&filled).unwrap()).unwrap();
        assert!((m.area - 1200.0).abs() < 1e-6, "{m:?}");
        let kept = sheets_with(&plate, &a.pairs, &Build { carry_holes: true, suppress_holes_below: 9.5 }).unwrap();
        assert_eq!(kept[0].holes.len(), 1);
    }

    #[test]
    fn a_sheet_trimmed_across_its_hole_is_notched_not_left_with_a_hole_outside_it() {
        // A plate 40 x 30 x 2 with a hole of radius 2 through it at (36, 15): one sheet carrying
        // the hole. Its outline's x = 40 side moved to x = 36, as a joint trimming the sheet
        // moves an edge, runs through the hole's centre: the sheet is 36 x 30 less the half of
        // the hole inside it, 1080 - 2 pi (the whole hole taken off would be 1080 - 4 pi).
        let hole = Loop2::circle(Vec2::new(36.0, 15.0), 2.0);
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![hole] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&plate, &opts(5.0)).unwrap();
        let mut s = sheets(&plate, &a.pairs).unwrap();
        assert!(s.len() == 1 && s[0].holes.len() == 1, "{s:?}");
        for c in &mut s[0].corners {
            if (c[0] - 40.0).abs() < 1e-9 {
                c[0] = 36.0;
            }
        }
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        let expected = 1080.0 - 2.0 * PI;
        assert!((m.area - expected).abs() < 0.05, "{} vs {expected}", m.area);
    }

    #[test]
    fn a_boss_on_a_plate_is_filled_over_and_reported_not_left_as_a_hole() {
        // A plate 40 x 30 x 2 and a boss of radius 5, 8 tall, on its top at (20, 15): the top face
        // has an opening where the boss stands, the bottom none. The sheet covers all 1200 mm²,
        // filled over the boss's foot of 25 pi.
        let plate = block(40.0, 30.0, 2.0);
        let boss =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(20.0, 15.0), 5.0), holes: vec![] }], 2.0, 8.0).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        assert!((flat[0].overlap_area - 1200.0).abs() < 1e-6, "{:?}", flat[0]);
        assert!((flat[0].filled_over - 25.0 * PI).abs() < 1e-3, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert!(s.iter().all(|x| x.holes.is_empty()), "{s:?}");
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("filled over")), "{notes:?}");
        // The boss's side and top are reported, not silently dropped.
        let c = completeness(&a, &confident(&a));
        assert!(c.accounts_for_every_face());
        assert!(c.reported.len() >= 2, "{c:?}");
    }

    #[test]
    fn a_round_plate_gives_a_round_sheet() {
        let disc =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 20.0), holes: vec![] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&disc, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{a:?}");
        let s = sheets(&disc, &a.pairs).unwrap();
        assert_eq!(s.len(), 1);
        assert!(s[0].curved);
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        let expected = PI * 400.0;
        assert!((m.area - expected).abs() < 0.05, "{} vs {expected}", m.area);
        // The round side, 2 tall, is the disc's rim: nothing is missing.
        let c = completeness(&a, &a.pairs);
        assert!(c.reported.is_empty(), "{c:?}");
    }

    #[test]
    fn a_tubes_wall_becomes_the_cylinder_halfway_between_its_faces() {
        // Outer radius 10, bore radius 8, 50 long: wall 2, mid radius 9, area 2 pi 9 50.
        let tube = extrude(
            &Plane::XY,
            &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 10.0), holes: vec![Loop2::circle(Vec2::new(0.0, 0.0), 8.0)] }],
            0.0,
            50.0,
        )
        .unwrap()
        .pop()
        .unwrap();
        let a = analyze(&tube, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{a:?}");
        assert!((round[0].thickness - 2.0).abs() < 1e-9, "{:?}", round[0]);
        assert_eq!(round[0].confidence, Confidence::High, "{:?}", round[0]);
        let expected = 2.0 * PI * 9.0 * 50.0;
        assert!((round[0].overlap_area - expected).abs() < expected * 1e-3, "{} vs {expected}", round[0].overlap_area);
        // The pick points lie on radius 10 and 8.
        let radii: Vec<f64> = round[0].points.iter().map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt()).collect();
        assert!(radii.iter().any(|r| (r - 10.0).abs() < 1e-6) && radii.iter().any(|r| (r - 8.0).abs() < 1e-6), "{radii:?}");
        let s = sheets(&tube, &confident(&a)).unwrap();
        assert_eq!(s.len(), 1);
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - expected).abs() < expected * 2e-3, "{} vs {expected}", m.area);
        assert!(body.is_surface());
        // The two end rings lie between radii 8 and 10: rims.
        let c = completeness(&a, &confident(&a));
        assert!(c.reported.is_empty() && c.rims.len() == 2, "{c:?}");
    }

    #[test]
    fn a_quarter_round_bend_gives_its_mid_radius_sheet() {
        // A sheet bent a quarter turn: inside radius 3, outside 5, 20 wide; wall 2, mid radius 4.
        let section = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(0.0, 3.0) },
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 3.0, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(3.0, 0.0), b: Vec2::new(5.0, 0.0) },
            ],
        };
        let bend = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&bend, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{a:?}");
        assert_eq!(round[0].confidence, Confidence::High, "{:?}", round[0]);
        let expected = 4.0 * FRAC_PI_2 * 20.0;
        assert!((round[0].overlap_area - expected).abs() < expected * 1e-3, "{} vs {expected}", round[0].overlap_area);
        let s = sheets(&bend, &confident(&a)).unwrap();
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - expected).abs() < expected * 2e-3, "{} vs {expected}", m.area);
        assert!(!report(&a, &s).iter().any(|n| n.contains("curved")), "{:?}", report(&a, &s));
    }

    /// A sheet 2 thick, 20 wide (along z): a flat leg 30 long on y = 0..2 (x -30..0), a quarter
    /// bend about (0, 5) of inside radius 3 and outside 5, and a flat leg 25 long on x = 3..5
    /// (y 5..30).
    fn leg_bend_leg() -> Body {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let section = Loop2 {
            segs: vec![
                Seg2::Line { a: p(-30.0, 0.0), b: p(0.0, 0.0) },
                Seg2::Arc { center: p(0.0, 5.0), radius: 5.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
                Seg2::Line { a: p(5.0, 5.0), b: p(5.0, 30.0) },
                Seg2::Line { a: p(5.0, 30.0), b: p(3.0, 30.0) },
                Seg2::Line { a: p(3.0, 30.0), b: p(3.0, 5.0) },
                Seg2::Arc { center: p(0.0, 5.0), radius: 3.0, start: 0.0, sweep: -FRAC_PI_2 },
                Seg2::Line { a: p(0.0, 2.0), b: p(-30.0, 2.0) },
                Seg2::Line { a: p(-30.0, 2.0), b: p(-30.0, 0.0) },
            ],
        };
        extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
    }

    #[test]
    fn a_leg_a_bend_and_a_leg_give_their_developed_area_sewn_at_the_tangent_lines() {
        // Mid-surface: the legs' 30 and 25 at y = 1 and x = 4, and the bend's quarter of radius 4
        // (2 pi long), all 20 wide: 20 (30 + 25 + 2 pi) = 1100 + 40 pi. (The same as the
        // volume over the thickness: 20 (2 * 55 + pi (25 - 9) / 4) / 2.)
        let part = leg_bend_leg();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        let s = sheets(&part, &confident(&a)).unwrap();
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        let expected = 1100.0 + 40.0 * PI;
        assert!((m.area - expected).abs() < expected * 1e-4, "{} vs {expected}", m.area);
        // Three sheets of four edges sewn along the two tangent lines: 10 edges, 8 open.
        assert_eq!(m.faces, 3, "{m:?}");
        assert_eq!(m.edges, 10, "{m:?}");
        assert_eq!(body.open_edge_count().unwrap(), 8);
        // The legs meet the bend tangentially: no joint is missing.
        assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        // 8 profile sides and 2 ends: 6 paired; the leg tips and the two ends are rims.
        let c = completeness(&a, &confident(&a));
        assert_eq!((c.faces, c.paired.len(), c.rims.len(), c.reported.len()), (10, 6, 4, 0), "{c:?}");
    }

    /// A plate 40 x 30 x 3 with two slots 12 x 20 (x 4..16 and 24..36, y 5..25).
    fn slotted_plate() -> Body {
        let slot = |x0: f64| Loop2::polygon(&[Vec2::new(x0, 5.0), Vec2::new(x0 + 12.0, 5.0), Vec2::new(x0 + 12.0, 25.0), Vec2::new(x0, 25.0)]);
        extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![slot(4.0), slot(24.0)] }], 0.0, 3.0).unwrap().pop().unwrap()
    }

    #[test]
    fn the_ribs_between_slots_are_offered_for_review_and_the_plate_is_built_without_them() {
        let plate = slotted_plate();
        let a = analyze(&plate, &opts(10.0)).unwrap();
        let chosen = confident(&a);
        assert_eq!(chosen.len(), 1, "{:?}", a.pairs.iter().map(|p| (p.faces, p.thickness, p.confidence)).collect::<Vec<_>>());
        assert!(a.pairs.len() > 1, "the ribs are candidates, for review");
        assert!(a.pairs.iter().filter(|p| p.confidence == Confidence::Review).all(|p| p.notes.iter().any(|n| n.starts_with("chunky"))));
        let s = sheets(&plate, &chosen).unwrap();
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 720.0).abs() < 1e-6, "{m:?}");
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("need a decision")), "{notes:?}");
        // The ribs' faces are named with the whole reason, one line for all of them.
        assert_eq!(notes.iter().filter(|n| n.ends_with(": in a pair that needs a decision and was not built")).count(), 1, "{notes:?}");
    }

    #[test]
    fn ribs_as_tall_as_the_plate_collapse_when_built_and_never_make_an_empty_sheet() {
        let plate = slotted_plate();
        let a = analyze(&plate, &opts(10.0)).unwrap();
        // Everything accepted: the ribs' sheets have both edges moved onto the plate's halfway line.
        let s = sheets(&plate, &a.pairs).unwrap();
        assert!(s.iter().any(|x| x.collapsed), "{:?}", s.iter().map(|x| (x.faces, x.collapsed)).collect::<Vec<_>>());
        surface_body(&s).unwrap();
        assert!(report(&a, &s).iter().any(|n| n.contains("absorbed")));
    }

    /// An I beam 100 long: flanges 40 x 4, web 3 thick, 60 tall, the web centred at x = 20.
    fn i_beam() -> Body {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let pts = [
            p(0.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 4.0),
            p(21.5, 4.0),
            p(21.5, 56.0),
            p(40.0, 56.0),
            p(40.0, 60.0),
            p(0.0, 60.0),
            p(0.0, 56.0),
            p(18.5, 56.0),
            p(18.5, 4.0),
            p(0.0, 4.0),
        ];
        extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 100.0).unwrap().pop().unwrap()
    }

    #[test]
    fn an_i_beam_gives_a_web_and_two_flanges_each_in_two_halves() {
        let beam = i_beam();
        let a = analyze(&beam, &opts(5.0)).unwrap();
        // The web and four flange pieces; the flanges' outer faces are each in two pairs.
        assert_eq!(a.pairs.len(), 5, "{a:?}");
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        // 12 profile sides and 2 ends: 8 in pairs; the four flange tips (4 tall) and the two
        // I-shaped ends are rims.
        let c = completeness(&a, &a.pairs);
        assert_eq!((c.faces, c.paired.len(), c.rims.len(), c.reported.len()), (14, 8, 6, 0), "{c:?}");
        // Joined: flanges 2 x 40 x 100 and the web between their middles, 56 x 100.
        let s = sheets(&beam, &a.pairs).unwrap();
        assert_eq!(s.len(), 5, "{s:?}");
        let total: f64 = s.iter().map(|x| area(&x.corners)).sum();
        assert!((total - 13600.0).abs() < 1e-6, "{total}");
        let body = surface_body(&s).unwrap();
        let m = solidcraft_kernel::measure(&body).unwrap();
        assert!((m.area - 13600.0).abs() < 1e-6, "{m:?}");
        assert_eq!(m.faces, 5);
        // Listed: the web stands on each flange's halfway plane in a T, the flange's two halves
        // either side of it, on x = 20 at y = 2 and y = 58, the beam's whole length.
        let listed = flat_joints_as_built(&beam, &a);
        assert_eq!((listed.len(), made_count(&listed)), (2, 2), "{listed:?}");
        let web = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9);
        for y in [2.0, 58.0] {
            let flange = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9 && (p.mid.point[1] - y).abs() < 1e-9);
            assert_eq!(flange.len(), 2, "{:?}", a.pairs);
            assert_eq!(made_between(&listed, [20.0, y, 0.0], [20.0, y, 100.0]), (WallsMeet::Tee, sorted([flange, web.clone()].concat())));
        }
    }

    #[test]
    fn an_i_beams_two_thicknesses_are_two_clusters_with_a_limit_each() {
        // The web: 3 thick, 52 x 100 = 5200 mm². The flanges: 4 thick, four halves of 18.5 x 100,
        // 7400 mm². Limits: 3 x 1.5 = 4.5 is past the middle 3.5 between 3 and 4, so 3.5; and
        // 4 x 1.5 = 6.
        let a = analyze(&i_beam(), &opts(5.0)).unwrap();
        let c = thickness_clusters(&a);
        assert_eq!(c.len(), 2, "{c:?}");
        assert!((c[0].thickness - 3.0).abs() < 1e-9 && (c[0].area - 5200.0).abs() < 1e-6 && c[0].pairs == 1, "{c:?}");
        assert!((c[1].thickness - 4.0).abs() < 1e-9 && (c[1].area - 7400.0).abs() < 1e-6 && c[1].pairs == 4, "{c:?}");
        assert!((c[0].suggested_limit - 3.5).abs() < 1e-9 && (c[1].suggested_limit - 6.0).abs() < 1e-9, "{c:?}");
        // The beam is 40 x 60 x 100: a fifth of its size is past 4, so the probe sees both.
        let max = suggested_max_thickness(&i_beam()).unwrap();
        assert!(max.is_some_and(|m| (m - 6.0).abs() < 1e-9), "{max:?}");
    }

    #[test]
    fn a_suggested_limit_leaves_out_the_next_cluster_under_the_scans_slack() {
        // Slack 0.3: 4 is 1 past 3, more than twice 0.3, so two clusters; the limit 3.5 takes walls
        // up to 3.5 + 0.3 = 3.8: the web (3), not the flanges (4).
        let loose = |max: f64, tolerance: f64| Options { tolerance, ..opts(max) };
        let c = thickness_clusters(&analyze(&i_beam(), &loose(5.0, 0.3)).unwrap());
        assert!(c.len() == 2 && (c[0].suggested_limit - 3.5).abs() < 1e-9, "{c:?}");
        let web = analyze(&i_beam(), &loose(c[0].suggested_limit, 0.3)).unwrap();
        assert!(!web.pairs.is_empty() && web.pairs.iter().all(|p| (p.thickness - 3.0).abs() < 1e-9), "{:?}", web.pairs);
        // Slack 0.6: a limit of 3.5 would take walls up to 4.1, the flanges too. 4 lies within
        // twice 0.6 of 3, so no limit parts them under that slack: one cluster, limit 4 x 1.5 = 6.
        let c = thickness_clusters(&analyze(&i_beam(), &loose(5.0, 0.6)).unwrap());
        assert!(c.len() == 1 && (c[0].suggested_limit - 6.0).abs() < 1e-9 && c[0].pairs == 5, "{c:?}");
    }

    #[test]
    fn a_suggested_limit_leaves_out_a_thicker_pair_that_needs_a_decision() {
        // A plate 40 x 30 x 2: one confident pair, limit 2 x 1.5 = 3. Beside it a pair 2.5 thick
        // that needs a decision (a rival, say, that a lower limit leaves out, so it could become
        // confident): the limit stops at the middle, (2 + 2.5) / 2 = 2.25, and leaves it out. A
        // pair 2.01 thick (within 1% of 2) cannot be told apart by any limit and changes nothing.
        let mut a = analyze(&block(40.0, 30.0, 2.0), &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{:?}", a.pairs);
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 3.0).abs() < 1e-9, "{c:?}");
        let plate = a.pairs[0].clone();
        let review = |t: f64| Pair { thickness: t, confidence: Confidence::Review, ..plate.clone() };
        a.pairs.push(review(2.01));
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 3.0).abs() < 1e-9, "{c:?}");
        a.pairs.push(review(2.5));
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && c[0].pairs == 1 && (c[0].suggested_limit - 2.25).abs() < 1e-9, "{c:?}");
    }

    #[test]
    fn a_suggested_limit_leaves_out_a_wall_past_the_analysis_limit() {
        // Two plates 40 x 30 apart along x, 2 and 2.5 thick, analysed up to 2.1: the 2.5 wall is
        // no pair, but a limit of 2 x 1.5 = 3 would take it. The analysis saw it 2.5 thick, so
        // the limit stops at the middle, (2 + 2.5) / 2 = 2.25, and analysed with it the 2 mm
        // plate is the only pair.
        let part = union(&cuboid([0.0, 0.0, 0.0], [40.0, 30.0, 2.0]), &cuboid([100.0, 0.0, 0.0], [140.0, 30.0, 2.5]));
        let a = analyze(&part, &opts(2.1)).unwrap();
        assert!(a.pairs.len() == 1 && (a.pairs[0].thickness - 2.0).abs() < 1e-9, "{:?}", a.pairs);
        assert!(a.beyond.is_some_and(|t| (t - 2.5).abs() < 1e-9), "{:?}", a.beyond);
        let c = thickness_clusters(&a);
        assert!(c.len() == 1 && (c[0].suggested_limit - 2.25).abs() < 1e-9, "{c:?}");
        let again = analyze(&part, &opts(c[0].suggested_limit)).unwrap();
        assert!(again.pairs.len() == 1 && (again.pairs[0].thickness - 2.0).abs() < 1e-9, "{:?}", again.pairs);
    }

    #[test]
    fn stored_points_find_the_same_pairs_again() {
        let beam = i_beam();
        let a = analyze(&beam, &opts(5.0)).unwrap();
        let points: Vec<[[f64; 3]; 2]> = a.pairs.iter().map(|p| p.points).collect();
        let again = pairs_at(&beam, &a, &points).unwrap();
        assert_eq!(again.iter().map(|p| p.faces).collect::<Vec<_>>(), a.pairs.iter().map(|p| p.faces).collect::<Vec<_>>());
        // A point off the body, and two faces that are no pair, are refused.
        assert!(pairs_at(&beam, &a, &[[[500.0, 0.0, 0.0], [0.0, 0.0, 0.0]]]).is_err());
        let not_a_pair = [a.pairs[0].points[0], [0.0, 30.0, 50.0]];
        assert!(pairs_at(&beam, &a, &[not_a_pair]).is_err());
    }

    /// The pairs' thicknesses and areas, sorted: what a body's analysis says whatever its faces'
    /// order.
    fn walls(a: &Analysis) -> Vec<(f64, f64, Confidence)> {
        let mut w: Vec<(f64, f64, Confidence)> = a.pairs.iter().map(|p| (p.thickness, p.overlap_area, p.confidence)).collect();
        w.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
        w
    }

    #[test]
    fn a_solid_read_back_from_step_gives_the_same_pairs_and_area() {
        // The L bracket's joined sheets are 1360 mm² and the I beam's 13600 mm² (tests above).
        for (solid, expected) in [(l_bracket(), 1360.0), (i_beam(), 13600.0)] {
            let step = solidcraft_kernel::step_export(&[&solid], "SolidCraft").unwrap();
            let read = solidcraft_kernel::step_import(&step).unwrap();
            let back = &read.bodies[0].body;
            assert!(!back.is_mesh());
            let (a, b) = (analyze(&solid, &opts(5.0)).unwrap(), analyze(back, &opts(5.0)).unwrap());
            let (wa, wb) = (walls(&a), walls(&b));
            assert_eq!(wa.len(), wb.len(), "{wa:?} against {wb:?}");
            for (x, y) in wa.iter().zip(&wb) {
                assert!((x.0 - y.0).abs() < 1e-6 && (x.1 - y.1).abs() < 1e-6 && x.2 == y.2, "{wa:?} against {wb:?}");
            }
            let c = completeness(&b, &confident(&b));
            assert!(c.reported.is_empty(), "{c:?}");
            let m = solidcraft_kernel::measure(&surface_body(&sheets(back, &confident(&b)).unwrap()).unwrap()).unwrap();
            assert!((m.area - expected).abs() < 1e-6, "{} against {expected}", m.area);
        }
    }

    #[test]
    fn the_conformance_plate_with_100_holes_gives_one_sheet_carrying_them_all() {
        // tests/step-conformance/plate_100_holes.step: 100 x 100 x 10, its four vertical corners
        // rounded to radius 4 (its 8 circles of radius 4) and 100 holes of radius 3 (its 200
        // circles of radius 3); the importer's test reads its volume as 71588.321 = 10 x this area.
        // The sheet: 10000 - 4 (16 - 4 pi) - 100 (9 pi) = 9936 - 884 pi mm², with 100 holes.
        let read = solidcraft_kernel::step_import(solidcraft_kernel::STEP_PLATE_100_HOLES).unwrap();
        let plate = &read.bodies[0].body;
        assert!(!plate.is_mesh());
        assert_eq!(plate.face_count(), 110);
        let a = analyze(plate, &opts(20.0)).unwrap();
        assert_eq!(a.pairs.len(), 1, "{:?}", a.pairs);
        assert_eq!(a.pairs[0].confidence, Confidence::High, "{:?}", a.pairs[0]);
        assert!((a.pairs[0].thickness - 10.0).abs() < 1e-6);
        // The four sides, four corners and 100 bores are 10 tall, as thick as the wall: rims.
        let c = completeness(&a, &confident(&a));
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (2, 108, 0), "{c:?}");
        let s = sheets(plate, &confident(&a)).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].holes.len(), 100);
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        let expected = 9936.0 - 884.0 * PI;
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
        assert_eq!(m.faces, 1);
    }

    /// A box from (x0, y0, z0) to (x1, y1, z1).
    fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Body {
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let outer = Loop2::polygon(&[p(lo[0], lo[1]), p(hi[0], lo[1]), p(hi[0], hi[1]), p(lo[0], hi[1])]);
        extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], lo[2], hi[2] - lo[2]).unwrap().pop().unwrap()
    }

    fn union(a: &Body, b: &Body) -> Body {
        solidcraft_kernel::boolean(a, b, BoolOp::Union).unwrap().unwrap()
    }

    #[test]
    fn three_walls_meeting_at_a_corner_are_each_joined_to_both_others() {
        // A floor 40 x 40 x 2 and two walls 2 thick, 30 tall, along its x = 0 and y = 0 edges.
        // Before joining: the floor 38 x 38, each wall 38 x 28. Each sheet meets the other two;
        // the second joint of each starts at the corner the first moved. Joined, every sheet
        // reaches the halfway lines x = 1, y = 1, z = 1: the floor 39 x 39 = 1521 and each wall
        // 39 x 29 = 1131, 3783 in all.
        let corner = union(
            &union(&cuboid([0.0, 0.0, 0.0], [40.0, 40.0, 2.0]), &cuboid([0.0, 0.0, 0.0], [2.0, 40.0, 30.0])),
            &cuboid([0.0, 0.0, 0.0], [40.0, 2.0, 30.0]),
        );
        let a = analyze(&corner, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        for pairs in [a.pairs.clone(), a.pairs.iter().rev().cloned().collect()] {
            let s = sheets(&corner, &pairs).unwrap();
            let mut areas: Vec<f64> = s.iter().map(|x| area(&x.corners)).collect();
            areas.sort_by(f64::total_cmp);
            assert!((areas[0] - 1131.0).abs() < 1e-6 && (areas[1] - 1131.0).abs() < 1e-6 && (areas[2] - 1521.0).abs() < 1e-6, "{areas:?}");
            assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        }
        // Listed: three Ls from the corner (1, 1, 1), along each wall's foot on the floor and up
        // where the walls meet.
        let listed = flat_joints_as_built(&corner, &a);
        assert_eq!((listed.len(), made_count(&listed)), (3, 3), "{listed:?}");
        for to in [[1.0, 40.0, 1.0], [40.0, 1.0, 1.0], [1.0, 1.0, 30.0]] {
            assert_eq!(made_between(&listed, [1.0, 1.0, 1.0], to).0, WallsMeet::Corner, "{to:?}");
        }
    }

    #[test]
    fn round_faces_of_the_same_sweep_at_different_angles_are_not_a_whole_wall() {
        // Outside radius 10 over 0 to 90 degrees, inside radius 8 over 45 to 135, 20 long: the
        // same length, the same sweep and the same chart area, but only 45 to 90 degrees has
        // material between the two. Offsetting the whole outer face would add 0 to 45 degrees.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let section = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(-8.0 * c, 8.0 * c) },
                Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start: 3.0 * PI / 4.0, sweep: -FRAC_PI_2 },
                Seg2::Line { a: Vec2::new(8.0 * c, 8.0 * c), b: Vec2::new(10.0, 0.0) },
            ],
        };
        let part = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert_eq!(round[0].confidence, Confidence::Review, "{:?}", round[0]);
        assert!(round[0].notes.iter().any(|n| n.starts_with("partial")), "{:?}", round[0]);
        // Its area is what the two share: 45 to 90 degrees (pi / 4) over the 20, at the mid
        // radius 9: 9 x 20 x pi / 4 = 45 pi, not the first face's whole quarter (90 pi).
        assert!((round[0].overlap_area - 45.0 * PI).abs() < 1e-6, "{:?}", round[0]);
        // Accepted anyway, it is not built, and its faces are reported.
        let s = sheets(&part, &a.pairs).unwrap();
        assert!(!s.iter().any(|x| x.faces == round[0].faces), "{s:?}");
        let c = completeness(&a, &s.iter().filter_map(|x| a.pairs.iter().find(|p| p.faces == x.faces).cloned()).collect::<Vec<_>>());
        assert!(round[0].faces.iter().all(|f| c.reported.iter().any(|(g, _)| g == f)), "{c:?}");
        // Chosen, the report names it and why, and does not ask for a decision already made.
        let notes = report_chosen(&a, &a.pairs, &s);
        let named = format!("the pair of faces {:?} was chosen but not built: partial", round[0].faces);
        assert!(notes.iter().any(|n| n.starts_with(&named)), "{notes:?}");
        assert!(!notes.iter().any(|n| n.contains("need a decision")), "{notes:?}");
        // Chosen alone, nothing is built: the build fails, and says why.
        let alone = std::slice::from_ref(round[0]);
        let s = sheets(&part, alone).unwrap();
        let error = something_built(&s, &report_chosen(&a, alone, &s)).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(&named), "{error}");
    }

    #[test]
    fn a_wall_meeting_a_skin_two_pairs_share_is_joined_whatever_the_pairs_order() {
        // A plate 40 long, y 0..2, with a wall 2 thick up from its right end (x 38..40, y 0..30)
        // and a rib 2 thick down from its middle (x 19..21, y -10..0), all 20 deep. The top face
        // (y = 2, x 0..38) is in two pairs: with the bottom left of the rib (x 0..19) and right of
        // it (x 21..40). Only the right one's sheet (x 21..38) reaches the wall, along the edge
        // where the top meets the wall's inner face. Joined, each sheet reaches the halfway lines
        // x = 39, x = 20 and y = 1: left 20 x 20 = 400, right 19 x 20 = 380, wall 29 x 20 = 580,
        // rib 11 x 20 = 220; 1580 in all, whichever of the two pairs comes first.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let pts = [
            p(0.0, 0.0),
            p(19.0, 0.0),
            p(19.0, -10.0),
            p(21.0, -10.0),
            p(21.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 30.0),
            p(38.0, 30.0),
            p(38.0, 2.0),
            p(0.0, 2.0),
        ];
        let part = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 4, "{:?}", a.pairs);
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        for pairs in [a.pairs.clone(), a.pairs.iter().rev().cloned().collect()] {
            let s = sheets(&part, &pairs).unwrap();
            let mut areas: Vec<f64> = s.iter().map(|x| area(&x.corners)).collect();
            areas.sort_by(f64::total_cmp);
            let expected = [220.0, 380.0, 400.0, 580.0];
            assert!(areas.len() == 4 && areas.iter().zip(expected).all(|(x, y)| (x - y).abs() < 1e-6), "{areas:?}");
            assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        }
    }

    #[test]
    fn a_round_wall_with_holes_is_refused_when_its_holes_were_asked_to_be_filled() {
        // The tube of radii 10 and 8, 50 long, drilled across at z = 25 (radius 1) through both
        // sides: the outer face has holes, which the offset carries; it cannot fill them. (The
        // holes take about pi/10 and pi/8 of the two faces' charts of 2 pi x 50 each, 0.05%
        // apart, within the 0.1% a whole wall allows; a wider drill makes the wall partial.)
        let tube = extrude(
            &Plane::XY,
            &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 10.0), holes: vec![Loop2::circle(Vec2::new(0.0, 0.0), 8.0)] }],
            0.0,
            50.0,
        )
        .unwrap()
        .pop()
        .unwrap();
        // Along y (the front plane's sketch y is -z), clear of the faces' seam at +x.
        let drill =
            extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, -25.0), 1.0), holes: vec![] }], -15.0, 30.0).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&tube, &drill, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<Pair> = a.pairs.iter().filter(|p| p.is_round()).cloned().collect();
        assert!(!round.is_empty() && round.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        assert!(sheets_with(&part, &round, &Build { carry_holes: false, suppress_holes_below: 0.0 }).is_err(), "{round:?}");
        assert!(sheets_with(&part, &round, &Build { carry_holes: true, suppress_holes_below: 5.0 }).is_err());
        assert!(sheets_with(&part, &round, &Build::default()).is_ok());
    }

    #[test]
    fn two_blind_pockets_facing_each_other_are_filled_over_not_cut_through() {
        // A plate 40 x 30 x 2 with pockets of radius 5, 0.5 deep, at (20, 15) in its top and its
        // bottom: 1 mm of material between their floors. The two faces' openings coincide, but
        // nothing goes through: the sheet is the whole 1200 mm², filled over the 25 pi of mouth.
        let plate = block(40.0, 30.0, 2.0);
        let pocket = |z: f64| {
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(20.0, 15.0), 5.0), holes: vec![] }], z, z + 0.5).unwrap().pop().unwrap()
        };
        let cut = |b: &Body, t: &Body| solidcraft_kernel::boolean(b, t, BoolOp::Cut).unwrap().unwrap();
        let part = cut(&cut(&plate, &pocket(1.5)), &pocket(0.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let main = a.pairs.iter().find(|p| (p.thickness - 2.0).abs() < 1e-9).unwrap_or_else(|| panic!("{:?}", a.pairs));
        assert!((main.overlap_area - 1200.0).abs() < 1e-6, "{main:?}");
        assert!((main.filled_over - 25.0 * PI).abs() < 1e-3, "{main:?}");
        let s = sheets(&part, std::slice::from_ref(main)).unwrap();
        assert!(s.iter().all(|x| x.holes.is_empty()), "{s:?}");
        // A hole through the plate is still carried (a_hole_through_a_plate_... above).
    }

    #[test]
    fn a_web_between_two_skins_is_seen_wherever_the_ray_falls() {
        // The I beam's two outer flange faces, 60 apart, with the limits round 60 and no aspect
        // limit: between them is the web under one strip and air beside it. One ray down the
        // web's middle meets nothing; the inner flange faces' and the web's edges lie between.
        let beam = i_beam();
        let a = analyze(&beam, &Options { min_thickness: 50.0, max_thickness: 65.0, min_aspect: 0.0, tolerance: 0.0 }).unwrap();
        assert_eq!(a.pairs.len(), 1, "{:?}", a.pairs);
        assert_eq!(a.pairs[0].confidence, Confidence::Review, "{:?}", a.pairs[0]);
        assert!(a.pairs[0].notes.iter().any(|n| n.starts_with("blocked")), "{:?}", a.pairs[0]);
        // Chosen anyway, it is built, and the report still says that its sheet spans air.
        let s = sheets(&beam, &a.pairs).unwrap();
        assert!(s.iter().any(|x| x.faces == a.pairs[0].faces), "{s:?}");
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(notes.iter().any(|n| n.contains("was built though it is blocked")), "{notes:?}");
        // The plain report finds the pair from its sheet and says so too.
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("was built though it is blocked")), "{notes:?}");
    }

    #[test]
    fn a_slots_width_does_not_depend_on_which_way_it_is_turned() {
        // A slot 6 long and 1 wide at 45 degrees through a plate: 6.08 across corner to corner
        // (the square root of 37), whichever way it is turned; its box along the axes is only
        // 4.95 on each side. Holes up to 5.5 filled: it is kept; up to 6.5: filled.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let (u, v) = (Vec2::new(c, c), Vec2::new(-c, c));
        let at = |s: f64, t: f64| Vec2::new(20.0 + u.x * s + v.x * t, 15.0 + u.y * s + v.y * t);
        let slot = Loop2::polygon(&[at(-3.0, -0.5), at(3.0, -0.5), at(3.0, 0.5), at(-3.0, 0.5)]);
        let plate = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![slot] }], 0.0, 2.0).unwrap().pop().unwrap();
        let a = analyze(&plate, &opts(5.0)).unwrap();
        let kept = sheets_with(&plate, &confident(&a), &Build { carry_holes: true, suppress_holes_below: 5.5 }).unwrap();
        assert_eq!(kept.iter().map(|s| s.holes.len()).sum::<usize>(), 1, "{kept:?}");
        let filled = sheets_with(&plate, &confident(&a), &Build { carry_holes: true, suppress_holes_below: 6.5 }).unwrap();
        assert_eq!(filled.iter().map(|s| s.holes.len()).sum::<usize>(), 0, "{filled:?}");
    }

    #[test]
    fn a_face_too_near_its_partner_says_so_not_that_it_is_too_far() {
        // A 2 mm plate with the limits 3 to 5: its big faces are 2 apart, below the thinnest.
        let a = analyze(&block(40.0, 30.0, 2.0), &Options { min_thickness: 3.0, ..opts(5.0) }).unwrap();
        let thin: Vec<&Leftover> = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::TooThin { .. })).collect();
        assert_eq!(thin.len(), 2, "{a:?}");
        assert!(thin.iter().all(|l| l.reason == Reason::TooThin { gap: 2.0 }), "{a:?}");
        let c = completeness(&a, &[]);
        assert!(c.reported.iter().filter(|(_, why)| why.contains("nearer than the thinnest")).count() == 2, "{c:?}");
    }

    #[test]
    fn faces_within_the_limits_that_do_not_overlap_say_so() {
        // Two blocks side by side, 10 apart along x: one 2 tall, the other from z = 1 to 11. The
        // first's top (z = 2) and the second's bottom (z = 1) face away from each other 1 apart,
        // within 0.5 to 1.5, but nothing of one lies across from the other.
        let part = union(&cuboid([0.0, 0.0, 0.0], [10.0, 10.0, 2.0]), &cuboid([20.0, 0.0, 1.0], [30.0, 10.0, 11.0]));
        assert_eq!(part.face_count(), 12);
        let a = analyze(&part, &Options { min_thickness: 0.5, ..opts(1.5) }).unwrap();
        assert!(a.pairs.is_empty(), "{:?}", a.pairs);
        let apart: Vec<&Leftover> = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::NoOverlap { .. })).collect();
        assert_eq!(apart.len(), 2, "{a:?}");
        assert!(apart.iter().all(|l| l.reason == Reason::NoOverlap { gap: 1.0 }), "{a:?}");
    }

    #[test]
    fn a_rim_two_walls_share_is_covered_only_when_both_are_built() {
        // The L bracket built with its 40 long leg alone (38 x 20 before joining): that leg's tip
        // is its rim, but the two L-shaped ends run up the other leg too, which is not built.
        let bracket = l_bracket();
        let a = analyze(&bracket, &opts(5.0)).unwrap();
        let long = a.pairs.iter().find(|p| (p.overlap_area - 760.0).abs() < 1e-6).cloned().unwrap_or_else(|| panic!("{:?}", a.pairs));
        let c = completeness(&a, &[long]);
        // Paired: its 2 faces; rims: its tip; reported: the other leg's 2 faces, its tip and the
        // two L-shaped ends.
        assert_eq!((c.paired.len(), c.rims.len(), c.reported.len()), (2, 1, 5), "{c:?}");
        assert!(c.accounts_for_every_face());
        // Both built: all four are rims (an_l_brackets_rims_are_... above).
        assert_eq!(completeness(&a, &a.pairs).rims.len(), 4);
    }

    #[test]
    fn hostile_limits_are_refused() {
        let body = block(10.0, 10.0, 1.0);
        for o in [
            Options { min_thickness: f64::NAN, ..opts(5.0) },
            Options { max_thickness: f64::INFINITY, ..opts(5.0) },
            Options { min_thickness: 3.0, ..opts(2.0) },
            Options { tolerance: -1.0, ..opts(5.0) },
            Options { min_aspect: f64::NAN, ..opts(5.0) },
            Options { min_thickness: -1.0, ..opts(5.0) },
        ] {
            assert!(analyze(&body, &o).is_err(), "{o:?}");
        }
    }

    #[test]
    fn hostile_inputs_to_the_build_are_refused_not_panics() {
        let plate = block(40.0, 30.0, 2.0);
        let a = analyze(&plate, &opts(5.0)).unwrap();
        // No pairs: no sheets, and no body to make of them.
        assert!(sheets(&plate, &[]).unwrap().is_empty());
        assert!(surface_body(&[]).is_err());
        // Pairs of another body: the I-beam's faces 9 and 13 are past the plate's 6.
        let beam = i_beam();
        let other = analyze(&beam, &opts(5.0)).unwrap();
        assert!(sheets(&plate, &other.pairs).is_err());
        // A bad hole size.
        assert!(sheets_with(&plate, &a.pairs, &Build { carry_holes: true, suppress_holes_below: f64::NAN }).is_err());
        // A sheet with no corners.
        let mut s = sheets(&plate, &a.pairs).unwrap();
        s[0].corners.clear();
        assert!(surface_body(&s).is_err());
        // A sheet with NaN corners.
        let mut s = sheets(&plate, &a.pairs).unwrap();
        s[0].corners[0] = [f64::NAN, 0.0, 0.0];
        assert!(surface_body(&s).is_err());
        // A one-face surface body: nothing faces it, nothing pairs.
        let one = surface_body(&sheets(&plate, &a.pairs).unwrap()).unwrap();
        let alone = analyze(&one, &opts(5.0)).unwrap();
        assert!(alone.pairs.is_empty());
        assert_eq!(alone.leftovers.len(), 1, "{alone:?}");
        // A mesh body has no exact faces.
        let tri = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let mesh = solidcraft_kernel::mesh_body(&tri, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert!(analyze(&mesh, &opts(5.0)).is_err());
        assert!(sheets(&mesh, &[]).is_err());
        // Stored points on nothing.
        assert!(pairs_at(&plate, &a, &[[[f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0]]]).is_err());
    }

    /// A tube of radii `inner` and `outer` about the z axis, from `z0` to `z1`.
    fn tube(inner: f64, outer: f64, z0: f64, z1: f64) -> Body {
        let ring = Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), outer), holes: vec![Loop2::circle(Vec2::new(0.0, 0.0), inner)] };
        extrude(&Plane::XY, &[ring], z0, z1).unwrap().pop().unwrap()
    }

    #[test]
    fn a_bore_stepped_between_two_counterbores_is_not_cut_out_at_the_counterbores_width() {
        // A plate 40 x 30 x 4 with counterbores of radius 5, 1 deep, at (20, 15) in its top and
        // its bottom, and a bore of radius 1 through between them. The faces' openings are both
        // radius 5, but at mid-thickness the wall is solid from radius 1 out: cutting the radius-5
        // mouth would take 24 pi of wall away. Not cut: the sheet is the whole 1200 mm², filled
        // over the 25 pi of mouth, and the pair needs a decision.
        let plate = block(40.0, 30.0, 4.0);
        let disc = |r: f64, z0: f64, z1: f64| {
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(20.0, 15.0), r), holes: vec![] }], z0, z1).unwrap().pop().unwrap()
        };
        let cut = |b: &Body, t: &Body| solidcraft_kernel::boolean(b, t, BoolOp::Cut).unwrap().unwrap();
        // The cutters run past the faces they open.
        let part = cut(&cut(&cut(&plate, &disc(5.0, 3.0, 5.0)), &disc(5.0, -1.0, 1.0)), &disc(1.0, -1.0, 5.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let main = a.pairs.iter().find(|p| (p.thickness - 4.0).abs() < 1e-9).unwrap_or_else(|| panic!("{:?}", a.pairs));
        assert!((main.overlap_area - 1200.0).abs() < 1e-6, "{main:?}");
        assert!((main.filled_over - 25.0 * PI).abs() < 1e-3, "{main:?}");
        assert_eq!(main.confidence, Confidence::Review, "{main:?}");
        let s = sheets(&part, std::slice::from_ref(main)).unwrap();
        assert!(s.iter().all(|x| x.holes.is_empty()), "{s:?}");
        // Built on request, the reply says the sheet fills the stepped bore, and the pair, built,
        // is no longer one that needs a decision (by `report`, which knows no choice, too).
        let notes = report_chosen(&a, std::slice::from_ref(main), &s);
        assert!(notes.iter().any(|n| n.contains("built over a bore: stepped")), "{notes:?}");
        // The other pairs for review (none built) are still counted: all but `main`.
        let others = a.pairs.iter().filter(|p| p.confidence == Confidence::Review && p.faces != main.faces).count();
        let counted = |notes: &[String]| notes.iter().any(|n| n.contains("need a decision"));
        let expected = format!("{others} pairs need a decision");
        for notes in [notes.clone(), report(&a, &s)] {
            assert_eq!(counted(&notes), others > 0, "{notes:?}");
            assert!(others == 0 || notes.iter().any(|n| n.starts_with(&expected)), "{notes:?}");
        }
    }

    #[test]
    fn a_blind_pocket_in_a_tubes_outside_keeps_the_round_wall_from_being_built() {
        // The tube of radii 8 and 10, 50 long, with a pocket of radius 1 from outside at z = 25,
        // its floor 9.5 from the axis: the outer face has an opening the bore has not. Its chart
        // area changes by about pi in 2 pi x 500, so the extents and areas still agree; the
        // openings do not. The outer face's offset would carry a hole the wall has not.
        let pocket =
            extrude(&Plane::XZ, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, -25.0), 1.0), holes: vec![] }], 9.5, 14.5).unwrap().pop().unwrap();
        let part = solidcraft_kernel::boolean(&tube(8.0, 10.0, 0.0, 50.0), &pocket, BoolOp::Cut).unwrap().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert_eq!(round[0].confidence, Confidence::Review, "{:?}", round[0]);
        assert!(round[0].notes.iter().any(|n| n.starts_with("opening")), "{:?}", round[0]);
        // Accepted anyway, it is not built.
        let s = sheets(&part, &a.pairs).unwrap();
        assert!(!s.iter().any(|x| x.faces == round[0].faces), "{s:?}");
    }

    #[test]
    fn a_short_small_ring_on_a_long_plate_is_still_paired() {
        // A plate 10,000 x 20 x 2 with a ring of radii 3 and 5, 2 tall (z = 2 to 4), standing on
        // it at the origin. A thousandth of the body is about 10: a probe that far from the
        // ring's faces misses a band 2 tall along the axis, and round a radius of 3 or 5 leaves
        // the cylinder by far more than half of it. The ring is still one round wall 2 thick.
        let part = union(&cuboid([-10.0, -10.0, 0.0], [9990.0, 10.0, 2.0]), &tube(3.0, 5.0, 2.0, 4.0));
        let loose = Options { min_thickness: 0.0, max_thickness: 2.5, min_aspect: 0.0, tolerance: 0.0 };
        let a = analyze(&part, &loose).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert!((round[0].thickness - 2.0).abs() < 1e-9, "{:?}", round[0]);
        // Its pick points lie on radii 5 and 3, on the band.
        for p in round[0].points {
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!(((r - 5.0).abs() < 1e-6 || (r - 3.0).abs() < 1e-6) && (2.0..=4.0).contains(&p[2]), "{p:?}");
        }
        // The plate's own wall is paired too.
        assert!(a.pairs.iter().any(|p| !p.is_round() && (p.thickness - 2.0).abs() < 1e-9), "{:?}", a.pairs);
    }

    #[test]
    fn two_tubes_one_inside_the_other_are_not_one_thick_wall() {
        // Tubes of radii 8 to 10 and 12 to 14, 50 long, joined by a ring of radii 8 to 14 from
        // z = 50 to 52. With limits up to 7 and no aspect limit, the bore (8) and the outside
        // (14) face each other 6 apart over the same length, but the faces at 10 and 12 lie
        // between them over it: air between two walls, not one wall 6 thick.
        let part = union(&union(&tube(8.0, 10.0, 0.0, 50.0), &tube(12.0, 14.0, 0.0, 50.0)), &tube(8.0, 14.0, 50.0, 52.0));
        let loose = Options { min_thickness: 0.0, max_thickness: 7.0, min_aspect: 0.0, tolerance: 0.0 };
        let a = analyze(&part, &loose).unwrap();
        let across: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round() && (p.thickness - 6.0).abs() < 1e-9).collect();
        assert!(!across.is_empty(), "{:?}", a.pairs);
        for p in across {
            assert_eq!(p.confidence, Confidence::Review, "{p:?}");
            assert!(p.notes.iter().any(|n| n.starts_with("blocked")), "{p:?}");
        }
        // One tube of radii 8 to 14: one wall 6 thick, its sheet at radius 11.
        let solid = tube(8.0, 14.0, 0.0, 50.0);
        let a = analyze(&solid, &loose).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        assert!(round.len() == 1 && round[0].confidence == Confidence::High && (round[0].thickness - 6.0).abs() < 1e-9, "{:?}", a.pairs);
        let s = sheets(&solid, &confident(&a)).unwrap();
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        // 2 pi 11 x 50 = 1100 pi.
        assert!((m.area - 1100.0 * PI).abs() < 1100.0 * PI * 1e-3, "{m:?}");
    }

    #[test]
    fn a_bore_and_an_outside_at_different_places_along_the_axis_are_no_pair() {
        // A tube of radii 8 to 20 from z = 0 to 10 on a solid round of radius 14 from z = 10 to
        // 30: the bore (8) and the round's outside (14) face each other 6 apart, within 0 to 7,
        // but over z 0..10 and z 10..30: they share no area, so they are no pair, and both say
        // that a face 6 away does not overlap them.
        let round =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 14.0), holes: vec![] }], 10.0, 20.0).unwrap().pop().unwrap();
        let part = union(&tube(8.0, 20.0, 0.0, 10.0), &round);
        let loose = Options { min_thickness: 0.0, max_thickness: 7.0, min_aspect: 0.0, tolerance: 0.0 };
        let a = analyze(&part, &loose).unwrap();
        assert!(!a.pairs.iter().any(Pair::is_round), "{:?}", a.pairs);
        let apart = a.leftovers.iter().filter(|l| matches!(l.reason, Reason::NoOverlap { gap } if (gap - 6.0).abs() < 1e-9)).count();
        assert_eq!(apart, 2, "{:?}", a.leftovers);
    }

    /// A disc of radius `r` about the z axis from `z0` to `z1`.
    fn disc(r: f64, z0: f64, z1: f64) -> Body {
        extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), r), holes: vec![] }], z0, z1).unwrap().pop().unwrap()
    }

    fn cut(a: &Body, b: &Body) -> Body {
        solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap()
    }

    /// The total area of the sheets, each a body of its own.
    fn sheet_area(s: &[Sheet]) -> f64 {
        surface_bodies(s, false).unwrap().iter().map(|b| solidcraft_kernel::measure(b).unwrap().area).sum()
    }

    /// A plate 60 x 60 x 4 (z 0..4) and a tube of radii 8 and 10 standing on it at the origin up
    /// to z = 40, its bore of radius 8 running on through the plate.
    fn tube_on_plate() -> Body {
        let part = union(&cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, 4.0]), &tube(8.0, 10.0, 2.0, 40.0));
        cut(&part, &disc(8.0, -1.0, 41.0))
    }

    #[test]
    fn a_tube_on_a_plate_is_joined_on_the_circle_its_halfway_cylinder_meets_the_plates_halfway_plane() {
        // The plate's sheet at z = 2 reaches in to the tube's halfway radius 9: 3600 - 81 pi. The
        // tube's sheet, radius 9, runs from its top (z = 40) down to the plate's halfway plane
        // (z = 2): 2 pi 9 38 = 684 pi. Before the joint the tube's sheet stood on the plate's top
        // (z = 4, 648 pi) and the plate's sheet had the bore's hole (3600 - 64 pi).
        let part = tube_on_plate();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!((round.len(), flat.len()), (1, 1), "{:?}", a.pairs);
        // The tube's wall: its outside (z 4..40) is all faced by the bore (z 0..40), which runs on
        // only past its end: one wall, built from the outside's offset.
        assert_eq!(round[0].confidence, Confidence::High, "{:?}", round[0]);
        assert!((round[0].overlap_area - 648.0 * PI).abs() < 648.0 * PI * 1e-3, "{:?}", round[0]);
        assert_eq!(flat[0].confidence, Confidence::High, "{:?}", flat[0]);
        assert!((flat[0].overlap_area - (3600.0 - 64.0 * PI)).abs() < 1e-3, "{:?}", flat[0]);
        // No two flat walls meet: no joint between flat walls is listed.
        assert!(flat_joints_as_built(&part, &a).is_empty());
        // One joint, a circle of radius 9 about (0, 0, 2).
        assert_eq!(a.joints.len(), 1, "{:?}", a.joints);
        let JointKind::Circle { centre, radius } = a.joints[0].kind.clone() else { panic!("{:?}", a.joints) };
        assert!((radius - 9.0).abs() < 1e-9 && near(centre, [0.0, 0.0, 2.0], 1e-9), "{:?}", a.joints);
        let s = sheets(&part, &confident(&a)).unwrap();
        let expected = 3600.0 + 603.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected}");
        let plate = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        assert_eq!(plate.holes.len(), 1, "{plate:?}");
        assert!(round_about(&plate.holes[0], Vec2::new(0.0, 0.0), 9.0, 9.0, 1e-6), "{plate:?}");
        // Nothing is left unjoined or filled over: the tube's foot is the joint's.
        let notes = report(&a, &s);
        assert!(!notes.iter().any(|n| n.contains("a joint") || n.contains("filled over")), "{notes:?}");
        // Sewn into one body, the same area.
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-4, "{m:?}");
    }

    #[test]
    fn round_ends_needing_different_travels_are_carried_each_its_own_distance() {
        // A tube between plates 4 and 4.002 thick: its sheet's ends travel 2 and 2.001 to the
        // plates' halfway planes. In a body about 94 across the joint tolerance is about 1e-4;
        // the old grouping slack (100 times it, about 1e-2) took both ends together and carried
        // both 2, so the second stopped 0.001 short. Now two extensions, each its own distance.
        // Two edges of one end (the same 2, to rounding) are still carried together.
        let tol = 94.0 * 1e-6;
        let end = |flat: usize, z: f64, distance: f64| RoundEnd { round: 2, flat, at: [9.0, 0.0, z], distance };
        let ends = vec![end(0, 4.0, 2.0), end(1, 36.0, 2.001), end(0, 4.0, 2.0 + 1e-12)];
        let groups = carried_together(ends, tol);
        assert_eq!(groups.len(), 2, "{groups:?}");
        assert_eq!(groups[0].0, 2.0, "{groups:?}");
        assert_eq!(groups[0].1.len(), 2, "{groups:?}");
        assert_eq!(groups[1], (2.001, vec![[9.0, 0.0, 36.0]]), "{groups:?}");
        // Ends as far as each other (within tol) go in one extension.
        let both = carried_together(vec![end(0, 4.0, 2.0), end(1, 36.0, 2.0 + tol * 0.5)], tol);
        assert_eq!(both.len(), 1, "{both:?}");
        assert!(carried_together(Vec::new(), tol).is_empty());
    }

    #[test]
    fn half_a_tube_on_a_plate_is_not_joined_on_a_circle_but_the_whole_tube_is() {
        // Half a tube (radii 8 and 10, angles 0 to 180 degrees, z 2..40) standing on the plate
        // 60 x 60 x 4: its two faces cover the same half of the wall, so it is a whole wall, but
        // it does not go round its axis. The plate's halfway plane z = 2 meets its halfway
        // cylinder in an arc only: no circle joint, reported not joined (in the analysis and the
        // build), and the plate's sheet keeps its own edge there.
        let half = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(8.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
                    Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(-8.0, 0.0) },
                    Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start: PI, sweep: -PI },
                ],
            },
            holes: vec![],
        };
        let wall = extrude(&Plane::XY, &[half], 2.0, 40.0).unwrap().pop().unwrap();
        let part = union(&cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, 4.0]), &wall);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<usize> = a.pairs.iter().enumerate().filter(|(_, p)| p.is_round()).map(|(i, _)| i).collect();
        assert_eq!(round.len(), 1, "{:?}", a.pairs);
        assert!(a.pairs[round[0]].round.as_ref().is_some_and(|r| r.whole && !r.full), "{:?}", a.pairs[round[0]]);
        assert!(!a.joints.iter().any(|j| matches!(j.kind, JointKind::Circle { .. })), "{:?}", a.joints);
        let arc = a
            .joints
            .iter()
            .filter(|j| j.pairs[1] == round[0] && matches!(&j.kind, JointKind::Open(why) if why.contains("does not go all the way round")))
            .count();
        assert_eq!(arc, 1, "{:?}", a.joints);
        let s = sheets(&part, &a.pairs).unwrap();
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(notes.iter().any(|n| n.contains("a joint with the round wall") && n.contains("does not go all the way round")), "{notes:?}");
        // The round sheet stands on the plate's top, z 4..40, uncarried: pi 9 36 = 324 pi.
        let tube_sheet = s.iter().find(|x| x.body.is_some()).unwrap_or_else(|| panic!("{s:?}"));
        let m = solidcraft_kernel::measure(tube_sheet.body.as_ref().unwrap()).unwrap();
        assert!((m.area - 324.0 * PI).abs() < 324.0 * PI * 1e-4, "{m:?}");
        // The whole tube still is joined on the circle.
        let a = analyze(&tube_on_plate(), &opts(5.0)).unwrap();
        assert!(a.pairs.iter().any(|p| p.round.as_ref().is_some_and(|r| r.full)), "{:?}", a.pairs);
        assert!(a.joints.iter().any(|j| matches!(j.kind, JointKind::Circle { .. })), "{:?}", a.joints);
    }

    #[test]
    fn a_ring_round_a_tube_is_a_t_joined_on_the_circle_of_the_tubes_halfway_radius() {
        // A tube of radii 8 and 10, z 0..40, with a ring of radii 10 to 30, z 18..22, round it.
        // The ring's sheet at z = 20 reaches in to radius 9: pi (900 - 81) = 819 pi. The tube's
        // outside is cut in two by the ring; each half's sheet runs to z = 20, together the whole
        // 2 pi 9 40 = 720 pi. In all 1539 pi.
        let part = union(&tube(8.0, 10.0, 0.0, 40.0), &tube(9.0, 30.0, 18.0, 22.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<&Pair> = a.pairs.iter().filter(|p| p.is_round()).collect();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!((round.len(), flat.len()), (2, 1), "{:?}", a.pairs);
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        let circles = a.joints.iter().filter(|j| matches!(j.kind, JointKind::Circle { radius, .. } if (radius - 9.0).abs() < 1e-9)).count();
        assert_eq!((a.joints.len(), circles), (2, 2), "{:?}", a.joints);
        let s = sheets(&part, &confident(&a)).unwrap();
        let expected = 1539.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected}");
        let notes = report(&a, &s);
        assert!(!notes.iter().any(|n| n.contains("a joint") || n.contains("filled over")), "{notes:?}");
        // The ring's step (the tube's wall between its faces) is the joint's while the tube is
        // built with it, and said again when the ring is built without the tube.
        let ring = flat[0];
        assert!(!ring.explained.is_empty(), "{ring:?}");
        assert!(!notes.iter().any(|n| n.contains("that accounts for it is not made")), "{notes:?}");
        let alone = sheets(&part, std::slice::from_ref(ring)).unwrap();
        let notes = report_chosen(&a, std::slice::from_ref(ring), &alone);
        assert!(notes.iter().any(|n| n.contains("that accounts for it is not made")), "{notes:?}");
    }

    #[test]
    fn a_cups_bottom_reaches_out_to_the_circle_of_its_walls_halfway_radius() {
        // A cup: a bottom of radius 20, z 0..2, and a wall of radii 18 and 20 up to z = 40. The
        // bottom's sheet at z = 1 reaches out from its floor's radius 18 to 19: 361 pi. The
        // wall's, radius 19, runs from z = 40 down to z = 1: 2 pi 19 39 = 1482 pi. In all 1843 pi.
        let part = union(&disc(20.0, 0.0, 2.0), &tube(18.0, 20.0, 1.0, 40.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert!(a.pairs.iter().all(|p| p.confidence == Confidence::High), "{:?}", a.pairs);
        let s = sheets(&part, &confident(&a)).unwrap();
        let expected = 1843.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected} {:?} {:?}", a.pairs, a.joints);
        assert!(!report(&a, &s).iter().any(|n| n.contains("a joint")), "{:?}", report(&a, &s));
        // The bottom's sheet reaches radius 19 and no farther.
        let floor = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        assert!(round_about(&floor.outline, Vec2::new(0.0, 0.0), 19.0, 19.0, 1e-6), "{floor:?}");
        // A hole of radius 2 through the bottom, 8 off the axis, stays open: the bottom's sheet
        // is 361 pi - 4 pi = 357 pi, the whole 1839 pi.
        let hole =
            extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(8.0, 0.0), 2.0), holes: vec![] }], -1.0, 3.0).unwrap().pop().unwrap();
        let holed = cut(&part, &hole);
        let a = analyze(&holed, &opts(5.0)).unwrap();
        let s = sheets(&holed, &confident(&a)).unwrap();
        let floor = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        assert_eq!(floor.holes.len(), 1, "{floor:?}");
        assert!(round_about(&floor.holes[0], Vec2::new(8.0, 0.0), 2.0, 2.0, 1e-6), "{floor:?}");
        let expected = 1839.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected} {:?} {:?}", a.pairs, a.joints);
    }

    #[test]
    fn a_slanted_bore_through_a_plate_is_carried_as_the_ellipse_it_cuts_the_halfway_plane_in() {
        // A plate 40 x 30 x 2 with a bore of radius 3 through (20, 15, 1), its axis tilted 30
        // degrees from z: the halfway plane z = 1 cuts it in an ellipse of semi-axes 3 and
        // 3 / cos 30, centred at (20, 15). The sheet is 1200 - 9 pi / cos 30. The two faces'
        // openings are that ellipse moved 1 tan 30 either way; what they share is smaller.
        let (s30, c30) = (30f64.to_radians().sin(), 30f64.to_radians().cos());
        let axis = Vec3::new(s30, 0.0, c30);
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 1.0) - axis * 10.0, axis, 3.0, 20.0).unwrap();
        let part = cut(&block(40.0, 30.0, 2.0), &drill);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - 9.0 * PI / c30;
        assert!((flat[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].confidence, Confidence::High, "{:?}", flat[0]);
        // The bore's slant is no opening filled over.
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 1, "{s:?}");
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
        // Square to the plate, the bore's own section is the openings': 1200 - 9 pi, as before.
        let square =
            cut(&block(40.0, 30.0, 2.0), &solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 4.0).unwrap());
        let a = analyze(&square, &opts(5.0)).unwrap();
        let m = solidcraft_kernel::measure(&surface_body(&sheets(&square, &confident(&a)).unwrap()).unwrap()).unwrap();
        assert!((m.area - (1200.0 - 9.0 * PI)).abs() < 0.05, "{m:?}");
    }

    #[test]
    fn a_steep_bore_whose_mouths_share_nothing_is_still_carried_as_its_ellipse() {
        // A plate 40 x 30 x 4 with a bore of radius 1 through (20, 15, 2), its axis tilted 60
        // degrees from z: each face's mouth is an ellipse 4 long (2 / cos 60) whose centres lie
        // 2 tan 60 = 3.46 either side of (20, 15), so the two mouths share nothing. The halfway
        // plane z = 2 cuts the bore in the ellipse of semi-axes 1 and 1 / cos 60 = 2: the sheet
        // is 1200 - 2 pi, one hole, nothing filled over.
        let (s60, c60) = (3f64.sqrt() / 2.0, 0.5);
        let axis = Vec3::new(s60, 0.0, c60);
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 2.0) - axis * 10.0, axis, 1.0, 20.0).unwrap();
        let part = cut(&block(40.0, 30.0, 4.0), &drill);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - 2.0 * PI;
        assert!((flat[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        assert_eq!(flat[0].confidence, Confidence::High, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 1, "{s:?}");
        let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
    }

    #[test]
    fn a_bore_tilted_one_in_4096_is_cut_as_its_halfway_section() {
        // A plate 40 x 30 x 4 with a bore of radius 1 through (20, 15, 2), its axis (1, 0, 4096):
        // the halfway plane z = 2 cuts it in the ellipse of semi-axes 1 and √(1 + 2^-24) (the two
        // differ by about 3e-8, within the circle-joint tolerance), but its mouths lie 4 / 4096
        // = 0.00098 apart, and what they share is about 0.002 mm² short of the section. The
        // sheet is 1200 - pi √(1 + 2^-24), one hole, nothing filled over.
        let axis = Vec3::new(1.0, 0.0, 4096.0) * (1.0 / (1.0f64 + 4096.0 * 4096.0).sqrt());
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 2.0) - axis * 10.0, axis, 1.0, 20.0).unwrap();
        let part = cut(&block(40.0, 30.0, 4.0), &drill);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - PI * (1.0f64 + 1.0 / (4096.0 * 4096.0)).sqrt();
        assert!((flat[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        let s = sheets(&part, &confident(&a)).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 1, "{s:?}");
    }

    #[test]
    fn two_parallel_slanted_bores_close_together_are_two_holes() {
        // A plate 40 x 30 x 4 with two bores of radius 1, their axes tilted 30 degrees from z
        // toward x, through (20, 15, 2) and (20, 18, 2): 3 apart across the tilt, within 100
        // times a tolerance of 0.04. Two cylinders, two sections: each the ellipse of semi-axes 1
        // and 1 / cos 30, so the sheet is 1200 - 2 pi / cos 30, two holes.
        let (s30, c30) = (0.5, 3f64.sqrt() / 2.0);
        let axis = Vec3::new(s30, 0.0, c30);
        let drill = |y: f64| solidcraft_kernel::cylinder(Vec3::new(20.0, y, 2.0) - axis * 10.0, axis, 1.0, 20.0).unwrap();
        let part = cut(&cut(&block(40.0, 30.0, 4.0), &drill(15.0)), &drill(18.0));
        let loose = Options { tolerance: 0.04, ..opts(5.0) };
        let a = analyze(&part, &loose).unwrap();
        let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
        assert_eq!(flat.len(), 1, "{:?}", a.pairs);
        let expected = 1200.0 - 2.0 * PI / c30;
        assert!((flat[0].overlap_area - expected).abs() < 1e-3, "{} against {expected}: {:?}", flat[0].overlap_area, flat[0]);
        assert_eq!(flat[0].filled_over, 0.0, "{:?}", flat[0]);
        let s = sheets(&part, std::slice::from_ref(flat[0])).unwrap();
        assert_eq!(s.iter().map(|x| x.holes.len()).sum::<usize>(), 2, "{s:?}");
    }

    /// The plate of `a_slanted_bore_through_a_plate_is_carried_as_the_ellipse_it_cuts_the_halfway_plane_in`
    /// (40 x 30 x 2, a bore of radius 3 through (20, 15, 1) tilted 30 degrees from z toward x),
    /// and the bore's axis.
    fn slanted_bore_plate() -> (Body, Vec3) {
        let (s30, c30) = (0.5, 3f64.sqrt() / 2.0);
        let axis = Vec3::new(s30, 0.0, c30);
        let drill = solidcraft_kernel::cylinder(Vec3::new(20.0, 15.0, 1.0) - axis * 10.0, axis, 3.0, 20.0).unwrap();
        (cut(&block(40.0, 30.0, 2.0), &drill), axis)
    }

    /// The faces of `b` that are not flat.
    fn curved_faces(b: &Body) -> Vec<usize> {
        b.faces(0.01).unwrap().iter().enumerate().filter(|(_, f)| f.plane_normal.is_none()).map(|(i, _)| i).collect()
    }

    /// Whether two loops are the same segments, their numbers equal to `tol`.
    fn same_loop(x: &Loop2, y: &Loop2, tol: f64) -> bool {
        let p = |v: &Vec2, w: &Vec2| (v.x - w.x).abs() <= tol && (v.y - w.y).abs() <= tol;
        x.segs.len() == y.segs.len()
            && x.segs.iter().zip(&y.segs).all(|pair| match pair {
                (Seg2::Conic { a, apex, b, w }, Seg2::Conic { a: a2, apex: apex2, b: b2, w: w2 }) => {
                    p(a, a2) && p(apex, apex2) && p(b, b2) && (w - w2).abs() <= tol
                }
                (s, t) => s == t,
            })
    }

    /// The slanted bore's plate's flat pair and its sheets, checked against the one-face bore's:
    /// the same overlap (1200 - 9 pi / cos 30), nothing filled over, and the same exact ellipse
    /// hole.
    fn same_as_one_face_bore(part: &Body) {
        let (whole, _) = slanted_bore_plate();
        let read = |b: &Body| {
            let a = analyze(b, &opts(5.0)).unwrap();
            let flat: Vec<Pair> = a.pairs.iter().filter(|p| !p.is_round()).cloned().collect();
            assert_eq!(flat.len(), 1, "{:?}", a.pairs);
            let s = sheets(b, &flat).unwrap();
            (flat, s)
        };
        let ((one, s1), (split, s2)) = (read(&whole), read(part));
        let expected = 1200.0 - 9.0 * PI / (3f64.sqrt() / 2.0);
        assert!((split[0].overlap_area - expected).abs() < 1e-6, "{} against {expected}: {:?}", split[0].overlap_area, split[0]);
        assert!((split[0].overlap_area - one[0].overlap_area).abs() < 1e-9, "{:?} against {:?}", split[0], one[0]);
        assert_eq!(split[0].filled_over, 0.0, "{:?}", split[0]);
        assert_eq!(split[0].confidence, Confidence::High, "{:?}", split[0]);
        assert!(split[0].notes.is_empty(), "{:?}", split[0].notes);
        assert_eq!((s1.len(), s2.len()), (1, 1), "{s2:?}");
        assert_eq!(s2[0].holes.len(), 1, "{s2:?}");
        assert!(s2[0].holes[0].segs.iter().all(|x| matches!(x, Seg2::Conic { .. })), "{s2:?}");
        assert!(same_loop(&s2[0].holes[0], &s1[0].holes[0], 1e-9), "{:?} against {:?}", s2[0].holes, s1[0].holes);
        let m = solidcraft_kernel::measure(&surface_body(&s2).unwrap()).unwrap();
        assert!((m.area - expected).abs() < expected * 1e-5, "{} against {expected}", m.area);
    }

    #[test]
    fn a_slanted_bore_in_two_halves_along_its_axis_is_cut_as_one_ellipse() {
        // The slanted bore's cylinder split in two halves by the plane through its axis and y
        // (the kernel's split gives three pieces here, a half perhaps also cut at the face's own
        // seam):
        // each piece borders both faces. One bore, cut as the same ellipse as the one face.
        let (part, axis) = slanted_bore_plate();
        let round = curved_faces(&part);
        assert_eq!(round.len(), 1);
        let along = Plane { origin: Vec3::new(20.0, 15.0, 1.0), x: axis, y: Vec3::new(0.0, 1.0, 0.0) };
        let halves = solidcraft_kernel::split_faces(&part, &round, &solidcraft_kernel::SplitTool::Plane(along)).unwrap();
        assert!(curved_faces(&halves).len() >= 2, "{}", curved_faces(&halves).len());
        same_as_one_face_bore(&halves);
    }

    #[test]
    fn a_slanted_bore_in_two_pieces_stacked_across_its_axis_is_cut_as_one_ellipse() {
        // The slanted bore's cylinder split by the plane z = 0.5, across its axis: the lower
        // piece borders only the bottom face, the upper only the top. Together they border both:
        // one bore, cut as the same ellipse as the one face.
        let (part, _) = slanted_bore_plate();
        let round = curved_faces(&part);
        let across = Plane { origin: Vec3::new(0.0, 0.0, 0.5), ..Plane::XY };
        let stacked = solidcraft_kernel::split_faces(&part, &round, &solidcraft_kernel::SplitTool::Plane(across)).unwrap();
        assert_eq!(curved_faces(&stacked).len(), 2);
        same_as_one_face_bore(&stacked);
    }

    #[test]
    fn plates_with_round_and_slanted_holes_read_back_from_step_give_the_same_mid_surface() {
        // The round-hole plate of `a_hole_through_a_plate_is_carried_to_its_surface_round`
        // (1200 - 25 pi, a hole of radius 5) and the slanted-bore plate (1200 - 9 pi / cos 30, its
        // ellipse), each written to STEP and read back (which may keep a bore as several faces):
        // the same pair, sheet, holes and area as before export.
        let hole = Loop2::circle(Vec2::new(20.0, 15.0), 5.0);
        let round = extrude(&Plane::XY, &[Region2 { outer: rect(40.0, 30.0).outer, holes: vec![hole] }], 0.0, 2.0).unwrap().pop().unwrap();
        let (slanted, _) = slanted_bore_plate();
        for (solid, expected) in [(round, 1200.0 - 25.0 * PI), (slanted, 1200.0 - 9.0 * PI / (3f64.sqrt() / 2.0))] {
            let step = solidcraft_kernel::step_export(&[&solid], "SolidCraft").unwrap();
            let read = solidcraft_kernel::step_import(&step).unwrap();
            let back = &read.bodies[0].body;
            assert!(!back.is_mesh());
            let mid = |b: &Body| {
                let a = analyze(b, &opts(5.0)).unwrap();
                let s = sheets(b, &confident(&a)).unwrap();
                let holes: Vec<f64> = s.iter().flat_map(|x| &x.holes).map(|h| Region2 { outer: h.ccw(), holes: Vec::new() }.area()).collect();
                let m = solidcraft_kernel::measure(&surface_body(&s).unwrap()).unwrap();
                (walls(&a), s.len(), holes, m.area)
            };
            let ((wa, na, ha, ma), (wb, nb, hb, mb)) = (mid(&solid), mid(back));
            assert_eq!(wa.len(), 1, "{wa:?}");
            assert_eq!(wa.len(), wb.len(), "{wa:?} against {wb:?}");
            for (x, y) in wa.iter().zip(&wb) {
                assert!((x.0 - y.0).abs() < 1e-6 && (x.1 - y.1).abs() < 1e-6 && x.2 == y.2, "{wa:?} against {wb:?}");
            }
            assert_eq!((na, ha.len()), (nb, hb.len()), "{ha:?} against {hb:?}");
            assert_eq!(ha.len(), 1, "{ha:?}");
            assert!(ha.iter().zip(&hb).all(|(x, y)| (x - y).abs() < 1e-6), "{ha:?} against {hb:?}");
            assert!((ma - expected).abs() < 0.05 && (mb - ma).abs() < 1e-6, "{mb} against {ma} and {expected}");
        }
    }

    #[test]
    fn a_tube_at_a_plates_edge_is_not_joined_past_the_plates_outline() {
        // The plate of `tube_on_plate` (60 x 60 x 4) with the tube of radii 8 and 10 standing at
        // (19, 0), its bore running on through: the ring a wall thickness outside the tube (radii
        // 10 to 12) runs past the plate's edge x = 30 (to x = 31). Joining would add the tube's
        // foot to the plate's sheet out there: not joined, and said why. The plate's sheet keeps
        // the bore's hole (3600 - 64 pi) and the tube's sheet stands on the plate's top (z 4..40,
        // 2 pi 9 36 = 648 pi): 3600 + 584 pi in all.
        let o = Vec2::new(19.0, 0.0);
        let ring = Region2 { outer: Loop2::circle(o, 10.0), holes: vec![Loop2::circle(o, 8.0)] };
        let tube = extrude(&Plane::XY, &[ring], 2.0, 40.0).unwrap().pop().unwrap();
        let bore = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(o, 8.0), holes: vec![] }], -1.0, 41.0).unwrap().pop().unwrap();
        let part = cut(&union(&cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, 4.0]), &tube), &bore);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert!(a.joints.iter().any(|j| matches!(j.kind, JointKind::Circle { .. })), "{:?}", a.joints);
        let chosen: Vec<Pair> = a.pairs.iter().filter(|p| p.is_round() || (p.thickness - 4.0).abs() < 1e-9).cloned().collect();
        let s = sheets(&part, &chosen).unwrap();
        let expected = 3600.0 + 584.0 * PI;
        let total = sheet_area(&s);
        assert!((total - expected).abs() < expected * 1e-4, "{total} against {expected}");
        let notes = report_chosen(&a, &chosen, &s);
        assert!(notes.iter().any(|n| n.contains("a joint with the round wall") && n.contains("does not reach all the way round")), "{notes:?}");
    }

    /// A plate 120 x 60 x 4 (x -30..90, z 0..4) stepped underneath: from x = 30 on its bottom is
    /// at z = 1. Its top is one face, in two flat pairs: 4 thick (halfway plane z = 2) over x
    /// -30..30 and 3 thick (z = 2.5) over 30..90. A tube of radii 8 and 10 stands on the top at
    /// `o` up to z = 40, its bore of radius 8 running on through the plate.
    fn tube_on_stepped_plate(o: Vec2) -> Body {
        let slab = cuboid([-30.0, -30.0, 0.0], [90.0, 30.0, 4.0]);
        let step = cuboid([30.0, -31.0, 0.0], [91.0, 31.0, 1.0]);
        let ring = Region2 { outer: Loop2::circle(o, 10.0), holes: vec![Loop2::circle(o, 8.0)] };
        let tube = extrude(&Plane::XY, &[ring], 2.0, 40.0).unwrap().pop().unwrap();
        let bore = extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(o, 8.0), holes: vec![] }], -1.0, 41.0).unwrap().pop().unwrap();
        cut(&union(&cut(&slab, &step), &tube), &bore)
    }

    #[test]
    fn a_tube_on_a_stepped_plate_is_carried_to_the_halfway_plane_of_the_step_it_stands_on() {
        // The tube's foot edge lies between the plate's top and the tube's outside: an end for
        // each of the two flat pairs holding the top. Only the step under the tube runs round it,
        // so the tube's sheet is carried to that step's halfway plane, whichever pair comes first:
        // standing over the 4 thick step, from z = 40 down to 2 (2 pi 9 38 = 684 pi); over the 3
        // thick one, down to 2.5 (2 pi 9 37.5 = 675 pi). Carried to the other step's plane it
        // would be 675 pi and 684 pi. Every joint is made and none is reported otherwise.
        for (o, down_to) in [(Vec2::new(0.0, 0.0), 2.0), (Vec2::new(60.0, 0.0), 2.5)] {
            let part = tube_on_stepped_plate(o);
            let a = analyze(&part, &opts(5.0)).unwrap();
            let flat: Vec<&Pair> = a.pairs.iter().filter(|p| !p.is_round()).collect();
            assert_eq!(flat.len(), 2, "{:?}", a.pairs);
            assert_eq!(flat[0].faces.iter().filter(|f| flat[1].faces.contains(f)).count(), 1, "{flat:?}");
            assert_eq!(a.pairs.iter().filter(|p| p.is_round()).count(), 1, "{:?}", a.pairs);
            // A circle joint read for each flat pair: the analysis cannot tell which is under it.
            assert_eq!(a.joints.iter().filter(|j| matches!(j.kind, JointKind::Circle { .. })).count(), 2, "{:?}", a.joints);
            let expected = 2.0 * PI * 9.0 * (40.0 - down_to);
            for pairs in [a.pairs.clone(), a.pairs.iter().rev().cloned().collect()] {
                let s = sheets(&part, &pairs).unwrap();
                let tube_sheet = s.iter().find(|x| x.body.is_some()).unwrap_or_else(|| panic!("{s:?}"));
                let m = solidcraft_kernel::measure(tube_sheet.body.as_ref().unwrap()).unwrap();
                assert!((m.area - expected).abs() < expected * 1e-4, "at {o:?}: {} against {expected}", m.area);
                let notes = report_chosen(&a, &pairs, &s);
                assert!(!notes.iter().any(|n| n.contains("a joint")), "at {o:?}: {notes:?}");
            }
        }
    }

    #[test]
    fn a_round_end_that_misses_the_flat_walls_plane_is_not_carried_and_the_joint_is_not_made() {
        // The tube on the plate (`tube_on_plate`): its sheet's foot at z = 4 is 2 from the
        // plate's halfway plane z = 2. Carried 2, its rim lies on the plane: kept (684 pi), the
        // joint made. Told to travel 1.5, the extension works but its rim lies at z = 2.5, off
        // the plane: the sheet keeps its own end (2 pi 9 36 = 648 pi) and the joint is named not
        // made, with why. An end two joined flat walls both claim is carried to neither.
        let part = tube_on_plate();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let ri = a.pairs.iter().position(Pair::is_round).unwrap();
        let fi = a.pairs.iter().position(|p| !p.is_round()).unwrap();
        let (_, ends) = round_joints(&part, &Query::new(part.record()), &a.pairs);
        assert!(!ends.is_empty() && ends.iter().all(|x| x.round == ri && x.flat == fi && (x.distance - 2.0).abs() < 1e-9), "{ends:?}");
        let p = &a.pairs[ri];
        let sheet = || offset_surface(&part, &[p.round.as_ref().unwrap().sheet_face], -(p.thickness * 0.5), 1e-3).unwrap();
        let tol = (part.size() * 1e-6).max(1e-6);
        let area = |b: &Body| solidcraft_kernel::measure(b).unwrap().area;
        let (made, notes, missed) = carry_ends(sheet(), &ends, &a.pairs, ri, &[(fi, ri)], tol);
        assert!(notes.is_empty() && missed.is_empty(), "{notes:?} {missed:?}");
        assert!((area(&made) - 684.0 * PI).abs() < 684.0 * PI * 1e-4, "{}", area(&made));
        assert!(rim_on(&made, &a.pairs[fi].mid, tol));
        // Not joined on the flat side: not carried at all.
        let (made, notes, missed) = carry_ends(sheet(), &ends, &a.pairs, ri, &[], tol);
        assert!(notes.is_empty() && missed.is_empty(), "{notes:?} {missed:?}");
        assert!((area(&made) - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", area(&made));
        assert!(!rim_on(&made, &a.pairs[fi].mid, tol));
        // Short of the plane.
        let short: Vec<RoundEnd> = ends.iter().map(|x| RoundEnd { distance: 1.5, ..*x }).collect();
        let (made, notes, missed) = carry_ends(sheet(), &short, &a.pairs, ri, &[(fi, ri)], tol);
        assert!((area(&made) - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", area(&made));
        assert!(notes.iter().any(|n| n.contains("does not lie on the flat wall's halfway plane")), "{notes:?}");
        assert_eq!(missed.len(), 1, "{missed:?}");
        assert!(missed[0].0 == fi && missed[0].1.contains("does not lie on this sheet's halfway plane"), "{missed:?}");
        // Claimed by a second joined flat pair at the same place: carried to neither.
        let mut both = ends.clone();
        both.extend(ends.iter().map(|x| RoundEnd { flat: fi + 100, ..*x }));
        let (made, _, missed) = carry_ends(sheet(), &both, &a.pairs, ri, &[(fi, ri), (fi + 100, ri)], tol);
        assert!((area(&made) - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", area(&made));
        let mut flats: Vec<usize> = missed.iter().map(|(f, _)| *f).collect();
        flats.sort_unstable();
        assert_eq!(flats, vec![fi, fi + 100], "{missed:?}");
        assert!(missed.iter().all(|(_, why)| why.contains("not decided")), "{missed:?}");
    }

    #[test]
    fn a_round_end_not_carried_leaves_the_flat_sheet_its_own_outline() {
        // The tube on the plate (`tube_on_plate`), its end told to travel 1.5 instead of 2: the
        // extended rim lies at z = 2.5, off the plate's halfway plane z = 2, and the kernel's rim
        // check refuses it. Both sheets keep their own edges: the tube's stands on the plate's
        // top (2 pi 9 36 = 648 pi), and the plate's is exactly the sheet built without the joint
        // (the plate chosen alone): the bore's hole of radius 8, not the joint's circle of
        // radius 9. The joint is named not made, with why.
        let part = tube_on_plate();
        let a = analyze(&part, &opts(5.0)).unwrap();
        let short: Carry = |made, ends, pairs, round, joined_to, tol| {
            let short: Vec<RoundEnd> = ends.iter().map(|x| RoundEnd { distance: 1.5, ..*x }).collect();
            carry_ends(made, &short, pairs, round, joined_to, tol)
        };
        let s = sheets_carried(&part, &a.pairs, &Build::default(), short).unwrap();
        let plate = s.iter().find(|x| x.body.is_none()).unwrap_or_else(|| panic!("{s:?}"));
        let tube_sheet = s.iter().find_map(|x| x.body.as_ref()).unwrap_or_else(|| panic!("{s:?}"));
        let flat_only: Vec<Pair> = a.pairs.iter().filter(|p| !p.is_round()).cloned().collect();
        let alone = sheets(&part, &flat_only).unwrap();
        assert_eq!(alone.len(), 1, "{alone:?}");
        assert_eq!(plate.outline, alone[0].outline);
        assert_eq!(plate.holes, alone[0].holes);
        assert_eq!(plate.corners, alone[0].corners);
        assert_eq!(plate.holes.len(), 1, "{plate:?}");
        assert!(round_about(&plate.holes[0], Vec2::new(0.0, 0.0), 8.0, 8.0, 1e-6), "{plate:?}");
        let (with, without) = (sheet_area(std::slice::from_ref(plate)), sheet_area(&alone));
        assert_eq!(with, without);
        assert!((with - (3600.0 - 64.0 * PI)).abs() < 1e-3, "{with}");
        let m = solidcraft_kernel::measure(tube_sheet).unwrap();
        assert!((m.area - 648.0 * PI).abs() < 648.0 * PI * 1e-4, "{}", m.area);
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(
            notes.iter().any(|n| n.contains("a joint with the round wall") && n.contains("does not lie on this sheet's halfway plane")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_round_sheet_joined_at_one_end_only_keeps_the_joined_walls_step_explained() {
        // The ring round the tube (`a_ring_round_a_tube_...`): the ring's step is explained by
        // the joints with the tube's two round walls, both made. A round sheet with two ends,
        // joined to this ring at one and not carried to another flat wall at the other, keeps
        // that other end's note ("a joint with a flat wall was not made", which does not say
        // which flat wall). The ring's own sheet names every joint with a round wall not made,
        // and names none here: its step stays explained. Only when the ring's sheet says this
        // joint was not made is the step said again, once per note the joint accounts for.
        // (A round wall between two flat walls reads as one to review today, its faces' openings
        // not matched across the wall, so the two-ended sheet is given its note here rather
        // than built.)
        let part = union(&tube(8.0, 10.0, 0.0, 40.0), &tube(9.0, 30.0, 18.0, 22.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let s = sheets(&part, &confident(&a)).unwrap();
        let ring = a.pairs.iter().find(|p| !p.is_round()).unwrap_or_else(|| panic!("{:?}", a.pairs));
        let by = ring.explained.first().map(|(by, _)| *by).unwrap_or_else(|| panic!("{ring:?}"));
        let accounted = ring.explained.iter().filter(|(b, _)| *b == by).count();
        assert!(accounted >= 1, "{ring:?}");
        let again = |sheets: &[Sheet]| {
            let not_made = format!("(the joint with the round wall of faces {by:?} that accounts for it is not made)");
            report_chosen(&a, &confident(&a), sheets).iter().filter(|n| n.ends_with(&not_made)).count()
        };
        assert_eq!(again(&s), 0);
        // The round sheet's other end not carried: the ring's joint is still made.
        let mut other_end = s.clone();
        let round = other_end.iter_mut().find(|x| x.faces == by).unwrap_or_else(|| panic!("{s:?}"));
        round.notes.push(
            "a joint with a flat wall was not made: the end carried 2.000 mm along the axis does not lie on the flat wall's halfway plane, so it keeps its own end"
                .to_string(),
        );
        assert_eq!(again(&other_end), 0);
        // The ring's sheet says the joint with this round wall was not made: said again.
        let plate = other_end.iter_mut().find(|x| x.faces == ring.faces).unwrap_or_else(|| panic!("{s:?}"));
        plate.notes.push(format!(
            "a joint with the round wall of faces {by:?} was not made: the round sheet's end, carried 2.000 mm along its axis, does not lie on this sheet's halfway plane (it keeps its own end)"
        ));
        assert_eq!(again(&other_end), accounted);
    }

    #[test]
    fn two_round_walls_meeting_are_reported_not_joined() {
        // A tube of radii 8 and 10 along z (z 0..40) and a branch of radii 3 and 5 along x out to
        // x = 30 at z = 20: the branch's outside starts at x = 8.5 inside the tube's wall (its
        // end disc lies within radii 8.5 to 9.9) and ends on the tube's outside; its bore runs on
        // through the wall into the tube's bore. Two round walls meeting: not joined yet, and
        // said so in the analysis.
        let branch_axis = Vec3::new(1.0, 0.0, 0.0);
        let outer = solidcraft_kernel::cylinder(Vec3::new(8.5, 0.0, 20.0), branch_axis, 5.0, 21.5).unwrap();
        let inner = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 20.0), branch_axis, 3.0, 31.0).unwrap();
        let part = cut(&union(&tube(8.0, 10.0, 0.0, 40.0), &outer), &inner);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let round: Vec<usize> = a.pairs.iter().enumerate().filter(|(_, p)| p.is_round()).map(|(i, _)| i).collect();
        assert!(round.len() >= 2, "{:?}", a.pairs);
        let meeting = a
            .joints
            .iter()
            .filter(|j| round.contains(&j.pairs[0]) && round.contains(&j.pairs[1]) && j.pairs[0] < j.pairs[1])
            .filter(|j| matches!(&j.kind, JointKind::Open(why) if why.contains("two round walls meet")))
            .count();
        assert!(meeting >= 1, "{:?} {:?}", a.joints, a.pairs);
    }

    #[test]
    fn a_rib_along_a_tube_is_reported_not_joined() {
        // A rib 2 thick (x -1..1) standing along a tube of radii 8 and 10 (y 9..30, z 0..40):
        // its halfway plane x = 0 runs along the tube's axis, the joint would be a straight line
        // on the tube's sheet. Not joined yet: said, in the analysis and the build.
        let rib = extrude(
            &Plane::XY,
            &[Region2 {
                outer: Loop2::polygon(&[Vec2::new(-1.0, 9.0), Vec2::new(1.0, 9.0), Vec2::new(1.0, 30.0), Vec2::new(-1.0, 30.0)]),
                holes: vec![],
            }],
            0.0,
            40.0,
        )
        .unwrap()
        .pop()
        .unwrap();
        let part = union(&tube(8.0, 10.0, 0.0, 40.0), &rib);
        let a = analyze(&part, &opts(5.0)).unwrap();
        let along = a.joints.iter().filter(|j| matches!(&j.kind, JointKind::Open(why) if why.contains("along the round wall's axis"))).count();
        let not_built = a.joints.iter().filter(|j| matches!(&j.kind, JointKind::Open(why) if why.contains("not built"))).count();
        assert!(along + not_built >= 1, "{:?}", a.joints);
        let s = sheets(&part, &a.pairs).unwrap();
        let notes = report_chosen(&a, &a.pairs, &s);
        assert!(notes.iter().any(|n| n.contains("a joint with the round wall")), "{notes:?}");
    }

    #[test]
    fn a_flat_leg_meeting_a_bend_at_an_angle_is_reported_not_taken_as_tangent() {
        // A quarter bend of radii 8 and 10 about the z axis (0 to 90 degrees), 20 tall, with a
        // flat leg leaving its 0-degree end at 45 degrees down: its sides run from (8, 0) and
        // (10, 0) along (1, -1) / sqrt 2. The bend runs along y there, so leg and bend meet at
        // 45 degrees on both edges: no tangent line, and no joint is made. Said, not silent.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let section = Loop2 {
            segs: vec![
                Seg2::Arc { center: p(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 },
                Seg2::Line { a: p(0.0, 10.0), b: p(0.0, 8.0) },
                Seg2::Arc { center: p(0.0, 0.0), radius: 8.0, start: FRAC_PI_2, sweep: -FRAC_PI_2 },
                Seg2::Line { a: p(8.0, 0.0), b: p(8.0 + 20.0 * c, -20.0 * c) },
                Seg2::Line { a: p(8.0 + 20.0 * c, -20.0 * c), b: p(10.0 + 20.0 * c, -20.0 * c) },
                Seg2::Line { a: p(10.0 + 20.0 * c, -20.0 * c), b: p(10.0, 0.0) },
            ],
        };
        let part = extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert!(a.pairs.iter().any(|p| p.is_round()) && a.pairs.iter().any(|p| !p.is_round()), "{:?}", a.pairs);
        let s = sheets(&part, &a.pairs).unwrap();
        let notes = report(&a, &s);
        assert!(notes.iter().any(|n| n.contains("meet at an angle")), "{notes:?}");
    }

    /// The joints between flat walls the analysis lists for `part` ([`flat_joints`]), checked
    /// against a build of every pair it analysed, which is what they describe. Each joint made has
    /// two pairs at least, in increasing order; its ends lie on the halfway planes of all its
    /// pairs and on edges of its pairs' built sheets, each at a corner of a built sheet (where the
    /// build moved their edges to, or where another sheet ends on the line), and its middle on an
    /// edge of one of its pairs' sheets. The joints listed not made are exactly the build's
    /// notes of joints not made, each on the first pair's sheet naming the second's faces; a note
    /// about two pairs that are both on a joint made is that joint's warning. A build that fails
    /// lists every joint not made, each two pairs once with the lower index first, exactly one of
    /// them where the build fails, with its own error.
    fn flat_joints_as_built(part: &Body, a: &Analysis) -> Vec<FlatJoint> {
        let listed = flat_joints(part, a);
        let built = match sheets(part, &a.pairs) {
            Ok(s) => s,
            Err(e) => {
                assert!(!listed.is_empty() && listed.iter().all(|j| matches!(j.kind, FlatJointKind::Open(_))), "{listed:?}");
                let e = e.to_string();
                // Exactly one entry is where the build fails, with its error; each two pairs
                // once, the lower index first.
                let fails = listed
                    .iter()
                    .filter(|j| matches!(&j.kind, FlatJointKind::Open(why) if why.contains("the build fails here: ")))
                    .collect::<Vec<_>>();
                assert!(
                    fails.len() == 1 && matches!(&fails[0].kind, FlatJointKind::Open(why) if why.contains(&format!("the build fails here: {e}"))),
                    "{e}: {listed:?}"
                );
                for (n, j) in listed.iter().enumerate() {
                    assert!(j.pairs.len() == 2 && j.pairs[0] < j.pairs[1], "{j:?}");
                    assert!(!listed[..n].iter().any(|k| k.pairs == j.pairs), "{listed:?}");
                }
                return listed;
            }
        };
        // Whether `p` lies on the plane of pair `i`'s halfway plane, and on an edge of `corners`.
        let on_plane = |i: usize, p: [f64; 3]| {
            let (o, n) = (a.pairs[i].mid.point, a.pairs[i].mid.outward);
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            ((p[0] - o[0]) * n[0] + (p[1] - o[1]) * n[1] + (p[2] - o[2]) * n[2]).abs() / length < 1e-9
        };
        let on_edge = |corners: &[[f64; 3]], p: [f64; 3]| {
            (0..corners.len()).any(|k| {
                let (s, e) = (corners[k], corners[(k + 1) % corners.len()]);
                let d = [e[0] - s[0], e[1] - s[1], e[2] - s[2]];
                let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                let t = ((p[0] - s[0]) * d[0] + (p[1] - s[1]) * d[1] + (p[2] - s[2]) * d[2]) / dd;
                (0.0..=1.0).contains(&t) && near([s[0] + d[0] * t, s[1] + d[1] * t, s[2] + d[2] * t], p, 1e-9)
            })
        };
        let standing = |i: usize| built.iter().filter(move |s| s.faces == a.pairs[i].faces && !s.collapsed);
        let says_not_made = |owner: usize, other: usize| {
            let note = format!("a joint with the sheet of faces {:?} was not made", a.pairs[other].faces);
            standing(owner).any(|s| s.notes.iter().any(|n| n.starts_with(&note)))
        };
        for j in &listed {
            match &j.kind {
                FlatJointKind::Made { ends, warning, .. } => {
                    assert!(j.pairs.len() >= 2 && j.pairs.windows(2).all(|w| w[0] < w[1]), "{j:?}");
                    assert!(!near(ends[0], ends[1], 1e-6), "{j:?}");
                    for end in ends {
                        // Where an edge the build moved there starts or ends: on an edge of its
                        // pairs' sheets, at a corner of a sheet (its own, or one ending on the
                        // line where the walls on it change).
                        assert!(j.pairs.iter().any(|i| standing(*i).any(|s| on_edge(&s.corners, *end))), "{end:?} of {j:?}");
                        assert!(
                            built.iter().any(|s| !s.curved && !s.collapsed && s.corners.iter().any(|c| near(*c, *end, 1e-9))),
                            "{end:?} of {j:?}"
                        );
                        // On the line every wall on it meets in.
                        assert!(j.pairs.iter().all(|i| on_plane(*i, *end)), "{end:?} of {j:?}");
                    }
                    // Its middle on an edge some joint moved there (no stretch without one).
                    let middle = [(ends[0][0] + ends[1][0]) / 2.0, (ends[0][1] + ends[1][1]) / 2.0, (ends[0][2] + ends[1][2]) / 2.0];
                    assert!(j.pairs.iter().any(|i| standing(*i).any(|s| on_edge(&s.corners, middle))), "{middle:?} of {j:?}");
                    let named = j.pairs.iter().any(|o| j.pairs.iter().any(|w| o != w && says_not_made(*o, *w)));
                    assert_eq!(warning.is_some(), named, "{j:?}");
                }
                // Two standing sheets the build joined on both sides that share no stretch of
                // the line: listed though the build says nothing, the lower index first, and on
                // no joint made.
                FlatJointKind::Open(why) if why == NO_STRETCH => {
                    let [lo, hi] = j.pairs[..] else { panic!("{j:?}") };
                    assert!(lo < hi && standing(lo).next().is_some() && standing(hi).next().is_some(), "{j:?}");
                    assert!(!says_not_made(lo, hi) && !says_not_made(hi, lo), "{j:?}");
                }
                FlatJointKind::Open(_) => {
                    let [owner, other] = j.pairs[..] else { panic!("{j:?}") };
                    assert!(says_not_made(owner, other), "{j:?}");
                }
            }
        }
        for s in &built {
            for n in s.notes.iter().filter(|n| n.starts_with("a joint with the sheet of faces")) {
                let owner = a.pairs.iter().position(|p| p.faces == s.faces).unwrap();
                let other = a.pairs.iter().position(|p| n.starts_with(&format!("a joint with the sheet of faces {:?} ", p.faces))).unwrap();
                let listed_so = listed.iter().any(|j| match &j.kind {
                    FlatJointKind::Open(_) => j.pairs == [owner, other],
                    FlatJointKind::Made { warning, .. } => j.pairs.contains(&owner) && j.pairs.contains(&other) && warning.is_some(),
                });
                assert!(listed_so, "{n}: {listed:?}");
            }
        }
        listed
    }

    /// The joint made between `from` and `to` (either way round) among `listed`: how the walls
    /// meet and the pairs on it.
    fn made_between(listed: &[FlatJoint], from: [f64; 3], to: [f64; 3]) -> (WallsMeet, Vec<usize>) {
        listed
            .iter()
            .find_map(|j| match &j.kind {
                FlatJointKind::Made { meet, ends, .. }
                    if (near(ends[0], from, 1e-9) && near(ends[1], to, 1e-9)) || (near(ends[0], to, 1e-9) && near(ends[1], from, 1e-9)) =>
                {
                    Some((*meet, j.pairs.clone()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no joint from {from:?} to {to:?}: {listed:?}"))
    }

    /// The pairs of `a` that `keep` keeps, in increasing order.
    fn pairs_where(a: &Analysis, keep: impl Fn(&Pair) -> bool) -> Vec<usize> {
        a.pairs.iter().enumerate().filter(|(_, p)| keep(p)).map(|(i, _)| i).collect()
    }

    fn sorted(mut v: Vec<usize>) -> Vec<usize> {
        v.sort_unstable();
        v
    }

    fn made_count(listed: &[FlatJoint]) -> usize {
        listed.iter().filter(|j| matches!(j.kind, FlatJointKind::Made { .. })).count()
    }

    /// A floor 100 x 100 x 4 (z 0 to 4, centred on the origin) and `ribs` standing through it.
    fn floor_with(ribs: &[([f64; 3], [f64; 3])]) -> Body {
        ribs.iter().fold(cuboid([-50.0, -50.0, 0.0], [50.0, 50.0, 4.0]), |part, (lo, hi)| union(&part, &cuboid(*lo, *hi)))
    }

    /// An open tray 60 x 40 x 20, walls and floor 2 thick.
    fn tray() -> Body {
        solidcraft_kernel::boolean(&cuboid([0.0, 0.0, 0.0], [60.0, 40.0, 20.0]), &cuboid([2.0, 2.0, 2.0], [58.0, 38.0, 30.0]), BoolOp::Cut)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn crossing_ribs_on_a_floor_are_listed_as_two_tees_on_its_halfway_plane_and_a_cross() {
        // Two ribs 3 thick and 20 tall (to z = 24) through the whole floor, one along x and one
        // along y. They cut the floor's top in four, so the floor is four pairs, and each rib is
        // two pairs, either side of the crossing. Built, every sheet reaches the halfway planes
        // z = 2, y = 0 and x = 0. Listed as the build joins them: the rib along x stands on the
        // floor in a T on y = 0, z = 2 from x = -50 to 50 (the four floor pairs and its two on
        // it), the rib along y the same on x = 0, and the ribs cross in an X on x = y = 0 from
        // z = 2 to z = 24. Nothing is left not joined.
        let part = floor_with(&[([-50.0, -1.5, 0.0], [50.0, 1.5, 24.0]), ([-1.5, -50.0, 0.0], [1.5, 50.0, 24.0])]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 8, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!((listed.len(), made_count(&listed)), (3, 3), "{listed:?}");
        let floor = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9);
        let along_x = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.mid.outward[1].abs() > 0.5);
        let along_y = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.mid.outward[0].abs() > 0.5);
        assert_eq!((floor.len(), along_x.len(), along_y.len()), (4, 2, 2), "{:?}", a.pairs);
        let tee_x = made_between(&listed, [-50.0, 0.0, 2.0], [50.0, 0.0, 2.0]);
        assert_eq!(tee_x, (WallsMeet::Tee, sorted([floor.clone(), along_x.clone()].concat())));
        let tee_y = made_between(&listed, [0.0, -50.0, 2.0], [0.0, 50.0, 2.0]);
        assert_eq!(tee_y, (WallsMeet::Tee, sorted([floor, along_y.clone()].concat())));
        let cross = made_between(&listed, [0.0, 0.0, 2.0], [0.0, 0.0, 24.0]);
        assert_eq!(cross, (WallsMeet::Cross, sorted([along_x, along_y].concat())));
        assert!(report(&a, &sheets(&part, &a.pairs).unwrap()).is_empty());
    }

    #[test]
    fn an_open_trays_walls_meet_each_other_and_its_floor_in_corners() {
        // Halfway planes: the floor's z = 1, the walls' x = 1, x = 59, y = 1 and y = 39. Every two
        // walls meet in an L: the floor and each wall along its foot on z = 1, and each two walls
        // at a corner from the floor's halfway plane up to the top, (1, 1, 1) to (1, 1, 20) and so
        // on. Eight corners, all made.
        let part = tray();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 5, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!((listed.len(), made_count(&listed)), (8, 8), "{listed:?}");
        let floor = pairs_where(&a, |p| p.mid.outward[2].abs() > 0.5);
        // The wall whose halfway plane is square to axis `k` at `at`.
        let wall = |k: usize, at: f64| pairs_where(&a, |p| p.mid.outward[k].abs() > 0.5 && (p.mid.point[k] - at).abs() < 1e-9);
        let (west, east, south, north) = (wall(0, 1.0), wall(0, 59.0), wall(1, 1.0), wall(1, 39.0));
        let corners = [
            ([1.0, 1.0, 1.0], [1.0, 1.0, 20.0], [west.clone(), south.clone()]),
            ([59.0, 1.0, 1.0], [59.0, 1.0, 20.0], [east.clone(), south.clone()]),
            ([59.0, 39.0, 1.0], [59.0, 39.0, 20.0], [east.clone(), north.clone()]),
            ([1.0, 39.0, 1.0], [1.0, 39.0, 20.0], [west.clone(), north.clone()]),
            ([1.0, 1.0, 1.0], [1.0, 39.0, 1.0], [floor.clone(), west]),
            ([59.0, 1.0, 1.0], [59.0, 39.0, 1.0], [floor.clone(), east]),
            ([1.0, 1.0, 1.0], [59.0, 1.0, 1.0], [floor.clone(), south]),
            ([1.0, 39.0, 1.0], [59.0, 39.0, 1.0], [floor, north]),
        ];
        for (from, to, walls) in corners {
            assert_eq!(made_between(&listed, from, to), (WallsMeet::Corner, sorted(walls.concat())), "{from:?} to {to:?}");
        }
    }

    #[test]
    fn a_rib_stopping_short_of_the_opposite_wall_is_a_tee_to_the_floor_and_to_its_wall() {
        // The tray with a rib 3 thick on y = 20 from its x = 0 wall to x = 40, short of the far
        // wall (x = 58 inside), as tall as the walls. The rib cuts the x = 0 wall's inside in two,
        // so that wall is two pairs. The rib stands on the floor in a T on y = 20, z = 1 from the
        // wall's halfway plane x = 1 to its free end x = 40, and on the wall in a T on x = 1,
        // y = 20 from z = 1 to 20; its end at x = 40 meets nothing. The eight corners stay.
        // The build also says four joints were not made: each half of the x = 0 wall with the y
        // wall at its far end (the halves share the wall's outside, whose corner edge meets each y
        // wall, and only the half next to it runs along it). Listed as the build says them.
        let part = union(&tray(), &cuboid([2.0, 18.5, 0.0], [40.0, 21.5, 20.0]));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 7, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!((listed.len(), made_count(&listed)), (14, 10), "{listed:?}");
        let floor = pairs_where(&a, |p| p.mid.outward[2].abs() > 0.5);
        let rib = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9);
        let west = pairs_where(&a, |p| p.mid.outward[0].abs() > 0.5 && (p.mid.point[0] - 1.0).abs() < 1e-9);
        assert_eq!((floor.len(), rib.len(), west.len()), (1, 1, 2), "{:?}", a.pairs);
        assert_eq!(made_between(&listed, [1.0, 20.0, 1.0], [40.0, 20.0, 1.0]), (WallsMeet::Tee, sorted([floor.clone(), rib.clone()].concat())));
        assert_eq!(made_between(&listed, [1.0, 20.0, 1.0], [1.0, 20.0, 20.0]), (WallsMeet::Tee, sorted([west.clone(), rib].concat())));
        // The floor's corner with the split wall: both halves on it.
        assert_eq!(made_between(&listed, [1.0, 1.0, 1.0], [1.0, 39.0, 1.0]), (WallsMeet::Corner, sorted([floor, west.clone()].concat())));
        let open: Vec<&FlatJoint> = listed.iter().filter(|j| matches!(j.kind, FlatJointKind::Open(_))).collect();
        assert!(open.iter().all(|j| j.pairs.iter().any(|p| west.contains(p))), "{open:?}");
        assert!(open.iter().all(|j| matches!(&j.kind, FlatJointKind::Open(why) if why.starts_with("no edge of the first pair's sheet"))), "{open:?}");
    }

    #[test]
    fn a_rib_standing_inside_a_floor_is_a_tee_whose_warning_the_build_still_gives() {
        // A rib 3 thick and 20 tall from x = -20 to 20 standing on the middle of the floor: its foot
        // is an opening in the floor's top only, so the floor's sheet is filled over it and has
        // no edge there. The rib's sheet is carried down to the floor's halfway plane and ends
        // inside the floor's sheet: a T on y = 0, z = 2 from x = -20 to 20. The build still says
        // the floor's side of it was not made (its sheet has no edge there): the T says so.
        let part = floor_with(&[([-20.0, -1.5, 0.0], [20.0, 1.5, 24.0])]);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(made_between(&listed, [-20.0, 0.0, 2.0], [20.0, 0.0, 2.0]), (WallsMeet::Tee, vec![0, 1]));
        let FlatJointKind::Made { warning: Some(warning), .. } = &listed[0].kind else { panic!("{listed:?}") };
        // The build's own note on the floor's sheet, word for word, after the floor's faces.
        let floor = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9)[0];
        let (mine, theirs) = (a.pairs[floor].faces, a.pairs[1 - floor].faces);
        let note =
            format!("a joint with the sheet of faces {theirs:?} was not made: no edge of this sheet lies along it, so the two sheets may not meet");
        assert_eq!(warning, &format!("on the sheet of faces {mine:?}: {note}"));
        let built = sheets(&part, &a.pairs).unwrap();
        assert!(built.iter().any(|s| s.faces == mine && s.notes.contains(&note)), "{built:?}");
    }

    #[test]
    fn the_builds_note_is_every_joint_lines_warning_that_holds_both_pairs() {
        // Pairs 0 (faces [0, 1]) and 1 (faces [2, 3]) are on two joint lines, a T and an X (a
        // floor under a short rib and a long one, all on one line); the build notes pair 0's
        // sheet not joined to pair 1's. Both lines carry the note; a line without pair 1 does
        // not. Pair 4 is on no joint made with pair 2: listed on its own.
        let made = |pairs: Vec<usize>, meet: WallsMeet| FlatJoint {
            pairs,
            kind: FlatJointKind::Made { meet, ends: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], warning: None },
        };
        let mut out = vec![made(vec![0, 1, 2], WallsMeet::Tee), made(vec![0, 1, 2, 3], WallsMeet::Cross), made(vec![0, 2], WallsMeet::Corner)];
        let lone = warn_unjoined(&mut out, &[(0, 1), (4, 2)], |i| Some([2 * i, 2 * i + 1]));
        assert_eq!(lone, vec![(4, 2)]);
        let note = "on the sheet of faces [0, 1]: a joint with the sheet of faces [2, 3] was not made: no edge of this sheet lies along it, so the two sheets may not meet";
        let warnings: Vec<Option<&str>> = out
            .iter()
            .map(|j| match &j.kind {
                FlatJointKind::Made { warning, .. } => warning.as_deref(),
                FlatJointKind::Open(_) => None,
            })
            .collect();
        assert_eq!(warnings, vec![Some(note), Some(note), None]);
        // Two notes on one line are joined by "; ".
        let mut one = vec![made(vec![0, 1], WallsMeet::Tee)];
        assert!(warn_unjoined(&mut one, &[(0, 1), (1, 0)], |i| Some([2 * i, 2 * i + 1])).is_empty());
        let FlatJointKind::Made { warning: Some(both), .. } = &one[0].kind else { panic!("{one:?}") };
        assert_eq!(
            both,
            &format!(
                "{note}; on the sheet of faces [2, 3]: a joint with the sheet of faces [0, 1] was not made: no edge of this sheet lies along it, so the two sheets may not meet"
            )
        );
    }

    #[test]
    fn two_standing_sheets_tried_on_a_line_they_share_no_stretch_of_are_listed_not_joined() {
        // Joints tried between pairs (2, 0), (0, 1), (1, 3) and (0, 2) again. Pairs 0 and 1 are on
        // a joint made; 0 and 2 are on none, both standing: listed once, 0 first; 1 and 3 are on
        // none, but pair 3's sheet does not stand (absorbed): not listed.
        let line = Line { point: [0.0, 0.0, 0.0], direction: [1.0, 0.0, 0.0] };
        let listed = vec![FlatJoint {
            pairs: vec![0, 1],
            kind: FlatJointKind::Made { meet: WallsMeet::Corner, ends: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], warning: None },
        }];
        let tried = [(line, 2, 0), (line, 0, 1), (line, 1, 3), (line, 0, 2)];
        assert_eq!(unlisted(&tried, &listed, |i| i != 3), vec![(0, 2)]);
        // A joint not made already listed for two pairs covers them.
        let open = FlatJoint { pairs: vec![2, 0], kind: FlatJointKind::Open("no edge".into()) };
        assert!(unlisted(&tried, &[listed[0].clone(), open], |i| i != 3).is_empty());
    }

    #[test]
    fn a_wall_leaning_at_a_slant_is_listed_as_the_build_joins_it_and_says_why_where_it_fails() {
        // A wall 3 thick across its faces, leaning 15 degrees from upright, standing through the
        // floor (its foot 3 / cos 15 wide on the floor's bottom, centred on x = 0, its top at
        // z = 24). Its halfway plane, x = z tan 15, meets the floor's z = 2 at 75 degrees, on
        // x = 2 tan 15 = 0.5358983848622454. The wall splits the floor's top, so the floor is two
        // pairs.
        let (sin, cos) = 15.0_f64.to_radians().sin_cos();
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let lean = |z: f64| z * sin / cos;
        // The front plane's sketch y runs down: -z.
        let section = Loop2::polygon(&[p(-1.5 / cos, 0.0), p(1.5 / cos, 0.0), p(1.5 / cos + lean(24.0), -24.0), p(-1.5 / cos + lean(24.0), -24.0)]);
        let leaning = |to: f64| {
            let wall = extrude(&Plane::XZ, &[Region2 { outer: section.clone(), holes: vec![] }], -50.0, to).unwrap().pop().unwrap();
            union(&floor_with(&[]), &wall)
        };
        // From y = -50 to 50, as wide as the floor: the build joins it, a T from y = -50 to 50
        // with the floor's two pairs and the wall's on it, listed made whatever the angle, with
        // the warning the build still gives about it.
        let part = leaning(50.0);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let x = 0.535_898_384_862_245_4;
        assert_eq!(made_between(&listed, [x, -50.0, 2.0], [x, 50.0, 2.0]), (WallsMeet::Tee, vec![0, 1, 2]));
        // From y = -50 to 100, running on 50 past the floor's edge: the build fails moving the
        // leaning sheet's edge (joints of walls meeting at a slant, issue #24285). Every joint is
        // listed not made, each saying the walls meet at a slant, the first with the build's own
        // error.
        let part = leaning(100.0);
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 3, "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(made_count(&listed), 0, "{listed:?}");
        assert!(!listed.is_empty(), "{:?}", a.pairs);
        for j in &listed {
            let FlatJointKind::Open(why) = &j.kind else { panic!("{j:?}") };
            assert!(why.starts_with("the walls meet at a slant (75.0 degrees, not square)") && why.contains("issue #24285"), "{why}");
        }
        let FlatJointKind::Open(first) = &listed[0].kind else { panic!("{listed:?}") };
        assert!(first.contains("the build fails here: "), "{first}");
    }

    #[test]
    fn a_rib_above_and_one_below_on_one_line_cross_only_where_both_are() {
        // The floor with a rib 3 thick under it along y = 0 its whole length (z -20 to 0) and a
        // short one on top on the same line (x -20 to 20, z 4 to 24). The rib under it splits the
        // floor's bottom, so the floor is two pairs. Both ribs' halfway planes are y = 0: one
        // wall, running on past the floor's halfway plane z = 2 on both sides only where the short
        // rib stands. So an X from (-20, 0, 2) to (20, 0, 2), all four pairs on it, and on either
        // side a T of the rib under it on the floor, its two pairs and the floor's two.
        // A block from `lo` to `hi` (the extrude runs from z = lo to z = hi).
        let block = |lo: [f64; 2], hi: [f64; 2], z0: f64, z1: f64| {
            let p = |x: f64, y: f64| Vec2::new(x, y);
            let outer = Loop2::polygon(&[p(lo[0], lo[1]), p(hi[0], lo[1]), p(hi[0], hi[1]), p(lo[0], hi[1])]);
            extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], z0, z1).unwrap().pop().unwrap()
        };
        let part = union(&union(&floor_with(&[]), &block([-20.0, -1.5], [20.0, 1.5], 4.0, 24.0)), &block([-50.0, -1.5], [50.0, 1.5], -20.0, 0.0));
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 4, "{:?}", a.pairs);
        let floor = pairs_where(&a, |p| (p.thickness - 4.0).abs() < 1e-9);
        let under = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.points[0][2] < 0.0);
        let above = pairs_where(&a, |p| (p.thickness - 3.0).abs() < 1e-9 && p.points[0][2] > 4.0);
        assert_eq!((floor.len(), under.len(), above.len()), (2, 1, 1), "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(made_count(&listed), 3, "{listed:?}");
        let tee = sorted([floor.clone(), under.clone()].concat());
        assert_eq!(made_between(&listed, [-50.0, 0.0, 2.0], [-20.0, 0.0, 2.0]), (WallsMeet::Tee, tee.clone()));
        assert_eq!(made_between(&listed, [-20.0, 0.0, 2.0], [20.0, 0.0, 2.0]), (WallsMeet::Cross, sorted([floor, under, above].concat())));
        assert_eq!(made_between(&listed, [20.0, 0.0, 2.0], [50.0, 0.0, 2.0]), (WallsMeet::Tee, tee));
    }

    #[test]
    fn a_rib_on_a_plate_a_tube_stands_on_is_listed_as_the_build_with_the_round_sheet_joins_it() {
        // The tube on the plate, and a rib 3 thick on y = 20 through the plate its whole width
        // (x -30 to 30, up to z = 24), clear of the tube (radius 10). The rib splits the plate's
        // top, so the plate is two pairs; the tube stands on one of them. The survey makes no
        // round sheet; the build makes the tube's and joins it on the circle of radius 9, which
        // changes only the plate's hole. Listed as the build joins the flat walls: a T on y = 20,
        // z = 2 from x = -30 to 30, the plate's two pairs and the rib's on it; nothing else.
        let part = union(&tube_on_plate(), &cuboid([-30.0, 18.5, 0.0], [30.0, 21.5, 24.0]));
        let a = analyze(&part, &opts(5.0)).unwrap();
        let plate = pairs_where(&a, |p| !p.is_round() && (p.thickness - 4.0).abs() < 1e-9);
        let rib = pairs_where(&a, |p| !p.is_round() && (p.thickness - 3.0).abs() < 1e-9);
        assert_eq!((plate.len(), rib.len(), a.pairs.iter().filter(|p| p.is_round()).count()), (2, 1, 1), "{:?}", a.pairs);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(made_between(&listed, [-30.0, 20.0, 2.0], [30.0, 20.0, 2.0]), (WallsMeet::Tee, sorted([plate, rib].concat())));
    }

    #[test]
    fn walls_at_a_slant_the_build_joins_are_listed_as_made() {
        // A plate 2 thick bent up at 120 degrees: a floor z 0 to 2 from x = 0 to 40, and a leg
        // leaning out from its x = 0 end at 60 degrees from the floor, up to z = 30, 2 thick
        // across its faces (its outer face through the origin, sin 60 x + cos 60 z = 0, its inner
        // face = 2), y -50 to 50. Halfway planes z = 1 and sin 60 x + cos 60 z = 1: they meet on
        // z = 1, x = (1 - cos 60) / sin 60 = 1 / sqrt 3, 60 degrees apart. The build moves both
        // sheets' edges onto that line: an L from y = -50 to 50, listed made like a square one.
        let (sin, cos) = (3.0_f64.sqrt() / 2.0, 0.5);
        let p = |x: f64, z: f64| Vec2::new(x, -z);
        // The front plane's sketch y runs down: -z.
        let section = Loop2::polygon(&[
            p(0.0, 0.0),
            p(40.0, 0.0),
            p(40.0, 2.0),
            p((2.0 - 2.0 * cos) / sin, 2.0),
            p((2.0 - 30.0 * cos) / sin, 30.0),
            p(-30.0 * cos / sin, 30.0),
        ]);
        let part = extrude(&Plane::XZ, &[Region2 { outer: section, holes: vec![] }], -50.0, 50.0).unwrap().pop().unwrap();
        let a = analyze(&part, &opts(5.0)).unwrap();
        assert_eq!(a.pairs.len(), 2, "{:?}", a.pairs);
        assert!(!planes_angle(&a.pairs[0].mid, &a.pairs[1].mid).unwrap().square);
        let listed = flat_joints_as_built(&part, &a);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let x = 1.0 / 3.0_f64.sqrt();
        assert_eq!(made_between(&listed, [x, -50.0, 1.0], [x, 50.0, 1.0]), (WallsMeet::Corner, vec![0, 1]));
    }
}

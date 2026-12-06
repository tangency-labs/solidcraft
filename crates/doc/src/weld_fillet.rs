//! Fillet welds (T244): one weld's beads along joints picked on one part, or among separate
//! parts (T289), as one body of their own, built by the kernel's exact bead through
//! solidcraft-kernel's [`bead`] calls. The parts are only read.
//!
//! - A joint is picked as an edge (a point on it), or as two faces (a point on each): the bead
//!   lies between them, along every edge they share.
//! - An edge picked alone takes its inside corner. An edge with two (a T of sheets: three faces at
//!   one edge) takes the corner of its first flange in the part's face order, and the other side
//!   ([`FilletWeld::other_side`]) the other (Q281). A solid's edge has one corner: its other side
//!   is another edge, so the weld builds on the edge picked and says so.
//! - The size is the throat `a` or the legs `z1`, `z2` (`z1` along the corner's first face); a
//!   throat's legs come from the angle between the faces, read by the kernel (Q279).
//! - The face is flat, convex or concave by its height `h` (Q282); a convex face higher than ISO
//!   5817 or AWS D1.1 allow for the weld's size still builds, with a notice.
//! - Spans and end shapes as the kernel lays them (Q280). A saved weld's intermittent lengths in
//!   millimetres ([`Row`], T345) start at the end of the joint its saved start touches, else at
//!   the joint's start, and are built on a weld along one edge; lengths past the joint's end are
//!   cut there, with a notice.
//! - The bead follows the real faces at any angle between them under 180 degrees, very sharp
//!   (20 degrees) or very open (160 degrees) as at a right angle (T207); a joint whose faces meet
//!   outside the fusion faces' 60 to 120 degrees builds with a notice ([`FUSION_FACES`]), and a
//!   size past its faces is refused with the leg that fits, as at any angle. A T joint (the
//!   web's foot ends inside the base's face, not at its edge) outside 70 to 100 degrees is told
//!   too that it is outside the recommended preparation angle ([`T_PREPARATION`]); a corner
//!   joint has only the 60 to 120 degrees. The angle never refuses a weld.
//! - Among separate parts ([`FilletWeld::others`]): an edge or a face point is looked up on the
//!   weld's part, then on the others in order. Two faces of different parts are welded along
//!   every edge of one that lies on the other in an inside corner, straight or curved (a web on a
//!   base along its foot's line, a rod or a tube standing on a plate round its foot's circle),
//!   with the same size, face, spans, ends and notices; all the beads are one body, joined where
//!   their ends meet. An edge that runs past the end of the part it lies on (a web longer than its
//!   plate) is welded up to that end, with a notice (T208).

use solidcraft_kernel::api::Vec3;
pub use solidcraft_kernel::bead::End;
use solidcraft_kernel::bead::{self, Meet, Placed, Run, Size};
use solidcraft_kernel::{Body, KernelError, PointClass, profiles};

use crate::weld_tolerance::{FILLET_CORNER_DEGREES, FILLET_T_DEGREES, Family, Level};

/// The default height of a convex or concave fillet face when none was used before (Q282).
pub const DEFAULT_HEIGHT: f64 = 1.0;

/// Where the fusion faces' band ([`FILLET_CORNER_DEGREES`], 60 to 120 degrees) comes from: EN
/// 1993-1-8 4.3.2.1 (a fillet weld connects parts whose fusion faces form 60 to 120 degrees; under
/// 60 it counts as a partial penetration butt weld, over 120 its strength is found by testing) and
/// ISO 9692-1 Table 3 row 3.1.3 (a corner joint's fillet, 60 to 120 degrees). AWS documents use the
/// same (D1.1's skewed-T limits not read).
pub const FUSION_FACES: &str = "EN 1993-1-8 4.3.2.1 and ISO 9692-1 Table 3 row 3.1.3: fusion faces at 60° to 120°";

/// Where the preparation band of a T joint ([`FILLET_T_DEGREES`], 70 to 100 degrees) comes from:
/// ISO 9692-1 Table 3, a T joint's fillet welded from one side. Advice on how the joint is
/// prepared, not on its strength (that is [`FUSION_FACES`]); a corner joint has no such band.
pub const T_PREPARATION: &str = "ISO 9692-1 Table 3: recommended preparation angle of a T joint's fillet welded from one side, 70° to 100°";

/// How far past a band an angle may read and still be within it (degrees): an angle read exactly
/// at a band's end is within.
const ANGLE_SLACK: f64 = 1e-9;

/// How far (mm) the T check's probe points stand off the joint's faces, at least ten times the
/// parts' modelling tolerance: well inside any plate a weld joins.
const PROBE: f64 = 0.01;

/// How a joint of a fillet weld is picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletPick {
    /// A point on the joint's edge.
    Edge([f64; 3]),
    /// A point on each of the two faces the bead lies between, the first leg's face first.
    Faces([[f64; 3]; 2]),
}

/// A fillet weld's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletSize {
    /// The throat `a`, the legs equal.
    Throat(f64),
    /// The legs `z1`, `z2`.
    Legs([f64; 2]),
}

/// A fillet weld's face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FilletFace {
    Flat,
    /// Convex, `height` over the chord between the toes.
    Convex {
        height: f64,
    },
    /// Concave, `depth` under the chord between the toes.
    Concave {
        depth: f64,
    },
}

/// One fillet weld on one part, or among it and `others`.
#[derive(Debug, Clone)]
pub struct FilletWeld<'a> {
    pub part: &'a Body,
    /// Further separate parts the weld runs among (T289); none: one part.
    pub others: Vec<&'a Body>,
    pub picks: Vec<FilletPick>,
    pub size: FilletSize,
    pub face: FilletFace,
    /// The other side of each joint picked as an edge (Q281).
    pub other_side: bool,
    /// The spans of each edge, as fractions of its length from its start, in order; none: the
    /// whole edge.
    pub spans: Vec<[f64; 2]>,
    /// Intermittent lengths in millimetres, as a saved weld gives them (T345), in place of
    /// `spans`: built on a weld along one edge ([`Row`]).
    pub row: Option<Row>,
    /// Where the row starts, as the weld saves it: a face of a part, the end of the joint it
    /// touches (T345). None, or a face touching neither end alone: the joint's start, chosen
    /// afresh ([`Fillet::start`]).
    pub start: Option<(&'a Body, usize)>,
    /// The ends of each span: at its start and at its end.
    pub ends: [End; 2],
    /// The document's standard family and the weld's quality level, for the notices.
    pub family: Family,
    pub level: Level,
}

/// An intermittent fillet weld's lengths, as a saved weld gives them in millimetres (T345,
/// [`crate::weld::WeldSpans`]): `count` lengths of `length`, `pitch` apart centre to centre, the
/// first starting at the joint's start, at the exact pitch (layout A): the end the weld's saved
/// start touches ([`FilletWeld::start`]), else the start of the joint's curve as the kernel's
/// spans count it.
/// Lengths past the joint's end are cut there, with a notice ([`FilletNotice::RowPastJoint`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub count: u32,
    pub length: f64,
    pub pitch: f64,
}

/// What a fillet weld says while it builds.
#[derive(Debug, Clone, PartialEq)]
pub enum FilletNotice {
    /// Joint `joint` (1-based) was picked as a solid's edge: its other side is another edge, so
    /// the bead lies on the side picked.
    OtherSideIsAnotherEdge { joint: usize },
    /// The convex face's height `height` passes `limit`, the largest `source` allows for this weld's
    /// face width on joint `joint`.
    ConvexityPastStandard { joint: usize, height: f64, limit: f64, source: &'static str },
    /// The faces of joint `joint` meet at `degrees`, outside `band`, the fusion faces' angles
    /// `source` gives for a fillet weld (T207): the bead builds on the real faces all the same.
    AngleOutsideStandard { joint: usize, degrees: f64, band: [f64; 2], source: &'static str },
    /// Joint `joint` is a T (the web's foot ends inside the base's face) whose faces meet at
    /// `degrees`, outside `band`, the recommended preparation angle `source` gives for a T welded
    /// from one side (T207): advice on the preparation, not a strength problem; the bead builds on
    /// the real faces all the same.
    AngleOutsidePreparation { joint: usize, degrees: f64, band: [f64; 2], source: &'static str },
    /// On joint `joint` an edge runs past the end of the part it lies on: the bead stops where that
    /// part ends, `length` of the edge's `edge_length` (T208). Given only where the weld's spans
    /// reach that end (spans are fractions of the joint, the stretch the faces meet along).
    StopsAtPartEnd { joint: usize, length: f64, edge_length: f64 },
    /// The intermittent lengths ([`Row`]) reach past the end of joint `joint`, `length` long
    /// (T345): `built` of the `saved` lengths are built, the last one cut at the joint's end where
    /// it runs past.
    RowPastJoint { joint: usize, length: f64, built: usize, saved: usize },
}

/// Why a fillet weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FilletRefusal {
    /// A size, height, span or pick the weld cannot take.
    #[error("{0}")]
    Invalid(&'static str),
    /// Joint `joint` (1-based) has no inside corner to lie in: an outside or flat edge.
    #[error("joint {joint} has no inside corner: a fillet weld lies in the corner between two faces")]
    NoCorner { joint: usize },
    /// A face point of joint `joint` lies on no face of the part (or of the weld's parts).
    #[error("a point of joint {joint} lies on no face of the part")]
    NoFace { joint: usize },
    /// The two faces of joint `joint` share no edge.
    #[error("the two faces of joint {joint} meet at no edge: pick two faces that touch")]
    FacesApart { joint: usize },
    /// Intermittent lengths ([`Row`]) are built on a weld along one edge for now (T345); this
    /// weld runs along `edges`.
    #[error("intermittent lengths are built on a weld along one edge for now; this weld runs along {edges} edges: weld each edge on its own")]
    RowOnSeveralEdges { edges: usize },
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, FilletRefusal>;

/// A fillet weld's body and its notices.
#[derive(Debug)]
pub struct Fillet {
    pub body: Body,
    pub notices: Vec<FilletNotice>,
    /// The start a row chose afresh, for the weld to save (T345); none where the saved start
    /// held, or the weld has no row.
    pub start: Option<RowStart>,
}

/// Where a row starts: face `face` of the weld's part `part` (0 its part, then its others in
/// order) touches the joint's end `at` there, and not its other end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowStart {
    pub part: usize,
    pub face: usize,
    pub at: [f64; 3],
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// The body of `weld`.
///
/// # Errors
/// [`FilletRefusal::Invalid`] for no picks, a size, height or span that is not usable;
/// [`FilletRefusal::NoCorner`], [`FilletRefusal::NoFace`], [`FilletRefusal::FacesApart`] for picks
/// that name no joint; the kernel's refusals (a size past its faces names the size that fits).
pub fn fillet_weld(weld: &FilletWeld) -> Result<Fillet> {
    if weld.picks.is_empty() {
        return Err(FilletRefusal::Invalid("a fillet weld needs at least one joint"));
    }
    let size = match weld.size {
        FilletSize::Throat(a) if positive(a) => Size::Throat(a),
        FilletSize::Legs([z1, z2]) if positive(z1) && positive(z2) => Size::Legs([z1, z2]),
        _ => return Err(FilletRefusal::Invalid("a fillet weld size that is not finite and positive")),
    };
    let sagitta = match weld.face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } if positive(height) => height,
        FilletFace::Concave { depth } if positive(depth) => -depth,
        _ => return Err(FilletRefusal::Invalid("a fillet weld face height that is not finite and positive")),
    };
    if !weld.spans.iter().all(|&[from, to]| from.is_finite() && to.is_finite() && from < to) {
        return Err(FilletRefusal::Invalid("a fillet weld span whose ends are not finite and in order"));
    }
    if weld.row.is_some() && !weld.spans.is_empty() {
        return Err(FilletRefusal::Invalid("a fillet weld with both spans and intermittent lengths"));
    }
    if !weld.others.is_empty() {
        return among(weld, size, sagitta);
    }
    let mut runs = Vec::new();
    let mut joints = Vec::new();
    let mut notices = Vec::new();
    for (i, pick) in weld.picks.iter().enumerate() {
        let joint = i + 1;
        match *pick {
            FilletPick::Edge(p) => {
                let edges = bead::edges_at(weld.part, &[p])?;
                let Some(&edge) = edges.first() else {
                    return Err(FilletRefusal::NoCorner { joint });
                };
                let faces = corner(weld.part, edge, weld.other_side, joint, &mut notices)?;
                runs.push(Run { edge, faces: Some(faces), size });
                joints.push(joint);
            }
            FilletPick::Faces([p, q]) => {
                let reach = profiles::zone_tolerance()?;
                let face = |at: [f64; 3]| -> Result<usize> { weld.part.face_within(at.into(), reach)?.ok_or(FilletRefusal::NoFace { joint }) };
                let (f, g) = (face(p)?, face(q)?);
                if f == g {
                    return Err(FilletRefusal::FacesApart { joint });
                }
                let shared = shared_edges(weld.part, f, g);
                if shared.is_empty() {
                    return Err(FilletRefusal::FacesApart { joint });
                }
                for edge in shared {
                    runs.push(Run { edge, faces: Some([f, g]), size });
                    joints.push(joint);
                }
            }
        }
    }
    let mut angles = Vec::with_capacity(runs.len());
    for (run, &joint) in runs.iter().zip(&joints) {
        let angle = bead::angle(weld.part, run.edge, run.faces)?;
        let tee = outside(FILLET_T_DEGREES, angle.to_degrees()) && run_is_tee(weld.part, run);
        angles.push(JointAngle { angle, joint, tee });
    }
    angle_notices(weld, size, sagitta, &angles, &mut notices);
    let (spans, start) = match weld.row {
        None => (weld.spans.clone(), None),
        Some(row) => {
            let ([run], [joint]) = (runs.as_slice(), joints.as_slice()) else {
                return Err(FilletRefusal::RowOnSeveralEdges { edges: runs.len() });
            };
            let spans = row_spans(row, edge_length(weld.part, run.edge)?, *joint, &mut notices)?;
            let ends =
                edge_ends(weld.part, run.edge).ok_or(FilletRefusal::Invalid("the joint's edge has no ends to start intermittent lengths from"))?;
            from_start(weld, &[weld.part], spans, ends)?
        }
    };
    let body = bead::weld(weld.part, &runs, sagitta, &spans, weld.ends)?;
    Ok(Fillet { body, notices, start })
}

/// `spans`, fractions of a joint with ends `ends` from its first, laid from the end the weld's
/// saved start touches ([`FilletWeld::start`]): turned round when that is the joint's last end.
/// A start that touches neither end alone is chosen afresh at the first end, with a face of
/// `parts` touching it and not the other end, for the weld to save.
fn from_start(weld: &FilletWeld, parts: &[&Body], spans: Vec<[f64; 2]>, ends: [Vec3; 2]) -> Result<(Vec<[f64; 2]>, Option<RowStart>)> {
    let reach = profiles::zone_tolerance()?;
    if let Some((part, face)) = weld.start {
        let touches = |p: Vec3| -> Result<bool> { Ok(part.point_lies_on_face(face, p, reach)?.is_some()) };
        match (touches(ends[0])?, touches(ends[1])?) {
            (true, false) => return Ok((spans, None)),
            (false, true) => return Ok((spans.iter().rev().map(|&[from, to]| [1.0 - to, 1.0 - from]).collect(), None)),
            _ => {}
        }
    }
    let [at, far] = ends;
    for (place, part) in parts.iter().enumerate() {
        for (face, _) in part.faces_within(at, reach)? {
            if part.point_lies_on_face(face, far, reach)?.is_none() {
                return Ok((spans, Some(RowStart { part: place, face, at: [at.x, at.y, at.z] })));
            }
        }
    }
    Ok((spans, None))
}

/// The spans of `row` along a joint `length` long, as fractions of it from its start (T345):
/// lengths starting at or past its end are left out, one running past it is cut there, with
/// [`FilletNotice::RowPastJoint`].
fn row_spans(row: Row, length: f64, joint: usize, notices: &mut Vec<FilletNotice>) -> Result<Vec<[f64; 2]>> {
    if row.count == 0 || !positive(row.length) || !positive(row.pitch) || !positive(length) {
        return Err(FilletRefusal::Invalid("intermittent lengths need a count, a length and a pitch, finite and positive"));
    }
    if row.pitch <= row.length {
        return Err(FilletRefusal::Invalid("intermittent lengths whose pitch is no longer than they are leave no gap: weld the joint whole"));
    }
    // a length ending within a hair of the joint's end ends there
    let slack = length * 1e-9;
    let mut spans = Vec::new();
    let mut cut = false;
    for i in 0..row.count {
        let from = f64::from(i) * row.pitch;
        if from >= length - slack {
            cut = true;
            break;
        }
        let to = from + row.length;
        cut |= to > length + slack;
        spans.push([from / length, to.min(length) / length]);
    }
    if cut {
        notices.push(FilletNotice::RowPastJoint { joint, length, built: spans.len(), saved: row.count as usize });
    }
    Ok(spans)
}

/// The exact length of record edge `edge` of `part`, along its own curve.
fn edge_length(part: &Body, edge: usize) -> Result<f64> {
    let record = part.record();
    let e = record.edges.get(edge).ok_or(FilletRefusal::Invalid("the joint's edge is not in the part"))?;
    solidcraft_kernel::route::curves::arc_length(e.parameters(), Some(e.interval))
        .ok()
        .filter(|l| positive(*l))
        .ok_or(FilletRefusal::Invalid("the joint's edge has no length to lay intermittent lengths along"))
}

/// The record edges along which the faces of `meet` meet: each edge of one face whose middle (on
/// its exact curve, [`solidcraft_kernel::edge_middle`]) lies on the other face, as `(part's place
/// in parts, edge)`.
fn meet_edges(parts: &[&Body], meet: &Meet, reach: f64) -> Result<Vec<(usize, usize)>> {
    let mut found = Vec::new();
    for (side, other) in [(0, 1), (1, 0)] {
        let (Some(&part), Some(&on)) = (parts.get(meet.parts[side]), parts.get(meet.parts[other])) else {
            return Ok(Vec::new());
        };
        let (face, on_face) = (meet.faces[side] as u32, meet.faces[other]);
        for (edge, (faces, _)) in part.edge_faces_and_points().into_iter().enumerate() {
            if !faces.contains(&face) {
                continue;
            }
            let Some(p) = solidcraft_kernel::edge_middle(part, edge)? else { continue };
            if on.point_lies_on_face(on_face, p, reach)?.is_some() {
                found.push((meet.parts[side], edge));
            }
        }
    }
    Ok(found)
}

/// The two ends of record edge `edge` of `part` on its exact curve, start first.
fn edge_ends(part: &Body, edge: usize) -> Option<[Vec3; 2]> {
    let curve = part.edge_curve(edge)?;
    let [t0, t1] = curve.interval();
    Some([curve.point(t0)?, curve.point(t1)?])
}

/// The corner a bead on `edge` of `part` lies in: the only one, or on a T of sheets the first
/// flange's (the other with `other_side`, Q281); a solid's edge picked for its other side says so.
fn corner(part: &Body, edge: usize, other_side: bool, joint: usize, notices: &mut Vec<FilletNotice>) -> Result<[usize; 2]> {
    let corners = bead::corners(part, edge)?;
    Ok(match (corners.as_slice(), other_side) {
        ([], _) => return Err(FilletRefusal::NoCorner { joint }),
        ([only], other) => {
            if other {
                notices.push(FilletNotice::OtherSideIsAnotherEdge { joint });
            }
            *only
        }
        ([first, _, ..], false) => *first,
        ([_, second, ..], true) => *second,
    })
}

/// The record edges of `part` between its faces `f` and `g`.
fn shared_edges(part: &Body, f: usize, g: usize) -> Vec<usize> {
    part.edge_faces_and_points()
        .iter()
        .enumerate()
        .filter(|(_, (faces, _))| faces.contains(&(f as u32)) && faces.contains(&(g as u32)))
        .map(|(e, _)| e)
        .collect()
}

/// One bead's joint as the angle notices read it: the angle between its faces (radians), its
/// joint (1-based), and whether it is a T joint ([`is_tee`]).
#[derive(Debug, Clone, Copy)]
struct JointAngle {
    angle: f64,
    joint: usize,
    tee: bool,
}

/// Whether `degrees` lies outside `band`, its ends within.
fn outside([low, high]: [f64; 2], degrees: f64) -> bool {
    degrees < low - ANGLE_SLACK || degrees > high + ANGLE_SLACK
}

/// The notices the angles between each joint's faces give, once per joint each: the fusion faces'
/// angle outside its band ([`FilletNotice::AngleOutsideStandard`]); on a T joint, the angle
/// outside the preparation band too ([`FilletNotice::AngleOutsidePreparation`]); then a convex
/// face (`sagitta > 0`) past the standard for the weld's size at that angle. None refuses.
fn angle_notices(weld: &FilletWeld, size: Size, sagitta: f64, angles: &[JointAngle], notices: &mut Vec<FilletNotice>) {
    for &JointAngle { angle, joint, tee } in angles {
        let degrees = angle.to_degrees();
        let told = notices.iter().any(|n| matches!(n, FilletNotice::AngleOutsideStandard { joint: j, .. } if *j == joint));
        if outside(FILLET_CORNER_DEGREES, degrees) && !told {
            notices.push(FilletNotice::AngleOutsideStandard { joint, degrees, band: FILLET_CORNER_DEGREES, source: FUSION_FACES });
        }
        let told = notices.iter().any(|n| matches!(n, FilletNotice::AngleOutsidePreparation { joint: j, .. } if *j == joint));
        if tee && outside(FILLET_T_DEGREES, degrees) && !told {
            notices.push(FilletNotice::AngleOutsidePreparation { joint, degrees, band: FILLET_T_DEGREES, source: T_PREPARATION });
        }
    }
    if sagitta > 0.0 {
        for &JointAngle { angle, joint, .. } in angles {
            convexity(weld, size, sagitta, angle, joint, notices);
        }
        notices.dedup();
    }
}

/// Whether the bead `run` of `part` lies in a T joint ([`is_tee`]), read at the middle of its edge.
fn run_is_tee(part: &Body, run: &Run) -> bool {
    let Some([f, g]) = run.faces else { return false };
    let lines = part.edge_faces_and_points();
    let Some(p) = lines.get(run.edge).and_then(|(_, points)| middle(points)) else { return false };
    is_tee(part, f, part, g, p)
}

/// Whether the joint `meet` between two of `parts` is a T ([`is_tee`]), read at the middle of an
/// edge of one face that lies on the other.
fn meet_is_tee(parts: &[&Body], meet: &Meet) -> bool {
    let (Some(&a), Some(&b)) = (parts.get(meet.parts[0]), parts.get(meet.parts[1])) else { return false };
    let [f, g] = meet.faces;
    let Ok(reach) = profiles::zone_tolerance() else { return false };
    for (on, face, other, other_face) in [(a, f, b, g), (b, g, a, f)] {
        for (faces, points) in on.edge_faces_and_points() {
            if !faces.contains(&(face as u32)) {
                continue;
            }
            let Some(p) = middle(&points) else { continue };
            if matches!(other.point_lies_on_face(other_face, p.into(), reach), Ok(Some(_))) {
                return is_tee(a, f, b, g, p);
            }
        }
    }
    false
}

/// A point of an edge drawn as `points` near its middle: the middle point, or between the two
/// ends of a straight edge.
fn middle(points: &[Vec3]) -> Option<[f64; 3]> {
    match points {
        [] => None,
        [a, b] => Some([(a.x + b.x) / 2.0, (a.y + b.y) / 2.0, (a.z + b.z) / 2.0]),
        _ => points.get(points.len() / 2).map(|p| [p.x, p.y, p.z]),
    }
}

/// Whether the joint between face `f` of `a` and face `g` of `b` at `p`, a point of both, is a T
/// joint (T207): the web's foot ends inside the base's face, either face being the base's. Past
/// the web's far side, just under the base's face, is the base's material; at a corner joint the
/// base ends there. Read exactly on the parts' faces and material, no mesh. A joint the reads
/// cannot settle counts as no T: it is told only the fusion faces' band.
fn is_tee(a: &Body, f: usize, b: &Body, g: usize, p: [f64; 3]) -> bool {
    tee_reads(a, f, b, g, p).unwrap_or(false)
}

fn tee_reads(a: &Body, f: usize, b: &Body, g: usize, p: [f64; 3]) -> Result<bool> {
    let reach = profiles::zone_tolerance()?;
    let (Some(on_f), Some(on_g)) = (a.point_lies_on_face(f, p.into(), reach)?, b.point_lies_on_face(g, p.into(), reach)?) else {
        return Ok(false);
    };
    let (Some(nf), Some(ng)) = (a.face_normal_at(f, on_f)?, b.face_normal_at(g, on_g)?) else {
        return Ok(false);
    };
    let (nf, ng, p) = ([nf.x, nf.y, nf.z], [ng.x, ng.y, ng.z], [on_g.x, on_g.y, on_g.z]);
    let probe = (10.0 * a.tolerance().max(b.tolerance())).max(PROBE);
    Ok(base_past_web(a, nf, b, ng, p, probe)? || base_past_web(b, ng, a, nf, p, probe)?)
}

/// Whether `base`'s material lies past the far side of `web`, `probe` under the base's face: from
/// a point in the web's foot `probe` off both faces (`nw`, `nb` their outward normals at `p`),
/// across the web along the base's face away from the bead, `probe` past the web's far face.
fn base_past_web(web: &Body, nw: [f64; 3], base: &Body, nb: [f64; 3], p: [f64; 3], probe: f64) -> Result<bool> {
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let cross = |u: [f64; 3], v: [f64; 3]| [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let at = |o: [f64; 3], d: [f64; 3], s: f64| [o[0] + d[0] * s, o[1] + d[1] * s, o[2] + d[2] * s];
    let along = cross(nw, nb);
    let length = dot(along, along).sqrt();
    // into the web's foot: between the base's outward normal and the web face's inward one; its
    // length 2 cos(θ / 2) for the angle θ between the faces, nothing where they are flat
    let foot = [nb[0] - nw[0], nb[1] - nw[1], nb[2] - nw[2]];
    let spread = dot(foot, foot);
    if length < 1e-9 || spread < 1e-12 {
        return Ok(false);
    }
    // along the base's face across the joint, away from the bead (the bead lies where `nw` points)
    let away = cross(along, nb);
    let sense = if dot(away, nw) > 0.0 { -1.0 / length } else { 1.0 / length };
    let away = [away[0] * sense, away[1] * sense, away[2] * sense];
    let inside = at(p, foot, 2.0 * probe / spread);
    if !matches!(web.classify_point(inside.into())?, PointClass::Inside) {
        return Ok(false);
    }
    let Some((across, far)) = web.raycast_face(inside.into(), away.into()) else { return Ok(false) };
    let exit = at(inside, away, across);
    // down the web's far face (normal `n`) to the base's face, `probe` under it: a far face that
    // leans over the base meets it further on than where the probe left the web
    let Some(n) = web.face_normal_at(far, exit.into())? else { return Ok(false) };
    let n = [n.x, n.y, n.z];
    let run = dot(n, away);
    if run.abs() < 1e-9 {
        return Ok(false);
    }
    let far_foot = at(at(exit, nb, -probe), away, probe * dot(n, nb) / run);
    let past = at(at(far_foot, away, probe), nb, -probe);
    Ok(matches!(base.classify_point(past.into())?, PointClass::Inside))
}

/// The notice for a convex face of `height` past the standard on joint `joint`, its faces at
/// `angle`.
fn convexity(weld: &FilletWeld, size: Size, height: f64, angle: f64, joint: usize, notices: &mut Vec<FilletNotice>) {
    let (limit, source) = convexity_limit(weld.family, weld.level, face_width(size, angle));
    if height > limit {
        notices.push(FilletNotice::ConvexityPastStandard { joint, height, limit, source });
    }
}

/// [`fillet_weld`] among `weld.part` and `weld.others` (T289): each pick on the first part that
/// holds it, two faces of different parts along the inside corner where they meet.
fn among(weld: &FilletWeld, size: Size, sagitta: f64) -> Result<Fillet> {
    let parts: Vec<&Body> = std::iter::once(weld.part).chain(weld.others.iter().copied()).collect();
    let reach = profiles::zone_tolerance()?;
    // each joint, its pick, and the faces' angle where the pick's resolution read it
    let mut placed: Vec<(Placed, usize, Option<f64>)> = Vec::new();
    let mut notices = Vec::new();
    // the ends a part cuts on each meet's joints, told where the bead reaches them; the length of
    // the last meet's joint cut short, which its spans are fractions of
    let mut cut_ends: Vec<([bool; 2], FilletNotice)> = Vec::new();
    let mut cut_length = None;
    // the last meet's joint's ends, which its spans count from
    let mut meet_ends = None;
    for (i, pick) in weld.picks.iter().enumerate() {
        let joint = i + 1;
        match *pick {
            FilletPick::Edge(p) => {
                // the first part with an edge at the point that has an inside corner; a lookup that
                // fails is the call's error, and a point near edges with no corner refuses as on one
                let mut found = None;
                for (at, part) in parts.iter().enumerate() {
                    let Some(edge) = bead::edge_near(part, p)? else {
                        continue;
                    };
                    if !bead::corners(part, edge)?.is_empty() {
                        found = Some((at, edge));
                        break;
                    }
                }
                let Some((at, edge)) = found else {
                    return Err(FilletRefusal::NoCorner { joint });
                };
                let faces = corner(parts[at], edge, weld.other_side, joint, &mut notices)?;
                placed.push((Placed::Run { part: at, run: Run { edge, faces: Some(faces), size } }, joint, None));
            }
            FilletPick::Faces([p, q]) => {
                let face = |point: [f64; 3]| -> Result<(usize, usize)> {
                    for (at, part) in parts.iter().enumerate() {
                        if let Some(f) = part.face_within(point.into(), reach)? {
                            return Ok((at, f));
                        }
                    }
                    Err(FilletRefusal::NoFace { joint })
                };
                let ((a, f), (b, g)) = (face(p)?, face(q)?);
                if a == b {
                    if f == g {
                        return Err(FilletRefusal::FacesApart { joint });
                    }
                    let shared = shared_edges(parts[a], f, g);
                    if shared.is_empty() {
                        return Err(FilletRefusal::FacesApart { joint });
                    }
                    for edge in shared {
                        placed.push((Placed::Run { part: a, run: Run { edge, faces: Some([f, g]), size } }, joint, None));
                    }
                    continue;
                }
                // along every edge of one face lying on the other, straight or curved
                let meet = Meet { parts: [a, b], faces: [f, g], size };
                let Some(read) = bead::meet_read(&parts, &meet)? else {
                    return Err(FilletRefusal::FacesApart { joint });
                };
                for cut in &read.cut_short {
                    cut_ends.push((cut.ends, FilletNotice::StopsAtPartEnd { joint, length: cut.length, edge_length: cut.edge_length }));
                }
                cut_length = read.cut_short.first().map(|cut| cut.length);
                meet_ends = Some(read.ends.map(Vec3::from));
                placed.push((Placed::Meet(meet), joint, Some(read.angle)));
            }
        }
    }
    let mut angles = Vec::with_capacity(placed.len());
    for (joint_placed, joint, read) in &placed {
        let (angle, tee) = match (joint_placed, read) {
            (Placed::Meet(meet), Some(angle)) => (*angle, outside(FILLET_T_DEGREES, angle.to_degrees()) && meet_is_tee(&parts, meet)),
            (Placed::Run { part, run }, None) => {
                let angle = bead::angle(parts[*part], run.edge, run.faces)?;
                (angle, outside(FILLET_T_DEGREES, angle.to_degrees()) && run_is_tee(parts[*part], run))
            }
            _ => continue,
        };
        angles.push(JointAngle { angle, joint: *joint, tee });
    }
    angle_notices(weld, size, sagitta, &angles, &mut notices);
    let (spans, start) = match weld.row {
        None => (weld.spans.clone(), None),
        Some(row) => {
            let [(only, joint, _)] = placed.as_slice() else {
                return Err(FilletRefusal::RowOnSeveralEdges { edges: placed.len() });
            };
            let no_ends = FilletRefusal::Invalid("the joint has no ends to start intermittent lengths from");
            let (length, ends) = match only {
                Placed::Run { part, run } => (edge_length(parts[*part], run.edge)?, edge_ends(parts[*part], run.edge).ok_or(no_ends)?),
                Placed::Meet(meet) => {
                    let edges = meet_edges(&parts, meet, reach)?;
                    let [(part, edge)] = edges[..] else {
                        return Err(FilletRefusal::RowOnSeveralEdges { edges: edges.len() });
                    };
                    let length = match cut_length {
                        Some(length) => length,
                        None => edge_length(parts[part], edge)?,
                    };
                    (length, meet_ends.ok_or(no_ends)?)
                }
                _ => return Err(FilletRefusal::Invalid("intermittent lengths on a joint of this kind")),
            };
            let spans = row_spans(row, length, *joint, &mut notices)?;
            from_start(weld, &parts, spans, ends)?
        }
    };
    // only where the bead reaches the end the part cuts: spans are fractions of the joint
    let reaches = |[start, end]: [bool; 2]| spans.is_empty() || spans.iter().any(|&[from, to]| (start && from <= 0.0) || (end && to >= 1.0));
    let told: Vec<FilletNotice> = cut_ends.into_iter().filter(|(ends, _)| reaches(*ends)).map(|(_, n)| n).collect();
    notices.splice(0..0, told);
    let joints: Vec<Placed> = placed.into_iter().map(|(j, _, _)| j).collect();
    let body = bead::weld_among(&parts, &joints, sagitta, &spans, weld.ends)?;
    Ok(Fillet { body, notices, start })
}

/// The width of a fillet's face, between its toes, at the angle `angle` (radians) between its
/// faces: equal legs `z` from a throat `a`, `z = a / cos(angle / 2)`, give `2 a tan(angle / 2)`;
/// legs `z1`, `z2` the third side of their triangle.
fn face_width(size: Size, angle: f64) -> f64 {
    match size {
        Size::Throat(a) => 2.0 * a * (angle / 2.0).tan(),
        Size::Legs([z1, z2]) => (z1 * z1 + z2 * z2 - 2.0 * z1 * z2 * angle.cos()).max(0.0).sqrt(),
        _ => 0.0,
    }
}

/// The largest convex height a fillet weld's face of width `width` may have, and its source
/// (PROVISIONAL until the Weld tolerance and gaps table has these rows, Q190):
/// - ISO documents: ISO 5817 Table 1, excess convexity of a fillet weld (reference 503 of ISO
///   6520-1): level B `1 + 0.1 b`, at most 3 mm; C `1 + 0.15 b`, at most 4 mm; D `1 + 0.25 b`, at
///   most 5 mm;
/// - AWS documents: AWS D1.1 fillet weld convexity, by face width W (D1.1:2006 5.24.3, as AWS
///   Inspection Trends, July 2010, tabulates it): W up to and at 5/16 in (8 mm) 1/16 in (1.6 mm);
///   W past 5/16 in and under 1 in (25 mm) 1/8 in (3.2 mm); W of 1 in and more 3/16 in (4.8 mm).
///   So a face exactly 25 mm wide is in the widest band.
fn convexity_limit(family: Family, level: Level, width: f64) -> (f64, &'static str) {
    match family {
        Family::Iso => {
            let (k, max, source) = match level {
                Level::B => (0.1, 3.0, "ISO 5817 level B (excess convexity, 503)"),
                Level::C => (0.15, 4.0, "ISO 5817 level C (excess convexity, 503)"),
                Level::D => (0.25, 5.0, "ISO 5817 level D (excess convexity, 503)"),
            };
            ((1.0 + k * width).min(max), source)
        }
        Family::Aws => {
            let limit = if width <= 8.0 {
                1.6
            } else if width < 25.0 {
                3.2
            } else {
                4.8
            };
            (limit, "AWS D1.1 (fillet weld convexity)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::api::Vec3;
    use solidcraft_kernel::{BoolOp, box_solid};

    /// A web 10 thick and 50 high standing on a base plate 100 wide and 10 thick, 100 long along
    /// y: inside corners along y at x = 45 and x = 55, z = 10.
    fn tee() -> Body {
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        solidcraft_kernel::boolean(&base, &web, BoolOp::Union).unwrap().unwrap()
    }

    fn weld<'a>(part: &'a Body, picks: Vec<FilletPick>, size: FilletSize, face: FilletFace) -> FilletWeld<'a> {
        FilletWeld {
            part,
            others: Vec::new(),
            picks,
            size,
            face,
            other_side: false,
            spans: Vec::new(),
            row: None,
            start: None,
            ends: [End::Square; 2],
            family: Family::Iso,
            level: Level::C,
        }
    }

    fn close(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} against {want}");
    }

    /// An edge picked alone, sized by its throat or its legs, and the same joint picked by its
    /// two faces: the bead is the triangle along the edge (legs `a sqrt 2` at 90 degrees), two
    /// joints give one body with both, and the part is unchanged.
    #[test]
    fn a_fillet_weld_is_its_triangle_along_each_joint_and_leaves_the_part() {
        let part = tee();
        let before = part.record().clone();
        let leg = 6.0;
        let one = 0.5 * leg * leg * 100.0;
        let left = FilletPick::Edge([45.0, 50.0, 10.0]);
        let right = FilletPick::Edge([55.0, 50.0, 10.0]);
        let faces = FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]]);
        for (picks, size, want) in [
            (vec![left], FilletSize::Legs([leg, leg]), one),
            (vec![left], FilletSize::Throat(leg / 2.0_f64.sqrt()), one),
            (vec![faces], FilletSize::Legs([leg, leg]), one),
            (vec![left, right], FilletSize::Legs([leg, leg]), 2.0 * one),
        ] {
            let got = fillet_weld(&weld(&part, picks.clone(), size, FilletFace::Flat)).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), want, &format!("{picks:?} {size:?}"));
            assert!(got.notices.is_empty(), "{:?}", got.notices);
        }
        assert!(part.record() == &before, "the part changed");
    }

    /// A convex face within ISO 5817 level C builds silently; one past it builds with the notice
    /// naming the limit; the other side of a solid's edge builds on the edge picked and says so.
    #[test]
    fn a_convex_face_past_the_standard_and_a_solid_s_other_side_build_with_notices() {
        let part = tee();
        let pick = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        // face width 6 sqrt 2 = 8.49: level C allows 1 + 0.15 * 8.49 = 2.27
        let fine = fillet_weld(&weld(&part, pick.clone(), legs, FilletFace::Convex { height: 1.0 })).unwrap();
        assert!(fine.notices.is_empty(), "{:?}", fine.notices);
        let high = fillet_weld(&weld(&part, pick.clone(), legs, FilletFace::Convex { height: 2.5 })).unwrap();
        assert!(
            matches!(high.notices.as_slice(), [FilletNotice::ConvexityPastStandard { joint: 1, limit, .. }] if (limit - (1.0 + 0.15 * 72.0_f64.sqrt())).abs() < 1e-9),
            "{:?}",
            high.notices
        );
        let mut other = weld(&part, pick, legs, FilletFace::Flat);
        other.other_side = true;
        let got = fillet_weld(&other).unwrap();
        assert_eq!(got.notices, vec![FilletNotice::OtherSideIsAnotherEdge { joint: 1 }]);
    }

    /// Spans lay their share of the edge; tapered and rounded ends build.
    #[test]
    fn spans_and_shaped_ends_build() {
        let part = tee();
        let mut w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.spans = vec![[0.1, 0.4], [0.6, 0.9]];
        let got = fillet_weld(&w).unwrap();
        close(got.body.volume_at(1e-9).unwrap(), 18.0 * 100.0 * 0.6, "spans");
        for ends in [[End::Taper; 2], [End::Round; 2]] {
            w.ends = ends;
            w.face = FilletFace::Convex { height: 1.0 };
            assert!(fillet_weld(&w).unwrap().body.volume_at(1e-9).unwrap() > 0.0, "{ends:?}");
        }
    }

    /// No picks, sizes and heights that are not positive, spans out of order, an outside edge, a
    /// face point off the part and two faces that do not touch are refused.
    #[test]
    fn picks_and_sizes_that_name_no_weld_are_refused() {
        let part = tee();
        let edge = vec![FilletPick::Edge([45.0, 50.0, 10.0])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        let flat = FilletFace::Flat;
        let invalid = |w: FilletWeld| matches!(fillet_weld(&w), Err(FilletRefusal::Invalid(_)));
        assert!(invalid(weld(&part, Vec::new(), legs, flat)));
        assert!(invalid(weld(&part, edge.clone(), FilletSize::Throat(0.0), flat)));
        assert!(invalid(weld(&part, edge.clone(), FilletSize::Legs([6.0, f64::NAN]), flat)));
        assert!(invalid(weld(&part, edge.clone(), legs, FilletFace::Convex { height: -1.0 })));
        let mut spans = weld(&part, edge, legs, flat);
        spans.spans = vec![[0.5, 0.2]];
        assert!(invalid(spans));
        // the base's outer top edge at x = 0 is an outside edge
        let outside = weld(&part, vec![FilletPick::Edge([0.0, 50.0, 10.0])], legs, flat);
        assert_eq!(fillet_weld(&outside).unwrap_err(), FilletRefusal::NoCorner { joint: 1 });
        let off = weld(&part, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [45.0, 50.0, 500.0]])], legs, flat);
        assert_eq!(fillet_weld(&off).unwrap_err(), FilletRefusal::NoFace { joint: 1 });
        // the web's left side and the base's bottom do not touch
        let apart = weld(&part, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [50.0, 50.0, 0.0]])], legs, flat);
        assert_eq!(fillet_weld(&apart).unwrap_err(), FilletRefusal::FacesApart { joint: 1 });
    }

    /// The tee of [`tee`] as two separate parts: the web standing on the base.
    fn web_and_base() -> (Body, Body) {
        let web = box_solid(Vec3::new(45.0, 0.0, 10.0), Vec3::new(55.0, 100.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        (web, base)
    }

    /// A fillet weld between two separate parts (T289): two faces of different parts picked are
    /// welded along the inside corner where they meet, sized by legs or throat, both sides of the
    /// web in one body; neither part changes. An edge picked on a part and a joint between parts
    /// are one weld.
    #[test]
    fn a_fillet_weld_between_two_parts_is_its_triangle_along_each_corner_and_leaves_both() {
        let (web, base) = web_and_base();
        let before = (web.record().clone(), base.record().clone());
        let leg = 6.0;
        let one = 0.5 * leg * leg * 100.0;
        let left = FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]]);
        let right = FilletPick::Faces([[55.0, 50.0, 30.0], [70.0, 50.0, 10.0]]);
        for (picks, size, want) in [
            (vec![left], FilletSize::Legs([leg, leg]), one),
            (vec![left], FilletSize::Throat(leg / 2.0_f64.sqrt()), one),
            (vec![left, right], FilletSize::Legs([leg, leg]), 2.0 * one),
        ] {
            let mut w = weld(&web, picks.clone(), size, FilletFace::Flat);
            w.others = vec![&base];
            let got = fillet_weld(&w).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), want, &format!("{picks:?} {size:?}"));
            assert!(got.notices.is_empty(), "{:?}", got.notices);
        }
        assert!(web.record() == &before.0 && base.record() == &before.1, "a part changed");
    }

    /// Between two parts, unequal legs run their first leg along the first face picked: legs 3 and 6
    /// with the web's side picked first reach 3 up the web and 6 along the base (to x = 39, z = 13);
    /// the picks the other way round, 6 up the web and 3 along the base (x = 42, z = 16).
    #[test]
    fn unequal_legs_between_two_parts_follow_the_face_picked_first() {
        let (web, base) = web_and_base();
        let (side, top) = ([45.0, 50.0, 30.0], [30.0, 50.0, 10.0]);
        for (picks, reach) in [([side, top], [39.0, 13.0]), ([top, side], [42.0, 16.0])] {
            let mut w = weld(&web, vec![FilletPick::Faces(picks)], FilletSize::Legs([3.0, 6.0]), FilletFace::Flat);
            w.others = vec![&base];
            let got = fillet_weld(&w).unwrap();
            close(got.body.volume_at(1e-9).unwrap(), 0.5 * 3.0 * 6.0 * 100.0, "unequal legs");
            let b = got.body.exact_bounds().unwrap();
            assert!((b.min.x - reach[0]).abs() < 1e-6 && (b.max.z - reach[1]).abs() < 1e-6, "{picks:?}: {b:?}");
            assert!((b.max.x - 45.0).abs() < 1e-6 && (b.min.z - 10.0).abs() < 1e-6, "{picks:?}: {b:?}");
        }
    }

    /// Between two parts: a convex face past ISO 5817 level B builds with the notice, read at the
    /// angle between the parts' faces; spans lay their share; faces of two parts that do not touch
    /// are refused as apart, a point on neither part as on no face.
    #[test]
    fn a_fillet_weld_between_two_parts_takes_notices_spans_and_refusals() {
        let (web, base) = web_and_base();
        let left = vec![FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]])];
        let legs = FilletSize::Legs([6.0, 6.0]);
        // legs 10: face width 10 sqrt 2 = 14.14, level B allows 1 + 0.1 * 14.14 = 2.41; 2.6 is past
        // it and under the kernel's overhang bound for these legs between parts (2.93)
        let mut high = weld(&web, left.clone(), FilletSize::Legs([10.0, 10.0]), FilletFace::Convex { height: 2.6 });
        high.others = vec![&base];
        high.level = Level::B;
        let got = fillet_weld(&high).unwrap();
        assert!(
            matches!(got.notices.as_slice(), [FilletNotice::ConvexityPastStandard { joint: 1, limit, .. }] if (limit - (1.0 + 0.1 * 200.0_f64.sqrt())).abs() < 1e-9),
            "{:?}",
            got.notices
        );
        let mut spans = weld(&web, left, legs, FilletFace::Flat);
        spans.others = vec![&base];
        spans.spans = vec![[0.1, 0.4], [0.6, 0.9]];
        close(fillet_weld(&spans).unwrap().body.volume_at(1e-9).unwrap(), 18.0 * 100.0 * 0.6, "spans");
        // the web's top and the base's bottom do not touch
        let mut apart = weld(&web, vec![FilletPick::Faces([[50.0, 50.0, 60.0], [50.0, 50.0, 0.0]])], legs, FilletFace::Flat);
        apart.others = vec![&base];
        assert_eq!(fillet_weld(&apart).unwrap_err(), FilletRefusal::FacesApart { joint: 1 });
        let mut off = weld(&web, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [45.0, 50.0, 500.0]])], legs, FilletFace::Flat);
        off.others = vec![&base];
        assert_eq!(fillet_weld(&off).unwrap_err(), FilletRefusal::NoFace { joint: 1 });
    }

    /// A part that ends mid-weld (T208): a web 140 long standing on a base 100 long, their faces
    /// picked. The bead stops at the base's ends (the triangle of legs 6 along 100) and the weld
    /// says so: 100 of the edge's 140, each end inside the base by a few zone tolerances. Neither part
    /// changes.
    #[test]
    fn a_fillet_weld_past_a_part_s_end_stops_there_with_a_notice() {
        let web = box_solid(Vec3::new(45.0, -20.0, 10.0), Vec3::new(55.0, 120.0, 60.0)).unwrap();
        let base = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let before = (web.record().clone(), base.record().clone());
        let mut w = weld(&web, vec![FilletPick::Faces([[45.0, 50.0, 30.0], [30.0, 50.0, 10.0]])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.others = vec![&base];
        let got = fillet_weld(&w).unwrap();
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((v - 18.0 * 100.0).abs() <= 1e-3, "{v}");
        assert!(
            matches!(got.notices.as_slice(), [FilletNotice::StopsAtPartEnd { joint: 1, length, edge_length }]
                if (length - 100.0).abs() <= 1e-4 && (edge_length - 140.0).abs() <= 1e-9),
            "{:?}",
            got.notices
        );
        assert!(web.record() == &before.0 && base.record() == &before.1, "a part changed");
        // spans that stop short of both ends the base cuts: no notice
        w.spans = vec![[0.25, 0.75]];
        let got = fillet_weld(&w).unwrap();
        assert!(got.notices.is_empty(), "{:?}", got.notices);
        // a span that runs to the joint's end does reach it
        w.spans = vec![[0.5, 1.0]];
        let got = fillet_weld(&w).unwrap();
        assert!(matches!(got.notices.as_slice(), [FilletNotice::StopsAtPartEnd { joint: 1, .. }]), "{:?}", got.notices);
    }

    /// A fillet weld round a rod standing on a plate, two separate parts (T289): the rod's side and
    /// the plate's top picked, the bead runs round the rod's foot; Pappus, the triangle of legs 6
    /// (area 18) round its centroid's circle at radius 17, to the fitted face's deviation.
    #[test]
    fn a_fillet_weld_round_a_rod_on_a_plate_follows_its_foot() {
        let rod = solidcraft_kernel::cylinder(Vec3::new(50.0, 50.0, 10.0), Vec3::new(0.0, 0.0, 1.0), 15.0, 50.0).unwrap();
        let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 10.0)).unwrap();
        let before = (rod.record().clone(), plate.record().clone());
        let mut w = weld(&rod, vec![FilletPick::Faces([[65.0, 50.0, 35.0], [30.0, 50.0, 10.0]])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        w.others = vec![&plate];
        let got = fillet_weld(&w).unwrap();
        let pappus = 18.0 * std::f64::consts::TAU * 17.0;
        let v = got.body.volume_at(1e-9).unwrap();
        assert!((v - pappus).abs() <= 1e-3 * pappus, "{v} against {pappus}");
        assert!(rod.record() == &before.0 && plate.record() == &before.1, "a part changed");
    }

    /// How far a plate leans over its base in [`leaning`] (degrees), T207's very sharp angle; its
    /// other side meets the base at 180 less it, the very open one.
    const LEAN: f64 = 20.0;

    /// Half the foot of [`leaning`]'s plate along x: 4 / sin(LEAN).
    fn half_foot() -> f64 {
        half_foot_at(LEAN)
    }

    /// Half the foot along x of a plate 8 thick leaning `lean` degrees over its base.
    fn half_foot_at(lean: f64) -> f64 {
        4.0 / lean.to_radians().sin()
    }

    /// A plate 8 thick leaning left at [`LEAN`] over a base 120 wide (x from -60 to 60) and 8
    /// thick, both 40 long along y; the plate's foot is cut flat on the base's top (z = 0) between
    /// x = -h and x = h ([`half_foot`]) and its top at z = 40. Its lower side meets the base at
    /// x = -h at LEAN, its upper side at x = h at 180 less LEAN. Apart: (plate, base).
    fn leaning() -> (Body, Body) {
        leaning_at(LEAN, [-60.0, 60.0])
    }

    /// [`leaning`]'s plate at `lean` degrees, its base from x = `base[0]` to `base[1]`: a T joint
    /// where the base runs past both sides of the foot, a corner joint where it ends at x = h.
    fn leaning_at(lean: f64, base: [f64; 2]) -> (Body, Body) {
        let slab = box_solid(Vec3::new(-4.0, -20.0, -30.0), Vec3::new(4.0, 20.0, 150.0)).unwrap();
        // turned about y until its axis, straight up, leans to the left (-x), `lean` above the base
        let about_y = |a: f64| solidcraft_kernel::affine::rotation([0.0; 3], [0.0, 1.0, 0.0], a).unwrap();
        let mut turn = (90.0 - lean).to_radians();
        if solidcraft_kernel::affine::apply_point(&about_y(turn), [0.0, 0.0, 1.0])[0] > 0.0 {
            turn = -turn;
        }
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let leant = solidcraft_kernel::transform(&slab, zero, zero, Vec3::new(0.0, 1.0, 0.0), turn).unwrap();
        let keep = box_solid(Vec3::new(-150.0, -30.0, 0.0), Vec3::new(150.0, 30.0, 40.0)).unwrap();
        let plate = solidcraft_kernel::boolean(&leant, &keep, BoolOp::Intersect).unwrap().unwrap();
        let base = box_solid(Vec3::new(base[0], -20.0, -8.0), Vec3::new(base[1], 20.0, 0.0)).unwrap();
        (plate, base)
    }

    /// The two joints of [`leaning`]: its angle (degrees), a point on the foot's edge, a point on
    /// the plate's side 20 up from it, a point on the base 40 out from x = 0 on that side.
    fn leaning_joints() -> [(f64, [f64; 3], [f64; 3], [f64; 3]); 2] {
        let (h, (s, c)) = (half_foot(), LEAN.to_radians().sin_cos());
        let up = |x: f64| [x - 20.0 * c, 0.0, 20.0 * s];
        [(LEAN, [-h, 0.0, 0.0], up(-h), [-40.0, 0.0, 0.0]), (180.0 - LEAN, [h, 0.0, 0.0], up(h), [40.0, 0.0, 0.0])]
    }

    /// The largest leg a refusal as too large names.
    fn fit_named(e: &FilletRefusal) -> f64 {
        let FilletRefusal::Kernel(KernelError::TooLarge(why)) = e else {
            panic!("not refused as too large: {e:?}");
        };
        let (_, rest) = why.split_once("that fits is ").unwrap_or_else(|| panic!("names no size: {why}"));
        let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '-' | '+')).collect();
        number.parse().unwrap_or_else(|_| panic!("no size in: {why}"))
    }

    /// T207: a plate leaning 20° over its base, two separate parts. Each side's bead lies in its
    /// corner, 20° on one side and 160° on the other: legs z, z give the triangle z² sin(θ) / 2,
    /// a throat a the legs a / cos(θ / 2) and the triangle a² tan(θ / 2); both build with the
    /// notice that the fusion faces are outside 60° to 120°, and, the base running past both sides
    /// of the plate's foot (a T), outside the T's preparation angle. Neither part changes.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_between_parts_build_with_the_angle_notice() {
        let (plate, base) = leaning();
        let before = (plate.record().clone(), base.record().clone());
        for (degrees, _, side, on_base) in leaning_joints() {
            let t = degrees.to_radians();
            for (size, area) in [
                (FilletSize::Legs([6.0, 6.0]), 18.0 * t.sin()),
                (FilletSize::Throat(2.0), 4.0 * (t / 2.0).tan()),
                (FilletSize::Legs([3.0, 6.0]), 9.0 * t.sin()),
            ] {
                let mut w = weld(&plate, vec![FilletPick::Faces([side, on_base])], size, FilletFace::Flat);
                w.others = vec![&base];
                let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{degrees}° {size:?}: {e}"));
                close(got.body.volume_at(1e-9).unwrap(), area * 40.0, &format!("{degrees}° {size:?}"));
                assert!(
                    matches!(got.notices.as_slice(), [
                        FilletNotice::AngleOutsideStandard { joint: 1, degrees: d, band, .. },
                        FilletNotice::AngleOutsidePreparation { joint: 1, degrees: e, band: t, .. },
                    ] if (d - degrees).abs() < 1e-6 && *band == FILLET_CORNER_DEGREES && (e - degrees).abs() < 1e-6 && *t == FILLET_T_DEGREES),
                    "{degrees}° {size:?}: {:?}",
                    got.notices
                );
            }
        }
        assert!(plate.record() == &before.0 && base.record() == &before.1, "a part changed");
    }

    /// T207: the leaning plate and its base as one part, each foot edge picked alone: the bead in
    /// the 20° and the 160° corner, with both angle notices (a T); a convex face builds too.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_on_one_part_build_with_the_angle_notice() {
        let (plate, base) = leaning();
        let part = solidcraft_kernel::boolean(&plate, &base, BoolOp::Union).unwrap().unwrap();
        for (degrees, foot, _, _) in leaning_joints() {
            let got = fillet_weld(&weld(&part, vec![FilletPick::Edge(foot)], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat))
                .unwrap_or_else(|e| panic!("{degrees}°: {e}"));
            close(got.body.volume_at(1e-9).unwrap(), 18.0 * degrees.to_radians().sin() * 40.0, &format!("{degrees}°"));
            assert!(
                matches!(
                    got.notices.as_slice(),
                    [FilletNotice::AngleOutsideStandard { joint: 1, .. }, FilletNotice::AngleOutsidePreparation { joint: 1, .. }]
                ),
                "{degrees}°: {:?}",
                got.notices
            );
            let convex = fillet_weld(&weld(&part, vec![FilletPick::Edge(foot)], FilletSize::Legs([6.0, 6.0]), FilletFace::Convex { height: 0.5 }))
                .unwrap_or_else(|e| panic!("{degrees}° convex: {e}"));
            assert!(convex.body.volume_at(1e-9).unwrap() > 0.0, "{degrees}° convex");
        }
    }

    /// T207: legs past the base's edge (60 - h of room on each side) at 20° and at 160° are
    /// refused naming the leg that fits, which is no more than that room; a retry at it builds.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_too_large_are_refused_with_the_leg_that_fits() {
        let (plate, base) = leaning();
        let room = 60.0 - half_foot();
        for (degrees, _, side, on_base) in leaning_joints() {
            let mut w = weld(&plate, vec![FilletPick::Faces([side, on_base])], FilletSize::Legs([55.0, 55.0]), FilletFace::Flat);
            w.others = vec![&base];
            let fit = fit_named(&fillet_weld(&w).map(|_| ()).unwrap_err());
            assert!(fit > 0.0 && fit <= room + 0.01, "{degrees}°: fits {fit}, room {room}");
            w.size = FilletSize::Legs([fit, fit]);
            let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{degrees}° at the fit {fit}: {e}"));
            close(got.body.volume_at(1e-9).unwrap(), 0.5 * fit * fit * degrees.to_radians().sin() * 40.0, &format!("{degrees}° at the fit"));
        }
    }

    /// T207 with T216's motion: the leaning plate and its base turned 37° about (1, 2, 3), moved,
    /// and read back from their records as a saved document holds them, welded on both sides (20°
    /// and 160°) by a throat, give the weld here moved, with the same angle notices.
    #[test]
    fn fillet_welds_at_20_and_160_degrees_follow_parts_turned_and_read_back() {
        use crate::weld_motion_tests::{at, moved_read_back, same_moved};
        let build = |there: bool| -> (Vec<Body>, Vec<FilletNotice>) {
            let (plate, base) = leaning();
            let (plate, base) = if there { (moved_read_back(&plate), moved_read_back(&base)) } else { (plate, base) };
            let picks = leaning_joints().iter().map(|&(_, _, side, on_base)| FilletPick::Faces([at(side, there), at(on_base, there)])).collect();
            let mut w = weld(&plate, picks, FilletSize::Throat(2.0), FilletFace::Flat);
            w.others = vec![&base];
            let got = fillet_weld(&w).unwrap_or_else(|e| panic!("there {there}: {e}"));
            (vec![got.body], got.notices)
        };
        let (here, told_here) = build(false);
        let (there, told_there) = build(true);
        same_moved(&here, &there, "fillet at 20° and 160°");
        let joints = |told: &[FilletNotice]| -> Vec<usize> {
            told.iter().filter_map(|n| if let FilletNotice::AngleOutsideStandard { joint, .. } = n { Some(*joint) } else { None }).collect()
        };
        assert_eq!(joints(&told_here), vec![1, 2], "{told_here:?}");
        assert_eq!(joints(&told_there), vec![1, 2], "{told_there:?}");
    }

    /// The fusion faces' band holds its ends: 60° and 120° are within, a hair past them outside;
    /// the right-angled tee gives no angle notice (the tests above).
    #[test]
    fn the_fusion_faces_band_holds_60_and_120_degrees() {
        let part = tee();
        let w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        for (degrees, told) in [(60.0, false), (120.0, false), (59.9, true), (120.1, true), (90.0, false)] {
            let mut notices = Vec::new();
            let joint = JointAngle { angle: f64::to_radians(degrees), joint: 1, tee: false };
            angle_notices(&w, Size::Legs([6.0, 6.0]), 0.0, &[joint, joint], &mut notices);
            assert_eq!(notices.len(), usize::from(told), "{degrees}°: {notices:?}");
        }
    }

    /// T207 (7 Dec): a T joint's preparation band holds its ends: 70° and 100° are within, 69.9°
    /// and 100.1° outside (told once per joint); a corner joint at the same angles is never told it.
    #[test]
    fn the_tee_preparation_band_holds_70_and_100_degrees() {
        let part = tee();
        let w = weld(&part, vec![FilletPick::Edge([45.0, 50.0, 10.0])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
        for (degrees, told) in [(70.0, false), (100.0, false), (69.9, true), (100.1, true), (90.0, false)] {
            for tee in [true, false] {
                let mut notices = Vec::new();
                let joint = JointAngle { angle: f64::to_radians(degrees), joint: 1, tee };
                angle_notices(&w, Size::Legs([6.0, 6.0]), 0.0, &[joint, joint], &mut notices);
                let preparation = notices.iter().filter(|n| matches!(n, FilletNotice::AngleOutsidePreparation { .. })).count();
                assert_eq!(preparation, usize::from(told && tee), "{degrees}° tee {tee}: {notices:?}");
                assert!(!notices.iter().any(|n| matches!(n, FilletNotice::AngleOutsideStandard { .. })), "{degrees}°: {notices:?}");
            }
        }
    }

    /// T207 (7 Dec): a plate leaning over its base, two separate parts, welded on its sharp side.
    /// A T (the base runs past both sides of the foot) at 65° is told it is outside the T's
    /// preparation angle (70° to 100°) but not the fusion faces' band (60° to 120°); the same 65° as
    /// a corner joint (the base ends at the plate's far side) is told neither; a T at 50° is told
    /// both. Each builds its triangle.
    #[test]
    fn a_tee_and_a_corner_at_65_and_50_degrees_are_told_their_own_bands() {
        for (lean, corner, want) in [(65.0, false, vec!["preparation"]), (65.0, true, vec![]), (50.0, false, vec!["fusion faces", "preparation"])] {
            let h = half_foot_at(lean);
            let (plate, base) = leaning_at(lean, [-60.0, if corner { h } else { 60.0 }]);
            let (s, c) = f64::to_radians(lean).sin_cos();
            let side = [-h - 20.0 * c, 0.0, 20.0 * s];
            let mut w = weld(&plate, vec![FilletPick::Faces([side, [-40.0, 0.0, 0.0]])], FilletSize::Legs([6.0, 6.0]), FilletFace::Flat);
            w.others = vec![&base];
            let what = format!("{lean}° corner {corner}");
            let got = fillet_weld(&w).unwrap_or_else(|e| panic!("{what}: {e}"));
            close(got.body.volume_at(1e-9).unwrap(), 18.0 * f64::to_radians(lean).sin() * 40.0, &what);
            let told: Vec<&str> = got
                .notices
                .iter()
                .map(|n| match n {
                    FilletNotice::AngleOutsideStandard { joint: 1, band, .. } if *band == FILLET_CORNER_DEGREES => "fusion faces",
                    FilletNotice::AngleOutsidePreparation { joint: 1, band, source, .. } if *band == FILLET_T_DEGREES && *source == T_PREPARATION => {
                        "preparation"
                    }
                    _ => "other",
                })
                .collect();
            assert_eq!(told, want, "{what}: {:?}", got.notices);
        }
    }

    /// AWS D1.1's convexity bands by face width W: 1/16 in up to and at 5/16 in (8 mm), 1/8 in
    /// past it and under 1 in (25 mm), 3/16 in from 1 in on. A face exactly 25 mm wide is in the
    /// widest band (W >= 1 in), one just under it in the middle band.
    #[test]
    fn the_aws_convexity_bands_change_just_past_8_mm_and_at_25_mm() {
        let aws = |w: f64| convexity_limit(Family::Aws, Level::C, w).0;
        for (w, want) in [(8.0, 1.6), (8.001, 3.2), (24.999, 3.2), (25.0, 4.8), (40.0, 4.8)] {
            let got = aws(w);
            assert!((got - want).abs() < 1e-12, "W {w}: {got}, want {want}");
        }
    }
}

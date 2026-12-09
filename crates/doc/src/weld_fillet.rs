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
//! - Among separate parts ([`FilletWeld::others`]): an edge or a face point is looked up on the
//!   weld's part, then on the others in order. Two faces of different parts are welded along
//!   every edge of one that lies on the other in an inside corner, straight or curved (a web on a
//!   base along its foot's line, a rod or a tube standing on a plate round its foot's circle),
//!   with the same size, face, spans, ends and notices; all the beads are one body, joined where
//!   their ends meet.

use solidcraft_kernel::api::Vec3;
pub use solidcraft_kernel::bead::End;
use solidcraft_kernel::bead::{self, Meet, Placed, Run, Size};
use solidcraft_kernel::{Body, KernelError, profiles};

use crate::weld_tolerance::{Family, Level};

/// The default height of a convex or concave fillet face when none was used before (Q282).
pub const DEFAULT_HEIGHT: f64 = 1.0;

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
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub count: u32,
    pub length: f64,
    pub pitch: f64,
    /// Where the first length starts, in millimetres from the joint's start (a weld's From/To:
    /// [`crate::weld::WeldSettings::extent`]); 0 for the joint's start.
    pub offset: f64,
    /// Where the lengths stop, in millimetres from the joint's start (the end of a weld's
    /// From/To), cut there without a notice; None: the joint's end.
    pub reach: Option<f64>,
    /// Lengths set on their own or left out (6d).
    pub sections: Vec<RowSection>,
}

/// One length of a [`Row`] set on its own (6d, [`crate::weld::WeldSection`]): its number in the
/// row (1 the first), its start (mm from the joint's start) and length where set, its end shapes
/// where set, and whether it is left out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RowSection {
    pub number: u32,
    pub start: Option<f64>,
    pub length: Option<f64>,
    pub ends: [Option<End>; 2],
    pub skip: bool,
}

/// One length of a [`Row`] as laid ([`row_spans`]): its number in the row, its span as fractions
/// of the joint from its start, its own end shapes where set, and whether it is left out (built
/// by no one, laid for the Weld panel to show).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Laid {
    pub number: u32,
    pub span: [f64; 2],
    pub ends: [Option<End>; 2],
    pub skip: bool,
}

/// A length of a row in space, for the Weld panel to show and pick (6d): its number in the row,
/// its ends along the joint, whether it is left out, and whether it is the other side's row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedSection {
    pub number: u32,
    pub ends: [[f64; 3]; 2],
    pub skip: bool,
    pub other_side: bool,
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
    /// The intermittent lengths ([`Row`]) reach past the end of joint `joint`, `length` long
    /// (T345): `built` of the `saved` lengths are built, the last one cut at the joint's end where
    /// it runs past.
    RowPastJoint { joint: usize, length: f64, built: usize, saved: usize },
    /// Lengths `numbers` of a row, set on their own (6d), overlap: built as one.
    SectionsJoined { numbers: [u32; 2] },
    /// Length `number` of a row is set on its own (6d), but the row has fewer lengths: the edit
    /// is kept, not built.
    SectionNotInRow { number: u32 },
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
    /// Intermittent lengths ([`Row`]) are built on two parts' faces that meet along one joint for
    /// now (T345); these meet along `joints` (an opening in one part under the other, or several
    /// edges).
    #[error(
        "intermittent lengths are built where two faces meet along one stretch for now; these faces meet along {joints} stretches: weld each stretch on its own"
    )]
    RowOnSeveralJoints { joints: usize },
    /// Every length of the weld's intermittent row is left out (6d).
    #[error("every length of the intermittent weld is skipped: untick one in Instances to skip")]
    AllSectionsSkipped,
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
    /// The length of the weld's path (mm), its runs' together; none where a joint has no length
    /// of its own (faces met along several stretches).
    pub length: Option<f64>,
    /// The joint a row is laid along, from the end it starts at (6a: the From/To drag arrows
    /// stand on it); none where the weld has no row.
    pub run: Option<[[f64; 3]; 2]>,
    /// The bodies of a row's lengths set to other end shapes than `body`'s (6d), one per set.
    pub more: Vec<Body>,
    /// A row's lengths in space (6d); none where the weld has no row.
    pub sections: Vec<PlacedSection>,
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
    if sagitta > 0.0 {
        for (run, &joint) in runs.iter().zip(&joints) {
            let angle = bead::angle(weld.part, run.edge, run.faces)?;
            convexity(weld, size, sagitta, angle, joint, &mut notices);
        }
        notices.dedup();
    }
    // each span's end shapes, the start's at the end the row is laid from (6c), a length's own
    // where set (6d)
    let (groups, start, from, sections) = match &weld.row {
        None => (vec![(weld.ends, weld.spans.clone())], None, None, Vec::new()),
        Some(row) => {
            let ([run], [joint]) = (runs.as_slice(), joints.as_slice()) else {
                return Err(FilletRefusal::RowOnSeveralEdges { edges: runs.len() });
            };
            let laid = row_spans(row, edge_length(weld.part, run.edge)?, *joint, &mut notices)?;
            let ends =
                edge_ends(weld.part, run.edge).ok_or(FilletRefusal::Invalid("the joint's edge has no ends to start intermittent lengths from"))?;
            let (laid, start, from, turned) = from_start(weld.start, &[weld.part], laid, ends)?;
            let shapes = if turned { [weld.ends[1], weld.ends[0]] } else { weld.ends };
            (by_shapes(&laid, shapes), start, Some(from), placed_sections(&laid, ends))
        }
    };
    let length = runs.iter().map(|run| edge_length(weld.part, run.edge).ok()).sum();
    let mut bodies = groups.iter().map(|(shapes, spans)| bead::weld(weld.part, &runs, sagitta, spans, *shapes));
    let body = bodies.next().ok_or(FilletRefusal::AllSectionsSkipped)??;
    let more = bodies.collect::<std::result::Result<Vec<Body>, KernelError>>()?;
    Ok(Fillet { body, notices, start, length, run: from.map(ends_of), more, sections })
}

/// The lengths of `laid` that are built, each with its end shapes (`shapes` where it sets none),
/// grouped by them in the order their first length is laid: one bead each (6d).
pub(crate) fn by_shapes(laid: &[Laid], shapes: [End; 2]) -> Vec<([End; 2], Vec<[f64; 2]>)> {
    let mut groups: Vec<([End; 2], Vec<[f64; 2]>)> = Vec::new();
    for l in laid.iter().filter(|l| !l.skip) {
        let own = [l.ends[0].unwrap_or(shapes[0]), l.ends[1].unwrap_or(shapes[1])];
        match groups.iter_mut().find(|(s, _)| *s == own) {
            Some((_, spans)) => spans.push(l.span),
            None => groups.push((own, vec![l.span])),
        }
    }
    groups
}

/// The lengths of `laid`, spans of the joint `ends` (its first end first), in space (shortcut: on
/// the chord between the joint's ends, which a curved edge's lengths are shown on too; upgrade
/// when the Weld panel picks lengths of curved joints).
pub(crate) fn placed_sections(laid: &[Laid], [a, b]: [Vec3; 2]) -> Vec<PlacedSection> {
    let at = |t: f64| {
        let p = a + (b - a) * t;
        [p.x, p.y, p.z]
    };
    laid.iter().map(|l| PlacedSection { number: l.number, ends: l.span.map(at), skip: l.skip, other_side: false }).collect()
}

/// `spans`, fractions of a joint with ends `ends` from its first, laid from the end the weld's
/// saved start `start` touches ([`FilletWeld::start`]): turned round when that is the joint's last
/// end (each length's own end shapes swapped with it). A start that touches neither end alone is chosen afresh at the first end, with a face of
/// `parts` touching it and not the other end, for the weld to save. With the joint's ends from
/// the one the spans are laid from, and whether that is the joint's last end (the spans turned).
pub(crate) fn from_start(
    start: Option<(&Body, usize)>,
    parts: &[&Body],
    spans: Vec<Laid>,
    ends: [Vec3; 2],
) -> Result<(Vec<Laid>, Option<RowStart>, [Vec3; 2], bool)> {
    let reach = profiles::zone_tolerance()?;
    if let Some((part, face)) = start {
        let touches = |p: Vec3| -> Result<bool> { Ok(part.point_lies_on_face(face, p, reach)?.is_some()) };
        match (touches(ends[0])?, touches(ends[1])?) {
            (true, false) => return Ok((spans, None, ends, false)),
            (false, true) => {
                let turned = spans.iter().rev().map(|l| Laid { span: [1.0 - l.span[1], 1.0 - l.span[0]], ends: [l.ends[1], l.ends[0]], ..*l });
                return Ok((turned.collect(), None, [ends[1], ends[0]], true));
            }
            _ => {}
        }
    }
    let [at, far] = ends;
    for (place, part) in parts.iter().enumerate() {
        for (face, _) in part.faces_within(at, reach)? {
            if part.point_lies_on_face(face, far, reach)?.is_none() {
                return Ok((spans, Some(RowStart { part: place, face, at: [at.x, at.y, at.z] }), ends, false));
            }
        }
    }
    Ok((spans, None, ends, false))
}

/// `ends` as coordinates.
fn ends_of(ends: [Vec3; 2]) -> [[f64; 3]; 2] {
    ends.map(|p| [p.x, p.y, p.z])
}

/// The lengths of `row` along a joint `length` long, as fractions of it from its start (T345), in
/// order, the ones left out too (6d): lengths starting at or past its end are left out, one
/// running past it is cut there, with [`FilletNotice::RowPastJoint`]. A length set on its own
/// takes its own start and length; built lengths that then overlap are built as one, with
/// [`FilletNotice::SectionsJoined`].
pub(crate) fn row_spans(row: &Row, length: f64, joint: usize, notices: &mut Vec<FilletNotice>) -> Result<Vec<Laid>> {
    if row.count == 0 || !positive(row.length) || !positive(row.pitch) || !positive(length) {
        return Err(FilletRefusal::Invalid("intermittent lengths need a count, a length and a pitch, finite and positive"));
    }
    if row.count > 1 && row.pitch <= row.length {
        return Err(FilletRefusal::Invalid("intermittent lengths whose pitch is no longer than they are leave no gap: weld the joint whole"));
    }
    if !(row.offset.is_finite() && row.offset >= 0.0) || row.reach.is_some_and(|r| !(r.is_finite() && r > row.offset)) {
        return Err(FilletRefusal::Invalid("a weld's From/To needs a start of 0 or more and a positive length"));
    }
    for section in row.sections.iter().filter(|e| e.number > row.count) {
        notices.push(FilletNotice::SectionNotInRow { number: section.number });
    }
    // each length where it is set to start and how long, in millimetres, in the order laid
    let mut lengths: Vec<(f64, f64, RowSection)> = (1..=row.count)
        .map(|number| {
            let own = row.sections.iter().find(|e| e.number == number).copied().unwrap_or(RowSection { number, ..RowSection::default() });
            let from = own.start.unwrap_or(row.offset + f64::from(number - 1) * row.pitch);
            (from, from + own.length.unwrap_or(row.length), own)
        })
        .collect();
    lengths.sort_by(|x, y| x.0.total_cmp(&y.0));
    // a length ending within a hair of the joint's end ends there
    let slack = length * 1e-9;
    let stop = row.reach.map_or(length, |r| r.min(length));
    let mut laid: Vec<Laid> = Vec::new();
    let mut cut = false;
    for (from, to, own) in lengths {
        if from >= stop - slack {
            cut |= stop >= length - slack && !own.skip;
            continue;
        }
        let to = to.min(row.reach.unwrap_or(f64::INFINITY));
        cut |= to > length + slack && !own.skip;
        let span = [from / length, to.min(length) / length];
        // built lengths set on their own that overlap the one before are built with it
        if !own.skip
            && let Some(last) = laid.iter_mut().rev().find(|l| !l.skip)
            && span[0] < last.span[1]
        {
            notices.push(FilletNotice::SectionsJoined { numbers: [last.number, own.number] });
            if span[1] > last.span[1] {
                (last.span[1], last.ends[1]) = (span[1], own.ends[1]);
            }
            continue;
        }
        laid.push(Laid { number: own.number, span, ends: own.ends, skip: own.skip });
    }
    let built = laid.iter().filter(|l| !l.skip).count();
    if built == 0 {
        if laid.is_empty() || row.sections.iter().all(|e| !e.skip) {
            return Err(FilletRefusal::Invalid("the weld starts past the end of its joint: give it a start inside the joint's length"));
        }
        return Err(FilletRefusal::AllSectionsSkipped);
    }
    if cut {
        notices.push(FilletNotice::RowPastJoint { joint, length, built, saved: row.count as usize });
    }
    Ok(laid)
}

/// The exact length of record edge `edge` of `part`, along its own curve.
fn edge_length(part: &Body, edge: usize) -> Result<f64> {
    let record = part.record();
    let e = record.edges.get(edge).ok_or(FilletRefusal::Invalid("the joint's edge is not in the part"))?;
    solidcraft_kernel::curves::arc_length(e.parameters(), Some(e.interval))
        .ok()
        .filter(|l| positive(*l))
        .ok_or(FilletRefusal::Invalid("the joint's edge has no length to lay intermittent lengths along"))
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
    // the last meet's first joint as the kernel reads it (its count of joints, its length and
    // its ends), which a row's spans are laid along
    let mut meet_joint = None;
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
                meet_joint = Some((read.joints, read.length, read.ends.map(Vec3::from)));
                placed.push((Placed::Meet(meet), joint, Some(read.angle)));
            }
        }
    }
    if sagitta > 0.0 {
        for (joint_placed, joint, read) in &placed {
            let angle = match (joint_placed, read) {
                (_, Some(angle)) => *angle,
                (Placed::Run { part, run }, None) => bead::angle(parts[*part], run.edge, run.faces)?,
                _ => continue,
            };
            convexity(weld, size, sagitta, angle, *joint, &mut notices);
        }
        notices.dedup();
    }
    // each span's end shapes, the start's at the end the row is laid from (6c)
    let (groups, start, from, sections) = match &weld.row {
        None => (vec![(weld.ends, weld.spans.clone())], None, None, Vec::new()),
        Some(row) => {
            let [(only, joint, _)] = placed.as_slice() else {
                return Err(FilletRefusal::RowOnSeveralEdges { edges: placed.len() });
            };
            let no_ends = FilletRefusal::Invalid("the joint has no ends to start intermittent lengths from");
            let (length, ends) = match only {
                Placed::Run { part, run } => (edge_length(parts[*part], run.edge)?, edge_ends(parts[*part], run.edge).ok_or(no_ends)?),
                // the joint the kernel found, its length where a part ends first only the stretch
                // the faces meet along; faces meeting along several stretches or edges are refused,
                // not laid out by one stretch's length
                Placed::Meet(_) => match meet_joint {
                    Some((1, length, ends)) => (length, ends),
                    Some((joints, ..)) => return Err(FilletRefusal::RowOnSeveralJoints { joints }),
                    None => return Err(no_ends),
                },
                _ => return Err(FilletRefusal::Invalid("intermittent lengths on a joint of this kind")),
            };
            let laid = row_spans(row, length, *joint, &mut notices)?;
            let (laid, start, from, turned) = from_start(weld.start, &parts, laid, ends)?;
            let shapes = if turned { [weld.ends[1], weld.ends[0]] } else { weld.ends };
            (by_shapes(&laid, shapes), start, Some(from), placed_sections(&laid, ends))
        }
    };
    let length = placed
        .iter()
        .map(|(p, _, _)| match p {
            Placed::Run { part, run } => edge_length(parts[*part], run.edge).ok(),
            Placed::Meet(_) => match meet_joint {
                Some((1, length, _)) => Some(length),
                _ => None,
            },
            _ => None,
        })
        .sum();
    let joints: Vec<Placed> = placed.into_iter().map(|(j, _, _)| j).collect();
    let mut bodies = groups.iter().map(|(shapes, spans)| bead::weld_among(&parts, &joints, sagitta, spans, *shapes));
    let body = bodies.next().ok_or(FilletRefusal::AllSectionsSkipped)??;
    let more = bodies.collect::<std::result::Result<Vec<Body>, KernelError>>()?;
    Ok(Fillet { body, notices, start, length, run: from.map(ends_of), more, sections })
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

//! What a dimension on a flat pattern view names on its body's flat (#19754): a straight outline
//! edge, a bend line, a corner where two straight edges meet, or a round cut-out. A flat's panels
//! and bends carry no feature history, so a reference is the flat's own geometry, saved where it
//! lay and which way it faced: it is found again as the nearest one of its kind that faces the
//! same way, within [`REACH_THICKNESSES`] of where it was. An edge or a corner that is the only one
//! facing its way is found however far it moved, so a dimension follows a flange's free edge when
//! the flange gets taller. A dimension is lost when the flat has no such place, and ambiguous when
//! two are as near, or when the nearest of several facing the same way is beyond the reach: it
//! never quietly measures another place. Coordinates are the flat's own,
//! as `sheet.flat_pattern` reports them, before the view's quarter turn.

use cad_geom::loop_lines::{LoopCorner, StraightRun, circle_marks, facing, foot, loop_circle, parallel, same_way, straight_runs};
use cad_geom::vec_geom::reading_way;
use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use super::require;
use crate::format::MAX_REAL;
use crate::model_ref::Status;
use crate::{Result, SurfaceSheet};

/// A place on a sheet metal body's flat pattern, in the flat's own millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FlatRef {
    /// A straight edge of the flat's outline or of a cut-out that isn't round: a point on it, and
    /// its unit normal pointing away from the material.
    Edge { at: [f64; 2], away: [f64; 2] },
    /// A bend line: a point on it, and its unit direction (either way along it).
    Bend { at: [f64; 2], along: [f64; 2] },
    /// Where two straight edges meet at an angle: the point, and each edge's normal away from the
    /// material, in the outline's order.
    Corner { at: [f64; 2], away: [[f64; 2]; 2] },
    /// A round cut-out: its centre.
    Hole { at: [f64; 2] },
}

/// What a [`FlatRef`] is on the flat as it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatPlace {
    /// A corner or a hole's centre.
    Point(Vec2),
    /// An edge or a bend line, from end to end.
    Line([Vec2; 2]),
}

/// The kinds of place [`FlatFeatures::nearest`] looks among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatKind {
    Edge,
    Bend,
    Corner,
    Hole,
}

impl FlatKind {
    /// All of them.
    pub const ALL: [FlatKind; 4] = [FlatKind::Edge, FlatKind::Bend, FlatKind::Corner, FlatKind::Hole];

    /// Its name in a command's parameters and in messages.
    pub fn name(self) -> &'static str {
        match self {
            FlatKind::Edge => "edge",
            FlatKind::Bend => "bend",
            FlatKind::Corner => "corner",
            FlatKind::Hole => "hole",
        }
    }
}

impl FlatRef {
    /// Its kind.
    pub fn kind(&self) -> FlatKind {
        match self {
            FlatRef::Edge { .. } => FlatKind::Edge,
            FlatRef::Bend { .. } => FlatKind::Bend,
            FlatRef::Corner { .. } => FlatKind::Corner,
            FlatRef::Hole { .. } => FlatKind::Hole,
        }
    }

    /// Where it was saved.
    pub fn at(&self) -> [f64; 2] {
        match self {
            FlatRef::Edge { at, .. } | FlatRef::Bend { at, .. } | FlatRef::Corner { at, .. } | FlatRef::Hole { at } => *at,
        }
    }

    /// A saved reference's rules: finite coordinates of at most [`MAX_REAL`], and directions of
    /// at most 1 a component.
    pub fn check(&self) -> Result<()> {
        let real = |v: [f64; 2]| v.iter().all(|c| c.is_finite() && c.abs() <= MAX_REAL);
        let unit = |v: [f64; 2]| v.iter().all(|c| c.is_finite() && c.abs() <= 1.0);
        let ok = real(self.at())
            && match self {
                FlatRef::Edge { away, .. } => unit(*away),
                FlatRef::Bend { along, .. } => unit(*along),
                FlatRef::Corner { away, .. } => away.iter().all(|v| unit(*v)),
                FlatRef::Hole { .. } => true,
            };
        require(ok, || format!("its flat pattern {} is finite, its directions at most 1 a component", self.kind().name()))
    }
}

fn v(p: [f64; 2]) -> Vec2 {
    Vec2::new(p[0], p[1])
}

fn a(p: Vec2) -> [f64; 2] {
    [p.x, p.y]
}

/// A flat's places a dimension can name: its straight edges (outline and cut-outs), its corners,
/// its round cut-outs and its bend lines, in the flat's own coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlatFeatures {
    pub edges: Vec<StraightRun>,
    pub corners: Vec<LoopCorner>,
    /// Each round cut-out's centre and radius.
    pub holes: Vec<(Vec2, f64)>,
    /// Each bend line, from its start to its end, with its number in the bend table.
    pub bends: Vec<(usize, [Vec2; 2])>,
    /// The sheet's thickness: how far a bend or a cut-out may have moved and still be the one a
    /// reference names ([`REACH_THICKNESSES`]).
    pub thickness: f64,
}

/// How far, in sheet thicknesses, a bend line or a round cut-out may lie from where a reference
/// saved it and still be found as the one it names. A change of K-factor, bend radius or thickness
/// moves them by less than a thickness; a removed one is then lost, never taken for another.
/// An edge or a corner has no such reach while it is the only one facing its way (a taller flange
/// moves its free edge as far as it grows); with others facing that way, one beyond the reach is
/// ambiguous ([`followed`]).
pub const REACH_THICKNESSES: f64 = 5.0;

/// What two places' distances from a saved place may differ by and still tie: then neither is the
/// one it names.
const TIE: f64 = 1e-6;

/// The one of `found` nearest, within `reach`: lost when none is, ambiguous when two tie.
fn one<T: Copy>(mut found: Vec<(f64, T)>, reach: f64, lost: impl FnOnce() -> Status) -> std::result::Result<T, Status> {
    found.retain(|(d, _)| *d <= reach);
    found.sort_by(|p, q| p.0.total_cmp(&q.0));
    match found.as_slice() {
        [] => Err(lost()),
        [first, second, ..] if second.0 - first.0 <= TIE => Err(Status::Ambiguous(Vec::new())),
        [first, ..] => Ok(first.1),
    }
}

/// The edge or corner of `found` (all facing the saved way) that a reference names: the only one,
/// however far it moved; else the nearest within `reach`, ambiguous when none is, as a stepped
/// outline's other edge might be the one nearer to where a moved edge was.
fn followed<T: Copy>(found: Vec<(f64, T)>, reach: f64, lost: impl FnOnce() -> Status) -> std::result::Result<T, Status> {
    match found.as_slice() {
        [only] => Ok(only.1),
        [] => Err(lost()),
        _ => one(found, reach, || Status::Ambiguous(Vec::new())),
    }
}

impl FlatFeatures {
    /// The places of `sheet`'s flat as its flat pattern shows it (`SurfaceSheet::shown`, the
    /// coordinates `sheet.flat_pattern` and the flat pattern view use).
    pub fn of(sheet: &SurfaceSheet) -> FlatFeatures {
        let shown = sheet.shown();
        let mut out = FlatFeatures::default();
        let mut add = |(edges, corners): (Vec<StraightRun>, Vec<LoopCorner>)| {
            out.edges.extend(edges);
            out.corners.extend(corners);
        };
        for region in &shown.regions {
            add(straight_runs(&region.outer, true));
            for hole in &region.holes {
                match loop_circle(hole) {
                    Some(circle) => out.holes.push(circle),
                    None => add(straight_runs(hole, false)),
                }
            }
        }
        out.bends = shown.bend_infos().iter().map(|b| (b.index, [b.start, b.end])).collect();
        out.thickness = shown.thickness;
        out
    }

    /// Where `r` is on this flat: the nearest place of its kind that faces its way (an edge's
    /// normal, a bend's line either way, both of a corner's normals) within [`REACH_THICKNESSES`] of
    /// where it was, or an edge or a corner that is the only one facing its way ([`followed`]). Lost
    /// when the flat has none, ambiguous when two are as near or several are and none is in reach.
    pub fn find(&self, r: &FlatRef) -> std::result::Result<FlatPlace, Status> {
        let at = v(r.at());
        let lost = |what: &'static str| move || Status::lost(format!("the flat pattern has no {what} now"));
        let to_line = |line: [Vec2; 2]| Seg2::Line { a: line[0], b: line[1] }.distance_to(at);
        match r {
            FlatRef::Edge { away, .. } => {
                let found = self.edges.iter().filter(|e| same_way(e.away, v(*away))).map(|e| (to_line([e.a, e.b]), FlatPlace::Line([e.a, e.b])));
                followed(found.collect(), self.reach(), lost("straight edge facing that way"))
            }
            FlatRef::Bend { along, .. } => {
                let way = [Vec2::ZERO, v(*along)];
                let found = self.bends.iter().filter(|(_, b)| parallel(*b, way)).map(|(_, b)| (to_line(*b), FlatPlace::Line(*b)));
                one(found.collect(), self.reach(), lost("bend line there"))
            }
            FlatRef::Corner { away, .. } => {
                let found = self.corners.iter().filter(|c| same_way(c.away[0], v(away[0])) && same_way(c.away[1], v(away[1])));
                followed(
                    found.map(|c| (c.at.dist(at), FlatPlace::Point(c.at))).collect(),
                    self.reach(),
                    lost("corner between edges facing those ways"),
                )
            }
            FlatRef::Hole { .. } => self.hole(r).map(|(centre, _)| FlatPlace::Point(centre)),
        }
    }

    /// The round cut-out `r` names, as its centre and radius: the nearest one to where it was, within
    /// [`REACH_THICKNESSES`]. Unmeasurable for a reference that isn't a hole.
    pub fn hole(&self, r: &FlatRef) -> std::result::Result<(Vec2, f64), Status> {
        let FlatRef::Hole { at } = r else { return Err(Status::Unmeasurable(format!("a flat pattern {} isn't round", r.kind().name()))) };
        let at = v(*at);
        let found = self.holes.iter().map(|(c, radius)| (c.dist(at), (*c, *radius))).collect();
        one(found, self.reach(), || Status::lost("the flat pattern has no round cut-out there now"))
    }

    /// How far a bend line or a cut-out may have moved: [`REACH_THICKNESSES`] of the sheet.
    fn reach(&self) -> f64 {
        REACH_THICKNESSES * self.thickness
    }

    /// Each place of one of `kinds`, named as a [`FlatRef`] that finds it again (an edge or a bend
    /// by its middle, a corner or a hole by its point), with its shape on the flat.
    pub fn places(&self, kinds: &[FlatKind]) -> Vec<(FlatRef, FlatShape)> {
        let mut out: Vec<(FlatRef, FlatShape)> = Vec::new();
        if kinds.contains(&FlatKind::Edge) {
            out.extend(self.edges.iter().map(|e| (FlatRef::Edge { at: a(e.a.lerp(e.b, 0.5)), away: a(e.away) }, FlatShape::Line([e.a, e.b]))));
        }
        if kinds.contains(&FlatKind::Bend) {
            out.extend(self.bends.iter().filter_map(|(_, line)| Some((bend_ref(*line)?, FlatShape::Line(*line)))));
        }
        if kinds.contains(&FlatKind::Corner) {
            out.extend(self.corners.iter().map(|c| (FlatRef::Corner { at: a(c.at), away: [a(c.away[0]), a(c.away[1])] }, FlatShape::Point(c.at))));
        }
        if kinds.contains(&FlatKind::Hole) {
            out.extend(self.holes.iter().map(|(c, r)| (FlatRef::Hole { at: a(*c) }, FlatShape::Circle(*c, *r))));
        }
        out
    }

    /// Bend `number` of the bend table, named as a [`FlatRef`].
    pub fn bend(&self, number: usize) -> Option<FlatRef> {
        self.bends.iter().find(|(n, _)| *n == number).and_then(|(_, line)| bend_ref(*line))
    }

    /// The round cut-out whose centre is nearest `p`, named as a [`FlatRef`].
    pub fn hole_at(&self, p: Vec2) -> Option<FlatRef> {
        let nearest = self.holes.iter().min_by(|x, y| x.0.dist(p).total_cmp(&y.0.dist(p)));
        nearest.map(|(c, _)| FlatRef::Hole { at: a(*c) })
    }

    /// The place of one of `kinds` nearest `p`, within `reach` ([`FlatShape::gap_to`]), the first
    /// of two as near.
    pub fn nearest(&self, p: Vec2, reach: f64, kinds: &[FlatKind]) -> Option<FlatRef> {
        let found = self.places(kinds).into_iter().map(|(r, shape)| (shape.gap_to(p), r));
        found.filter(|(d, _)| *d <= reach).min_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, r)| r)
    }
}

/// A place's shape on the flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatShape {
    Line([Vec2; 2]),
    /// A round cut-out's centre and radius.
    Circle(Vec2, f64),
    Point(Vec2),
}

impl FlatShape {
    /// How far `p` is from it: from the line between its ends, from its circle, from its point.
    pub fn gap_to(&self, p: Vec2) -> f64 {
        match self {
            FlatShape::Line([a, b]) => Seg2::Line { a: *a, b: *b }.distance_to(p),
            FlatShape::Circle(c, r) => (c.dist(p) - r).abs(),
            FlatShape::Point(q) => q.dist(p),
        }
    }
}

/// A bend line named by its middle and its way; `None` for one with no length.
fn bend_ref([s, e]: [Vec2; 2]) -> Option<FlatRef> {
    Some(FlatRef::Bend { at: a(s.lerp(e, 0.5)), along: a(reading_way(s, e)?) })
}

/// The two points a distance between `a` and `b` is measured between: a point to a point, a
/// point to its foot on a line, or between two parallel lines where they face each other.
pub fn span(a: FlatPlace, b: FlatPlace) -> std::result::Result<[Vec2; 2], Status> {
    let no_length = || Status::Unmeasurable("a flat pattern edge or bend line has no length".into());
    match (a, b) {
        (FlatPlace::Point(p), FlatPlace::Point(q)) => Ok([p, q]),
        (FlatPlace::Point(p), FlatPlace::Line(line)) => Ok([p, foot(p, line).ok_or_else(no_length)?]),
        (FlatPlace::Line(line), FlatPlace::Point(p)) => Ok([foot(p, line).ok_or_else(no_length)?, p]),
        (FlatPlace::Line(l), FlatPlace::Line(m)) => {
            facing(l, m).ok_or_else(|| Status::Unmeasurable("its two lines aren't parallel: dimension a corner or a hole to a line instead".into()))
        }
    }
}

/// A round cut-out's centre and the start, middle and end of its circle, as a radial dimension
/// lays it out.
pub fn circle_points(centre: Vec2, radius: f64) -> [Vec2; 4] {
    let [start, mid, end] = circle_marks(centre, radius);
    [centre, start, mid, end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::loop_lines::StraightRun;

    /// A 2 mm flat with a bottom edge facing −y at y = 0 and a top one facing +y at y = 60, one bend
    /// line along x at y = 20, and two Ø10 cut-outs at (30, 35) and (70, 35).
    fn flat() -> FlatFeatures {
        let run = |a: [f64; 2], b: [f64; 2], away: [f64; 2]| StraightRun { a: v(a), b: v(b), away: v(away) };
        FlatFeatures {
            edges: vec![run([0.0, 0.0], [100.0, 0.0], [0.0, -1.0]), run([100.0, 60.0], [0.0, 60.0], [0.0, 1.0])],
            corners: Vec::new(),
            holes: vec![(Vec2::new(30.0, 35.0), 5.0), (Vec2::new(70.0, 35.0), 5.0)],
            bends: vec![(1, [Vec2::new(0.0, 20.0), Vec2::new(100.0, 20.0)])],
            thickness: 2.0,
        }
    }

    /// An edge is the nearest facing its way, however far it moved: one saved at y = 40 facing −y is
    /// the bottom edge, not the nearer top one.
    #[test]
    fn an_edge_is_found_by_the_way_it_faces() {
        let found = flat().find(&FlatRef::Edge { at: [50.0, 40.0], away: [0.0, -1.0] });
        assert_eq!(found, Ok(FlatPlace::Line([Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0)])));
        assert!(matches!(flat().find(&FlatRef::Edge { at: [50.0, 40.0], away: [1.0, 0.0] }), Err(Status::Lost(..))));
    }

    /// A bend line or a cut-out is found within five thicknesses (10 mm here) of where it was saved:
    /// one 9 mm off is found, one 11 mm off is lost rather than taken for another.
    #[test]
    fn a_bend_or_a_hole_is_lost_beyond_its_reach() {
        let f = flat();
        assert!(f.find(&FlatRef::Bend { at: [50.0, 29.0], along: [1.0, 0.0] }).is_ok());
        assert!(matches!(f.find(&FlatRef::Bend { at: [50.0, 31.0], along: [-1.0, 0.0] }), Err(Status::Lost(..))));
        assert_eq!(f.hole(&FlatRef::Hole { at: [39.0, 35.0] }), Ok((Vec2::new(30.0, 35.0), 5.0)));
        assert!(matches!(f.hole(&FlatRef::Hole { at: [50.0, 46.0] }), Err(Status::Lost(..))));
    }

    /// A stepped outline, the review's case: two edges face +y, at y = 40 (x 50 to 100) and y = 60
    /// (x 0 to 50). One saved on the y = 60 edge at (25, 60) still finds it 9 mm on (a flange grown
    /// that much). Once that edge has moved to y = 85 it is 25 mm away and the y = 40 edge 32 mm
    /// (√(25² + 20²)), neither within the 10 mm reach, so the reference is ambiguous, never read on
    /// the y = 40 edge.
    #[test]
    fn a_stepped_outlines_edge_moved_far_is_ambiguous() {
        let run = |a: [f64; 2], b: [f64; 2]| StraightRun { a: v(a), b: v(b), away: Vec2::new(0.0, 1.0) };
        let stepped = |top: f64| FlatFeatures {
            edges: vec![run([100.0, 40.0], [50.0, 40.0]), run([50.0, top], [0.0, top])],
            thickness: 2.0,
            ..FlatFeatures::default()
        };
        let saved = FlatRef::Edge { at: [25.0, 60.0], away: [0.0, 1.0] };
        assert_eq!(stepped(69.0).find(&saved), Ok(FlatPlace::Line([Vec2::new(50.0, 69.0), Vec2::new(0.0, 69.0)])));
        assert_eq!(stepped(85.0).find(&saved), Err(Status::Ambiguous(Vec::new())));
        // Alone, the same edge is followed however far it moved.
        let alone = FlatFeatures { edges: vec![run([50.0, 85.0], [0.0, 85.0])], thickness: 2.0, ..FlatFeatures::default() };
        assert_eq!(alone.find(&saved), Ok(FlatPlace::Line([Vec2::new(50.0, 85.0), Vec2::new(0.0, 85.0)])));
    }

    /// A place as near two of its kind names neither: ambiguous.
    #[test]
    fn a_place_between_two_is_ambiguous() {
        let mut f = flat();
        f.thickness = 20.0;
        assert_eq!(f.hole(&FlatRef::Hole { at: [50.0, 35.0] }), Err(Status::Ambiguous(Vec::new())));
    }
}

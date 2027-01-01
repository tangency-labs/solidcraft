//! A groove turned into a shaft, read off the shaft's profile in the half plane of its axis, and
//! whether a square-ended insert and its shank go into it.
//!
//! A profile point is `(x, y)`: `x` along the axis, `y` its distance from it. A groove is a floor
//! level with the axis between two shoulders square to it that rise away from the axis.

use cad_values::{Seg2, Vec2};

use crate::Aabb2;
use crate::channel_walls::at_level;
use crate::profile::Seg2Geom;
use crate::vec_geom::Vec2Geom;

/// Levels and radii within this (mm) are the same, and a clearance within it is none.
pub const SAME: f64 = 1e-6;

/// How far apart (mm) the ends of any two pieces of a profile may be and still be one corner: each
/// face finds the corner from its own edge. Faces that meet less closely give more
/// ([`Piece::slack`]).
const JOINED: f64 = 1e-5;

/// How many times as long along the axis as across it a chamfer or round on a shoulder's outer
/// edge may be. A longer one is the shaft's own taper, not a broken edge.
const BROKEN_EDGE: f64 = 2.0;

/// A piece of a shaft's profile: the section of one of its faces.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The line or arc.
    pub seg: Seg2,
    /// How far (mm) the face may stand from the edges it shares with its neighbours, as an
    /// imported shaft's may: its ends and the next pieces' are one corner up to that far apart.
    pub slack: f64,
}

/// One side of a [`Groove`].
#[derive(Clone, Debug, PartialEq)]
pub struct Shoulder {
    /// The pieces of the profile it lies on, from the root outwards.
    pub pieces: Vec<usize>,
    /// Where it stands along the axis.
    pub level: f64,
    /// The radius it reaches out to: its cylinder's where a chamfer or a round breaks the edge.
    pub outer_radius: f64,
    /// How far the corner at the root keeps a square end from it, along the axis: as far as the
    /// profile between the two stands above the floor, so 0 for a sharp corner and for one
    /// relieved below the floor all the way.
    pub corner: f64,
}

/// A groove between two shoulders.
#[derive(Clone, Debug, PartialEq)]
pub struct Groove {
    /// The piece of the profile its floor lies on.
    pub floor: usize,
    /// The radius of its floor: of the largest face, where it is in several.
    pub root_radius: f64,
    /// Its shoulders, the lower along the axis first.
    pub shoulders: [Shoulder; 2],
    /// How far (mm) the floor's faces may stand from their edges: what stands no more than that
    /// above the floor is the floor.
    pub slack: f64,
}

/// Why a profile has no groove at the piece picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoGroove {
    /// No floor level with the axis is reached from the piece.
    NoFloor,
    /// The floor does not run up to a shoulder square to the axis at the end given: `false` the
    /// lower along the axis, `true` the higher.
    Open {
        /// Which end.
        higher: bool,
    },
}

/// How an insert's width compares with the groove's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthFit {
    /// The insert is wider: it cuts a shoulder wherever it stands.
    Wider,
    /// As wide as the groove.
    Same,
    /// Narrower: it leaves material beside it unless it moves along the axis.
    Narrower,
}

/// The room between an insert and one shoulder; less than 0 where the insert cuts into it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideRoom {
    /// From the insert's side to the shoulder.
    pub shoulder: f64,
    /// From the insert's corner to the round or chamfer at the root.
    pub corner: f64,
}

/// A square-ended insert at the groove's floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsertFit {
    /// Where its two sides stand along the axis.
    pub span: [f64; 2],
    /// Its width against the groove's.
    pub width: WidthFit,
    /// The room on each side, as [`Groove::shoulders`].
    pub room: [SideRoom; 2],
    /// How far it can move along the axis at the floor and cut neither shoulder nor corner: 0
    /// when it can't, or fits nowhere.
    pub travel: f64,
}

impl SideRoom {
    /// Whether the insert cuts into the shoulder or the corner at its root.
    #[must_use]
    pub fn cuts(&self) -> bool {
        self.shoulder < 0.0 || self.corner < 0.0
    }
}

impl InsertFit {
    /// Whether it clears both shoulders and both root corners where it stands.
    #[must_use]
    pub fn clears(&self) -> bool {
        !self.room.iter().any(SideRoom::cuts)
    }
}

/// The shank behind an insert, as the insert goes in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShankFit {
    /// The room between the shank's front and the material under it with the insert at the root;
    /// less than 0 where the shank meets the material first.
    pub room: f64,
    /// How deep the insert is in the groove, from its higher shoulder, where the shank stops it:
    /// the whole depth when it doesn't, 0 when the insert does not reach the groove.
    pub depth: f64,
}

/// `v`, or 0 where it is within [`SAME`] of it.
fn settled(v: f64) -> f64 {
    if v.abs() <= SAME { 0.0 } else { v }
}

/// How a piece of a profile runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    /// Level with the axis: a cylinder.
    Along,
    /// Square to the axis: a plane.
    Across,
    /// Any other way: a cone or a round.
    Other,
}

fn run(piece: &Seg2) -> Run {
    let Seg2::Line { a, b } = piece else {
        return Run::Other;
    };
    match ((a.x - b.x).abs() <= SAME, (a.y - b.y).abs() <= SAME) {
        (false, true) => Run::Along,
        (true, false) => Run::Across,
        _ => Run::Other,
    }
}

/// A walk along the pieces of a profile, taking each at most once.
struct Walk<'a> {
    pieces: &'a [Piece],
    /// Which pieces it has been on.
    taken: Vec<bool>,
    /// The slack of the piece it is on.
    slack: f64,
    /// How far apart the ends at the corner it came through may be.
    joined: f64,
}

impl<'a> Walk<'a> {
    /// One that starts on the piece `first`.
    fn from(pieces: &'a [Piece], first: usize) -> Walk<'a> {
        let taken = (0..pieces.len()).map(|i| i == first).collect();
        let slack = pieces.get(first).map_or(0.0, |p| p.slack);
        Walk {
            pieces,
            taken,
            slack,
            joined: JOINED.max(slack),
        }
    }

    /// The piece that goes on from the corner `at`, and its far end.
    fn next(&mut self, at: Vec2) -> Option<(usize, &'a Seg2, Vec2)> {
        let near = |p: Vec2| (p - at).length();
        let ends = |p: &Piece| {
            let (start, end) = (p.seg.start(), p.seg.end());
            if near(start) <= near(end) {
                (start, end)
            } else {
                (end, start)
            }
        };
        let slack = JOINED.max(self.slack);
        let (index, (piece, taken)) = self
            .pieces
            .iter()
            .zip(&mut self.taken)
            .enumerate()
            .filter(|(_, (p, taken))| !**taken && near(ends(p).0) <= slack.max(p.slack))
            .min_by(|(_, (a, _)), (_, (b, _))| near(ends(a).0).total_cmp(&near(ends(b).0)))?;
        *taken = true;
        (self.slack, self.joined) = (piece.slack, slack.max(piece.slack));
        Some((index, &piece.seg, ends(piece).1))
    }
}

/// The floor of the groove `picked` is a piece of: itself, or the first piece level with the axis
/// on the way in from it.
fn floor_from(pieces: &[Piece], picked: usize) -> Option<usize> {
    let mut walk = Walk::from(pieces, picked);
    let (mut index, mut piece) = (picked, &pieces.get(picked)?.seg);
    let (a, b) = (piece.start(), piece.end());
    let mut inner = if a.y <= b.y { a } else { b };
    while run(piece) != Run::Along {
        // A round with its bottom between its ends, or a side that runs out again, has no floor.
        let from = inner;
        if piece.bounds().min.y < from.y - SAME {
            return None;
        }
        (index, piece, inner) = walk.next(from)?;
        if inner.y > from.y + walk.joined {
            return None;
        }
    }
    Some(index)
}

/// A floor as the faces found so far have it: the largest radius and slack of them.
struct Floor {
    radius: f64,
    slack: f64,
}

/// The boxes of the parts of `piece` that stand more than `joined` above the radius `root`, each
/// from where it crosses that radius.
fn above(piece: &Seg2, root: f64, joined: f64) -> Vec<Aabb2> {
    let whole = piece.bounds();
    let mut cuts = vec![0.0];
    // A round that the floor runs into is above it from its start: rounding may put its lowest
    // place a little below.
    if whole.min.y < root - joined {
        let at = match *piece {
            Seg2::Line { a, b } => vec![at_level(a, b, root)],
            Seg2::Arc { center, radius, .. } => {
                let up = root - center.y;
                let half = (radius * radius - up * up).max(0.0).sqrt();
                vec![
                    Vec2::new(center.x - half, root),
                    Vec2::new(center.x + half, root),
                ]
            }
            _ => Vec::new(),
        };
        cuts.extend(at.into_iter().map(|p| piece.closest_param(p)));
        cuts.sort_by(f64::total_cmp);
    }
    cuts.push(1.0);
    cuts.iter()
        .zip(cuts.iter().skip(1))
        .filter(|(from, to)| from < to)
        .map(|(from, to)| piece.bounds_between(*from, *to))
        .filter(|part| part.max.y > root + joined)
        .collect()
}

/// The shoulder that `walk` comes to from the end `at` of the floor it starts on, the one at its
/// `higher` end along the axis or the other. `floor` takes in the floor's faces on the way.
fn shoulder_from(
    mut walk: Walk<'_>,
    mut at: Vec2,
    floor: &mut Floor,
    higher: bool,
) -> Option<Shoulder> {
    let root = at.y;
    let mut between = Vec::new();
    let (first, level) = loop {
        let (index, piece, far) = walk.next(at)?;
        match run(piece) {
            Run::Across if far.y > at.y => {
                at = far;
                break (index, piece.start().x);
            }
            Run::Across => return None,
            // The floor goes on in another face.
            Run::Along if (far.y - root).abs() <= walk.joined && between.is_empty() => {
                floor.radius = floor.radius.max(far.y);
                floor.slack = floor.slack.max(walk.slack);
            }
            // Another floor above this one: no shoulder of it.
            Run::Along if far.y > root + walk.joined => return None,
            Run::Along | Run::Other => between.push((piece, walk.joined)),
        }
        at = far;
    };
    // How far a place stands from the shoulder, towards the floor.
    let off = |part: &Aabb2| {
        if higher {
            level - part.min.x
        } else {
            part.max.x - level
        }
    };
    let corner = between
        .iter()
        .flat_map(|(piece, joined)| above(piece, floor.radius, *joined))
        .map(|part| off(&part))
        .fold(0.0, f64::max);
    let mut shoulder = Shoulder {
        pieces: vec![first],
        level,
        outer_radius: at.y,
        corner: settled(corner),
    };
    let mut broken = false;
    while let Some((index, piece, far)) = walk.next(at) {
        match run(piece) {
            // A shoulder in more than one face goes on outwards.
            Run::Across if far.y > at.y && !broken => {
                shoulder.pieces.push(index);
                shoulder.outer_radius = far.y;
            }
            Run::Other if far.y > at.y => broken = true,
            Run::Along => {
                let (along, across) = ((at.x - level).abs(), at.y - shoulder.outer_radius);
                if across > SAME && along <= BROKEN_EDGE * across {
                    shoulder.outer_radius = at.y;
                }
                break;
            }
            _ => break,
        }
        at = far;
    }
    Some(shoulder)
}

impl Groove {
    /// The groove that the piece `picked` of a shaft's profile is the floor, a shoulder or a root
    /// corner of. The pieces are in any order and run either way.
    ///
    /// # Errors
    /// [`NoGroove`]: the piece leads to no floor, or the floor to no shoulder at an end.
    pub fn of_profile(pieces: &[Piece], picked: usize) -> Result<Groove, NoGroove> {
        let index = floor_from(pieces, picked).ok_or(NoGroove::NoFloor)?;
        let piece = pieces.get(index).ok_or(NoGroove::NoFloor)?;
        let (a, b) = (piece.seg.start(), piece.seg.end());
        let (low, high) = if a.x <= b.x { (a, b) } else { (b, a) };
        let mut floor = Floor {
            radius: a.y,
            slack: piece.slack.max(0.0),
        };
        let mut side = |at: Vec2, higher: bool| {
            shoulder_from(Walk::from(pieces, index), at, &mut floor, higher)
                .ok_or(NoGroove::Open { higher })
        };
        let shoulders = [side(low, false)?, side(high, true)?];
        Ok(Groove {
            floor: index,
            root_radius: floor.radius,
            shoulders,
            slack: floor.slack,
        })
    }

    /// From one shoulder to the other, along the axis.
    #[must_use]
    pub fn width(&self) -> f64 {
        let [low, high] = &self.shoulders;
        high.level - low.level
    }

    /// From the root out to the higher shoulder's edge.
    #[must_use]
    pub fn depth(&self) -> f64 {
        let [low, high] = &self.shoulders;
        low.outer_radius.max(high.outer_radius) - self.root_radius
    }

    /// Midway between the shoulders, along the axis.
    #[must_use]
    pub fn middle(&self) -> f64 {
        let [low, high] = &self.shoulders;
        low.level / 2.0 + high.level / 2.0
    }

    /// The part of the floor that a square end can stand on, along the axis: from the corner at the
    /// one shoulder's root to the other's. An insert that moves over the whole floor sweeps it.
    #[must_use]
    pub fn flat(&self) -> [f64; 2] {
        let [low, high] = &self.shoulders;
        [low.level + low.corner, high.level - high.corner]
    }

    /// What something `width` wide sweeps along the axis, in line with the middle of an insert
    /// `insert` wide, as that moves over the whole floor ([`Self::flat`]).
    #[must_use]
    pub fn swept(&self, insert: f64, width: f64) -> [f64; 2] {
        let ([from, to], past) = (self.flat(), (width - insert) / 2.0);
        [from - past, to + past]
    }

    /// A point on `shoulder` in the profile, halfway out from the floor.
    #[must_use]
    pub fn on_shoulder(&self, shoulder: &Shoulder) -> Vec2 {
        let out = self.root_radius / 2.0 + shoulder.outer_radius / 2.0;
        Vec2::new(shoulder.level, out)
    }

    /// The place along the axis of something `width` wide that stands `offset` from the middle.
    #[must_use]
    pub fn span(&self, width: f64, offset: f64) -> [f64; 2] {
        let at = self.middle() + offset;
        [at - width / 2.0, at + width / 2.0]
    }

    /// How an insert `width` wide with a square end fits at the root, its middle `offset` along
    /// the axis from the groove's.
    #[must_use]
    pub fn insert(&self, width: f64, offset: f64) -> InsertFit {
        let span = self.span(width, offset);
        let [low, high] = &self.shoulders;
        let [from, to] = span;
        let [flat_from, flat_to] = self.flat();
        let room = |gap: f64, corner: f64| SideRoom {
            shoulder: settled(gap),
            corner: settled(gap - corner),
        };
        let spare = settled(self.width() - width);
        InsertFit {
            span,
            width: if spare < 0.0 {
                WidthFit::Wider
            } else if spare > 0.0 {
                WidthFit::Narrower
            } else {
                WidthFit::Same
            },
            room: [
                room(from - low.level, low.corner),
                room(high.level - to, high.corner),
            ],
            travel: settled(flat_to - flat_from - width).max(0.0),
        }
    }

    /// How far the insert goes in before a shank that starts `behind` the cutting edge meets the
    /// material, which reaches out to the radius `reach` anywhere round the axis under the shank.
    #[must_use]
    pub fn shank(&self, reach: f64, behind: f64) -> ShankFit {
        let room = settled(self.root_radius + behind - reach);
        ShankFit {
            room,
            depth: (self.depth() + room.min(0.0)).max(0.0),
        }
    }

    /// Whether material that reaches out to the radius `reach` under the insert stands above the
    /// root.
    #[must_use]
    pub fn above_root(&self, reach: f64) -> bool {
        reach - self.root_radius > JOINED.max(self.slack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
        Seg2::Line {
            a: Vec2::new(a[0], a[1]),
            b: Vec2::new(b[0], b[1]),
        }
    }

    fn chain(points: &[[f64; 2]]) -> Vec<Seg2> {
        points.windows(2).map(|w| line(w[0], w[1])).collect()
    }

    /// The groove of a profile whose faces stand on their edges.
    fn groove_at(segs: &[Seg2], picked: usize) -> Result<Groove, NoGroove> {
        Groove::of_profile(&loose(segs, 0.0), picked)
    }

    /// The pieces of a profile whose faces may stand `slack` from their edges.
    fn loose(segs: &[Seg2], slack: f64) -> Vec<Piece> {
        let piece = |seg: &Seg2| Piece { seg: *seg, slack };
        segs.iter().map(piece).collect()
    }

    /// #45010's shaft: 40 across and 30 long, a groove from 12 to 15 down to 38 across.
    fn shaft() -> Vec<Seg2> {
        chain(&[
            [0.0, 0.0],
            [0.0, 20.0],
            [12.0, 20.0],
            [12.0, 19.0],
            [15.0, 19.0],
            [15.0, 20.0],
            [30.0, 20.0],
            [30.0, 0.0],
        ])
    }

    fn sharp(piece: usize, level: f64, outer_radius: f64) -> Shoulder {
        Shoulder {
            pieces: vec![piece],
            level,
            outer_radius,
            corner: 0.0,
        }
    }

    #[test]
    fn the_floor_and_either_shoulder_give_the_groove() {
        let want = Groove {
            floor: 3,
            root_radius: 19.0,
            shoulders: [sharp(2, 12.0, 20.0), sharp(4, 15.0, 20.0)],
            slack: 0.0,
        };
        for picked in [2, 3, 4] {
            let found = groove_at(&shaft(), picked).unwrap();
            assert_eq!(found, want, "from piece {picked}");
            assert_eq!(
                [found.width(), found.depth(), found.middle()],
                [3.0, 1.0, 13.5]
            );
        }
        // the pieces the other way round and in the other order: the shoulders by level still
        let turned: Vec<Seg2> = shaft().iter().rev().map(Seg2Geom::reversed).collect();
        let found = groove_at(&turned, 3).unwrap();
        assert_eq!(
            found.shoulders,
            [sharp(4, 12.0, 20.0), sharp(2, 15.0, 20.0)]
        );
    }

    /// 4 mm: 11.5 to 15.5, 0.5 into each shoulder. 3 mm: 12 to 15. 2 mm: 12.5 to 14.5, 0.5 clear
    /// each side, so 1 mm to move.
    #[test]
    fn the_issues_three_inserts() {
        let groove = groove_at(&shaft(), 3).unwrap();
        for (width, span, room, fit, travel) in [
            (4.0, [11.5, 15.5], -0.5, WidthFit::Wider, 0.0),
            (3.0, [12.0, 15.0], 0.0, WidthFit::Same, 0.0),
            (2.0, [12.5, 14.5], 0.5, WidthFit::Narrower, 1.0),
        ] {
            let found = groove.insert(width, 0.0);
            let side = SideRoom {
                shoulder: room,
                corner: room,
            };
            assert_eq!(
                found,
                InsertFit {
                    span,
                    width: fit,
                    room: [side; 2],
                    travel
                },
                "{width} mm"
            );
            assert_eq!(found.clears(), room >= 0.0);
        }
        // 2 mm moved 0.5 up lies at the higher shoulder; 0.75 up, 0.25 into it
        let room = |offset: f64| groove.insert(2.0, offset).room.map(|r| r.shoulder);
        assert_eq!(room(0.5), [1.0, 0.0]);
        assert_eq!(room(0.75), [1.25, -0.25]);
        // rounding is no overlap, a micrometre is
        assert_eq!(
            groove.insert(3.0 + 1e-9, 0.0).room.map(|r| r.shoulder),
            [0.0; 2]
        );
        assert!(!groove.insert(3.002, 0.0).clears());
    }

    /// A shank 0.6 behind the edge over shoulders of radius 20: at the root its front is at 19.6,
    /// so it stops the insert 0.4 short, 0.6 deep. One 1 mm behind just touches. Beside a flange
    /// of radius 25 the insert stops at 24.4 and never reaches the groove.
    #[test]
    fn a_shank_stops_the_insert_where_it_meets_the_material() {
        let groove = groove_at(&shaft(), 3).unwrap();
        let close = |found: ShankFit, room: f64, depth: f64| {
            assert!(
                (found.room - room).abs() < 1e-12 && (found.depth - depth).abs() < 1e-12,
                "{found:?}"
            );
        };
        close(groove.shank(20.0, 0.6), -0.4, 0.6);
        close(groove.shank(20.0, 1.0), 0.0, 1.0);
        close(groove.shank(19.0, 0.6), 0.6, 1.0);
        close(groove.shank(25.0, 0.6), -5.4, 0.0);
        assert!(!groove.above_root(19.0) && groove.above_root(19.01));
    }

    /// Root rounds of 0.2 at both sides of the same groove leave 2.6 of the floor flat, and
    /// chamfers of 0.3 on both shoulders end the flat part of each at 19.7 but the depth at 20.
    #[test]
    fn root_rounds_and_broken_edges() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let round = |x: f64, start: f64| Seg2::Arc {
            center: Vec2::new(x, 19.2),
            radius: 0.2,
            start,
            sweep: quarter,
        };
        let pieces = vec![
            line([12.2, 19.0], [14.8, 19.0]),
            round(12.2, 2.0 * quarter),
            round(14.8, 3.0 * quarter),
            line([12.0, 19.2], [12.0, 19.7]),
            line([15.0, 19.7], [15.0, 19.2]),
            line([12.0, 19.7], [11.7, 20.0]),
            line([15.0, 19.7], [15.3, 20.0]),
            line([11.7, 20.0], [0.0, 20.0]),
            line([15.3, 20.0], [30.0, 20.0]),
        ];
        for picked in 0..5 {
            let groove = groove_at(&pieces, picked).unwrap();
            assert!(
                (groove.width() - 3.0).abs() < 1e-12 && (groove.depth() - 1.0).abs() < 1e-12,
                "{groove:?}"
            );
            assert!(
                groove
                    .shoulders
                    .iter()
                    .all(|s| (s.corner - 0.2).abs() < 1e-12),
                "{groove:?}"
            );
            // 3 mm meets both shoulders but cuts 0.2 into each round; 2.6 mm fits exactly
            let found = groove.insert(3.0, 0.0);
            assert!(
                found
                    .room
                    .iter()
                    .all(|r| r.shoulder == 0.0 && (r.corner + 0.2).abs() < 1e-12),
                "{found:?}"
            );
            assert!(!found.clears() && found.travel == 0.0);
            assert!(groove.insert(2.6, 0.0).clears());
            assert!((groove.insert(2.0, 0.0).travel - 0.6).abs() < 1e-12);
        }
    }

    /// A corner relieved below the floor lets a square end up to the shoulder.
    #[test]
    fn a_relieved_corner_leaves_the_whole_width() {
        let pieces = chain(&[
            [0.0, 20.0],
            [12.0, 20.0],
            [12.0, 19.0],
            [14.5, 19.0],
            [14.7, 18.8],
            [15.0, 18.8],
            [15.0, 20.0],
            [30.0, 20.0],
        ]);
        let groove = groove_at(&pieces, 2).unwrap();
        assert_eq!((groove.width(), groove.root_radius), (3.0, 19.0));
        assert_eq!(
            groove
                .shoulders
                .iter()
                .map(|s| s.corner)
                .collect::<Vec<_>>(),
            [0.0; 2]
        );
    }

    /// A corner that dips below the floor and comes up again before the shoulder is in the way from
    /// where it comes up: the line from (14.6, 18.8) to (14.8, 19.2) passes 19 at 14.7, 0.1 from
    /// the shoulder. An insert 2.8 wide, which fits between the shoulders, overlaps it by 0.1. After
    /// a dip that comes up at 14.75, a round of 0.25 from there out to the shoulder at 15 is in the
    /// way from 14.75 on, and a corner that leans out over the floor from where it reaches
    /// farthest.
    #[test]
    fn a_dip_below_the_floor_does_not_clear_the_corner_past_it() {
        let dipped = |up: &[[f64; 2]]| {
            let mut points = vec![[0.0, 20.0], [12.0, 20.0], [12.0, 19.0], [14.5, 19.0]];
            points.push([14.6, 18.8]);
            points.extend(up);
            chain(&points)
        };
        let pieces = dipped(&[[14.8, 19.2], [14.8, 20.0], [30.0, 20.0]]);
        let groove = groove_at(&pieces, 2).unwrap();
        assert!((groove.width() - 2.8).abs() < 1e-12);
        let [low, high] = groove.insert(2.8, 0.0).room;
        assert!(!low.cuts() && low.corner == 0.0 && high.shoulder == 0.0);
        assert!((high.corner + 0.1).abs() < 1e-12, "{high:?}");
        assert!((groove.insert(2.0, 0.0).travel - 0.7).abs() < 1e-12);
        // the same groove the other way round along the axis
        let turned: Vec<Seg2> = pieces
            .iter()
            .map(|s| s.map_controls(|p| Vec2::new(-p.x, p.y)))
            .collect();
        let back = groove_at(&turned, 2).unwrap();
        assert!((back.insert(2.8, 0.0).room[0].corner + 0.1).abs() < 1e-12);

        let mut pieces = dipped(&[[14.75, 19.0]]);
        pieces.push(Seg2::Arc {
            center: Vec2::new(14.75, 19.25),
            radius: 0.25,
            start: -std::f64::consts::FRAC_PI_2,
            sweep: std::f64::consts::FRAC_PI_2,
        });
        pieces.extend(chain(&[[15.0, 19.25], [15.0, 20.0], [30.0, 20.0]]));
        let groove = groove_at(&pieces, 2).unwrap();
        assert!((groove.shoulders[1].corner - 0.25).abs() < 1e-12);

        let leaning = dipped(&[
            [14.8, 19.2],
            [14.3, 19.4],
            [15.0, 19.6],
            [15.0, 20.0],
            [30.0, 20.0],
        ]);
        let groove = groove_at(&leaning, 2).unwrap();
        assert!((groove.shoulders[1].corner - 0.7).abs() < 1e-12);
    }

    /// Two faces of an imported shaft may meet only within their edges' tolerance: the floor 0.0004
    /// above the edge it shares with a shoulder is that shoulder's floor where either face gives
    /// that slack, and not where neither does. Its second face, 0.0002 higher still, is the root.
    /// Material up to the floor's slack above it is the floor's own.
    #[test]
    fn faces_that_meet_within_their_slack_are_one_groove() {
        let mut segs = shaft();
        segs[3] = line([12.0, 19.0004], [14.0, 19.0004]);
        segs.push(line([14.0, 19.0006], [15.0, 19.0006]));
        for picked in [2, 3, 4, 7] {
            assert!(groove_at(&segs, picked).is_err());
            let mut pieces = loose(&segs, 0.0);
            (pieces[3].slack, pieces[7].slack) = (1e-3, 1e-3);
            let found = Groove::of_profile(&pieces, picked).unwrap();
            assert_eq!(
                found.shoulders,
                [sharp(2, 12.0, 20.0), sharp(4, 15.0, 20.0)],
                "from piece {picked}"
            );
            assert_eq!((found.width(), found.root_radius), (3.0, 19.0006));
            assert!(!found.above_root(19.001) && found.above_root(19.01));
            // one sloppy edge elsewhere is not the groove's
            (pieces[3].slack, pieces[7].slack, pieces[6].slack) = (0.0, 0.0, 1e-3);
            assert!(Groove::of_profile(&pieces, picked).is_err());
        }
    }

    /// What an insert sweeps over the whole floor: the flat part between root corners of 0.2. A
    /// shank 5 wide behind a 2 mm insert stands 1.5 past it on each side all the way.
    #[test]
    fn what_a_tool_sweeps_over_the_whole_floor() {
        let mut groove = groove_at(&shaft(), 3).unwrap();
        assert_eq!(
            (groove.flat(), groove.swept(2.0, 2.0)),
            ([12.0, 15.0], [12.0, 15.0])
        );
        assert_eq!(groove.swept(2.0, 5.0), [10.5, 16.5]);
        groove.shoulders[0].corner = 0.25;
        assert_eq!(groove.swept(2.0, 5.0), [10.75, 16.5]);
        assert_eq!(
            groove.on_shoulder(&groove.shoulders[1]),
            Vec2::new(15.0, 19.5)
        );
    }

    /// Floors and shoulders in several faces are one floor and one shoulder; a long taper beyond
    /// the shoulder is the shaft's, not a broken edge; unequal shoulders give the deeper depth.
    #[test]
    fn split_faces_a_taper_and_unequal_shoulders() {
        let pieces = chain(&[
            [0.0, 24.0],
            [8.0, 21.0],
            [12.0, 20.0],
            [12.0, 19.5],
            [12.0, 19.0],
            [13.0, 19.0],
            [15.0, 19.0],
            [15.0, 22.0],
            [30.0, 22.0],
        ]);
        let groove = groove_at(&pieces, 4).unwrap();
        let [low, high] = &groove.shoulders;
        assert_eq!(
            (low.level, low.outer_radius, low.pieces.clone()),
            (12.0, 20.0, vec![3, 2])
        );
        assert_eq!((high.level, high.outer_radius), (15.0, 22.0));
        assert_eq!((groove.width(), groove.depth()), (3.0, 3.0));
    }

    #[test]
    fn what_is_no_groove_says_why() {
        let shaft = shaft();
        // the shaft's outside goes down into the groove, and to its end
        assert_eq!(groove_at(&shaft, 1), Err(NoGroove::Open { higher: false }));
        // the end face runs in to the axis
        assert_eq!(groove_at(&shaft, 0), Err(NoGroove::NoFloor));
        assert_eq!(groove_at(&shaft, 99), Err(NoGroove::NoFloor));
        // a step has a shoulder on one side only
        let step = chain(&[
            [0.0, 20.0],
            [12.0, 20.0],
            [12.0, 19.0],
            [30.0, 19.0],
            [30.0, 0.0],
        ]);
        assert_eq!(groove_at(&step, 2), Err(NoGroove::Open { higher: true }));
        // sides that lean are not square to the axis
        let vee = chain(&[
            [0.0, 20.0],
            [12.0, 20.0],
            [12.5, 19.0],
            [14.5, 19.0],
            [15.0, 20.0],
            [30.0, 20.0],
        ]);
        assert!(matches!(groove_at(&vee, 2), Err(NoGroove::Open { .. })));
        // a round bottom has no floor, nor has a groove of two leaning sides
        let bowl = Seg2::Arc {
            center: Vec2::new(13.5, 20.0),
            radius: 1.5,
            start: std::f64::consts::PI,
            sweep: std::f64::consts::PI,
        };
        let round = [
            line([0.0, 20.0], [12.0, 20.0]),
            bowl,
            line([15.0, 20.0], [30.0, 20.0]),
        ];
        assert_eq!(groove_at(&round, 1), Err(NoGroove::NoFloor));
        let sharp = chain(&[
            [0.0, 20.0],
            [12.0, 20.0],
            [13.5, 19.0],
            [15.0, 20.0],
            [30.0, 20.0],
        ]);
        assert_eq!(groove_at(&sharp, 1), Err(NoGroove::NoFloor));
    }
}

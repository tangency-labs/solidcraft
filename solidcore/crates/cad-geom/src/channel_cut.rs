//! How the two walls of a channel are cut, seen end on: how far each leans off straight down, how deep its
//! cut runs before it drops straight down, and how far apart the two walls' feet are. Each wall runs from
//! the surface the channel opens on, at the top, down to its foot; `y` points up out of the channel.

use cad_values::{Seg2, Vec2};

use crate::det::DetMath;
use crate::prelude::*;

/// How one wall is cut.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WallCut {
    /// How far its first piece leans off straight down (radians); 0 for a wall that runs straight down.
    pub lean: f64,
    /// How far from its start the cut ends: where its last piece that is not straight down ends. 0 for a
    /// wall that runs straight down.
    pub depth: f64,
    /// Whether the cut turns on its way: an arc in it, or a second slope.
    pub turns: bool,
}

/// How the two walls are cut.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChannelCut {
    /// The first wall (at the lower `x`) and the second, cut from the top.
    pub walls: [WallCut; 2],
    /// The same two cut from the bottom, read from there up: walls that run back out again (an X, a K).
    pub under: [WallCut; 2],
    /// How far down each wall runs in all.
    pub height: [f64; 2],
    /// How far the second wall's foot lies past the first one's along `x`, each foot where the wall
    /// reaches farthest in.
    pub foot: f64,
}

impl ChannelCut {
    /// Whether the channel is cut from its bottom too.
    #[must_use]
    pub fn twice(&self) -> bool {
        self.under.iter().any(|wall| wall.depth > 0.0)
    }
}

/// How `walls` are cut; what strays by no more than `tol` is straight. `None` for a wall with no piece.
#[must_use]
pub fn channel_cut(walls: [&[Seg2]; 2], tol: f64) -> Option<ChannelCut> {
    let [first, second] = walls;
    let foot = |wall: &[Seg2], down: &[Seg2]| {
        let top = wall.first()?.start();
        Some(down.last().map_or(top, crate::profile::Seg2Geom::end).x)
    };
    let height = |wall: &[Seg2]| Some(wall.first()?.start().y - wall.last()?.end().y);
    let ([a, under_a], [b, under_b]) = (parted(first, 1.0, tol), parted(second, -1.0, tol));
    Some(ChannelCut {
        walls: [wall_cut(&a, tol), wall_cut(&b, tol)],
        under: [wall_cut(&under_a, tol), wall_cut(&under_b, tol)],
        height: [height(first)?, height(second)?],
        foot: foot(second, &b)? - foot(first, &a)?,
    })
}

/// `wall` parted where it starts to run back out of the channel, in being `way` along `x`: its pieces
/// down to there, and the rest from the bottom up.
fn parted(wall: &[Seg2], way: f64, tol: f64) -> [Vec<Seg2>; 2] {
    let out = |s: &Seg2| way * (s.end().x - s.start().x) < -tol;
    let (down, rest) = wall.split_at(wall.iter().position(out).unwrap_or(wall.len()));
    [
        down.to_vec(),
        rest.iter()
            .rev()
            .map(crate::profile::Seg2Geom::reversed)
            .collect(),
    ]
}

/// The points `off` out from where each of `walls` starts, away from the channel, and `off` above it.
#[must_use]
pub fn beside_channel(walls: [&[Seg2]; 2], off: f64) -> Option<[Vec2; 2]> {
    let [first, second] = walls;
    let (a, b) = (first.first()?.start(), second.first()?.start());
    Some([
        Vec2::new(a.x - off, a.y + off),
        Vec2::new(b.x + off, b.y + off),
    ])
}

/// How `wall` is cut ([`channel_cut`]), read down from the top or up from the bottom.
fn wall_cut(wall: &[Seg2], tol: f64) -> WallCut {
    let down = |s: &Seg2| matches!(s, Seg2::Line { a, b } if (a.x - b.x).abs() <= tol);
    let lean = |s: &Seg2| {
        let way = s.start_tangent();
        way.x.abs().det_atan2(way.y.abs())
    };
    let cut = wall
        .iter()
        .rposition(|s| !down(s))
        .and_then(|last| wall.get(..=last))
        .unwrap_or_default();
    let (Some(top), Some(first), Some(last)) = (wall.first(), cut.first(), cut.last()) else {
        return WallCut::default();
    };
    let slope = lean(first);
    // (two slopes are one where the second strays from the first by no more than `tol` over its length)
    let strays = |s: &Seg2| (lean(s) - slope).abs() * s.start().dist(s.end()) > tol;
    WallCut {
        lean: slope,
        depth: (top.start().y - last.end().y).abs(),
        turns: cut
            .iter()
            .any(|s| !matches!(s, Seg2::Line { .. }) || strays(s)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
        Seg2::Line {
            a: Vec2::new(a[0], a[1]),
            b: Vec2::new(b[0], b[1]),
        }
    }

    /// A 3-4-5 slope: 6 across and 8 down leans atan(6/8), its cut 8 deep above a straight 2; the same in
    /// two pieces. The other wall goes 6 straight down, a quarter circle of 6 in to x = 1, and 2 down: its
    /// cut is 12 deep and turns. The feet are 1 - (-1) = 2 apart.
    #[test]
    fn a_channel_s_walls_are_read_as_cut() {
        let slope = [
            line([-7.0, 0.0], [-1.0, -8.0]),
            line([-1.0, -8.0], [-1.0, -10.0]),
        ];
        let pieces = [
            line([-7.0, 0.0], [-4.0, -4.0]),
            line([-4.0, -4.0], [-1.0, -8.0]),
        ];
        let arc = Seg2::Arc {
            center: Vec2::new(1.0, -6.0),
            radius: 6.0,
            start: 0.0,
            sweep: -FRAC_PI_2,
        };
        let round = [
            line([7.0, 0.0], [7.0, -6.0]),
            arc,
            line([1.0, -12.0], [1.0, -14.0]),
        ];
        let cut = channel_cut([&slope, &round], 1e-6).unwrap();
        let [a, b] = cut.walls;
        assert!((a.lean - 0.75_f64.det_atan()).abs() < 1e-12 && (a.depth - 8.0).abs() < 1e-12);
        assert!(!a.turns && b.turns && b.lean == 0.0 && (b.depth - 12.0).abs() < 1e-12);
        assert!((cut.foot - 2.0).abs() < 1e-12);
        let same = channel_cut([&pieces, &pieces], 1e-6).unwrap();
        assert!(!same.walls[0].turns && (same.walls[0].depth - 8.0).abs() < 1e-12);
        let square = [line([3.0, 0.0], [3.0, -8.0])];
        let straight = channel_cut([&slope, &square], 1e-6).unwrap().walls[1];
        assert_eq!(
            straight,
            WallCut {
                lean: 0.0,
                depth: 0.0,
                turns: false
            }
        );
        assert_eq!(
            beside_channel([&slope, &square], 1.0),
            Some([Vec2::new(-8.0, 1.0), Vec2::new(4.0, 1.0)])
        );
        assert!(channel_cut([&slope, &[]], 1e-6).is_none());
        assert!(!cut.twice() && cut.height == [10.0, 14.0]);
    }

    /// Cut from both ends: 6 in over 8 down, 2 straight down, and 3 back out over 4 down: both lean
    /// atan(3/4), 8 and 4 deep, 14 high in all. The other wall is straight, 2 from the first one's nose.
    #[test]
    fn a_channel_cut_from_both_ends_is_read_from_both_w70() {
        let nose = [
            line([-7.0, 0.0], [-1.0, -8.0]),
            line([-1.0, -8.0], [-1.0, -10.0]),
            line([-1.0, -10.0], [-4.0, -14.0]),
        ];
        let square = [line([1.0, 0.0], [1.0, -14.0])];
        let cut = channel_cut([&nose, &square], 1e-6).unwrap();
        for (wall, depth) in [(cut.walls[0], 8.0), (cut.under[0], 4.0)] {
            assert!((wall.lean - 0.75_f64.det_atan()).abs() < 1e-12);
            assert!((wall.depth - depth).abs() < 1e-12 && !wall.turns);
        }
        assert!(cut.twice() && cut.height == [14.0, 14.0] && (cut.foot - 2.0).abs() < 1e-12);
        assert_eq!([cut.walls[1], cut.under[1]], [WallCut::default(); 2]);
        assert!(!channel_cut([&square, &square], 1e-6).unwrap().twice());
    }
}

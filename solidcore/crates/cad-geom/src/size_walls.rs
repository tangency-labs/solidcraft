//! The walls that the sizes of a base shape (a box, a cylinder, a coil …) move: where each stands,
//! which way it goes and how far it goes with its size. An application stands a drag arrow on each
//! ([`SizeWall`]); which size a wall belongs to, and how far it may be pulled, are its choices.

use std::f64::consts::PI;

use cad_values::Vec3;

use crate::vector;

/// One wall a size moves. It stands `share` of the size from `base` along `dir` (unit), so moving
/// the wall changes the size by `1 / share` of the way. `base` does not depend on the size itself.
/// A negative `share` is a wall that goes out as its number falls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeWall {
    /// Where the wall would be for a size of 0.
    pub base: Vec3,
    /// The way it goes, out of the shape.
    pub dir: Vec3,
    /// How far it goes for each unit of the size.
    pub share: f64,
}

impl SizeWall {
    /// The wall's point for a size of `size`.
    #[must_use]
    pub fn at(&self, size: f64) -> Vec3 {
        self.base + self.dir * (size * self.share)
    }

    /// The wall when more than the size itself moves it, as when its shape's place or another size
    /// changes with it: it stands at `here` for a size of `size`, and at `there` for sizes larger by
    /// `more` and by twice that. None when it does not move along its own direction, or not as far
    /// the second time as the first: no share of the size says where such a wall goes.
    #[must_use]
    pub fn moving(self, size: f64, here: Vec3, more: f64, there: [Vec3; 2]) -> Option<SizeWall> {
        /// Less than this share of the way (rounding, or a wall that stays) is none.
        const STAYS: f64 = 1e-6;
        let dir = self.dir;
        let share_of = |way: Vec3| vector::dot([way.x, way.y, way.z], [dir.x, dir.y, dir.z]) / more;
        let [first, second] = there;
        let (share, next) = (share_of(first - here), share_of(second - first));
        let even = (next - share).abs() <= STAYS * share.abs().max(1.0);
        if !share.is_finite() || share.abs() < STAYS || !even {
            return None;
        }
        // The size's own share, exactly, where nothing else moves the wall.
        let share = if (share - self.share).abs() < STAYS {
            self.share
        } else {
            share
        };
        Some(SizeWall {
            base: here - self.dir * (size * share),
            dir: self.dir,
            share,
        })
    }
}

/// A box, or the box a wedge is made in: the point that places it, the unit axes its length, width
/// and height run along, and how much of each lies behind that point (0 for a corner, 0.5 for the
/// centre, 1 for a side that faces the other way).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    /// The point that places it.
    pub point: Vec3,
    /// The way its length, width and height run.
    pub axes: [Vec3; 3],
    /// How much of each lies behind the point.
    pub behind: [f64; 3],
    /// Its length, width and height.
    pub sizes: [f64; 3],
}

impl Block {
    /// The point `along` (from the corner, along each axis).
    fn at(&self, along: [f64; 3]) -> Vec3 {
        let behind = self.behind.into_iter().zip(self.sizes);
        self.axes
            .into_iter()
            .zip(along)
            .zip(behind)
            .fold(self.point, |p, ((axis, along), (behind, size))| {
                p + axis * (along - behind * size)
            })
    }

    /// The walls the three sizes move, each where `across` puts it along the other two axes. A
    /// size that lies all behind the point moves the wall at the corner, and one around it moves
    /// both by half.
    fn sides(&self, across: [[f64; 3]; 3]) -> [SizeWall; 3] {
        let [x, y, z] = self.axes;
        let [behind_x, behind_y, behind_z] = self.behind;
        let [length, width, height] = self.sizes;
        let [for_x, for_y, for_z] = across;
        let side = |axis: Vec3, behind: f64, along: [f64; 3]| {
            let (dir, share) = if behind >= 1.0 {
                (-axis, 1.0)
            } else {
                (axis, 1.0 - behind)
            };
            SizeWall {
                base: self.at(along),
                dir,
                share,
            }
        };
        [
            side(x, behind_x, [behind_x * length, for_x[1], for_x[2]]),
            side(y, behind_y, [for_y[0], behind_y * width, for_y[2]]),
            side(z, behind_z, [for_z[0], for_z[1], behind_z * height]),
        ]
    }

    /// The walls of a box: its length, width and height, each at the middle of its side.
    #[must_use]
    pub fn walls(&self) -> [SizeWall; 3] {
        self.sides([self.sizes.map(|v| v * 0.5); 3])
    }

    /// The walls of a wedge whose small face, at the full width, spans `small` along the length
    /// and along the height (each its low and its high end): the length and the height at the
    /// middle of the big face, the width at the middle of the small one (of the big one where that
    /// is the side the width moves), then the small face's low and high ends, along the length and
    /// along the height.
    #[must_use]
    pub fn wedge_walls(&self, small: [[f64; 2]; 2]) -> [SizeWall; 7] {
        let ([length, width, height], [_, behind, _]) = (self.sizes, self.behind);
        let [x, _, z] = self.axes;
        let [middle_x, middle_z] = small.map(|[low, high]| (low + high) * 0.5);
        let face = [middle_x, width, middle_z];
        let big = [length * 0.5, 0.0, height * 0.5];
        let [l, w, h] = self.sides([big, if behind >= 1.0 { big } else { face }, big]);
        let end = |base: [f64; 3], axis: Vec3, share: f64| SizeWall {
            base: self.at(base),
            dir: axis * share,
            share,
        };
        let (from_x, from_z) = ([0.0, width, middle_z], [middle_x, width, 0.0]);
        [
            l,
            w,
            h,
            end(from_x, x, -1.0),
            end(from_x, x, 1.0),
            end(from_z, z, -1.0),
            end(from_z, z, 1.0),
        ]
    }
}

/// How far a shape goes from `base` along `axis` (unit): a cylinder's or a cone's height, a coil's
/// height or its pitch. A `size` below zero runs against the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rise {
    /// Where it starts.
    pub base: Vec3,
    /// The way a size above zero goes.
    pub axis: Vec3,
    /// The height, or the pitch.
    pub size: f64,
    /// How far it goes for each unit of `size`: the turns of a coil whose size is its pitch.
    pub per: f64,
    /// How much of `size` is not on the way: a height over the ends of a coil's wire counts one
    /// section more than its middle line climbs.
    pub past: f64,
}

impl Rise {
    /// A rise of `size` itself.
    #[must_use]
    pub fn new(base: Vec3, axis: Vec3, size: f64) -> Self {
        Self {
            base,
            axis,
            size,
            per: 1.0,
            past: 0.0,
        }
    }

    /// 1 along the axis, -1 against it.
    #[must_use]
    pub fn way(&self) -> f64 {
        if self.size < 0.0 { -1.0 } else { 1.0 }
    }

    /// The point `part` of the way up: 0 is the base, 1 the end.
    #[must_use]
    pub fn at(&self, part: f64) -> Vec3 {
        self.base + self.axis * ((self.size * self.per - self.way() * self.past) * part)
    }

    /// The wall the size moves: the end, on the axis.
    #[must_use]
    pub fn wall(&self) -> SizeWall {
        let way = self.way();
        SizeWall {
            base: self.base - self.axis * (way * self.past * 0.5),
            dir: self.axis * way,
            share: way * self.per,
        }
    }
}

/// The section of a coil's wire, `size` wide: how far it reaches across the coil's diameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WireSection {
    /// Its width along the coil's axis, a circle's diameter.
    pub size: f64,
    /// An equilateral triangle; else a circle or a square, as deep as wide.
    pub triangle: bool,
    /// How much of the section lies inside the coil's diameter: 0, 0.5 or 1.
    pub inside: f64,
}

impl WireSection {
    fn depth(&self) -> f64 {
        /// The height of an equilateral triangle of side 1: half the root of 3.
        const TRIANGLE: f64 = 0.866_025_403_784_438_6;
        if self.triangle {
            self.size * TRIANGLE
        } else {
            self.size
        }
    }

    /// How far the wire reaches along the coil's axis at an end cut square to it: its size by the
    /// cosine of its slope, which is steeper where a turn of `pitch` goes round a smaller circle.
    /// The middle of the section runs on that circle. An end cut through the axis reaches the
    /// whole size.
    #[must_use]
    pub fn square_end(&self, diameter: f64, pitch: f64) -> f64 {
        let round = PI * (diameter + self.depth() * (1.0 - 2.0 * self.inside));
        let turn = crate::det::hypot(round, pitch);
        if turn > 0.0 {
            self.size * round.abs() / turn
        } else {
            self.size
        }
    }

    /// The outside of the wire, which the coil's diameter moves, to the `side` (unit) of `centre`,
    /// a point on the axis.
    #[must_use]
    pub fn wall(&self, centre: Vec3, side: Vec3) -> SizeWall {
        SizeWall {
            base: centre + side * (self.depth() * (1.0 - self.inside)),
            dir: side,
            share: 0.5,
        }
    }

    /// The diameter at which the wire touches the coil's axis.
    #[must_use]
    pub fn least_diameter(&self) -> f64 {
        2.0 * self.depth() * self.inside
    }
}

/// The walls of a torus: the outside of the ring, to the `side` (unit) of `centre`, which its
/// major radius moves, and the top of the ring there, along `axis` (unit), which its minor radius
/// moves.
#[must_use]
pub fn ring_walls(centre: Vec3, axis: Vec3, side: Vec3, major: f64, minor: f64) -> [SizeWall; 2] {
    [
        SizeWall {
            base: centre + side * minor,
            dir: side,
            share: 1.0,
        },
        SizeWall {
            base: centre + side * major,
            dir: axis,
            share: 1.0,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// The walls' points for the sizes the block has.
    fn points(block: &Block) -> [Vec3; 3] {
        let walls = block.walls();
        [0, 1, 2].map(|i| walls[i].at(block.sizes[i]))
    }

    #[test]
    fn a_wall_that_its_place_moves_too_goes_as_far_as_both() {
        let wall = |base: f64| SizeWall {
            base: v(base, 5.0, 0.0),
            dir: Vec3::X,
            share: 1.0,
        };
        // A box of 20 about its middle by its corner at half its length: half to each side.
        let half = wall(-10.0).moving(
            20.0,
            wall(-10.0).at(20.0),
            2.0,
            [wall(-11.0).at(22.0), wall(-12.0).at(24.0)],
        );
        let half = half.expect("it moves");
        assert_eq!((half.share, half.base), (0.5, v(0.0, 5.0, 0.0)));
        assert_eq!(half.at(30.0), v(15.0, 5.0, 0.0));
        // Nothing else moves it: the wall as it was.
        let alone = wall(0.0).moving(
            20.0,
            wall(0.0).at(20.0),
            2.0,
            [wall(0.0).at(22.0), wall(0.0).at(24.0)],
        );
        assert_eq!(alone, Some(wall(0.0)));
        // The corner goes back with the square of the length: no share says how far the wall goes.
        let square = |size: f64| wall(-size * size / 100.0).at(size);
        assert_eq!(
            wall(-4.0).moving(20.0, square(20.0), 2.0, [square(22.0), square(24.0)]),
            None
        );
        // The corner goes back as far as the length goes out: the wall stays.
        assert_eq!(
            wall(-20.0).moving(
                20.0,
                wall(-20.0).at(20.0),
                2.0,
                [wall(-22.0).at(22.0), wall(-24.0).at(24.0)]
            ),
            None
        );
    }

    #[test]
    fn a_box_is_moved_from_its_corner_its_centre_or_the_side_it_stands_on() {
        let sizes = [40.0, 30.0, 20.0];
        let block = |behind| Block {
            point: v(1.0, 2.0, 3.0),
            axes: WORLD,
            behind,
            sizes,
        };
        assert_eq!(
            points(&block([0.0; 3])),
            [
                v(41.0, 17.0, 13.0),
                v(21.0, 32.0, 13.0),
                v(21.0, 17.0, 23.0)
            ]
        );
        let centred = block([0.5; 3]);
        assert_eq!(
            points(&centred),
            [v(21.0, 2.0, 3.0), v(1.0, 17.0, 3.0), v(1.0, 2.0, 13.0)]
        );
        // Pulled out by 5, a box about its centre grows by 10.
        assert_eq!(centred.walls()[0].at(50.0), v(26.0, 2.0, 3.0));
        // On the underside of a part it grows down.
        let hanging = block([0.5, 0.5, 1.0]);
        assert_eq!(hanging.walls()[2].dir, -Vec3::Z);
        assert_eq!(points(&hanging)[2], v(1.0, 2.0, -17.0));
    }

    #[test]
    fn a_wedges_small_face_has_a_wall_for_each_end() {
        let block = Block {
            point: Vec3::ZERO,
            axes: WORLD,
            behind: [0.0; 3],
            sizes: [40.0, 30.0, 24.0],
        };
        let walls = block.wedge_walls([[10.0, 30.0], [6.0, 18.0]]);
        let sizes = [40.0, 30.0, 24.0, 10.0, 30.0, 6.0, 18.0];
        let at: Vec<Vec3> = walls.iter().zip(sizes).map(|(w, s)| w.at(s)).collect();
        assert_eq!(
            at,
            [
                v(40.0, 0.0, 12.0),
                v(20.0, 30.0, 12.0),
                v(20.0, 0.0, 24.0),
                v(10.0, 30.0, 12.0),
                v(30.0, 30.0, 12.0),
                v(20.0, 30.0, 6.0),
                v(20.0, 30.0, 18.0),
            ]
        );
        // The low ends point out, so they go out as their number falls.
        assert_eq!(
            (walls[3].dir, walls[3].at(4.0)),
            (-Vec3::X, v(4.0, 30.0, 12.0))
        );
        assert_eq!(
            (walls[5].dir, walls[5].at(0.0)),
            (-Vec3::Z, v(20.0, 30.0, 0.0))
        );
    }

    #[test]
    fn a_rise_runs_either_way_along_its_axis() {
        let up = Rise::new(v(0.0, 0.0, 5.0), Vec3::Z, 20.0);
        assert_eq!(
            (up.at(0.5), up.at(1.0)),
            (v(0.0, 0.0, 15.0), v(0.0, 0.0, 25.0))
        );
        assert_eq!((up.wall().dir, up.wall().at(20.0)), (Vec3::Z, up.at(1.0)));
        let down = Rise::new(v(0.0, 0.0, 5.0), Vec3::Z, -20.0);
        assert_eq!((down.way(), down.at(1.0)), (-1.0, v(0.0, 0.0, -15.0)));
        assert_eq!(
            (down.wall().dir, down.wall().at(-20.0)),
            (-Vec3::Z, down.at(1.0))
        );
        // Four turns of 8 climb 32; a pull of 4 at the end adds 1 to the pitch.
        let pitch = Rise {
            size: 8.0,
            per: 4.0,
            ..up
        };
        assert_eq!(
            (pitch.wall().at(8.0), pitch.wall().at(9.0)),
            (v(0.0, 0.0, 37.0), v(0.0, 0.0, 41.0))
        );
        // An overall height of 40 over a wire of 4: its middle line climbs 36, from the base, and
        // the wire's own ends lie 2 beyond that on either side.
        let overall = Rise {
            size: 40.0,
            past: 4.0,
            ..up
        };
        assert_eq!(
            (overall.at(1.0), overall.wall().at(40.0)),
            (v(0.0, 0.0, 41.0), v(0.0, 0.0, 43.0))
        );
    }

    #[test]
    fn a_coils_wire_reaches_out_from_its_diameter() {
        let section = |triangle, inside| WireSection {
            size: 3.0,
            triangle,
            inside,
        };
        let wall = section(false, 0.5).wall(v(0.0, 0.0, 16.0), Vec3::X);
        assert_eq!(wall.at(30.0), v(16.5, 0.0, 16.0));
        assert_eq!(
            section(false, 1.0).wall(Vec3::ZERO, Vec3::X).at(30.0),
            v(15.0, 0.0, 0.0)
        );
        assert_eq!(
            section(false, 0.0).wall(Vec3::ZERO, Vec3::X).at(30.0),
            v(18.0, 0.0, 0.0)
        );
        assert_eq!(section(false, 0.5).least_diameter(), 3.0);
        assert_eq!(section(false, 0.0).least_diameter(), 0.0);
        let depth = section(true, 1.0).least_diameter() * 0.5;
        assert!((depth * depth - 6.75).abs() < 1e-12, "3 · √3 / 2: {depth}");
    }

    #[test]
    fn a_square_end_reaches_less_along_the_axis_the_steeper_the_wire() {
        let section = |triangle, inside| WireSection {
            size: 4.0,
            triangle,
            inside,
        };
        // A turn of 120 round 40 π: 4 · 40 π / √((40 π)² + 120²).
        let reach = section(false, 0.5).square_end(40.0, 120.0);
        assert!((reach - 2.892_866_993_370_1).abs() < 1e-12, "{reach}");
        assert_eq!(section(false, 0.5).square_end(40.0, -120.0), reach);
        assert_eq!(section(false, 0.5).square_end(40.0, 0.0), 4.0);
        // The middle of the section runs on a circle 4 narrower or wider, a triangle's 2 √3.
        for (triangle, depth) in [(false, 4.0), (true, 4.0 * 0.75_f64.sqrt())] {
            for (inside, way) in [(1.0, -1.0), (0.0, 1.0)] {
                let middle = section(triangle, 0.5).square_end(40.0 + way * depth, 120.0);
                let reach = section(triangle, inside).square_end(40.0, 120.0);
                assert!(
                    (reach - middle).abs() < 1e-12,
                    "{triangle} {inside}: {reach}"
                );
            }
        }
    }

    #[test]
    fn a_torus_is_moved_outside_and_on_top_of_its_ring() {
        let [major, minor] = ring_walls(v(1.0, 0.0, 0.0), Vec3::Z, Vec3::X, 20.0, 6.0);
        assert_eq!((major.at(20.0), major.dir), (v(27.0, 0.0, 0.0), Vec3::X));
        assert_eq!((minor.at(6.0), minor.dir), (v(21.0, 0.0, 6.0), Vec3::Z));
    }
}

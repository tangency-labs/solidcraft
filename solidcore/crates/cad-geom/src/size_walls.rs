//! The walls that the sizes of a base shape (a box, a cylinder, a coil …) or of a hole ([`Bore`])
//! move: where each stands, which way it goes and how far it goes with its size. An application
//! stands a drag arrow on each ([`SizeWall`]); which size a wall belongs to, and how far it may be
//! pulled, are its choices.

use std::f64::consts::{FRAC_PI_2, PI};

use cad_values::{Loop2, Plane, Seg2, Vec3};

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::profile::{Loop2Geom, Seg2Geom};
use crate::vec_geom::{Vec2Geom, Vec3Geom};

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
}

/// Candidate walls for a signed offset of a closed sketch profile, with the length of
/// the segment each stands on. Positive grows the region, so at a hole it points in.
/// Either winding is valid. Sample more than one normal on a long arc so that a circle
/// still offers a radial pull when one diameter points straight at the viewer.
pub fn profile_walls(
    plane: Plane,
    ring: &Loop2,
    hole: bool,
) -> impl Iterator<Item = (SizeWall, f64)> + '_ {
    let area = ring.signed_area();
    let left = (area > 0.0) == hole;
    ring.segs.iter().flat_map(move |seg| {
        let length = seg.length();
        let turns = matches!(seg, Seg2::Arc { sweep, .. } if sweep.abs() > FRAC_PI_2);
        let positions: &[f64] = if turns { &[0.5, 0.25, 0.75] } else { &[0.5] };
        positions.iter().filter_map(move |&t| {
            if area == 0.0 || !area.is_finite() || !length.is_finite() {
                return None;
            }
            let normal = seg.derivative(t).normalized()?.perp();
            let dir = plane.dir_to_world(if left { normal } else { -normal });
            let base = plane.to_world(seg.point_at(t));
            Some((
                SizeWall {
                    base,
                    dir,
                    share: 1.0,
                },
                length,
            ))
        })
    })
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

/// A hole from the face it starts on, and where its sizes move its walls: the bore's own, and those
/// of a recess about its mouth (a counterbore, or a countersink's [`Cone`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bore {
    /// The middle of its mouth, on the face.
    pub centre: Vec3,
    /// Out of the face (unit).
    pub out: Vec3,
    /// The way the bore's wall is pulled (unit), square to `out`.
    pub side: Vec3,
    /// The bore's diameter.
    pub diameter: f64,
}

/// How square to the face an eye must look into a hole for a way across the face to be seen at a
/// useful length: the sine of 20°.
const SEEN_ACROSS: f64 = 0.342;

impl Bore {
    /// The wall of the bore, `depth` below the face.
    #[must_use]
    pub fn wall(&self, depth: f64) -> SizeWall {
        SizeWall {
            base: self.centre - self.out * depth,
            dir: self.side,
            share: 0.5,
        }
    }

    /// The edge of the recess on the face, for an eye that looks along `sight` (unit), `up` on its
    /// screen: a quarter turn from [`Bore::side`], on the half where a line out of the face goes
    /// on the screen, so away from the hole's depth. Seen straight into the hole it is the half
    /// toward `up`. Along the face, where that quarter turn points at the eye or away from it, it
    /// is `side` too.
    #[must_use]
    pub fn edge(&self, sight: Vec3, up: Vec3) -> SizeWall {
        let across = self.out.cross(self.side);
        let (into, along) = (self.out.dot(sight), across.dot(sight));
        let way = if along.abs() > 1e-3 {
            -into * along
        } else {
            across.dot(up)
        };
        let dir = if into.abs() < SEEN_ACROSS {
            self.side
        } else if way < 0.0 {
            -across
        } else {
            across
        };
        SizeWall {
            base: self.centre,
            dir,
            share: 0.5,
        }
    }

    /// The floor of a counterbore `top` wide, which its depth moves from the face: at the middle of
    /// the floor, on the side away from [`Bore::side`].
    #[must_use]
    pub fn floor(&self, top: f64) -> SizeWall {
        SizeWall {
            base: self.centre - self.side * ((self.diameter + top) * 0.25),
            dir: -self.out,
            share: 1.0,
        }
    }

    /// The cone of a countersink `top` wide whose sides are `angle` (radians) apart, `pocket` below
    /// the face. `None` for an angle that makes no cone.
    #[must_use]
    pub fn cone(&self, top: f64, angle: f64, pocket: f64) -> Option<Cone> {
        let half = angle * 0.5;
        let (radius, tan) = (top * 0.5, half.det_tan());
        let given = [radius, pocket, tan].iter().all(|v| v.is_finite());
        if !(given && half > 0.0 && half < FRAC_PI_2 && tan > 0.0) {
            return None;
        }
        let middle = self.centre - self.out * pocket;
        Some(Cone {
            edge: middle - self.side * radius,
            apex: middle - self.out * (radius / tan),
            out: self.out,
            away: -self.side,
            half,
            end: pocket + ((radius - self.diameter * 0.5) / tan).max(0.0),
        })
    }
}

/// The cone of a countersink, cut through its axis. As its angle changes at the same diameter, each
/// side turns about its point on the upper edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// Its upper edge, on the side away from [`Bore::side`].
    pub edge: Vec3,
    /// Its point, where its sides would meet on the axis.
    pub apex: Vec3,
    /// Along the axis, out of the face (unit).
    pub out: Vec3,
    /// From the axis to `edge` (unit). The side through `edge` goes on past it `half` from `out`
    /// toward `away`.
    pub away: Vec3,
    /// Half the angle between its sides (radians).
    pub half: f64,
    /// How far below the face it is as wide as the bore.
    pub end: f64,
}

impl Cone {
    /// The arc between the cone's two sides, about its point, that crosses them `past` beyond the
    /// upper edge: from the side through [`Cone::edge`] to the other.
    #[must_use]
    pub fn arc(&self, past: f64) -> Vec<Vec3> {
        const STEPS: u32 = 32;
        let radius = (self.edge - self.apex).len() + past;
        (0..=STEPS)
            .map(|i| {
                let turn = self.half * (1.0 - 2.0 * f64::from(i) / f64::from(STEPS));
                self.apex + (self.out * turn.det_cos() + self.away * turn.det_sin()) * radius
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec2;

    #[test]
    fn profile_offset_grows_the_outside_and_shrinks_a_hole_in_either_winding() {
        let circle = Loop2::circle(Vec2::ZERO, 5.0);
        for ring in [&circle, &circle.reversed()] {
            for hole in [false, true] {
                let walls: Vec<_> = profile_walls(Plane::XY, ring, hole).collect();
                assert!(walls.len() >= 2);
                for (wall, _) in walls {
                    for offset in [-1.0, 0.0, 1.0] {
                        let p = wall.at(offset);
                        assert_eq!(p.z, 0.0);
                        let radius = if hole { 5.0 - offset } else { 5.0 + offset };
                        assert!((p.length() - radius).abs() < 1e-10);
                    }
                }
            }
        }
    }

    #[test]
    fn profile_offset_is_per_side_in_the_sketch_plane() {
        let rect = Loop2::polygon(&[
            Vec2::new(-4.0, -3.0),
            Vec2::new(4.0, -3.0),
            Vec2::new(4.0, 3.0),
            Vec2::new(-4.0, 3.0),
        ]);
        for ring in [&rect, &rect.reversed()] {
            let walls: Vec<_> = profile_walls(Plane::XY, ring, false).collect();
            assert_eq!(walls.len(), 4);
            for (offset, width, height) in [(1.0, 10.0, 8.0), (0.0, 8.0, 6.0), (-1.0, 6.0, 4.0)] {
                for (wall, length) in &walls {
                    let p = wall.at(offset);
                    assert_eq!(p.z, 0.0);
                    if *length == 8.0 {
                        assert_eq!((p.x, p.y.abs()), (0.0, height / 2.0));
                    } else {
                        assert_eq!((p.x.abs(), p.y), (width / 2.0, 0.0));
                    }
                }
            }
        }
    }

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

    /// A hole of 6 down from the top of a plate, pulled along X.
    const HOLE: Bore = Bore {
        centre: Vec3::new(20.0, 20.0, 10.0),
        out: Vec3::Z,
        side: Vec3::X,
        diameter: 6.0,
    };

    fn close(a: Vec3, b: Vec3) -> bool {
        a.dist(b) < 1e-9
    }

    #[test]
    fn a_holes_walls_stand_at_their_sizes() {
        // The bore below a recess of 4: 1 out is 2 more of the diameter.
        assert_eq!(HOLE.wall(4.0).at(6.0), v(23.0, 20.0, 6.0));
        assert_eq!(HOLE.wall(4.0).at(8.0), v(24.0, 20.0, 6.0));
        // The floor of a counterbore of 11, half way between the two walls, on the other side.
        assert_eq!(HOLE.floor(11.0).at(4.0), v(15.75, 20.0, 6.0));
    }

    #[test]
    fn the_edge_of_a_recess_is_pulled_a_quarter_turn_from_the_bore_and_away_from_its_depth() {
        let look = |x: f64, y: f64, z: f64| v(x, y, z).normalized().expect("a way to look");
        let edge = |hole: Bore, sight: Vec3, up: Vec3| hole.edge(sight, up).dir;
        // From above and the front, the back of the edge goes up on the screen as Z does.
        assert_eq!(edge(HOLE, look(0.0, 1.0, -1.0), Vec3::Z), Vec3::Y);
        // From behind, the front does.
        assert_eq!(edge(HOLE, look(0.0, -1.0, -1.0), Vec3::Z), -Vec3::Y);
        // A hole in the underside seen from below: its depth goes up, so the edge goes down.
        let under = Bore {
            out: -Vec3::Z,
            ..HOLE
        };
        assert_eq!(edge(under, look(0.0, 1.0, 1.0), Vec3::Z), Vec3::Y);
        // Straight down, the half that is up.
        assert_eq!(edge(HOLE, -Vec3::Z, Vec3::Y), Vec3::Y);
        assert_eq!(edge(HOLE, -Vec3::Z, -Vec3::Y), -Vec3::Y);
        // Along the face a quarter turn would point at the eye.
        assert_eq!(edge(HOLE, Vec3::Y, Vec3::Z), Vec3::X);
        assert_eq!(edge(HOLE, look(0.0, 1.0, -0.2), Vec3::Z), Vec3::X);
    }

    #[test]
    fn a_countersinks_side_turns_about_its_upper_edge() {
        let cone = |angle: f64, pocket: f64| HOLE.cone(12.0, angle.to_radians(), pocket);
        let right = cone(90.0, 0.0).expect("a cone");
        assert!(close(right.edge, v(14.0, 20.0, 10.0)), "{right:?}");
        assert!(close(right.apex, v(20.0, 20.0, 4.0)), "{right:?}");
        assert!((right.end - 3.0).abs() < 1e-9, "{right:?}");
        // Another angle, or a pocket for the head above: the edge keeps its place on the side.
        let sharp = cone(60.0, 0.0).expect("a cone");
        assert!(close(sharp.edge, right.edge) && sharp.apex.z < right.apex.z);
        let sunk = cone(90.0, 2.0).expect("a cone");
        assert!(close(sunk.edge, v(14.0, 20.0, 8.0)) && (sunk.end - 5.0).abs() < 1e-9);
        // The arc's ends are on the two sides, as far past the edge on both.
        let arc = right.arc(2.0);
        let past = 2.0 / 2f64.sqrt();
        assert!(close(arc[0], v(14.0 - past, 20.0, 10.0 + past)), "{arc:?}");
        assert!(
            close(arc[arc.len() - 1], v(26.0 + past, 20.0, 10.0 + past)),
            "{arc:?}"
        );
        // One as wide as the bore, or narrower, ends where it starts.
        let flush = HOLE.cone(6.0, 1.5, 0.0).expect("a cone");
        assert_eq!(flush.end, 0.0);
        for (top, angle) in [
            (12.0, 0.0),
            (12.0, 180.0),
            (12.0, f64::NAN),
            (f64::INFINITY, 90.0),
        ] {
            assert_eq!(
                HOLE.cone(top, f64::to_radians(angle), 0.0),
                None,
                "{top} {angle}"
            );
        }
    }
}

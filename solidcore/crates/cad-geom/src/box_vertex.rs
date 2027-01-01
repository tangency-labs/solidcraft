//! The vertex three straight beads run up to round the outside of a corner, as at a vertex of a box
//! made of plates set edge to edge: each bead lies in the corner two of the parts make, and each
//! part has one edge that ends its two beads. Where the beads meet when they run on past their
//! joints, the planes they are cut by there, and the flat facet through the points their toes end at.

use cad_values::{Plane, Vec2, Vec3};

use crate::about_line::{lean, off_line, turned_to};
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec3Geom;

pub mod cap;

/// Under this a length is nothing and two points are one (mm).
const SAME: f64 = 1e-6;
/// Under this sine two directions are one.
const PARALLEL: f64 = 1e-6;

/// A straight corner of two flat faces: a point on each, and for each the part it belongs to and its
/// unit normal, out of the part.
#[derive(Clone, Copy, Debug)]
pub struct CornerJoint {
    /// A point on each face.
    pub on: [Vec3; 2],
    /// Each face's part and its normal.
    pub faces: [(usize, Vec3); 2],
}

/// One face of a corner: its part, its normal, and the way up it from the corner.
type Side = (usize, Vec3, Vec3);

impl CornerJoint {
    /// The corner's line, a point and a unit direction, and its two sides.
    fn read(&self) -> Option<(Vec3, Vec3, [Side; 2])> {
        let ([p, q], [(part, n), (other, m)]) = (self.on, self.faces);
        let along = n.cross(m);
        if along.len() < PARALLEL {
            return None;
        }
        let up = |n: Vec3, m: Vec3| (m - n * n.dot(m)).normalized();
        let (first, second) = (up(n, m)?, up(m, n)?);
        let root = p + first * ((q - p).dot(m) / first.dot(m));
        Some((
            root,
            along.normalized()?,
            [(part, n, first), (other, m, second)],
        ))
    }

    /// Where the lines of this corner and `other` cross.
    #[must_use]
    pub fn crossing(&self, other: &Self) -> Option<Vec3> {
        let ((p, a, _), (q, b, _)) = (self.read()?, other.read()?);
        let across = a.cross(b);
        if across.len() < PARALLEL {
            return None;
        }
        let at = p + a * ((q - p).cross(b).dot(across) / across.len2());
        (off_line(at, q, b).len() <= SAME).then_some(at)
    }
}

/// One of the beads at a [`BoxVertex`].
#[derive(Clone, Copy, Debug)]
struct Run {
    /// The way it runs from the vertex.
    along: Vec3,
    /// The parts' edges its two toes come to, unit vectors from the vertex: the one it shares with the
    /// next bead, and the one it shares with the last.
    edges: [Vec3; 2],
    /// The sides those lie on.
    sides: [Side; 2],
    /// Whether the joint's second face is the one at the first edge.
    turned: bool,
}

/// The vertex of three corner joints of three parts' outsides, nothing in the space between the
/// parts' edges there.
#[derive(Clone, Copy, Debug)]
pub struct BoxVertex {
    /// Where the three joints meet.
    pub at: Vec3,
    runs: [Run; 3],
}

/// How one bead ends at a filled vertex.
#[derive(Clone, Copy, Debug)]
pub struct RunOn {
    /// How far before the vertex its section starts to reach all of the fill, its longest leg to spare
    /// for a face that stands proud.
    pub before: f64,
    /// How far past the vertex its last leg comes onto its face: 0 where the parts' edges are square to
    /// the joint.
    pub late: f64,
    /// The normals, out of the bead, of the planes through the vertex it meets the next and the last
    /// bead in when they run on.
    pub meets: [Vec3; 2],
    /// The normal, out of the bead, of the plane between the parts' two edges its joint ends in.
    pub end: Vec3,
}

/// One flat facet over a vertex, through the points the toes end at.
#[derive(Clone, Copy, Debug)]
pub struct Facet {
    /// Those points.
    pub corners: [Vec3; 3],
    /// Its plane, which looks at the vertex, and the corners counter-clockwise in it.
    pub plane: Plane,
    /// See `plane`.
    pub outline: [Vec2; 3],
    /// How far the vertex lies under it.
    pub throat: f64,
}

/// The fill of a [`BoxVertex`] between beads of given legs.
#[derive(Clone, Copy, Debug)]
pub struct VertexFill {
    /// Where the three beads' flat faces meet.
    pub meet: Vec3,
    /// How each bead ends, in the joints' order.
    pub runs: [RunOn; 3],
    /// The least distance from the vertex to a bead's flat face.
    pub throat: f64,
    /// Whether every two beads are each other's mirror image in the plane they meet in: raised and hollow
    /// faces then meet in one line there too.
    pub even: bool,
    /// The facet, where every two beads' toes end at one point.
    pub facet: Option<Facet>,
    /// Points inside the fill.
    pub inside: [Vec3; 5],
}

/// The edge of the part that the sides `x` and `y` of two joints belong to, as a unit vector from the
/// vertex to the toes on them.
fn edge(x: Side, y: Side) -> Option<Vec3> {
    let along = x.1.cross(y.1);
    if x.0 != y.0 || along.len() < PARALLEL {
        return None;
    }
    let edge = turned_to(along.normalized()?, x.2);
    (edge.dot(x.2) > PARALLEL && edge.dot(y.2) > PARALLEL).then_some(edge)
}

impl BoxVertex {
    /// The vertex the corners `joints` meet at round the outside of three parts. `None` where their lines
    /// do not cross in one point, or the beads in them do not end between the edges of three parts (runs
    /// that meet in an inside corner).
    #[must_use]
    pub fn of(joints: [CornerJoint; 3]) -> Option<Self> {
        let [a, b, c] = joints;
        let at = a.crossing(&b)?;
        let (a, b, c) = (a.read()?, b.read()?, c.read()?);
        if off_line(at, c.0, c.1).len() > SAME {
            return None;
        }
        let order = |[first, second]: [Side; 2], turned: bool| {
            if turned {
                [second, first]
            } else {
                [first, second]
            }
        };
        for turn in 0..8_u8 {
            let turned = [turn & 1 != 0, turn & 2 != 0, turn & 4 != 0];
            let [ta, tb, tc] = turned;
            let (sa, sb, sc) = (order(a.2, ta), order(b.2, tb), order(c.2, tc));
            let ([a0, a1], [b0, b1], [c0, c1]) = (sa, sb, sc);
            let (Some(ab), Some(bc), Some(ca)) = (edge(a0, b1), edge(b0, c1), edge(c0, a1)) else {
                continue;
            };
            let run = |along: Vec3, edges: [Vec3; 2], opposite: Vec3, sides, turned| {
                let [next, last] = edges;
                let across = next.cross(last);
                let (out, on) = (across.dot(opposite), across.dot(along));
                if out.abs() < PARALLEL || on.abs() < PARALLEL {
                    return None;
                }
                // the bead lies on the other side of its end than the vertex's space
                let along = if out * on > 0.0 { -along } else { along };
                Some(Run {
                    along,
                    edges,
                    sides,
                    turned,
                })
            };
            let runs = [
                run(a.1, [ab, ca], bc, sa, ta),
                run(b.1, [bc, ab], ca, sb, tb),
                run(c.1, [ca, bc], ab, sc, tc),
            ];
            if let [Some(a), Some(b), Some(c)] = runs {
                return Some(Self {
                    at,
                    runs: [a, b, c],
                });
            }
        }
        None
    }

    /// Whether `other` is the same place.
    #[must_use]
    pub fn same_place(&self, other: &Self) -> bool {
        self.at.dist(other.at) <= SAME
    }

    /// Where along its joint, from `root` along the unit vector `way`, the bead `run` has the vertex, and
    /// whether it runs on from there the way of `way`.
    #[must_use]
    pub fn place(&self, run: usize, root: Vec3, way: Vec3) -> Option<(f64, bool)> {
        let run = self.runs.get(run)?;
        Some(((self.at - root).dot(way), lean(run.along, way) > 0.0))
    }

    /// The fill between beads with the legs `legs`: for each joint, in the order of its faces, how far up
    /// each its toe is. `None` where the beads do not all three meet over the vertex: one so much larger
    /// than the others that they end against it.
    #[must_use]
    pub fn fill(&self, legs: [[f64; 2]; 3]) -> Option<VertexFill> {
        let [a, b, c] = self.runs;
        let [la, lb, lc] = legs;
        let (a, b, c) = (Bead::of(a, la)?, Bead::of(b, lb)?, Bead::of(c, lc)?);
        // the point on all three flat faces
        let det = a.normal.dot(b.normal.cross(c.normal));
        if det.abs() < PARALLEL {
            return None;
        }
        let meet = (b.normal.cross(c.normal) * a.throat
            + c.normal.cross(a.normal) * b.throat
            + a.normal.cross(b.normal) * c.throat)
            * (1.0 / det);
        let (ra, rb, rc) = (a.run_on(meet)?, b.run_on(meet)?, c.run_on(meet)?);
        let even = a.mirrors(&b, meet) && b.mirrors(&c, meet) && c.mirrors(&a, meet);
        let throat = a.throat.min(b.throat).min(c.throat);
        // (just under each bead's face, out of the plane it ends in)
        let under = |bead: &Bead| self.at + (bead.next + bead.last) * 0.45 + meet * 0.05;
        Some(VertexFill {
            meet: self.at + meet,
            runs: [ra, rb, rc],
            throat,
            even,
            facet: self.facet([&a, &b, &c], meet),
            inside: [
                self.at + meet * 0.5,
                self.at + meet * 0.98,
                under(&a),
                under(&b),
                under(&c),
            ],
        })
    }

    /// The facet over `beads`, which run on to `meet`.
    fn facet(&self, beads: [&Bead; 3], meet: Vec3) -> Option<Facet> {
        let [a, b, c] = beads;
        let one = |x: &Bead, y: &Bead| x.next.dist(y.last) <= SAME;
        if !(one(a, b) && one(b, c) && one(c, a)) {
            return None;
        }
        let inward = (b.next - a.next).cross(c.next - a.next).normalized()?;
        let (inward, corners) = if inward.dot(a.next) > 0.0 {
            (-inward, [a.next, c.next, b.next])
        } else {
            (inward, [a.next, b.next, c.next])
        };
        let throat = -inward.dot(a.next);
        if !(throat > SAME && -inward.dot(meet) > throat + SAME) {
            return None;
        }
        let corners = corners.map(|p| self.at + p);
        let plane = Plane::from_normal(self.at + a.next, inward)?;
        Some(Facet {
            corners,
            plane,
            outline: corners.map(|p| plane.to_local(p)),
            throat,
        })
    }
}

/// A [`Run`] with its legs: where its toes come to the parts' edges, from the vertex, and its flat face.
struct Bead {
    run: Run,
    next: Vec3,
    last: Vec3,
    /// Its section's toes, square to it.
    toes: [Vec3; 2],
    /// The flat face's unit normal, out of the bead, and how far from the vertex it lies.
    normal: Vec3,
    throat: f64,
}

impl Bead {
    fn of(run: Run, [first, second]: [f64; 2]) -> Option<Self> {
        let [next_leg, last_leg] = if run.turned {
            [second, first]
        } else {
            [first, second]
        };
        let ([next_edge, last_edge], [(_, _, next_way), (_, _, last_way)]) = (run.edges, run.sides);
        if !(next_leg > SAME && last_leg > SAME) {
            return None;
        }
        let next = next_edge * (next_leg / next_edge.dot(next_way));
        let last = last_edge * (last_leg / last_edge.dot(last_way));
        let normal = turned_to(run.along.cross(last - next).normalized()?, next);
        let throat = normal.dot(next);
        (throat > SAME).then_some(Self {
            run,
            next,
            last,
            toes: [next_way * next_leg, last_way * last_leg],
            normal,
            throat,
        })
    }

    /// How it ends where the three run on to `meet`. `None` where that is not over the vertex, between
    /// the parts' three edges.
    fn run_on(&self, meet: Vec3) -> Option<RunOn> {
        let along = self.run.along;
        let [next, last] = self.run.edges;
        let out = |normal: Vec3| Some(turned_to(normal.normalized()?, -along));
        let end = out(next.cross(last))?;
        // (each of its two faces has it on the outside)
        let over = |(_, normal, _): &Side| normal.dot(meet) > SAME;
        if !(end.dot(meet) > SAME && self.run.sides.iter().all(over)) {
            return None;
        }
        let meets = [out(next.cross(meet))?, out(last.cross(meet))?];
        let [by_next, by_last] = meets;
        // (the other edge on its side of each)
        if by_next.dot(last) > 0.0 || by_last.dot(next) > 0.0 {
            return None;
        }
        let places = [meet, self.next, self.last].map(|p| p.dot(along));
        let longest = self.toes.iter().map(|toe| toe.len()).fold(0.0, f64::max);
        Some(RunOn {
            before: longest - places.into_iter().fold(0.0, f64::min),
            late: self.next.dot(along).max(self.last.dot(along)).max(0.0),
            meets,
            end,
        })
    }

    /// Whether it is the mirror image of the `next` bead in the plane they meet in where they run on to
    /// `meet`.
    fn mirrors(&self, next: &Self, meet: Vec3) -> bool {
        let [edge, _] = self.run.edges;
        let Some(across) = edge.cross(meet).normalized() else {
            return false;
        };
        let image = |v: Vec3| v - across * (2.0 * v.dot(across));
        let ([mine, other], [their_other, theirs]) = (self.toes, next.toes);
        image(self.run.along).dist(next.run.along) <= PARALLEL
            && image(mine).dist(theirs) <= SAME
            && image(other).dist(their_other) <= SAME
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vec_geom::Vec2Geom;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// The three corners at the vertex of three plates set edge to edge: part 0's edge there runs along
    /// `c`, part 1's along `b`, part 2's along `a`, the joints along `x`, `y` and `z`.
    fn plates([x, y, z]: [Vec3; 3], [a, b, c]: [Vec3; 3]) -> [CornerJoint; 3] {
        // (a face's normal looks to the vertex's space, `towards` it)
        let face = |part: usize, along: Vec3, edge: Vec3, towards: Vec3| {
            let n = turned_to(along.cross(edge).normalized().unwrap(), towards);
            (along * 30.0 + edge * 4.0, (part, n))
        };
        let joint = |one: (Vec3, (usize, Vec3)), two: (Vec3, (usize, Vec3))| CornerJoint {
            on: [one.0, two.0],
            faces: [one.1, two.1],
        };
        [
            joint(face(0, x, c, b), face(1, x, b, c)),
            joint(face(0, y, c, a), face(2, y, a, c)),
            joint(face(1, z, b, a), face(2, z, a, b)),
        ]
    }

    /// Six times the volume between the vertex at the origin and the triangle `p`, `q`, `r`.
    fn six(p: Vec3, q: Vec3, r: Vec3) -> f64 {
        p.dot(q.cross(r)).abs()
    }

    const SQUARE: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

    /// A square box, legs L: the beads' faces meet at (L/2, L/2, L/2) out from the vertex, three pyramids
    /// of L x L/2 x L/2 x 1/3 between them, L^3 / 4; the facet cuts off L^3 / 6, L / root 3 thick.
    #[test]
    fn beads_of_one_size_meet_over_the_middle_of_a_square_vertex() {
        let out = SQUARE.map(|d| -d);
        let vertex = BoxVertex::of(plates(SQUARE, out)).unwrap();
        assert!(vertex.at.len() < 1e-12);
        let leg = 50.0_f64.sqrt();
        let fill = vertex.fill([[leg; 2]; 3]).unwrap();
        let half = -leg / 2.0;
        assert!(fill.meet.dist(v(half, half, half)) < 1e-9, "{fill:?}");
        assert!(fill.even && (fill.throat - 5.0).abs() < 1e-9);
        let facet = fill.facet.unwrap();
        assert!((facet.throat - leg / 3.0_f64.sqrt()).abs() < 1e-9);
        assert!((facet.plane.height(vertex.at) - facet.throat).abs() < 1e-9);
        let [o, s, t] = facet.outline;
        assert!((s - o).cross(t - o) > 0.0, "counter-clockwise");
        let [p, q, r] = facet.corners;
        let run_on = six(p, q, fill.meet) + six(q, r, fill.meet) + six(r, p, fill.meet);
        assert!((run_on / 6.0 - leg * leg * leg / 4.0).abs() < 1e-9);
        assert!((six(p, q, r) / 6.0 - leg * leg * leg / 6.0).abs() < 1e-9);
        for run in fill.runs {
            assert!((run.before - 1.5 * leg).abs() < 1e-9 && run.late == 0.0);
        }
        // the joint along x ends in the plane x = 0 and meets the others' beads in x = y and x = z
        let [x, ..] = fill.runs;
        assert!(x.end.dist(v(-1.0, 0.0, 0.0)) < 1e-12);
        let root = 0.5_f64.sqrt();
        for n in x.meets {
            let of = |w: Vec3| n.dist(w) < 1e-9;
            assert!(of(v(-root, root, 0.0)) || of(v(-root, 0.0, root)), "{n:?}");
        }
        assert_eq!(
            vertex.place(0, v(-3.0, 0.0, 0.0), SQUARE[0]),
            Some((3.0, true))
        );
    }

    /// Legs 8 and 6 in each joint: every bead's face crosses the middle line at m / 8 + m / 6 = 1,
    /// m = 24 / 7. The toes end at two points on each edge: no facet, and no two beads alike. Legs of 10
    /// beside two beads of 3 would meet at -2: the two small beads end against the large one.
    #[test]
    fn beads_of_other_sizes_meet_where_their_faces_do() {
        let vertex = BoxVertex::of(plates(SQUARE, SQUARE.map(|d| -d))).unwrap();
        let fill = vertex.fill([[8.0, 6.0], [6.0, 8.0], [8.0, 6.0]]).unwrap();
        let m = -24.0 / 7.0;
        assert!(fill.meet.dist(v(m, m, m)) < 1e-9, "{fill:?}");
        assert!(!fill.even && fill.facet.is_none());
        assert!((fill.throat - 4.8).abs() < 1e-9);
        assert!(vertex.fill([[10.0; 2], [3.0; 2], [3.0; 2]]).is_none());
    }

    /// Walls at 120 degrees in plan, cut square: their ends stand 60 degrees apart, the bottom's edge
    /// square to both. Legs 6: with a, b the walls' edges and c the bottom's, the faces meet at
    /// 3 a + 3 b + 1.5 c (1.5 x 3 + 1.5 = 6 on the bottom's beads, 3 x 3 = 9 = 6 x 1.5 on the upright one).
    #[test]
    fn a_vertex_that_is_not_square_is_filled_to_where_the_faces_meet() {
        let h = 0.75_f64.sqrt();
        let (y, a, b) = (v(-0.5, h, 0.0), v(-h, -0.5, 0.0), v(0.0, -1.0, 0.0));
        let c = v(0.0, 0.0, -1.0);
        let vertex = BoxVertex::of(plates([SQUARE[0], y, SQUARE[2]], [a, b, c])).unwrap();
        let fill = vertex.fill([[6.0; 2]; 3]).unwrap();
        assert!(fill.meet.dist(a * 3.0 + b * 3.0 + c * 1.5) < 1e-9);
        // (the upright bead's section is a sharper one than the bottom's)
        assert!(!fill.even && fill.facet.is_some());
        // a wall's end cut at a slant, 60 degrees to its joint: its leg of 6 comes onto it 6 / tan 60 late
        let slant = v(0.5, -h, 0.0);
        let vertex = BoxVertex::of(plates(SQUARE, [-SQUARE[0], slant, c])).unwrap();
        let [x, ..] = vertex.fill([[6.0; 2]; 3]).unwrap().runs;
        assert!((x.late - 6.0 / 3.0_f64.sqrt()).abs() < 1e-9, "{x:?}");
    }

    /// Three runs in the inside corner of the same box end against each other: no vertex to fill.
    #[test]
    fn an_inside_corner_is_no_vertex() {
        let [x, y, z] = SQUARE;
        let joint = |along: Vec3, one: (usize, Vec3), two: (usize, Vec3)| CornerJoint {
            on: [along * 30.0; 2],
            faces: [one, two],
        };
        let inside = [
            joint(x, (0, z), (1, y)),
            joint(y, (0, z), (2, x)),
            joint(z, (1, y), (2, x)),
        ];
        assert!(BoxVertex::of(inside).is_none());
    }
}

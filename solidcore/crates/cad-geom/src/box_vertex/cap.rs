//! The piece over a box's vertex between three beads that end there, given as its flat and round
//! faces: part of a ball through the beads' end arcs (a dome over raised faces, a dish over hollow
//! ones), or flat beads with toes run out that go on until they meet, the ridges they meet in and
//! the tip rounded.

use cad_values::{Plane, Vec3};

use super::{BoxVertex, SAME, VertexFill};
use crate::about_line::{lean, off_line, turned_to};
use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec3Geom;

/// Where a face or a round edge lies.
#[derive(Clone, Copy, Debug)]
pub struct Seat {
    /// A point on its axis; on a flat face any point of it.
    pub at: Vec3,
    /// Its unit axis; a flat face's normal.
    pub axis: Vec3,
    /// The unit way its angles count from, square to the axis.
    pub from: Vec3,
}

/// An edge's curve, from its first end to its second.
#[derive(Clone, Copy, Debug)]
pub enum CapCurve {
    /// Along the unit `way`, `long` far.
    Line {
        /// The unit way it runs.
        way: Vec3,
        /// Its length.
        long: f64,
    },
    /// Round the seat's axis, right-handed.
    Arc {
        /// Its centre and axis.
        seat: Seat,
        /// Its radius.
        radius: f64,
    },
}

/// The surface a face lies on.
#[derive(Clone, Copy, Debug)]
pub enum CapSurface {
    /// A plane.
    Flat(Seat),
    /// A cone that widens along its axis.
    Cone {
        /// A point on its axis, and the axis.
        seat: Seat,
        /// Its radius there.
        radius: f64,
        /// The angle between its axis and its side (radians).
        half_angle: f64,
    },
    /// A ball.
    Ball {
        /// Its centre.
        seat: Seat,
        /// Its radius.
        radius: f64,
    },
}

/// One face of a [`Cap`].
#[derive(Clone, Debug)]
pub struct CapFace {
    /// What it lies on.
    pub surface: CapSurface,
    /// Whether the surface's own normal (away from its axis or centre) looks out of the piece.
    pub outward: bool,
    /// Its edges in turn, counter-clockwise seen from outside, each with whether it runs forward.
    pub edges: Vec<(usize, bool)>,
}

/// A closed piece over a vertex, as its faces.
#[derive(Clone, Debug)]
pub struct Cap {
    /// The points its edges end at.
    pub points: Vec<Vec3>,
    /// Its edges: the points each runs from and to, and its curve.
    pub edges: Vec<([usize; 2], CapCurve)>,
    /// Its faces.
    pub faces: Vec<CapFace>,
    /// The least distance from the vertex to its outside.
    pub throat: f64,
}

/// Beads that run on until they meet, their ridges and tip rounded.
#[derive(Clone, Debug)]
pub struct Rounded {
    /// The piece over the vertex as far as the beads' faces are flat.
    pub cap: Cap,
    /// The planes it ends in towards the parts' edges, looking at the vertex: past each the two beads
    /// that meet there go on over their toes' run-outs. The first bead's next edge is at the first.
    pub floors: [Plane; 3],
}

/// The end of one bead square to it at the vertex, all from there: the points its toes end at, on
/// the edge it shares with the next bead and on the one it shares with the last.
struct End {
    along: Vec3,
    next: Vec3,
    last: Vec3,
    /// Its flat face's unit normal, out of the bead.
    normal: Vec3,
    /// The unit normal of its end, out of the piece over the vertex.
    back: Vec3,
}

/// Where the ridge between two beads begins to be rounded, at the run-out of their toes, and the
/// points beside it there. All from the vertex.
struct Ridge {
    start: Vec3,
    /// On the parts' edge, on the end of the bead it is the next edge of, and on the other bead's.
    foot: [Vec3; 3],
    floor: Vec3,
}

/// A piece in the making, its points from the vertex `at`.
struct Draft {
    at: Vec3,
    points: Vec<Vec3>,
    edges: Vec<([usize; 2], CapCurve)>,
    faces: Vec<CapFace>,
}

impl BoxVertex {
    /// The beads' ends at the vertex, in the joints' order. `None` where two toes do not end at one
    /// point, or a bead's end is not square to it (its section is no arc of a circle there).
    fn ends(&self, fill: &VertexFill) -> Option<[End; 3]> {
        let facet = fill.facet?;
        let inward = facet.plane.normal();
        let [a, b, c] = &self.runs;
        let [ra, rb, rc] = &fill.runs;
        let end = |run: &super::Run, back: Vec3| {
            let [next, last] = run
                .edges
                .map(|edge| edge * (-facet.throat / inward.dot(edge)));
            let normal = turned_to(run.along.cross(last - next).normalized()?, next);
            let square = [next, last]
                .iter()
                .all(|toe| lean(*toe, run.along).abs() <= SAME);
            square.then_some(End {
                along: run.along,
                next,
                last,
                normal,
                back,
            })
        };
        Some([end(a, -ra.end)?, end(b, -rb.end)?, end(c, -rc.end)?])
    }

    /// The part of one ball over the vertex between beads whose faces stand `rise` over the flat one in
    /// their middle (less than 0: hollow), each an arc of a circle: through the arcs they end in. `None`
    /// where no one ball goes through all three.
    #[must_use]
    pub fn ball(&self, fill: &VertexFill, rise: [f64; 3]) -> Option<Cap> {
        let ends = self.ends(fill)?;
        let [a, b, c] = &ends;
        let toes = [a.next, b.next, c.next];
        let [p, q, r] = toes;
        let crown = |end: &End, rise: f64| (end.next + end.last) * 0.5 + end.normal * rise;
        let [rise_a, rise_b, rise_c] = rise;
        let crowns = [crown(a, rise_a), crown(b, rise_b), crown(c, rise_c)];
        let out = -fill.facet?.plane.normal();
        // the ball through the toes and the first crown, then the other crowns on it
        let (u, v) = (q - p, r - p);
        let across = u.cross(v);
        let middle =
            p + (across.cross(u) * v.len2() + v.cross(across) * u.len2()) * (0.5 / across.len2());
        let [first, ..] = crowns;
        let up = 2.0 * out.dot(first - middle);
        if up.abs() <= SAME {
            return None;
        }
        let centre = middle + out * (((first - middle).len2() - (p - middle).len2()) / up);
        let radius = centre.dist(p);
        if crowns
            .iter()
            .any(|crown| (centre.dist(*crown) - radius).abs() > SAME)
        {
            return None;
        }
        // (a dome has the vertex inside its ball, a dish's ball begins at the toes)
        let dome = up > 0.0;
        let past_toe = |toe: &Vec3| centre.dot(*toe) > toe.len2();
        if (centre.len() < radius) != dome || toes.iter().any(|toe| past_toe(toe) == dome) {
            return None;
        }
        // (a high dome is thinnest at its rim)
        let throat = if dome && lean(centre, out) > 0.0 {
            fill.throat
        } else {
            (radius - centre.len()).abs()
        };

        let mut draft = Draft::new(self.at);
        let vertex = draft.point(Vec3::ZERO);
        let [ip, iq, ir] = toes.map(|toe| draft.point(toe));
        let rims = [(a, [ip, ir]), (b, [iq, ip]), (c, [ir, iq])];
        for ((end, [next, last]), crown) in rims.into_iter().zip(crowns) {
            draft.arc(
                [next, last],
                centre - end.back * centre.dot(end.back),
                crown,
            )?;
            draft.flat(end.back, &[vertex, next, last])?;
        }
        // (its angles count from the side away from the piece)
        let from = if dome { -out } else { out };
        let seat = draft.seat(centre, u.normalized()?, from);
        draft.face(CapSurface::Ball { seat, radius }, dome, out, &[ip, iq, ir])?;
        Some(draft.cap(throat))
    }

    /// The flat beads run on until they meet, their toes run out `run_out` over the parts: the tip they
    /// meet in rounded by a ball of `radius`, and each ridge from there by the cone that ball leaves
    /// towards the toes, down to nothing where the run-outs begin. `None` where the beads are not alike,
    /// or the ball does not fit between the run-outs.
    #[must_use]
    pub fn rounded(&self, fill: &VertexFill, run_out: f64, radius: f64) -> Option<Rounded> {
        let ends = self.ends(fill)?;
        if !(fill.even && run_out > SAME && radius > SAME && radius < fill.throat) {
            return None;
        }
        let meet = fill.meet - self.at;
        let centre = meet * (1.0 - radius / fill.throat);
        let ridge = |one: &End, two: &End| {
            let ways = [one.last - one.next, two.next - two.last].map(Vec3Geom::normalized);
            let [Some(way), Some(other)] = ways else {
                return None;
            };
            let up = meet - one.next;
            let share = run_out / up.dot(way);
            let start = one.next + up * share;
            let floor = turned_to(one.along.cross(two.along).normalized()?, one.next);
            let foot = one.next * (floor.dot(start) / floor.dot(one.next));
            // (the ball's point on the face lies past the run-outs, so its cones do not cross)
            let on_face = centre + one.normal * radius;
            let fits = share > 0.0
                && share < 1.0
                && start.dist(centre) > radius + SAME
                && lean(on_face - start, one.along) < -SAME;
            fits.then_some(Ridge {
                start,
                foot: [foot, one.next + way * run_out, two.last + other * run_out],
                floor,
            })
        };
        let [a, b, c] = &ends;
        let ridges = [ridge(a, b)?, ridge(b, c)?, ridge(c, a)?];

        let mut draft = Draft::new(self.at);
        let vertex = draft.point(Vec3::ZERO);
        let tips = [a, b, c].map(|end| draft.point(centre + end.normal * radius));
        let marks = ridges
            .each_ref()
            .map(|ridge| (draft.point(ridge.start), ridge.foot.map(|p| draft.point(p))));
        let ([ta, tb, tc], [ma, mb, mc]) = (tips, marks);
        for (end, tip, (start, [edge, near, _]), (past, [far_edge, _, far])) in
            [(a, ta, ma, mc), (b, tb, mb, ma), (c, tc, mc, mb)]
        {
            draft.flat(end.back, &[vertex, edge, near, far, far_edge])?;
            draft.flat(end.normal, &[near, start, tip, past, far])?;
        }
        let [ga, gb, gc] = &ridges;
        for (ridge, (start, [edge, near, far]), [one, two], [i, j]) in [
            (ga, ma, [a, b], [ta, tb]),
            (gb, mb, [b, c], [tb, tc]),
            (gc, mc, [c, a], [tc, ta]),
        ] {
            draft.flat(ridge.floor, &[edge, near, start, far])?;
            // the cone from the ridge's start that touches the ball, in a circle
            let long = ridge.start.dist(centre);
            let axis = (centre - ridge.start) * (1.0 / long);
            let ring = centre - axis * (radius * radius / long);
            let on_ring = [one, two].map(|end| centre + end.normal * radius);
            let [from, to] = on_ring;
            draft.arc([i, j], ring, from + to - ring)?;
            let out = off_line(one.normal + two.normal, Vec3::ZERO, axis).normalized()?;
            let cone = CapSurface::Cone {
                seat: draft.seat(ring, axis, -out),
                radius: ring.dist(from),
                half_angle: (radius / long).det_asin(),
            };
            draft.face(cone, true, out, &[start, i, j])?;
        }
        let out = meet.normalized()?;
        let axis = off_line(b.normal - a.normal, Vec3::ZERO, out).normalized()?;
        let seat = draft.seat(centre, axis, -out);
        draft.face(CapSurface::Ball { seat, radius }, true, out, &tips)?;
        let floor = |ridge: &Ridge| Plane::from_normal(self.at + ridge.start, -ridge.floor);
        Some(Rounded {
            cap: draft.cap(fill.throat),
            floors: [floor(ga)?, floor(gb)?, floor(gc)?],
        })
    }
}

impl Draft {
    fn new(at: Vec3) -> Self {
        Self {
            at,
            points: Vec::new(),
            edges: Vec::new(),
            faces: Vec::new(),
        }
    }

    fn point(&mut self, p: Vec3) -> usize {
        self.points.push(p);
        self.points.len() - 1
    }

    fn seat(&self, p: Vec3, axis: Vec3, from: Vec3) -> Seat {
        Seat {
            at: self.at + p,
            axis,
            from,
        }
    }

    /// An arc between two points round `centre`, by way of `through`.
    fn arc(&mut self, ends: [usize; 2], centre: Vec3, through: Vec3) -> Option<()> {
        let [start, _] = ends;
        let start = *self.points.get(start)? - centre;
        let axis = start.cross(through - centre).normalized()?;
        let seat = self.seat(centre, axis, start.normalized()?);
        let radius = start.len();
        self.edges.push((ends, CapCurve::Arc { seat, radius }));
        Some(())
    }

    /// A flat face looking `out`, round the points `around`.
    fn flat(&mut self, out: Vec3, around: &[usize]) -> Option<()> {
        let [first, second, ..] = around else {
            return None;
        };
        let (first, second) = (*self.points.get(*first)?, *self.points.get(*second)?);
        let seat = self.seat(first, out, (second - first).normalized()?);
        self.face(CapSurface::Flat(seat), true, out, around)
    }

    /// A face on `surface` looking `out` in its middle, round the points `around` in either order:
    /// along the edges there are between them, and straight ones for the others.
    fn face(
        &mut self,
        surface: CapSurface,
        outward: bool,
        out: Vec3,
        around: &[usize],
    ) -> Option<()> {
        let mut around = around.to_vec();
        let at: Vec<Vec3> = around
            .iter()
            .map(|&i| self.points.get(i).copied())
            .collect::<Option<_>>()?;
        let first = *at.first()?;
        let turn = at
            .iter()
            .zip(at.iter().skip(1))
            .fold(Vec3::ZERO, |sum, (p, q)| {
                sum + (*p - first).cross(*q - first)
            });
        if turn.dot(out) < 0.0 {
            around.reverse();
        }
        let mut edges = Vec::with_capacity(around.len());
        for (&i, &j) in around.iter().zip(around.iter().cycle().skip(1)) {
            let known = self
                .edges
                .iter()
                .position(|(ends, _)| *ends == [i, j] || *ends == [j, i]);
            if let Some(k) = known {
                edges.push((k, self.edges.get(k)?.0 == [i, j]));
                continue;
            }
            let along = *self.points.get(j)? - *self.points.get(i)?;
            let (way, long) = (along.normalized()?, along.len());
            self.edges.push(([i, j], CapCurve::Line { way, long }));
            edges.push((self.edges.len() - 1, true));
        }
        self.faces.push(CapFace {
            surface,
            outward,
            edges,
        });
        Some(())
    }

    fn cap(self, throat: f64) -> Cap {
        let at = self.at;
        Cap {
            points: self.points.into_iter().map(|p| at + p).collect(),
            edges: self.edges,
            faces: self.faces,
            throat,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::CornerJoint;
    use super::*;

    /// The vertex of a square box at (3, 2, 1), its joints along x, y and z, and the fill between beads
    /// of the legs `leg`.
    fn square(leg: f64) -> (BoxVertex, VertexFill) {
        let at = Vec3::new(3.0, 2.0, 1.0);
        let [x, y, z] = [Vec3::X, Vec3::Y, Vec3::Z];
        let joint = |along: Vec3, one: (usize, Vec3), two: (usize, Vec3)| CornerJoint {
            on: [at + along * 30.0; 2],
            faces: [one, two],
        };
        // (part 0 is the bottom under x and y, its ends looking out along -y and -x)
        let vertex = BoxVertex::of([
            joint(x, (0, -y), (1, -z)),
            joint(y, (0, -x), (2, -z)),
            joint(z, (1, -x), (2, -y)),
        ])
        .unwrap();
        (vertex, vertex.fill([[leg; 2]; 3]).unwrap())
    }

    /// Every edge ends one face forward and one backward, and lies on its curve at both ends.
    fn closed(cap: &Cap) {
        for (k, (ends, curve)) in cap.edges.iter().enumerate() {
            let uses: Vec<bool> = cap
                .faces
                .iter()
                .flat_map(|face| &face.edges)
                .filter(|(edge, _)| *edge == k)
                .map(|(_, forward)| *forward)
                .collect();
            assert!(
                uses == [true, false] || uses == [false, true],
                "{k} {uses:?}"
            );
            let [p, q] = ends.map(|i| cap.points[i]);
            match curve {
                CapCurve::Line { way, long } => assert!((p + *way * *long).dist(q) < 1e-9),
                CapCurve::Arc { seat, radius } => {
                    assert!((p.dist(seat.at) - radius).abs() < 1e-9);
                    assert!((q.dist(seat.at) - radius).abs() < 1e-9);
                    assert!((q - p).dot(seat.axis).abs() < 1e-9);
                    // (less than half a turn, right-handed from the start)
                    assert!((p - seat.at).cross(q - seat.at).dot(seat.axis) > 0.0);
                }
            }
        }
    }

    /// Throat 5, faces 1 high: arcs of radius (25 + 1) / 2 = 13 round (t, t) with t = (5 - 12) / root 2 =
    /// -4.9497 from the vertex, so a ball of root(169 + 24.5) = 13.9104 round (t, t, t), 13.9104 -
    /// 8.5732 = 5.3372 over the vertex.
    #[test]
    fn raised_ends_lie_on_one_ball() {
        let (vertex, fill) = square(50.0_f64.sqrt());
        let cap = vertex.ball(&fill, [1.0; 3]).unwrap();
        closed(&cap);
        assert_eq!(
            (cap.points.len(), cap.edges.len(), cap.faces.len()),
            (4, 6, 4)
        );
        assert!((cap.throat - 5.3372).abs() < 1e-4, "{}", cap.throat);
        let CapSurface::Ball { seat, radius } = cap.faces[3].surface else {
            panic!("{cap:?}")
        };
        assert!(cap.faces[3].outward && (radius - 193.5_f64.sqrt()).abs() < 1e-9);
        // (the vertex's space lies below the box, so t turns round)
        let t = 7.0 / 2.0_f64.sqrt();
        assert!(
            seat.at.dist(vertex.at + Vec3::new(t, t, t)) < 1e-9,
            "{seat:?}"
        );
        // beads of unlike faces, and flat ones, lie on none
        assert!(vertex.ball(&fill, [1.0, 1.0, 0.9]).is_none());
        assert!(vertex.ball(&fill, [0.0; 3]).is_none());
    }

    /// Throat 5 under faces 1 deep: legs 6 root 2, arcs of radius (36 + 1) / 2 = 18.5 round t = (6 + 17.5) /
    /// root 2 = 16.6170, a ball of root(342.25 + 276.125) = 24.8671, 28.7815 - 24.8671 = 3.9144 thick.
    #[test]
    fn hollow_ends_lie_on_one_ball() {
        let (vertex, fill) = square(72.0_f64.sqrt());
        let cap = vertex.ball(&fill, [-1.0; 3]).unwrap();
        closed(&cap);
        assert!((cap.throat - 3.9144).abs() < 1e-4, "{}", cap.throat);
        assert!(!cap.faces[3].outward);
    }

    /// Throat 5, toes run out 2, a ball of 2: its centre 3 / root 2 out along each axis, the ridges' rounding
    /// from (5 - 1) / root 2 = 2.8284 before the toe's 7.0711, at 5.6569 with 1.4142 to each side. A ball of 3 or
    /// more reaches the run-outs.
    #[test]
    fn ridges_are_rounded_down_to_nothing_at_the_run_outs() {
        let (vertex, fill) = square(50.0_f64.sqrt());
        let Rounded { cap, floors } = vertex.rounded(&fill, 2.0, 2.0).unwrap();
        closed(&cap);
        assert_eq!(
            (cap.points.len(), cap.edges.len(), cap.faces.len()),
            (16, 27, 13)
        );
        let root = 2.0_f64.sqrt();
        let centre = vertex.at - Vec3::new(1.0, 1.0, 1.0) * (3.0 / root);
        let mut cones = 0;
        for face in &cap.faces {
            let corners: Vec<Vec3> = face
                .edges
                .iter()
                .map(|&(k, forward)| cap.points[cap.edges[k].0[usize::from(!forward)]])
                .collect();
            match face.surface {
                CapSurface::Flat(seat) => {
                    // (every corner in its plane, the piece's middle under it)
                    let up = |p: Vec3| (p - seat.at).dot(seat.axis);
                    assert!(corners.iter().all(|p| up(*p).abs() < 1e-9), "{face:?}");
                    assert!(up(centre) < 0.0);
                }
                CapSurface::Cone {
                    seat,
                    radius,
                    half_angle,
                } => {
                    // (its side goes from nothing at the ridge's start to the ball)
                    let start = corners
                        .iter()
                        .find(|p| (p.dist(centre) - 2.0).abs() > 1e-6)
                        .unwrap();
                    let down = (seat.at - *start).dot(seat.axis);
                    assert!((radius / down - half_angle.det_tan()).abs() < 1e-9);
                    let far = (vertex.at - *start).len2();
                    assert!((far - (32.0 + 4.0)).abs() < 1e-9, "{far}");
                    cones += 1;
                }
                CapSurface::Ball { seat, radius } => {
                    assert!(seat.at.dist(centre) < 1e-9 && radius == 2.0);
                }
            }
        }
        assert_eq!(cones, 3);
        for floor in floors {
            assert!((floor.height(vertex.at) - 32.0_f64.sqrt()).abs() < 1e-9);
        }
        assert!(vertex.rounded(&fill, 2.0, 2.9).is_some());
        assert!(vertex.rounded(&fill, 2.0, 3.0).is_none());
        assert!(vertex.rounded(&fill, 0.0, 2.0).is_none());
    }
}

//! The bead round an outside corner of a standing part: where two roots end at the foot of an
//! upright edge of their wall, the two beads' end sections both stand in that edge
//! ([`crate::Corner`]), and the piece between them is a fan of such sections turned about the
//! edge, each leg on the seat as long as the beads' own. It is sewn from its faces like the beads:
//! its two flat ends are theirs, its seat face lies on the seat's own surface.

use cad_geom::about_line::{Swing, normal_towards, passing, slope, stepped};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, EdgeSpec, FaceSpec};

use crate::fit::{MOST_PIECES, fair, leg_edge, off_surface};
use crate::section::{Section, THIN, halves, profile};
use crate::stock::Part;
use crate::surf::Surf;
use crate::{Bead, Corner, Finish, Refusal, SNAP, Sewn, Size, Stats, shell};

/// How near (mm) a bead's end section must be to the corner to be the one that meets there.
const AT_CORNER: f64 = 0.05;
/// The fan's first pieces turn no more than this (radians).
const PIECE_TURN: f64 = 0.3;
/// The turn (radians) either side of a section its points' rates are read over.
const RATE_TURN: f64 = 1e-3;
/// The least and the most the walls may turn at the corner (radians: 3 and 165 degrees).
const LEAST_TURN: f64 = 0.05;
const MOST_FAN: f64 = 2.88;
/// The cosine of the steepest the seat may fall away from the upright edge at the corner (150
/// degrees): past that the bead there is a film.
const STEEPEST: f64 = -0.866;

/// One section of the fan: its seat toe and its face from the edge to that toe.
struct Rib {
    toe: Vec3,
    face: Vec<Vec3>,
}

/// What the fan's sections are read from: the foot of the upright edge, the way up it, the wall
/// toe on it, and the seat.
struct Fan<'a> {
    foot: Vec3,
    along: Vec3,
    top: Vec3,
    seat: &'a Surf,
    leg: f64,
    finish: Finish,
    strips: usize,
}

impl Fan<'_> {
    /// The section that stands in the edge and looks along `out` (a unit vector square to the
    /// edge), across the way `ahead` round it, its face `prouder` (mm) than asked.
    fn rib(&self, out: Vec3, ahead: Vec3, prouder: f64) -> Option<Rib> {
        let cut = self.seat.cut(self.foot, self.foot, ahead, out)?;
        let toe = cut.at(cut.chord(self.foot, self.leg, f64::INFINITY)?);
        let falls = slope(toe - self.foot, self.along)?;
        if falls < STEEPEST || falls > -STEEPEST {
            return None;
        }
        let long = (toe - self.top).len();
        let (rise, throat) = passing(self.top, toe, self.foot)?;
        // (as `Tracer::face` reads it, so that the fan's end sections are the beads' own)
        let sag = match self.finish {
            Finish::Flat => 0.0,
            Finish::Concave { depth } => -(depth.max(0.0).min(0.9 * throat).min((throat - THIN).max(0.0)).min(0.45 * long)),
            Finish::Convex { height } => height.max(0.0).min(0.45 * long),
            Finish::Halves(_) => 0.0,
        };
        let sag = (sag + prouder).min(0.45 * long);
        let face = match self.finish {
            Finish::Halves(sags) => halves(self.top, toe, rise, sags, [1.0; 2], sag, self.strips),
            _ => profile(self.top, toe, rise, sag, self.strips),
        };
        let clear = face.iter().skip(1).take(self.strips.saturating_sub(1)).all(|p| self.seat.off(*p) > 0.0);
        clear.then_some(Rib { toe, face })
    }
}

/// The piece that carries the beads `a` and `b` of one weld round the outside corner `at` of the
/// part they stand along, on face `seat_face` of `seat`; not yet cut off at the other parts. `Err`
/// says why there is none: the two beads are then as they are, open at the corner.
pub fn corner(seat: &Body, seat_face: usize, [a, b]: [&Sewn; 2], at: Vec3, way: &Corner, size: Size) -> Result<Sewn, Refusal> {
    let part = Part::new(seat);
    let surf = part.face(seat_face).surf.ok_or(Refusal::Face("seat"))?;
    // shortcut: no piece on a ball, a cone or a ring; upgrade with a fan of rows, as the beads' legs
    if surf.round() {
        return Err(Refusal::Layout("no corner piece is made yet on a ball, a cone, a dished head or an elbow"));
    }
    let end = |sewn: &Sewn| -> Option<Section> {
        let near = sewn.tips.iter().min_by(|p, q| (p.r - at).len().total_cmp(&(q.r - at).len()))?;
        ((near.r - at).len() <= AT_CORNER).then(|| near.clone())
    };
    let (Some(first), Some(last)) = (end(a), end(b)) else { return Err(Refusal::Layout("a bead stops short of the corner")) };
    let along = way.along;
    let tall = along * (size.legs[0] * way.lift);
    let stands = |s: &Section| {
        s.on == 0
            && s.wall.faces.len() == 1
            && s.seat.faces == [seat_face]
            && !s.seat.short()
            && (s.wall.toe() - s.r - tall).len() <= SNAP
            && (s.r - first.r).len() <= SNAP
    };
    if !stands(&first) || !stands(&last) {
        return Err(Refusal::Layout("a bead's end does not stand in the upright edge"));
    }
    let strips = first.face.len().saturating_sub(1);
    if strips == 0 || last.face.len() != first.face.len() {
        return Err(Refusal::Layout("the faces of the two beads differ"));
    }
    let (foot, top) = (first.r, first.wall.toe());
    let swing = Swing::between(along, first.seat.toe() - first.r, last.seat.toe() - last.r).ok_or(Refusal::Layout("a leg along the upright edge"))?;
    let turn = swing.angle;
    if !(LEAST_TURN..=MOST_FAN).contains(&turn.abs()) {
        return Err(Refusal::Layout("the walls turn too little or too far"));
    }
    let fan = Fan { foot, along, top, seat: &surf, leg: size.legs[1], finish: size.finish, strips };
    let rib = |angle: f64| {
        let u = (angle / turn).clamp(0.0, 1.0);
        fan.rib(swing.at(angle), swing.ahead(angle), first.prouder * (1.0 - u) + last.prouder * u)
    };

    // The largest coordinate and the curves' tolerance, as the beads have them.
    let far = [foot, top, first.seat.toe(), last.seat.toe()].iter().fold(1.0_f64, |m, p| m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs()));
    let tol = (4e-8 * far).min(2e-6);
    // The curves across the fan. Rail 0 runs straight across, a hair down the face from the edge,
    // and a flat face closes the tip above it: a ruled face that closes to a point is one the
    // sewing does not take.
    let below = |face: &[Vec3]| {
        let next = *face.get(1)?;
        stepped(top, next, THIN.min(0.25 * (next - top).len()))
    };
    let (Some(tip_a), Some(tip_b)) = (below(&first.face), below(&last.face)) else { return Err(Refusal::Layout("a face with no width")) };
    let steep = || Refusal::Layout("the seat falls or rises too steeply there");
    let mut n = ((turn.abs() / PIECE_TURN).ceil() as usize).max(2);
    let (rails, mid, mid_rates) = loop {
        let mut points: Vec<Vec<Vec3>> = vec![Vec::with_capacity(n + 1); strips + 1];
        let mut rates: Vec<Vec<Vec3>> = vec![Vec::with_capacity(n + 1); strips + 1];
        for j in 0..=n {
            let u = j as f64 / n as f64;
            let angle = turn * u;
            let step = RATE_TURN * turn.signum();
            let (before, after) = (rib(angle - step).ok_or_else(steep)?, rib(angle + step).ok_or_else(steep)?);
            let face = if j == 0 {
                first.face.clone()
            } else if j == n {
                last.face.clone()
            } else {
                rib(angle).ok_or_else(steep)?.face
            };
            for (q, (along, rate)) in points.iter_mut().zip(&mut rates).enumerate() {
                if q == 0 {
                    along.push(if j == n { tip_b } else { tip_a + (tip_b - tip_a) * u });
                    rate.push(tip_b - tip_a);
                } else if let (Some(p), Some(b), Some(f)) = (face.get(q), before.face.get(q), after.face.get(q)) {
                    along.push(*p);
                    rate.push(*f - *b);
                }
            }
        }
        let chains: Option<Vec<EdgeSpec>> = points.iter().zip(&rates).map(|(p, r)| fair(p, r, true)).collect();
        let chains = chains.ok_or(Refusal::Layout("a curve of fewer than two points"))?;
        let worst = chains.last().map_or(f64::INFINITY, |toe| off_surface(toe, &surf));
        if worst <= tol {
            // the fan reaches further than the beads beside it: past the seat's end it would hang in the air
            let held = |p: &Vec3| seat.face_within(*p, SNAP).ok().flatten().is_some();
            if points.last().is_some_and(|toes| !toes.iter().all(held)) {
                return Err(Refusal::Layout("the part under it ends within the corner"));
            }
            let at_mid = |rows: &[Vec<Vec3>]| -> Option<Vec<Vec3>> { rows.iter().map(|row| row.get(n / 2).copied()).collect() };
            let (Some(mid), Some(mid_rates)) = (at_mid(&points), at_mid(&rates)) else { return Err(Refusal::Layout("no middle section")) };
            break (chains, mid, mid_rates);
        }
        if 2 * n > MOST_PIECES {
            return Err(Refusal::Fit(worst));
        }
        n *= 2;
    };

    let no_area = || Refusal::Layout("a face of the corner has no area");
    let (Some(head), Some(toe)) = (rails.first(), rails.last()) else { return Err(Refusal::Layout("no curve")) };
    let leg = |s: &Section| leg_edge(&surf, s.r, s.tan, foot, s.seat.toe(), tol).ok_or(Refusal::Layout("a leg's edge across the corner"));
    let (leg_a, leg_b) = (leg(&first)?, leg(&last)?);
    let mut faces: Vec<FaceSpec> = Vec::with_capacity(strips + 4);
    // on the seat, between the two beads' legs
    let halfway = rib(0.5 * turn).ok_or_else(steep)?;
    let inside = surf.onto((foot + halfway.toe) * 0.5);
    faces.push(shell::stock_face(&surf, vec![leg_a.clone(), toe.clone(), leg_b.reversed()], inside).ok_or_else(no_area)?);
    // the two flat ends, on the beads' own
    let ends = [(&first, tip_a, &leg_a, swing.ahead(0.0) * -turn.signum()), (&last, tip_b, &leg_b, swing.ahead(turn) * turn.signum())];
    for (s, tip, leg, outward) in ends {
        let mut edges = vec![EdgeSpec::Line { a: foot, b: top }, EdgeSpec::Line { a: top, b: tip }];
        let mut here = tip;
        for p in s.face.iter().skip(1) {
            edges.push(EdgeSpec::Line { a: here, b: *p });
            here = *p;
        }
        edges.push(leg.reversed());
        faces.push(shell::cap(edges, outward).ok_or_else(no_area)?);
    }
    // the tip at the edge
    let outward = normal_towards(tip_a - top, tip_b - top, top - foot).ok_or_else(no_area)?;
    let tip = vec![EdgeSpec::Line { a: top, b: tip_a }, head.clone(), EdgeSpec::Line { a: tip_b, b: top }];
    faces.push(shell::cap(tip, outward).ok_or_else(no_area)?);
    // the bead's face, in the beads' own strips
    for (q, pair) in rails.windows(2).enumerate() {
        let ([rail, next], Some(&[p, s]), Some(&[dp, ds])) = (pair, mid.get(q..q + 2), mid_rates.get(q..q + 2)) else {
            return Err(Refusal::Layout("a strip's curve is missing"));
        };
        let probe = (p + s) * 0.5;
        let outward = normal_towards((dp + ds) * 0.5, s - p, probe - foot).ok_or_else(no_area)?;
        faces.push(shell::strip(rail, next, probe, outward).ok_or_else(no_area)?);
    }
    let body = solidcraft_kernel::sew(&faces).map_err(|e| Refusal::Sew(e.to_string()))?;
    let middle = halfway.face.get(strips / 2).copied().filter(|_| strips > 1).unwrap_or((top + halfway.toe) * 0.5);
    let mut samples: Vec<Vec3> = first.probes().into_iter().chain(last.probes()).collect();
    samples.extend([middle, (foot + middle) * 0.5, middle + (halfway.toe - middle) * 0.9, middle + (top - middle) * 0.9]);
    let stats = Stats { faces: faces.len(), ..Stats::default() };
    let bead = Bead { bodies: vec![body], notices: Vec::new(), stats, cut: Vec::new() };
    Ok(Sewn { bead, samples, roots: vec![foot], tips: Vec::new(), cells: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ends, Joint, fillet_sewn_ended};
    use cad_geom::det::DetMath;
    use solidcraft_kernel::bead::End;
    use solidcraft_kernel::{BoolOp, PointClass};

    /// The two parts, the four beads round the foot, and its four corners with where they are.
    struct Foot {
        post: Body,
        seat: Body,
        beads: Vec<Sewn>,
        turned: Vec<Sewn>,
        corners: Vec<Vec3>,
    }

    /// A post 40 x 40, its middle `off` to the side, standing on a round of radius `r` along y at
    /// z 0 (in a trough of that radius where `bore`), a3 all around it.
    fn round_foot(r: f64, bore: bool, off: f64, finish: Finish) -> Foot {
        let leg = 3.0 * std::f64::consts::SQRT_2;
        let size = Size { legs: [leg, leg], finish };
        let round = solidcraft_kernel::cylinder(Vec3::new(0.0, -100.0, 0.0), Vec3::Y, r, 200.0).unwrap();
        let block = |lo: [f64; 3], hi: [f64; 3]| solidcraft_kernel::box_solid(lo.into(), hi.into()).unwrap();
        let made = |a: &Body, b: &Body, op| solidcraft_kernel::boolean(a, b, op).unwrap().unwrap();
        let (seat, post) = if bore {
            let trough = made(&block([-80.0, -90.0, -80.0], [80.0, 90.0, 0.0]), &round, BoolOp::Cut);
            (trough, made(&block([off - 20.0, -20.0, -80.0], [off + 20.0, 20.0, 10.0]), &round, BoolOp::Intersect))
        } else {
            (round.clone(), made(&block([off - 20.0, -20.0, 0.0], [off + 20.0, 20.0, r + 40.0]), &round, BoolOp::Cut))
        };
        let sign = if bore { -1.0 } else { 1.0 };
        let foot = |x: f64, y: f64| Vec3::new(x, y, sign * (r * r - x * x).sqrt());
        let corners = vec![foot(off + 20.0, -20.0), foot(off + 20.0, 20.0), foot(off - 20.0, 20.0), foot(off - 20.0, -20.0)];
        // each corner's lift: one over the cosine of the slope there
        let way = |p: &Vec3| Corner { along: Vec3::Z, lift: r / p.z.abs() };
        // (a round side's middle lies half the way round, not half the way across)
        let half = 0.5 * (((off - 20.0) / r).det_asin() + ((off + 20.0) / r).det_asin());
        let middle = r * half.det_sin();
        let middles = [foot(off + 20.0, 0.0), foot(middle, 20.0), foot(off - 20.0, 0.0), foot(middle, -20.0)];
        let mut beads = Vec::new();
        for m in middles {
            let edge = (0..post.edge_count())
                .find(|&e| {
                    post.edge_curve(e).is_some_and(|c| {
                        let [a, b] = c.interval();
                        c.point(0.5 * (a + b)).is_some_and(|p| (p - m).len() < 1e-3)
                    })
                })
                .unwrap_or_else(|| panic!("r {r} bore {bore} off {off}: no foot edge at {m:?}"));
            let wall_face = post.topology().edge_faces(edge).into_iter().find(|&f| post.planar_face(f).is_some()).expect("its wall");
            let (_, seat_face) = seat.face_and_dist_at(m, 1e-3).expect("its seat");
            let curve = post.edge_curve(edge).unwrap();
            let tips = curve.interval().map(|t| curve.point(t).unwrap());
            let mut ends = Ends::both(End::Square);
            ends.shapes = [None; 2];
            ends.corners = tips.map(|t| corners.iter().find(|c| (**c - t).len() < 1e-6).map(way));
            assert!(ends.corners.iter().all(Option::is_some), "{tips:?}");
            let joint = Joint { wall: &post, wall_face, edge, seat: &seat, seat_face, others: &[] };
            beads.push(fillet_sewn_ended(&joint, size, &ends).unwrap_or_else(|e| panic!("r {r} bore {bore} off {off} {finish:?}: {e}")));
        }
        // corner k lies between bead k and the one before it
        let mut turned = Vec::new();
        for (k, c) in corners.iter().enumerate() {
            let (_, seat_face) = seat.face_and_dist_at(*c, 1e-3).unwrap();
            let pair = [&beads[(k + 3) % 4], &beads[k]];
            turned.push(
                corner(&seat, seat_face, pair, *c, &way(c), size).unwrap_or_else(|e| panic!("r {r} bore {bore} off {off} {finish:?}, {c:?}: {e}")),
            );
        }
        Foot { post, seat, beads, turned, corners }
    }

    /// The corner of a post on a round that ends 1.1 legs past it is made; where the round ends 0.9
    /// legs past it, short of the fan's reach of one leg, it is left open, with why.
    #[test]
    fn a_corner_past_the_seats_end_is_left_open_w143corner() {
        let leg = 3.0 * std::f64::consts::SQRT_2;
        let size = Size { legs: [leg, leg], finish: Finish::Flat };
        let Foot { beads, corners, .. } = round_foot(60.0, false, 0.0, Finish::Flat);
        // the corner at x 20, y 20, between the first two beads
        let at = corners[1];
        let way = Corner { along: Vec3::Z, lift: 60.0 / at.z };
        for (past, open) in [(1.1, false), (0.9, true)] {
            let seat = solidcraft_kernel::cylinder(Vec3::new(0.0, -100.0, 0.0), Vec3::Y, 60.0, 120.0 + past * leg).unwrap();
            let (_, seat_face) = seat.face_and_dist_at(at, 1e-3).unwrap();
            let why = corner(&seat, seat_face, [&beads[0], &beads[1]], at, &way, size).err();
            assert_eq!(why, open.then_some(Refusal::Layout("the part under it ends within the corner")), "{past} legs");
        }
    }

    /// All around a square post on a round (W143), centred and to the side (its corners on slopes
    /// that differ), in a trough, and as FT10 stands: the four beads and the four corners close the
    /// foot, each corner a sound solid in neither part, with nothing open round it or either side
    /// of the two sections it shares with its beads.
    #[test]
    fn a_post_on_a_round_has_its_four_corners_w143corner() {
        let faces = [Finish::Flat, Finish::Convex { height: 0.5 }, Finish::Concave { depth: 0.5 }];
        for (r, bore, off) in [(60.0, false, 0.0), (60.0, false, 12.0), (60.0, true, 0.0), (30.15, false, 0.0)] {
            for finish in faces {
                let what = format!("r {r} bore {bore} off {off} {finish:?}");
                let Foot { post, seat, beads, turned, corners } = round_foot(r, bore, off, finish);
                let all: Vec<&Body> = beads.iter().chain(&turned).flat_map(|s| &s.bead.bodies).collect();
                assert_eq!(all.len(), 8, "{what}: {:?}", beads.iter().map(|b| b.bead.notices.clone()).collect::<Vec<_>>());
                let inside = |b: &Body, p: Vec3| matches!(b.classify_point(p), Ok(PointClass::Inside));
                for (piece, c) in turned.iter().zip(&corners) {
                    let body = &piece.bead.bodies[0];
                    solidcraft_kernel::check_kept(body).unwrap_or_else(|e| panic!("{what}: {e}"));
                    // flat, a quarter cone 4.24 out and up to 5.67 high: 18.9 to 19.9 mm3
                    let v = body.volume_at(1e-6).unwrap();
                    let (least, most) = if finish == Finish::Flat { (18.0, 21.0) } else { (8.0, 38.0) };
                    assert!(v > least && v < most, "{what}: {v} mm3");
                    let (sx, sy) = ((c.x - off).signum(), c.y.signum());
                    for degrees in [0.0_f64, 0.01, 15.0, 30.0, 45.0, 60.0, 75.0, 89.99, 90.0] {
                        let (sin, cos) = degrees.to_radians().det_sin_cos();
                        let p = *c + Vec3::new(sx * cos, sy * sin, 0.0) * 0.8 + Vec3::Z * 1.6;
                        // (on a shared section: a hair to either side of it)
                        let near = [p, p - Vec3::X * (0.01 * sx), p - Vec3::Y * (0.01 * sy)];
                        assert!(near.iter().any(|p| all.iter().any(|b| inside(b, *p))), "{what}: open {degrees} degrees round {c:?}");
                        assert!(!inside(&post, p) && !inside(&seat, p));
                    }
                    for part in [&post, &seat] {
                        let shared = solidcraft_kernel::boolean(body, part, BoolOp::Intersect).unwrap_or_else(|e| panic!("{what}: {e}"));
                        let v = shared.map_or(0.0, |b| b.volume_at(1e-6).unwrap());
                        assert!(v < 1e-2, "{what}: {v} mm3 in a part");
                    }
                }
            }
        }
    }
}

//! Where the toe of a finished bead has nothing under it: over a notch, a slot or a hole in the face it lies on,
//! or past a corner cut off that face. An opening under a toe that leaves the joint itself whole does not change
//! the weld: the bead runs on at its size and the user is told where, once a weld (AlexanderMech, 24 Dec).
//!
//! Read from the beads themselves, whichever builder laid them: each edge of a bead that lies on a part's flat or
//! round face is cut where an edge of the part crosses it, so no opening between two places is missed.
//! shortcut: toes on planes and cylinders; upgrade when one on a cone or a freeform face is found to hang over.

use cad_geom::track::{self, Skin};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, FaceSurface, PointClass, face_surface, map_on_threads};

use super::direct::BESIDE;
use super::{BuiltWeld, END_FIT, TOUCH, WeldNotice, arr, boxes_beyond, dot, run_length, vadd, vscale, vsub, vunit};
use crate::weld::WeldSettings;

type P3 = [f64; 3];

/// The shortest stretch of a toe told of (mm), a straight joint's own least.
const LEAST: f64 = 0.1;
/// How far in from a toe (mm), in turn, the bead is looked for over the face, and how high over it: a blended toe
/// leaves the face slowly.
const IN: [f64; 4] = [0.1, 0.5, 1.0, 2.0];
const OVER: f64 = 0.01;
/// How far off square (a cosine, 1 degree) a face still stands straight up off another.
const SQUARE: f64 = 0.017_45;

/// A place where a toe hangs over an opening of a part.
struct Spot {
    skin: Skin,
    at: [f64; 2],
}

impl Spot {
    fn point(&self) -> P3 {
        self.skin.at(self.at)
    }
}

/// Tells once where the toes of `built`'s beads hang over openings in `parts`. (That a hole lies under a bead, at its
/// toe or not, is told of its joint and its part besides, a code `weld.status` gives: [`in_words`].)
pub(super) fn told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    // (an edge weld lies on its plates' ends, a layer inside its face: neither has a toe out on a face)
    if !matches!(s.weld_type.as_str(), "fillet" | "tack") {
        return;
    }
    // (a side built as a weld of its own has told of its own: read again here with the other side's)
    built.notices.retain(|n| !by_place(n));
    let _span = solidcraft_profile::span("weld", "toe_openings");
    let bodies: Vec<&Body> = parts.iter().map(|(_, body)| *body).collect();
    let deep = s.size.get("s").copied().unwrap_or(0.0);
    let bridged = built.notices.iter().any(tells_gap);
    let mut spots: Vec<Spot> = Vec::new();
    // (each bead is read by itself, side by side: a weld in passes has dozens; the places in the beads' order)
    let read = map_on_threads(&built.bodies, 16, |bead| hanging(bead, &bodies, deep, bridged));
    for spot in read.into_iter().flatten().flatten() {
        if !spots.iter().any(|other| one_opening(&bodies, other, spot.point())) {
            spots.push(spot);
        }
    }
    if spots.is_empty() {
        return;
    }
    let places: Vec<String> = spots
        .iter()
        .map(|spot| {
            // (no -0.0; each with its unit, which is what a design in inches turns the three by)
            let [x, y, z] = spot.point().map(|v| (10.0 * v).round() / 10.0 + 0.0);
            format!("x {x:.1} mm, y {y:.1} mm, z {z:.1} mm")
        })
        .collect();
    built.notices.push(WeldNotice::Curved(format!("{RUNS_ON} {}.", places.join("; "))));
}

/// How the notice starts; the places follow.
pub(super) const RUNS_ON: &str = "The bead runs on at its size where its toe has nothing under it (a notch, a hole or the end of the face). Look at";

/// Whether `n` is the notice [`told`] gives, with the places.
fn by_place(n: &WeldNotice) -> bool {
    matches!(n, WeldNotice::Curved(text) if text.starts_with(RUNS_ON))
}

/// Whether `n` tells of a gap at the joint, with its size.
fn tells_gap(n: &WeldNotice) -> bool {
    matches!(
        n,
        WeldNotice::Tack(crate::weld_tack::TackNotice::Gap { .. }) | WeldNotice::FilletApart(crate::weld_fillet_apart::FilletNotice::Gap { .. })
    )
}

/// The builder's `notices` as text, each thing told once: that a hole lies under a bead's toe, of its joint and part,
/// only where no notice gives the places.
pub fn in_words(notices: &[WeldNotice]) -> Vec<String> {
    let placed = notices.iter().any(by_place);
    let hole =
        |n: &WeldNotice| matches!(n, WeldNotice::HoleUnderToe { .. } | WeldNotice::Fillet(crate::weld_fillet::FilletNotice::HoleUnderToe { .. }));
    notices.iter().filter(|n| !(placed && hole(n))).map(ToString::to_string).filter(|text| !text.is_empty()).collect()
}

/// Which of `points` lie in the air: on none of `bodies` and in none.
pub(super) fn in_air(bodies: &[&Body], points: &[P3]) -> Vec<bool> {
    let asked: Vec<Vec3> = points.iter().map(|&p| p.into()).collect();
    let mut air = vec![true; asked.len()];
    for body in bodies {
        if !air.contains(&true) {
            break;
        }
        // (a part holds no place outside its box, which is kept with it: in a design of a thousand bodies asking each
        // of them took more than a second a weld)
        let room = body.exact_bounds().ok().map(|b| b.inflated(2.0 * TOUCH));
        let within = |p: &Vec3| room.is_none_or(|b| b.contains(*p));
        let left: Vec<usize> = air.iter().zip(&asked).enumerate().filter(|(_, (air, p))| **air && within(p)).map(|(k, _)| k).collect();
        let points: Vec<Vec3> = left.iter().filter_map(|&k| asked.get(k)).copied().collect();
        if points.is_empty() {
            continue;
        }
        // (a part that gives no answer is taken to lie there: nothing is told)
        let on = body.points_within_faces(&points, TOUCH).ok().filter(|on| on.len() == points.len());
        let on_it = |at: usize| on.as_ref().is_none_or(|on| on.get(at) != Some(&false));
        let off: Vec<Vec3> = points.iter().enumerate().filter(|(at, _)| !on_it(*at)).map(|(_, p)| *p).collect();
        // (in one call: a call makes the part's search structures again, whatever it asks. One place that cannot be
        // told fails them all: then each by itself)
        let classes = body.classify_points(&off).ok().filter(|classes| classes.len() == off.len());
        let mut classes = classes.into_iter().flatten();
        for (at, (&k, p)) in left.iter().zip(&points).enumerate() {
            let held = on_it(at) || classes.next().or_else(|| body.classify_point(*p).ok()) != Some(PointClass::Outside);
            if let Some(air) = air.get_mut(k) {
                *air = !held;
            }
        }
    }
    air
}

/// The flat or round skin of face `face` of `body`.
pub(super) fn skin(body: &Body, face: usize) -> Option<Skin> {
    match face_surface(body, face)? {
        FaceSurface::Plane { normal, point } => Skin::new(arr(point), arr(normal.vec()), None),
        FaceSurface::Cylinder { origin, axis, radius } => Skin::new(arr(origin), arr(axis.vec()), Some(radius)),
        _ => None,
    }
}

/// Whether `a` and the point `b` lie over one opening: nothing of a part lies on the straight line between them on the
/// skin of `a`. (`b` may lie on the opening's rim: the line is asked up to just short of it.)
fn one_opening(bodies: &[&Body], a: &Spot, b: P3) -> bool {
    let [u, v, off] = a.skin.place(b);
    if off.abs() > TOUCH {
        return false;
    }
    const STEPS: u32 = 16;
    let line = [a.at, [u, v]];
    let long = (track::length(&line) - BESIDE).max(0.0);
    let between = |k: u32| track::along(&line, long * f64::from(k) / f64::from(STEPS)).map(|(at, _)| a.skin.at(at));
    in_air(bodies, &(0..=STEPS).filter_map(between).collect::<Vec<P3>>()).into_iter().all(|air| air)
}

/// Whether `spot`, in the air beside `bodies`, lies in the root gap of the bead's own joint: the bead lies on two parts and
/// no third (`along`: places on its edges), and the place straight between the nearest one of each on its skin, with
/// nothing else there. A tack's end lies so. (A gap between two plates of the floor is an opening: the bead lies on the
/// wall as well.)
fn in_gap(bodies: &[&Body], along: &[P3], spot: &Spot) -> bool {
    let p = spot.point();
    let along: Vec<Vec3> = along.iter().map(|&q| q.into()).collect();
    let on: Vec<&Body> = bodies.iter().copied().filter(|body| body.points_within_faces(&along, TOUCH).is_ok_and(|on| on.contains(&true))).collect();
    let &[a, b] = on.as_slice() else { return false };
    let nearest = |body: &Body| {
        let (_, face) = body.nearest_face(p.into())?;
        body.closest_to_point(&[face], &[], p).ok().flatten()
    };
    let (Some(a), Some(b)) = (nearest(a), nearest(b)) else { return false };
    run_length([a.to, b.to]) > a.distance + b.distance - TOUCH && [a.to, b.to].into_iter().all(|at| one_opening(bodies, spot, at))
}

/// An edge of a bead drawn on a part's skin, and the place in [`hanging`]'s list of the parts' edges on that skin.
struct Drawn {
    edge: usize,
    part: usize,
    skin: Skin,
    line: Vec<[f64; 2]>,
    across: usize,
}

/// The places where a toe of `bead`, its root `deep` into the parts, hangs over an opening that ends short of the joint.
/// `bridged`: the user is told of a gap at the joint.
fn hanging(bead: &Body, bodies: &[&Body], deep: f64, bridged: bool) -> Vec<Spot> {
    let near: Vec<(usize, &Body)> = bodies.iter().copied().enumerate().filter(|(_, body)| !boxes_beyond(bead, body, TOUCH)).collect();
    let beside: Vec<&Body> = near.iter().map(|(_, body)| *body).collect();
    let lines = |body: &Body| -> Vec<(Vec<u32>, Vec<P3>)> {
        body.edge_faces_and_points().into_iter().map(|(faces, points)| (faces, points.into_iter().map(arr).collect())).collect()
    };
    let edges = lines(bead);
    // (of every part beside it: one may lie over another's opening)
    let own: Vec<Vec<P3>> = beside.iter().flat_map(|body| lines(body)).map(|(_, points)| points).collect();
    let mut drawn: Vec<Drawn> = Vec::new();
    let mut acrosses: Vec<Vec<Vec<[f64; 2]>>> = Vec::new();
    // each toe in pieces between the part's edges that cross it: which one, the piece's middle and the way on there, how long
    let mut middles: Vec<(usize, [f64; 2], [f64; 2], f64)> = Vec::new();
    for (part, body) in near {
        for skin in (0..body.face_count()).filter_map(|face| skin(body, face)) {
            // (a skin the part has in several faces once)
            let on: Vec<(usize, Vec<[f64; 2]>)> = edges
                .iter()
                .enumerate()
                .filter(|(edge, _)| !drawn.iter().any(|d| d.edge == *edge && d.part == part && alike(&d.skin, &skin)))
                .filter_map(|(edge, (_, points))| Some((edge, skin.drawn(points, END_FIT)?)))
                .collect();
            if on.is_empty() {
                continue;
            }
            let across: Vec<Vec<[f64; 2]>> = own.iter().filter_map(|points| skin.drawn(points, END_FIT)).collect();
            for (edge, line) in on {
                let ends = [0.0, track::length(&line)];
                for [from, to] in track::pieces(track::crossed(&line, &across, skin.turn(), TOUCH), Some(ends), LEAST) {
                    if to - from > LEAST
                        && let Some((at, way)) = track::along(&line, 0.5 * (from + to))
                    {
                        middles.push((drawn.len(), at, way, to - from));
                    }
                }
                drawn.push(Drawn { edge, part, skin, line, across: acrosses.len() });
            }
            acrosses.push(across);
        }
    }
    // (the longest first: of several over one opening it is the one told)
    middles.sort_by(|a, b| b.3.total_cmp(&a.3));
    let asked: Vec<P3> = middles.iter().filter_map(|&(k, at, ..)| Some(drawn.get(k)?.skin.at(at))).collect();
    let air = in_air(&beside, &asked);
    let open = middles.iter().zip(air).filter(|(_, air)| *air).filter_map(|(&(k, at, way, _), _)| Some((drawn.get(k)?, at, way)));
    let open: Vec<(&Drawn, [f64; 2], [f64; 2])> = open.collect();
    // (each place asks the bead and the parts several times, by itself: side by side, told in the same order)
    let told = map_on_threads(&open, 16, |&(on, at, way)| {
        if edges.get(on.edge).is_some_and(|(faces, _)| at_end(bead, faces, &on.skin, at)) {
            return None;
        }
        let (inward, long) = laid(bead, &on.skin, at, way)?;
        if runs_through(bead, &on.skin, at, inward, None, deep) {
            return None;
        }
        // (the root itself, with the bead over a skin at an angle to this one there: an opening right through the
        // joint that the bead is meant to run over, a slit)
        let root = drawn.iter().filter(|other| other.edge == on.edge && !alike(&other.skin, &on.skin)).any(|other| {
            track::along(&other.line, 0.5 * track::length(&other.line)).is_some_and(|(at, way)| laid(bead, &other.skin, at, way).is_some())
        });
        // (nor where the opening goes on to the joint: a part is there again somewhere from the toe to the joint, which
        // across a gap lies past the part's foot: from how far in)
        let whole = || {
            let foot = long - BESIDE;
            let line = [at, [at[0] + inward[0] * foot, at[1] + inward[1] * foot]];
            let cuts = track::crossed(&line, acrosses.get(on.across)?, on.skin.turn(), TOUCH);
            let pieces: Vec<[f64; 2]> = track::pieces(cuts, Some([0.0, foot]), LEAST).into_iter().chain([[foot; 2]]).collect();
            let middle = |[from, to]: &[f64; 2]| Some(on.skin.at(track::along(&line, 0.5 * (from + to))?.0));
            let asked = pieces.iter().map(middle).collect::<Option<Vec<P3>>>()?;
            pieces.iter().zip(in_air(&beside, &asked)).find(|(_, air)| !air).map(|([from, _], _)| *from)
        };
        let spot = Spot { skin: on.skin, at };
        let open = if root || long <= BESIDE { None } else { whole() }?;
        let own = runs_through(bead, &on.skin, at, inward, Some(open), deep) || (bridged && in_gap(&beside, &asked, &spot));
        (!own).then_some(spot)
    });
    told.into_iter().flatten().flatten().collect()
}

/// Whether the edge between `faces` of `bead`, at the place `at` on `skin`, is one of a square end's and not of a toe: the
/// bead stands straight up off the skin there. So it does all along the end of a bead that lies against another part's
/// side, over a low part's top or beside a narrow one too. (A crown may leave a skin squarely as well, but bows over it.)
pub(super) fn at_end(bead: &Body, faces: &[u32], skin: &Skin, at: [f64; 2]) -> bool {
    let (p, n) = (skin.at(at), skin.off(at));
    let mut beyond = faces.iter().map(|&f| f as usize).filter(|&f| !self::skin(bead, f).is_some_and(|own| alike(&own, skin)));
    beyond.any(|f| match face_surface(bead, f) {
        Some(FaceSurface::Cylinder { axis, .. }) => dot(arr(axis.vec()), n).abs() > 1.0 - SQUARE,
        _ => bead.face_normal_at(f, p.into()).ok().flatten().is_some_and(|m| dot(arr(m), n).abs() < SQUARE),
    })
}

/// Whether the bead goes on past the end of `skin` at the place `at` there, on its edge between `faces`: the face beyond looks back at the skin.
/// So it does round the corner of a wall that leans, where the bead's one face climbs the corner's edge from the one side's height to the
/// other's (W244). At a toe along a plate's end the bead's face goes back over the plate, and looks away from it.
pub(super) fn past_end(bead: &Body, faces: &[u32], skin: &Skin, at: [f64; 2]) -> bool {
    let (p, n) = (skin.at(at), skin.off(at));
    let mut beyond = faces.iter().map(|&f| f as usize).filter(|&f| !self::skin(bead, f).is_some_and(|own| alike(&own, skin)));
    beyond.any(|f| bead.face_normal_at(f, p.into()).ok().flatten().is_some_and(|m| dot(arr(m), n) < -SQUARE))
}

/// Whether the bead goes on through `skin` beside the place `at` on one of its edges, from which it lies `inward`: a seam
/// between two sides of a bead round a corner, in line with the next wall but past its end, is no toe. A root `deep`
/// into the part is not taken for that. `open`: how far in a part is there again; the bead is then looked for half way
/// there, where a corner's crown stands a step over the lower side's: the bead lies on itself there.
/// Where the kernel does not tell on which side of the bead a place just off the skin lies, the skin's own place says it:
/// under a toe the bead ends on the skin, in a seam none of its faces is near.
pub(super) fn runs_through(bead: &Body, skin: &Skin, at: [f64; 2], inward: [f64; 2], open: Option<f64>, deep: f64) -> bool {
    let holds = |far: f64, height: f64| {
        let to = [at[0] + inward[0] * far, at[1] + inward[1] * far];
        bead.contains(vadd(skin.at(to), vscale(skin.off(to), height)).into())
    };
    let through = IN.into_iter().find_map(|far| {
        let side = [1.0_f64, -1.0].into_iter().find(|side| holds(far, side * OVER))?;
        let far = open.map_or(far, |open| 0.5 * open);
        let inside = || {
            let place = skin.at([at[0] + inward[0] * far, at[1] + inward[1] * far]);
            deep == 0.0 && bead.points_within_faces(&[place.into()], 2.0 * OVER).is_ok_and(|on| on == [false])
        };
        Some(holds(far, -side * (deep + 2.0 * OVER)) || inside())
    });
    through == Some(true)
}

/// Whether two skins are one.
pub(super) fn alike(a: &Skin, b: &Skin) -> bool {
    [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].into_iter().all(|at| a.place(b.at(at))[2].abs() <= END_FIT) && (a.turn() - b.turn()).abs() <= END_FIT
}

/// Which of `points` lie outside `bead`, asked in one call: a call makes the bead's search structures again, whatever it
/// asks. None where it cannot tell one of them.
fn outside(bead: &Body, points: &[P3]) -> Vec<bool> {
    let asked: Vec<Vec3> = points.iter().map(|&p| p.into()).collect();
    match bead.classify_points(&asked) {
        Ok(found) => found.iter().map(|class| matches!(class, PointClass::Outside)).collect(),
        Err(_) => vec![false; points.len()],
    }
}

/// Which way over `skin` the bead lies from the place `at` on one of its edges, which runs `way` there, and how
/// far. `None` where the bead does not lie on the skin beside it.
pub(super) fn laid(bead: &Body, skin: &Skin, at: [f64; 2], way: [f64; 2]) -> Option<([f64; 2], f64)> {
    // (a bead lies inside a round skin where that is a bore)
    let heights: &[f64] = if skin.turn() > 0.0 { &[OVER, -OVER] } else { &[OVER] };
    let to = |inward: [f64; 2], far: f64| [at[0] + inward[0] * far, at[1] + inward[1] * far];
    let mut asked: Vec<([f64; 2], f64, P3)> = Vec::new();
    for inward in [[-way[1], way[0]], [way[1], -way[0]]] {
        for &height in heights {
            asked.extend(IN.map(|far| (inward, far, vadd(skin.at(to(inward, far)), vscale(skin.off(to(inward, far)), height)))));
        }
    }
    // (most edges asked have no bead beside them on the skin: said by the one call; the first place left is asked by itself)
    let out = outside(bead, &asked.iter().map(|&(.., over)| over).collect::<Vec<P3>>());
    let held = asked.iter().zip(out).find(|((.., over), out)| !*out && bead.contains((*over).into()));
    let (&(inward, far, over), _) = held?;
    // on to where the bead ends, straight on from there
    let ahead = vunit(vsub(skin.at(to(inward, far + 0.1)), skin.at(to(inward, far))))?;
    let hits = bead.face_hits_by_ray(over, ahead).ok()?;
    let long = hits.iter().map(|hit| hit.distance).filter(|d| *d > 1e-6).fold(f64::INFINITY, f64::min);
    long.is_finite().then_some((inward, far + long))
}

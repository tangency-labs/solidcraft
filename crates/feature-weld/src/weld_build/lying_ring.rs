//! A fillet along a round ring lying on a flat face (#24180 B19-13, a wire ring on a plate as a guard):
//! the bead beside a round bar lying there ([`super::lying_run`]) carried round the ring's axis, outside
//! it or inside, its legs from the corner under the wire's widest point, out along the face and up the
//! wire's side, the groove under that corner filled.
//!
//! Not here: a bent rod that does not close, a ring off its face or tilted on it, a wire that is not
//! round.

use std::f64::consts::{SQRT_2, TAU};

use cad_geom::det::DetMath;
use cad_geom::profile::Seg2Geom as _;
use cad_geom::track::Track;
use cad_geom::vec_geom::Vec2Geom as _;
use solidcraft_kernel::api::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, FaceSurface, face_surface, revolve};

use super::{
    BLEND_OVERLAP, BuiltWeld, Picked, ROOT_GAP, Result, TOUCH, WeldBuildRefusal, WeldNotice, all_touch, arr, boxes_beyond, comes_out, cross, deep,
    direct, dot, end_shapes, faced_section, fillet_faces, fillet_size, keep_clear, picked_as_saved, ring_feet, rotate_about_m, row_of, sections_told,
    vadd, vscale, vsub, vunit, wants_passes,
};
use crate::weld::WeldSettings;
use crate::weld_fillet::{FilletFace, FilletSize, PlacedSection, row_round};
use crate::weld_groove::MARK_HEIGHT;

type P3 = [f64; 3];

const NO_ROOM: WeldBuildRefusal =
    WeldBuildRefusal::WrongJoint("no fillet fits on this side of the ring: the flat face ends beside it, or the ring is too narrow inside");

/// A ring lying on a flat face.
pub(super) struct Lying {
    /// The ring's part and the flat face's.
    parts: [usize; 2],
    /// The way up off the face, and the point on it under the ring's middle.
    n: P3,
    foot: P3,
    /// The radius of the wire's middle line, and the wire's.
    major: f64,
    minor: f64,
    /// 1 for a bead outside the ring, -1 inside.
    side: f64,
    /// The unit way out from the ring's middle to where its lengths start.
    start: P3,
}

/// The ring's skin picked by its face: its middle, its axis, and the radii of the wire's middle line and
/// of the wire.
fn torus(p: &Picked, parts: &[(&str, &Body)]) -> Option<(P3, P3, f64, f64)> {
    match face_surface(parts.get(p.part)?.1, p.index).filter(|_| !p.edge)? {
        FaceSurface::Torus { center, axis, major, minor } => Some((arr(center), arr(axis.vec()), major, minor)),
        _ => None,
    }
}

/// The rings the picks name, each picked on its wire, with the flat face it lies on picked or not. `None`
/// where the picks name anything else.
pub(super) fn found(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<Lying>> {
    let (wires, faces): (Vec<&Picked>, Vec<&Picked>) = line.iter().partition(|p| torus(p, parts).is_some());
    if wires.is_empty() || faces.iter().any(|p| p.edge) {
        return None;
    }
    let mut all: Vec<Lying> = Vec::new();
    let mut lain = vec![false; faces.len()];
    for wire in wires {
        let (centre, axis, major, minor) = torus(wire, parts)?;
        let body = parts[wire.part].1;
        let near = (0..parts.len()).filter(|&o| faces.is_empty() && o != wire.part && !boxes_beyond(body, parts[o].1, TOUCH));
        let any = near.flat_map(|o| (0..parts[o].1.face_count()).map(move |f| (o, f, None, None)));
        let named = faces.iter().enumerate().filter(|(_, p)| p.part != wire.part).map(|(k, p)| (p.part, p.index, p.at, Some(k)));
        let (part, n, clicked, pick) = named.chain(any).find_map(|(part, f, at, pick)| {
            let plate = parts[part].1;
            let (n, q) = (plate.face_plane_normal(f).ok().flatten()?.value, arr(plate.planar_face(f)?.origin));
            let level = dot(vsub(centre, q), n);
            let lies = dot(axis, n).abs() > 1.0 - 1e-6 && (level - minor).abs() <= TOUCH && major > minor;
            lies.then_some(())?;
            // on the face, and whole, all the way round
            let y = vunit(cross(n, [1.0, 0.0, 0.0])).or_else(|| vunit(cross(n, [0.0, 1.0, 0.0])))?;
            let feet = ring_feet(vsub(centre, vscale(n, level)), major, y, cross(n, y)).map(|(p, _)| p);
            let tops = feet.map(|p| vadd(p, vscale(n, level + minor)));
            (all_touch(plate, &feet) && all_touch(body, &tops)).then_some((part, n, at, pick))
        })?;
        if let Some(k) = pick {
            lain[k] = true;
        }
        // how far out from the axis a click lies, and which way
        let out = |q: P3| {
            let w = vsub(q, centre);
            let w = vsub(w, vscale(n, dot(w, n)));
            (dot(w, w).sqrt(), w)
        };
        // the side the face was clicked on, else the wire
        let side = [clicked, wire.at].into_iter().flatten().map(|q| out(q).0 - major).find(|d| d.abs() > 1e-6);
        let side = side.map_or(1.0, f64::signum);
        let start =
            wire.at.and_then(|q| vunit(out(q).1)).or_else(|| vunit(cross(n, [1.0, 0.0, 0.0]))).or_else(|| vunit(cross(n, [0.0, 1.0, 0.0])))?;
        // (a wire's skin may be in several pieces)
        let foot = vsub(centre, vscale(n, minor));
        let same = |r: &Lying| {
            let off = vsub(r.foot, foot);
            r.parts == [wire.part, part] && r.side == side && dot(off, off).sqrt().max((r.major - major).abs()) <= TOUCH
        };
        if !all.iter().any(same) {
            all.push(Lying { parts: [wire.part, part], n, foot, major, minor, side, start });
        }
    }
    lain.iter().all(|l| *l).then_some(all)
}

impl Lying {
    /// The bead's section on `side` at `share` of the size and face asked, in a half plane through the
    /// axis (x up off the face, y out from the axis), its corner under the wire's widest point and its
    /// middle there. `None` where it does not fit between the wire and the axis.
    fn section(&self, side: f64, (size, face): (FilletSize, FilletFace), share: f64, run_out: Option<f64>) -> Option<Section> {
        let (r, middle) = (self.minor, self.major);
        let face = match face {
            FilletFace::Flat => FilletFace::Flat,
            FilletFace::Convex { height } => FilletFace::Convex { height: height * share },
            FilletFace::Concave { depth } => FilletFace::Concave { depth: depth * share },
        };
        let (high, dip) = match face {
            FilletFace::Flat => (0.0, 0.0),
            FilletFace::Convex { height } => (height, 0.0),
            FilletFace::Concave { depth } => (0.0, depth),
        };
        let [up, along] = match size {
            FilletSize::Legs(legs) => legs.map(|z| z * share),
            FilletSize::Throat(a) => [(a * share + dip) * SQRT_2; 2],
        };
        // the toe up the side, over the wire's middle by `rise` (or under it)
        let rise = up - r;
        if up < MARK_HEIGHT || along < MARK_HEIGHT || rise >= r {
            return None;
        }
        let wide = (r * r - rise * rise).sqrt();
        // the face from toe to toe clears the wire
        if (r + along - wide) * wide < up * rise {
            return None;
        }
        let reach = r + along + run_out.unwrap_or(0.0);
        if side < 0.0 && middle - reach - high <= ROOT_GAP {
            return None;
        }
        // the wire and the face meet at no angle: from where they are a root gap apart
        let low = ROOT_GAP - r;
        let near = (r * r - low * low).max(0.0).sqrt();
        let toes = [Vec2::new(0.0, middle + side * (r + along)), Vec2::new(up, middle + side * wide)];
        let root = Vec2::new(0.0, middle + side * near);
        let turn = |out: f64, up: f64| (side * out).det_atan2(up);
        let from = turn(wide, rise);
        let wire = Seg2::Arc { center: Vec2::new(r, middle), radius: r, start: from, sweep: turn(near, low) - from };
        let region = faced_section(root, toes, [vec![Seg2::Line { a: toes[0], b: root }], vec![wire]], face, run_out)?;
        let corner = Vec2::new(0.0, middle + side * r);
        let wire = (Vec2::new(r, middle), r);
        Some(Section { region, reach, inside: [0.1 * up, middle + side * (r + 0.1 * along)], wire, toes, corner, face })
    }

    /// Whether the leg on the flat face, `reach` out from under the wire's middle, has its toe on it somewhere: over
    /// an opening under the rest the bead runs on ([`direct::rests`]).
    fn on_face(&self, side: f64, reach: f64, parts: &[(&str, &Body)]) -> bool {
        let toe = self.major + side * (self.minor + 0.98 * (reach - self.minor));
        let line = Track::OnFlat { centre: self.foot, n: self.n, y: self.start, radius: toe };
        direct::rests_round(parts[self.parts[1]].1, &line, toe, &[[0.0, TAU]]) == Some(true)
    }

    /// `section` carried round the axis from `from` to `to`, shares of a whole turn from the start.
    fn carried(&self, section: &Section, [from, to]: [f64; 2]) -> Option<Body> {
        let way = |share: f64| rotate_about_m(self.start, self.n, share * TAU);
        let frame = Plane { origin: self.foot.into(), x: self.n.into(), y: way(from).into() };
        let turn = |angle: f64| {
            let mut made = revolve(&frame, std::slice::from_ref(&section.region), Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), angle).ok()?;
            made.pop().filter(|_| made.is_empty())
        };
        if to - from > 1.0 - 1e-9 {
            return turn(TAU);
        }
        // (which way a revolve turns depends on the side of the axis its section lies on: both tried)
        let [up, out] = section.inside;
        let inside: Vec3 = vadd(vadd(self.foot, vscale(self.n, up)), vscale(way(0.5 * (from + to)), out)).into();
        [1.0, -1.0].into_iter().find_map(|sign| turn(sign * (to - from) * TAU).filter(|piece| piece.contains(inside)))
    }
}

impl Section {
    /// It in one with the root of a penetration `asked`, no deeper than its two parts hold, and what the user is told of
    /// the one asked. `walls`: how thick the flat face's part is, and the wire's own wall, each with its part's name.
    fn fused(self, asked: f64, walls: [(f64, &str); 2]) -> (Section, Option<WeldNotice>) {
        const ALONG: usize = 64;
        let root = |deep: f64| deep::under_legs(self.toes, self.corner, self.face, deep);
        if let Err(why) = root(asked) {
            return (self, Some(why));
        }
        // how far the root goes in under the flat face (x up off it) and under the wire's skin; no root, nothing comes out
        let depths = |deep: f64| -> Option<[f64; 2]> {
            let (arc, (middle, r)) = (*root(deep).ok()?.outer.segs.first()?, self.wire);
            let near = (0..=ALONG).map(|k| arc.point_at(k as f64 / ALONG as f64).dist(middle)).fold(f64::INFINITY, f64::min);
            Some([-arc.bounds().min.x, r - near])
        };
        let held_by = |k: usize| deep::deepest(asked, |deep| depths(deep).is_none_or(|depth| depth[k] <= walls[k].0 + 1e-6));
        let (under, wire) = (held_by(0), held_by(1));
        let (deep, part) = if wire < under { (wire, walls[1].1) } else { (under, walls[0].1) };
        let held = |built| WeldNotice::PenetrationHeld { asked, built, part: part.to_owned() };
        if root(deep).is_err() {
            return (self, Some(held(None)));
        }
        match deep::beside_round(self.region.clone(), self.toes, self.corner, self.face, deep) {
            Ok(region) => (Section { region, ..self }, (deep < asked).then(|| held(Some(deep)))),
            Err(why) => (self, Some(why)),
        }
    }
}

struct Section {
    region: Region2,
    /// How far out from under the wire's middle the bead reaches along the flat face.
    reach: f64,
    /// A point of the bead just out of its corner: up off the face, out from the axis.
    inside: [f64; 2],
    /// The wire's middle and its radius.
    wire: (Vec2, f64),
    /// Its toes on the flat face and up the wire, the corner its legs are measured from, and its face as laid.
    toes: [Vec2; 2],
    corner: Vec2,
    face: FilletFace,
}

/// The fillet of `s` along each ring its picks name ([`found`]), on the side clicked, the other one, or
/// both; its From/To and lengths laid round from the click. `None` where the picks name no ring.
pub(super) fn fillet(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    let rings = found(&picked_as_saved(s, "line", parts).ok()?, parts)?;
    let mut all = BuiltWeld { bodies: Vec::new(), notices: not_drawn(s) };
    for ring in &rings {
        let sides: &[bool] = if s.both_sides { &[false, true] } else { &[false] };
        for &second in sides {
            let turned = second || (s.side == "other" && !s.both_sides);
            match bead(s, parts, ring, if turned { -ring.side } else { ring.side }, second) {
                Ok(built) => {
                    all.bodies.extend(built.bodies);
                    for notice in built.notices {
                        if !all.notices.contains(&notice) {
                            all.notices.push(notice);
                        }
                    }
                }
                Err(why) if second => all.notices.push(WeldNotice::OtherSideNotBuilt { why: why.to_string() }),
                Err(why) => return Some(Err(why)),
            }
        }
    }
    Some(Ok(all))
}

/// What a fillet asks for that is not drawn along a ring.
/// shortcut: no passes, one face and square ends, all told; upgrade when a ring is asked
/// for with them.
fn not_drawn(s: &WeldSettings) -> Vec<WeldNotice> {
    let mut told = Vec::new();
    if wants_passes(s) {
        told.push(WeldNotice::PassesNotShown);
    }
    if fillet_faces(s).1.is_some() {
        told.push(WeldNotice::Curved("Along a ring lying on a flat face the whole face is drawn as its first half.".to_owned()));
    }
    if (s.extent.is_some() || s.spans.is_some()) && end_shapes(s) != [solidcraft_kernel::bead::End::Square; 2] {
        told.push(WeldNotice::LengthEndsSquare);
    }
    told
}

/// The bead of `ring` on `side`; `second`: the other side's of a weld on both.
fn bead(s: &WeldSettings, parts: &[(&str, &Body)], ring: &Lying, side: f64, second: bool) -> Result<BuiltWeld> {
    let _span = solidcraft_profile::span("weld", "fillet_lying_ring");
    let asked = (fillet_size(s)?, fillet_faces(s).0);
    let run_out = s.blend_toes.then(|| s.overlap.unwrap_or(BLEND_OVERLAP));
    let fits = |share: f64| ring.section(side, asked, share, run_out).filter(|section| ring.on_face(side, section.reach, parts));
    let mut notices = Vec::new();
    let section = match fits(1.0) {
        Some(section) => section,
        // the largest that fits, to a thousandth of the size asked
        None => {
            let (mut low, mut high, mut best) = (0.0, 1.0, None);
            for _ in 0..10 {
                let share = 0.5 * (low + high);
                match fits(share) {
                    Some(section) => (low, best) = (share, Some(section)),
                    None => high = share,
                }
            }
            notices.push(WeldNotice::SizeReduced { share: low });
            best.ok_or(NO_ROOM)?
        }
    };
    let section = match s.size.get("s") {
        Some(&deep) => {
            const OFF: f64 = 0.05;
            // (each read in from the corner: down through the flat face's part, and into the wire's side at its widest)
            let thick = |part: usize, from: P3, into: P3| {
                let (name, body) = parts[part];
                (comes_out(body, vadd(from, vscale(into, OFF)), into).map_or(f64::INFINITY, |(far, ..)| far + OFF), name)
            };
            let corner = vadd(ring.foot, vscale(ring.start, ring.major + side * ring.minor));
            let walls = [
                thick(ring.parts[1], corner, vscale(ring.n, -1.0)),
                thick(ring.parts[0], vadd(corner, vscale(ring.n, ring.minor)), vscale(ring.start, -side)),
            ];
            let (section, told) = section.fused(deep, walls);
            notices.extend(told);
            section
        }
        None => section,
    };
    let failed = || WeldBuildRefusal::NotBuiltYet("a fillet along this ring");
    // measured along the corner under the wire's widest point
    let radius = ring.major + side * ring.minor;
    let length = TAU * radius;
    notices.extend([WeldNotice::PathLength { length }, WeldNotice::PathCloses]);
    let at = |run: f64| vadd(ring.foot, vscale(rotate_about_m(ring.start, ring.n, run / radius), radius));
    let shift = s.spans.as_ref().filter(|_| second && s.staggered).map_or(0.0, |r| r.pitch_mm / 2.0);
    let bodies = match row_of(s, shift, second) {
        None => vec![ring.carried(&section, [0.0, 1.0]).ok_or_else(failed)?],
        Some(row) => {
            let mut told = Vec::new();
            let mut laid = row_round(&row, length, true, 1, &mut told)?;
            crate::weld_fillet::on_over_start(&row, length, 1, &mut laid, &mut told);
            if s.extent.is_some() {
                let points = (0..=36).map(|k| length * f64::from(k) / 36.0).map(|run| (run, at(run))).collect();
                notices.push(WeldNotice::PathCourse { points });
            }
            if s.spans.is_some() {
                let placed = laid.iter().map(|l| {
                    let along = l.span.map(|f| f * length);
                    PlacedSection { number: l.number, ends: along.map(at), skip: l.skip, other_side: second, along }
                });
                notices.push(sections_told([at(0.0), at(length)], placed.collect(), second));
                notices.extend(told.into_iter().map(WeldNotice::Fillet));
            } else if !told.is_empty() {
                notices.push(WeldNotice::ExtentPastEnd { length });
            }
            laid.iter().filter(|l| !l.skip).map(|l| ring.carried(&section, l.span).ok_or_else(failed)).collect::<Result<Vec<Body>>>()?
        }
    };
    // (its walls are the wire's skin and the flat face themselves, but for a penetration's)
    let clear: Vec<bool> = (0..parts.len()).map(|k| ring.parts.contains(&k) && !s.size.contains_key("s")).collect();
    keep_clear(&bodies, parts, &clear);
    Ok(BuiltWeld { bodies, notices })
}

/// Whether the picks of a fillet name rings alone, each bead running closed round, whole.
pub(super) fn closed_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    s.weld_type == "fillet" && row_of(s, 0.0, false).is_none() && picked_as_saved(s, "line", parts).is_ok_and(|line| found(&line, parts).is_some())
}

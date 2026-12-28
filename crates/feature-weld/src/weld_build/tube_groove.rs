//! Butt welds round the foot of a tube on another part it does not stand square on (H127): a round or a box section on a
//! round tube (T-, Y- and K-joints), or leaning on a flat face. The groove readers ask for one section all along the joint;
//! here its angle changes from place to place. The weld is what the tube's own wall, carried on to the other part, fills
//! between the two: the groove as it is modelled, bevel, root face and opening alike, its face level with the tube's outside
//! and its root with the bore. A convex, concave or blended face is that of a ring laid round the foot in the wall's place
//! ([`Foot::collar`]), cut by the same parts (H128). A tube square on a flat face is the readers' own.
//!
//! A hopper on a plate, its flat walls leaning each its own way, is filled alike: every wall carried on along itself, so that
//! the corners close in their mitres; its raised faces are [`Foot::splayed`]'s (H134).

use cad_geom::blended_curve;
use cad_geom::det::DetMath as _;
use cad_geom::profile::{Loop2Geom as _, Seg2Geom as _};
use cad_geom::tube_collar::{CollarFace, TubeOutline};
use cad_geom::vec_geom::Vec2Geom as _;
use cad_geom::vector::directions_aligned;
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, EdgeCurveKind, EdgeSpec, FaceSpec, SurfSpec, sew_touching_traced};

use super::{
    ADDED_THROAT, Asking, BLEND_OVERLAP, BuiltWeld, FACE_HEIGHT, GAP_SLACK, GROOVE_REACH, NO_ROOT_IN_THE_BORE, Picked, Result, TOUCH,
    WeldBuildRefusal, WeldNotice, apart, arr, boxes_beyond, boxes_cross, cross, dot, faces_beside, groove_name, named, picked, plate_across,
    run_length, sawn, size, toe_runs, two_largest, vadd, vscale, vsub, vunit, wants_passes, whole_depth, within_gap,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_surfacing::whole_face;

type P3 = [f64; 3];

/// Rays start so far off a face, and tools run so far past what they cut (mm).
const OFF: f64 = 1.0;
/// Along one edge no more than about so many places are looked at.
const PLACES: usize = 12;
/// How far outside the tube the other part has to run on (mm): a tube end to end with it, or let into a hole of it, is no foot.
const BESIDE: [f64; 2] = [1.0, 4.0];
/// A step down between two such places steeper than this is an edge, not the part's own slope (4 in 1, 76 degrees).
const STEEPEST: f64 = 4.0;
/// Pieces smaller than this (mm3) are what two faces that touch leave of each other, no weld metal.
const CRUMB: f64 = 1e-2;
/// The strips a convex, concave or blended face is laid in from toe to toe.
const STRIPS: usize = 32;
/// How far such a face laps over the groove's edges (mm): on them, its own edges would run along two faces of a part at once.
const LAP: f64 = 0.05;
/// How far into the other part its ring runs (mm), to be cut off there.
const BELOW: f64 = 0.5;
/// How far beside an edge or a skin the parts are looked at, to look past neither (mm).
const ASIDE: f64 = 1e-3;
/// The cosine of half a degree: a tube that leans less stands square.
const SQUARE: f64 = 0.99996;
/// So many of a hopper's longest stretches between its edges are looked at for its leaning walls (it may have an upright part).
const STRETCHES: usize = 3;

const NOTHING_TO_FILL: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "there is no groove to fill here: the tube's end lies on the other part all round. Bevel its end or leave a root opening, or weld it with a fillet",
);
const HOLE_TOO_WIDE: WeldBuildRefusal = WeldBuildRefusal::WrongJoint(
    "the hole in the part under this tube is wider than the tube's bore, so the groove has no bottom there: make the hole no wider than the bore",
);
const NOT_FROM_INSIDE: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet(
    "a groove partly filled, or with an added fillet, from inside a tube that leans or stands on a round part: weld it from the arrow side",
);
const NO_GAP_ASKED: WeldBuildRefusal =
    WeldBuildRefusal::NotBuiltYet("this root gap round a tube that leans or stands on a round part: no place of the tube gives it");
const NOT_CARRIED_ON: WeldBuildRefusal = WeldBuildRefusal::NotBuiltYet("a groove round a tube whose end cannot be carried on to the other part");
/// What such a weld says of a face that could not be laid as asked.
const FACE_FLAT: &str = "The face is drawn flat, level with the tube's outside: the face asked does not fit round this joint, as the tube is about as wide as the round one under it, the groove shuts at the tube's outside, or the wall is too thin or its corners too tight for it. It is kept with the weld.";

/// The face of `s` that is not level: how high it stands (how deep it dips where negative), and how far its toes run out.
fn raised(s: &WeldSettings) -> Option<(f64, Option<f64>)> {
    let height = s.size.get("h").copied().unwrap_or(FACE_HEIGHT);
    match s.face.as_str() {
        _ if s.add_fillet => None,
        _ if s.blend_toes => Some((height, Some(s.overlap.unwrap_or(BLEND_OVERLAP)))),
        "convex" => Some((height, None)),
        "concave" => Some((-height, None)),
        _ => None,
    }
}

/// One side of the tube's outside: its face, a point on it and the way out there.
struct Wall {
    face: usize,
    at: P3,
    out: P3,
}

/// A round part under a tube: a point of its axis, the way across both, its radius.
struct Round {
    at: P3,
    across: P3,
    radius: f64,
}

impl Round {
    /// How far beside the round part's middle `p` lies.
    fn beside(&self, p: P3) -> f64 {
        dot(vsub(p, self.at), self.across).abs()
    }
}

/// The foot of a tube on another part.
struct Foot {
    /// The tube and the part it stands on: their places in the weld's parts.
    on: [usize; 2],
    /// Across the tube above its end, looking down it; its section there.
    plane: Plane,
    section: Region2,
    walls: Vec<Wall>,
    /// A hopper's walls in the bore, their way out into the metal; none for a tube, whose walls run along `plane`'s normal.
    bore: Vec<Wall>,
    /// The edges round the tube's outside at its foot, each with the face of the outside it bounds.
    toes: Vec<(usize, usize)>,
    /// How far below `plane` the tube's outside, carried on, last meets the other part.
    deep: f64,
    /// The round part under it, and how far below `plane` that is widest; a tube as wide runs out there.
    under: Option<(Round, f64)>,
    /// The tube is about as wide as the round part: at its sides that falls away too steeply for a face but the level one.
    matched: bool,
}

/// The butt weld `s` round such a foot; `None` where its picks name another joint.
pub(super) fn butt(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    if s.stretch.is_some() {
        return None;
    }
    let groove = picked(s, "groove", parts).ok()?;
    if let Some(foot) = Foot::of(&groove, parts) {
        return Some(foot.built(s, parts, &groove));
    }
    // (all around, so none of the picks is asked for its wall)
    if s.all_around { on_joined(&groove, parts, |foot, now, _| foot.built(s, now, &[])) } else { None }
}

/// `then` of the hopper that separate plates make together, its walls: those `groove` names and all that touch them, but for
/// the part they stand on. Given its foot, the parts with the plates made one, and the plates. `None` where they make none.
fn on_joined<T>(groove: &[Picked], parts: &[(&str, &Body)], then: impl Fn(Foot, &[(&str, &Body)], &[usize]) -> T) -> Option<T> {
    let mut on = named(&[groove]);
    on.extend(plate_across(groove, parts).map(|(part, _)| part));
    on.iter().find_map(|&base| {
        let mut of: Vec<usize> = on.iter().copied().filter(|&i| i != base).collect();
        let mut k = 0;
        while let Some(&from) = of.get(k) {
            let touches = |i: &usize| !boxes_beyond(parts[from].1, parts[*i].1, TOUCH) && apart(parts[from].1, parts[*i].1) <= TOUCH;
            let more: Vec<usize> = (0..parts.len()).filter(|i| *i != base && !of.contains(i)).filter(touches).collect();
            of.extend(more);
            k += 1;
        }
        // (a hopper has a wall that leans; without one the parts are not joined to look, which takes long in a large frame)
        let up = parts[base].1.face_plane_normal(*two_largest(parts[base].1).first()?).ok()??.value;
        let leans = |i: &usize| {
            let largest = two_largest(parts[*i].1).first().and_then(|&face| parts[*i].1.face_plane_normal(face).ok().flatten());
            largest.is_some_and(|n| (1e-6..SQUARE).contains(&dot(n.value, up).abs()))
        };
        if of.len() < 3 || !of.iter().any(leans) {
            return None;
        }
        let one = solidcraft_kernel::union_all(&of.iter().map(|&i| parts[i].1).collect::<Vec<_>>()).ok()?;
        let rest = || (0..parts.len()).filter(|i| !of.contains(i));
        let now: Vec<(&str, &Body)> = std::iter::once((parts[*of.first()?].0, &one)).chain(rest().map(|i| parts[i])).collect();
        let foot = Foot::read([0, 1 + rest().position(|i| i == base)?], &now).filter(|foot| !foot.bore.is_empty())?;
        Some(then(foot, &now, &of))
    })
}

/// The edges of the tube the bead of `s` runs along, each with its part; `None` for any other joint.
pub(super) fn course(s: &WeldSettings, groove: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<(usize, usize)>> {
    if let Some(foot) = Foot::of(groove, parts) {
        let tube = foot.on[0];
        let walls: Vec<usize> = foot.chosen(s, groove, parts).iter().flat_map(|w| whole_face(parts[tube].1, w.face)).collect();
        return Some(foot.toes.iter().filter(|(_, face)| walls.contains(face)).map(|(edge, _)| (tube, *edge)).collect());
    }
    if !s.all_around {
        return None;
    }
    // (each plate's own edge there)
    on_joined(groove, parts, |foot, now, of| {
        let own = |&(edge, _): &(usize, usize)| {
            let middle = solidcraft_kernel::edge_middle(now.first()?.1, edge).ok()??;
            of.iter().find_map(|&i| parts[i].1.nearest_edge(middle, TOUCH).ok().flatten().map(|(edge, _)| (i, edge)))
        };
        foot.toes.iter().filter_map(own).collect()
    })
}

/// Whether the picks `groove` lie on such a foot with flat walls, which a weld can go all around or along one by one.
pub(super) fn closes(groove: &[Picked], parts: &[(&str, &Body)]) -> bool {
    Foot::of(groove, parts).is_some_and(|foot| foot.walls.iter().any(|w| parts[foot.on[0]].1.planar_face(w.face).is_some()))
        || on_joined(groove, parts, |_, _, _| ()).is_some()
}

/// Whether the butt weld `s` has the level face alone: round a tube about as wide as the round one it stands on.
pub(super) fn level_only(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    picked(s, "groove", parts).ok().and_then(|groove| Foot::of(&groove, parts)).is_some_and(|foot| foot.matched)
}

impl Foot {
    /// The weld `s` round this foot, at the root gap it asks for.
    fn built(&self, s: &WeldSettings, parts: &[(&str, &Body)], groove: &[Picked]) -> Result<BuiltWeld> {
        let Some(gap) = s.root_gap else { return self.laid(s, parts, groove) };
        self.at_gap(parts, gap).and_then(|tube| {
            // (laid round a copy of the tube so far off: no part moves, and the weld may lie in the tube)
            let now: Vec<(&str, &Body)> =
                parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == self.on[0] { &tube } else { body })).collect();
            let foot = Self::read(self.on, &now).ok_or(NO_GAP_ASKED)?;
            foot.laid(&WeldSettings { root_gap: None, ..s.clone() }, &now, groove)
        })
    }

    fn of(groove: &[Picked], parts: &[(&str, &Body)]) -> Option<Self> {
        let mut on = named(&[groove]);
        on.extend(plate_across(groove, parts).map(|(part, _)| part));
        let [a, b] = on[..] else { return None };
        [[a, b], [b, a]].into_iter().find_map(|on| Self::read(on, parts))
    }

    fn read(on: [usize; 2], parts: &[(&str, &Body)]) -> Option<Self> {
        let [tube, base] = on.map(|i| parts[i].1);
        // (a plate is no tube: the least one of flat faces has three walls outside, three inside and two ends)
        if tube.face_count() < 8 && (0..tube.face_count()).all(|f| tube.planar_face(f).is_some()) {
            return None;
        }
        let edges = tube.edge_faces_and_points();
        let straight = along(tube, &edges).and_then(|way| Self::read_along(on, parts, &edges, way, false));
        // (a hopper has no way along it but the one off the plate)
        straight.or_else(|| {
            let up = base.face_plane_normal(*two_largest(base).first()?).ok()??.value;
            Self::read_along(on, parts, &edges, up, true)
        })
    }

    /// The foot of a tube along `way`, or of a hopper that narrows or widens that way (`splayed`).
    fn read_along(on: [usize; 2], parts: &[(&str, &Body)], edges: &[(Vec<u32>, Vec<Vec3>)], way: P3, splayed: bool) -> Option<Self> {
        let start = arr(*edges.first()?.1.first()?);
        // where its ends are: between them, in the widest stretch without an edge's end, its section is whole
        let mut stops: Vec<f64> = edges.iter().flat_map(|(_, points)| points).map(|p| dot(vsub(arr(*p), start), way)).collect();
        stops.sort_by(f64::total_cmp);
        let mut clear: Vec<[f64; 2]> = stops.windows(2).filter_map(|w| if let [a, b] = w { Some([*a, *b]) } else { None }).collect();
        clear.sort_by(|a, b| (b[1] - b[0]).total_cmp(&(a[1] - a[0])));
        let most = if splayed { STRETCHES } else { 1 };
        let mut middles = clear.into_iter().take(most).map(|[from, to]| vadd(start, vscale(way, (from + to) / 2.0)));
        middles.find_map(|middle| Self::read_at(on, parts, edges, (middle, way), splayed))
    }

    /// [`Foot::read_along`], its section taken at `middle`.
    fn read_at(on: [usize; 2], parts: &[(&str, &Body)], edges: &[(Vec<u32>, Vec<Vec3>)], (middle, way): (P3, P3), splayed: bool) -> Option<Self> {
        let [tube, base] = on.map(|i| parts[i].1);
        // (down is to the end nearer the other part)
        let nearest = |down: f64| {
            let there: Vec<Vec3> =
                edges.iter().flat_map(|(_, points)| points).copied().filter(|p| down * dot(vsub(arr(*p), middle), way) > 0.0).collect();
            base.nearest_distances(&there).into_iter().fold(f64::INFINITY, f64::min)
        };
        let down = if nearest(1.0) <= nearest(-1.0) { way } else { vscale(way, -1.0) };
        let plane = Plane::from_normal(Vec3::from(middle), Vec3::from(down))?;
        let mut sections = solidcraft_kernel::plane_section_regions(tube, &plane, 1e-6).ok()?;
        let section = sections.pop().filter(|region| sections.is_empty() && region.holes.len() == 1)?;
        let mut walls: Vec<Wall> = Vec::new();
        let mut tapers = 0.0_f64;
        for seg in &section.outer.segs {
            let at = plane.to_world(seg.mid());
            let (_, face) = tube.nearest_face(at)?;
            let out = normal(tube, face, arr(at))?;
            tapers = tapers.max(dot(out, down).abs());
            if !walls.iter().any(|w| w.face == face) {
                walls.push(Wall { face, at: arr(at), out });
            }
        }
        let mut bore: Vec<Wall> = Vec::new();
        if splayed {
            let hole = section.holes.first()?;
            for seg in &hole.segs {
                let at = plane.to_world(seg.mid());
                let (_, face) = tube.nearest_face(at)?;
                bore.push(Wall { face, at: arr(at), out: vscale(normal(tube, face, arr(at))?, -1.0) });
            }
            // (flat walls alone, and no corner that turns in: their planes make the hopper)
            let planes_make = |walls: &[Wall], outline: &Loop2| {
                let within = |w: &Wall| outline.segs.iter().all(|s| dot(vsub(arr(plane.to_world(s.start())), w.at), w.out) < TOUCH);
                walls.iter().all(|w| tube.planar_face(w.face).is_some() && within(w))
            };
            if !planes_make(&walls, &section.outer) || !planes_make(&bore, hole) {
                return None;
            }
        }
        let outside: Vec<usize> = walls.iter().flat_map(|w| whole_face(tube, w.face)).collect();
        let depth = |p: P3| dot(vsub(p, middle), down);
        let skin = two_largest(base).first().and_then(|&face| sawn::skin(base, face));
        let under = skin.and_then(|(at, axis, radius)| {
            let round = Round { at, across: vunit(cross(axis, down))?, radius };
            // (along the round part's axis to where it passes the tube's own)
            let centre = walls.first().and_then(|w| sawn::skin(tube, w.face)).map_or(middle, |(centre, ..)| centre);
            let level = vunit(cross(round.across, axis))?;
            Some((round, depth(centre) + dot(vsub(at, centre), level) / dot(down, level)))
        });
        // on the round part's own skin, however steep, or past its side
        let on_skin = |face: usize| skin.zip(sawn::skin(base, face)).is_some_and(|(a, b)| sawn::same_axis(&a, &b) && (a.2 - b.2).abs() < TOUCH);
        let past = |p: P3| under.as_ref().is_some_and(|(round, _)| round.beside(p) > round.radius - 2.0 * ASIDE);
        let mut toes = Vec::new();
        let (mut deep, mut square, mut wide): (f64, bool, f64) = (0.0, true, 0.0);
        for (edge, (faces, points)) in edges.iter().enumerate() {
            let own: Vec<usize> = faces.iter().map(|&f| f as usize).filter(|f| outside.contains(f)).collect();
            let &[face] = own.as_slice() else { continue };
            if points.iter().any(|p| depth(arr(*p)) <= 0.0) {
                continue;
            }
            for p in places(points) {
                // (level: a hopper's walls look down or up)
                let out = normal(tube, face, p)?;
                let out = vunit(vsub(out, vscale(down, dot(out, down))))?;
                // (a hopper with a spout of its own under it: its leaning walls do not end here)
                if splayed && tube.contains(vadd(vsub(p, vscale(out, ASIDE)), vscale(down, OFF)).into()) {
                    return None;
                }
                wide = under.as_ref().map_or(0.0, |(round, _)| wide.max(round.beside(p)));
                let (mut before, mut far): (Option<f64>, f64) = (None, 0.0);
                for step in std::iter::once(0.0).chain(BESIDE) {
                    // (a hair inside: a tube as wide as the round part passes it by)
                    let from = vsub(vadd(p, vscale(out, step - ASIDE)), vscale(down, OFF));
                    let Some(hit) = base.face_hits_by_ray(from, down).ok()?.into_iter().next() else {
                        if before.is_some() && past(from) {
                            break;
                        }
                        return None;
                    };
                    let under = hit.distance - OFF;
                    match before {
                        None if !(-TOUCH..=GROOVE_REACH).contains(&under) => return None,
                        None => {
                            deep = deep.max(depth(p) + under);
                            square &=
                                base.planar_face(hit.face).is_some() && directions_aligned(normal(base, hit.face, hit.point)?, down, SQUARE, true);
                        }
                        Some(last) if f64::abs(under - last) > STEEPEST * (step - far) && !on_skin(hit.face) => return None,
                        Some(_) => {}
                    }
                    (before, far) = (Some(under), step);
                }
            }
            toes.push((edge, face));
        }
        // (a hopper or a cone is no tube: its walls carried on along that do not meet its own foot)
        if (tapers * deep > TOUCH) != splayed {
            return None;
        }
        // (its skin falls `STEEPEST` this far beside its middle)
        let matched = under.as_ref().is_some_and(|(round, _)| wide > round.radius * STEEPEST / STEEPEST.det_hypot(1.0));
        (!toes.is_empty() && square == splayed).then_some(Self { on, plane, section, walls, bore, toes, deep, under, matched })
    }

    /// The walls the weld `s` lies along: round a box section those picked, by a face, by the bevel under it or by an edge,
    /// or the one nearest a pick on the other part; all of them all around, and of a round tube.
    fn chosen(&self, s: &WeldSettings, groove: &[Picked], parts: &[(&str, &Body)]) -> Vec<&Wall> {
        let all = || self.walls.iter().collect::<Vec<_>>();
        let tube = parts[self.on[0]].1;
        if s.all_around || self.walls.iter().all(|w| sawn::skin(tube, w.face).is_some()) {
            return all();
        }
        let among = |faces: &[usize]| -> Vec<usize> {
            let on = |w: &Wall| whole_face(tube, w.face).iter().any(|f| faces.contains(f));
            self.walls.iter().enumerate().filter(|(_, w)| on(w)).map(|(i, _)| i).collect()
        };
        let mut picked: Vec<usize> = Vec::new();
        for p in groove.iter().filter(|p| p.part == self.on[0]) {
            let faces: Vec<usize> = if p.edge {
                tube.edge_faces_and_points().get(p.index).map_or(Vec::new(), |(faces, _)| faces.iter().map(|&f| f as usize).collect())
            } else {
                vec![p.index]
            };
            let walls = among(&faces);
            picked.extend(if walls.is_empty() { among(&faces_beside(tube, &faces)) } else { walls });
        }
        if picked.is_empty() {
            let off = |w: &Wall, q: P3| dot(vsub(q, w.at), w.out);
            let nearest = |q: P3| (0..self.walls.len()).max_by(|&i, &j| off(&self.walls[i], q).total_cmp(&off(&self.walls[j], q)));
            picked.extend(groove.iter().filter_map(|p| p.at).find_map(nearest));
        }
        let own: Vec<&Wall> = self.walls.iter().enumerate().filter(|(i, _)| picked.contains(i)).map(|(_, w)| w).collect();
        if own.is_empty() { all() } else { own }
    }

    /// The tube moved along itself until it stands `gap` off the other part where they are nearest.
    fn at_gap(&self, parts: &[(&str, &Body)], gap: f64) -> Result<Body> {
        let ([tube, base], down) = (self.on.map(|i| parts[i].1), arr(self.plane.normal()));
        let (mut last, mut was) = (0.0, apart(tube, base));
        let mut by = gap - was;
        for _ in 0..12 {
            let moved = solidcraft_kernel::transform(tube, vscale(down, -by).into(), Vec3::ZERO, down.into(), 0.0)?;
            let now = apart(&moved, base);
            if (now - gap).abs() <= GAP_SLACK / 10.0 {
                return Ok(moved);
            }
            // (how much of a step along the tube parts the two: all of it on a crown, less on a slope)
            let rate = (now - was) / (by - last);
            (last, was) = (by, now);
            by += (gap - now) / if rate > 0.05 { rate } else { 1.0 };
        }
        Err(NO_GAP_ASKED)
    }

    /// How thick the tube's wall is.
    fn thickness(&self, tube: &Body) -> Option<f64> {
        self.walls.iter().filter_map(|w| thick_at(tube, w)).reduce(f64::min)
    }

    /// What of the room across the hopper, over `span` along `plane`'s normal, lies `under` its flat `walls`' skins or deeper.
    fn within(&self, walls: &[Wall], under: f64, span: [f64; 2]) -> Result<Body> {
        let r = self.reach(span[1]);
        let room = Region2 { outer: Loop2::polygon(&[Vec2::new(-r, -r), Vec2::new(r, -r), Vec2::new(r, r), Vec2::new(-r, r)]), holes: Vec::new() };
        planes(walls)
            .into_iter()
            .try_fold(solid(&self.plane, &room, span)?, |body, w| beyond(&body, vsub(w.at, vscale(w.out, under)), vscale(w.out, -1.0)))
    }

    /// Farther than the hopper reaches from anywhere in it, `long` below `plane` too.
    fn reach(&self, long: f64) -> f64 {
        2.0 * self.section.outer.segs.iter().map(|s| s.start().x.det_hypot(s.start().y)).fold(0.0, f64::max) + 10.0 * long
    }

    /// [`Foot::collar`] round a hopper: along each of the walls `chosen` one section, square to it, under the face asked (a
    /// blended one the curve of every joint whose skins stand at an angle, H128). What lies under all of them is the ring, so
    /// that they meet in mitres; the walls not chosen end it in their own planes. With what is told of toes cut short.
    fn splayed(
        &self,
        [tube, base]: [&Body; 2],
        chosen: &[&Wall],
        [thick, long]: [f64; 2],
        (height, run): (f64, Option<f64>),
    ) -> Option<(Body, Option<WeldNotice>)> {
        let (down, reach, into) = (arr(self.plane.normal()), self.reach(long), thick / 4.0);
        let edges = tube.edge_faces_and_points();
        let (along, ends): (Vec<&Wall>, Vec<&Wall>) = planes(&self.walls).into_iter().partition(|w| chosen.iter().any(|c| one_plane(c, w)));
        let (mut ring, mut told): (Option<Body>, Option<WeldNotice>) = (None, None);
        for w in along {
            // the section: x level out from the wall's skin at `plane`, y down
            let fall = dot(w.out, down);
            let out = vunit(vsub(w.out, vscale(down, fall)))?;
            let lean = -fall / dot(w.out, out);
            let skin = |deep: f64| Vec2::new(lean * deep, deep);
            let way = cad_geom::section_points::way_to(Vec2::ZERO, skin(1.0))?;
            let own = |face: usize| self.walls.iter().any(|o| o.face == face && one_plane(o, w));
            let toes: Vec<P3> = self
                .toes
                .iter()
                .filter(|(_, face)| own(*face))
                .filter_map(|(edge, _)| edges.get(*edge))
                .flat_map(|(_, points)| places(points))
                .collect();
            let depths = toes.iter().map(|p| dot(vsub(*p, w.at), down));
            let (high, low) = depths.fold((f64::INFINITY, f64::NEG_INFINITY), |(high, low), d| (high.min(d), low.max(d)));
            let (toe, foot) = (skin(low), skin(self.deep));
            let open = toe.dist(foot);
            // (an end that is not level along the wall; a groove shut outside)
            if !low.is_finite() || low - high > TOUCH || open < LAP {
                return None;
            }
            let (from, to, face) = if let Some(run) = run {
                let on_base = |far: f64| {
                    toes.iter().all(|p| {
                        let over =
                            vadd(vadd(*p, vscale(down, self.deep - low - OFF)), vscale(out, cad_geom::section_points::right_of(toe, foot) + far));
                        base.face_hits_by_ray(over, down).is_ok_and(|hits| hits.first().is_some_and(|hit| (hit.distance - OFF).abs() < TOUCH))
                    })
                };
                let far = toe_runs::longest(blended_curve::foot(height, run, open), on_base)?;
                told = told.or_else(|| toe_runs::told(run, [Some(run), Some(far.min(run))]));
                let (from, to) = (toe - way * run, foot + Vec2::X * far);
                (from, to, blended_curve::curve((from, way), (to, Vec2::X))?)
            } else {
                let (from, to) = (toe - way * LAP, foot + Vec2::X * LAP);
                (from, to, blended_curve::bowed(from, to, height)?)
            };
            // (its hidden sides run in the wall and in the plate, on no face of either)
            let inner = |deep: f64| skin(deep) - Vec2::X * into;
            let top = from.y - STEEPEST * into;
            if top <= 0.0 {
                return None;
            }
            let rest =
                [to, Vec2::new(to.x, self.deep + BELOW), inner(long), Vec2::new(-reach, long), Vec2::new(-reach, 0.0), inner(0.0), inner(top), from];
            let lines = rest.windows(2).filter_map(|w| if let [a, b] = w { Some(Seg2::Line { a: *a, b: *b }) } else { None });
            let section = Region2 { outer: Loop2 { segs: std::iter::once(face).chain(lines).collect() }, holes: Vec::new() };
            let plane = Plane { origin: w.at.into(), x: out.into(), y: down.into() };
            let under = solid(&plane, &section, [-reach, reach]).ok()?;
            ring = Some(match ring {
                Some(ring) => solidcraft_kernel::boolean(&ring, &under, BoolOp::Intersect).ok()??,
                None => under,
            });
        }
        let ring = ends.into_iter().try_fold(ring?, |ring, w| beyond(&ring, w.at, vscale(w.out, -1.0)).ok())?;
        let bore = self.within(&self.bore, 0.0, [-OFF, long + OFF]).ok()?;
        Some((solidcraft_kernel::boolean(&ring, &bore, BoolOp::Cut).ok()??, told))
    }

    /// The ring that takes the place of the tube's wall `thick` under a face that is not level ([`raised`]): that face
    /// outside, the bore inside, and all else of it in the tube or in the other part. `None` where the face does not fit.
    fn collar(&self, [tube, base]: [&Body; 2], thick: f64, (height, run): (f64, Option<f64>)) -> Option<Body> {
        let _span = solidcraft_profile::span("weld", "tube_groove_collar");
        let down = arr(self.plane.normal());
        let outline = TubeOutline::new(&self.section.outer)?;
        let bore = self.section.holes.first()?.reversed();
        let round = outline.least_round() - thick;
        if round < LAP {
            return None;
        }
        // (past the bore, and short of the middle of its corners)
        let inside = thick + OFF.min(round / 2.0);
        // beside the tube's outside, `deep` below `plane`
        let place = |side: usize, u: f64, p: Vec2| Some(vadd(arr(self.plane.to_world(outline.beside(side, u, p.x)?)), vscale(down, p.y)));
        let first = |body: &Body, from: P3, way: P3| Some(body.face_hits_by_ray(from, way).ok()?.first()?.distance);
        // how deep the tube ends and the other part begins there
        let low = self.deep + OFF;
        let lip = |side: usize, u: f64, out: f64| Some(low - first(tube, place(side, u, Vec2::new(out, low))?, vscale(down, -1.0))?);
        let seat = |side: usize, u: f64, out: f64| first(base, place(side, u, Vec2::new(out, 0.0))?, down);
        let section = |side: usize, u: f64| -> Option<Vec<Vec3>> {
            let slope = |out: f64| Some((seat(side, u, out + ASIDE)? - seat(side, u, out)?) / ASIDE);
            let edges = [Vec2::new(0.0, lip(side, u, -ASIDE)?), Vec2::new(0.0, seat(side, u, 0.0)?)];
            let steep = slope(0.0)?;
            let open = cad_geom::section_points::drop_to(edges[1], edges[0]);
            let (up, out) = run.map_or((LAP, LAP), |run| (run, blended_curve::foot(height, run, open) / steep.det_hypot(1.0)));
            let toes = [Vec2::new(0.0, edges[0].y - up), Vec2::new(out, seat(side, u, out)?)];
            let face = CollarFace { toes, slope: slope(out)?, height, blended: run.is_some() };
            // (its hidden sides follow the tube's end and the other part's skin, however these slope)
            let (root, under) = (lip(side, u, LAP - thick)?, seat(side, u, LAP - thick)?);
            let foot = under - slope(LAP - thick)? * (inside - thick + LAP) + BELOW;
            // (a groove shut outside; a hole wider than the bore)
            if open < LAP || steep.max(face.slope) > STEEPEST || under - edges[1].y > STEEPEST * thick {
                return None;
            }
            let into = thick / 4.0;
            let mut ring = vec![Vec2::new(-into, toes[0].y.min(lip(side, u, -into)?) - into)];
            ring.extend(face.points(STRIPS)?);
            ring.extend([Vec2::new(out, toes[1].y + BELOW), Vec2::new(-inside, foot), Vec2::new(-inside, root.min(edges[0].y) - thick - OFF)]);
            ring.into_iter().map(|p| place(side, u, p).map(Vec3::from)).collect()
        };
        let mut sides: Vec<Vec<Vec<Vec3>>> = (0..outline.sides()).map(|side| outline.curves(side, &|u| section(side, u))).collect::<Option<_>>()?;
        // (each side ends in the very points the next begins in)
        let begins: Vec<Vec<Vec3>> = sides.iter().map(|side| side.iter().filter_map(|curve| curve.first().copied()).collect()).collect();
        for (side, next) in sides.iter_mut().zip(begins.iter().cycle().skip(1)) {
            for (end, begin) in side.iter_mut().filter_map(|curve| curve.last_mut()).zip(next) {
                *end = *begin;
            }
        }
        let mut faces: Vec<FaceSpec> = Vec::new();
        for side in &sides {
            for (low, high) in side.iter().zip(side.iter().cycle().skip(1)) {
                let line = |a: Option<&Vec3>, b: Option<&Vec3>| Some(EdgeSpec::Line { a: *a?, b: *b? });
                let [a, b] = [low, high].map(|ctrl| EdgeSpec::Chain { degree: 3, ctrl: ctrl.clone().into() });
                let round = vec![a.clone(), line(low.last(), high.last())?, b.reversed(), line(high.first(), low.first())?];
                faces.push(FaceSpec { loops: vec![round], surface: SurfSpec::Ruled { a, b }, probe: None });
            }
        }
        let ring = sew_touching_traced(&faces).ok()?.0;
        let bore = solid(&self.plane, &Region2 { outer: bore, holes: Vec::new() }, [-OFF, self.deep + 3.0 * OFF]).ok()?;
        solidcraft_kernel::boolean(&ring, &bore, BoolOp::Cut).ok()?
    }

    /// The tube's wall from above its end to `long` below, or the `ring` in its place, of `walls` alone and no deeper than
    /// `depth` from the outside.
    fn wall(&self, tube: &Body, walls: &[&Wall], thick: f64, depth: Option<f64>, long: f64, ring: Option<Body>) -> Result<Body> {
        let down = arr(self.plane.normal());
        let mut wall = match ring {
            Some(ring) => ring,
            None if self.bore.is_empty() => solid(&self.plane, &self.section, [0.0, long])?,
            None => {
                let bore = self.within(&self.bore, 0.0, [-OFF, long + OFF])?;
                solidcraft_kernel::boolean(&self.within(&self.walls, 0.0, [0.0, long])?, &bore, BoolOp::Cut)?.ok_or(NOT_CARRIED_ON)?
            }
        };
        if let Some(depth) = depth {
            // what lies deeper is left open
            let round = self.walls.first().and_then(|w| sawn::skin(tube, w.face)).filter(|_| self.walls.len() == walls.len());
            let core = if let Some((centre, axis, radius)) = round.filter(|_| self.walls.iter().all(|w| sawn::skin(tube, w.face).is_some())) {
                let middle = vadd(centre, vscale(axis, dot(vsub(arr(self.plane.origin), centre), axis)));
                solidcraft_kernel::cylinder(vsub(middle, vscale(down, OFF)).into(), down.into(), radius - depth, long + 2.0 * OFF)?
            } else if !self.bore.is_empty() {
                self.within(&self.walls, depth, [-OFF, long + OFF])?
            } else {
                let mut core = solid(&self.plane, &Region2 { outer: self.section.outer.clone(), holes: Vec::new() }, [-OFF, long + OFF])?;
                for w in self.walls.iter().filter(|w| tube.planar_face(w.face).is_some()) {
                    core = beyond(&core, vsub(w.at, vscale(w.out, depth)), vscale(w.out, -1.0))?;
                }
                core
            };
            wall = solidcraft_kernel::boolean(&wall, &core, BoolOp::Cut)?.ok_or(NOT_CARRIED_ON)?;
        }
        if walls.len() == self.walls.len() {
            return Ok(wall);
        }
        // (through the corners beside it, as far in as the wall is thick)
        let deep = |w: &Wall| if self.bore.is_empty() { thick } else { thick_at(tube, w).unwrap_or(thick) };
        let along = walls.iter().map(|w| beyond(&wall, vsub(w.at, vscale(w.out, deep(w))), w.out)).collect::<Result<Vec<Body>>>()?;
        match along.as_slice() {
            [one] => Ok(one.clone()),
            more => Ok(solidcraft_kernel::union_all(&more.iter().collect::<Vec<_>>())?),
        }
    }

    fn laid(&self, s: &WeldSettings, parts: &[(&str, &Body)], groove: &[Picked]) -> Result<BuiltWeld> {
        let _span = solidcraft_profile::span("weld", "tube_groove");
        let [tube, base] = self.on.map(|i| parts[i].1);
        within_gap(s, [tube, base], groove_name(s))?;
        let depth = if s.penetration == "partial" { Some(size(s, "s")?) } else { None };
        if (depth.is_some() || s.add_fillet) && (s.both_sides || s.side == "other") {
            return Err(NOT_FROM_INSIDE);
        }
        let thick = self.thickness(tube).ok_or(NOT_CARRIED_ON)?;
        let walls = self.chosen(s, groove, parts);
        // (short of where a round part is widest: past it a tube as wide would come out again)
        let widest = self.under.as_ref().map_or(f64::INFINITY, |(_, deep)| deep - LAP);
        let long = widest.min(self.deep + 3.0 * OFF);
        let runs_out = |p: &Vec3| self.matched && self.under.as_ref().is_some_and(|(round, _)| round.beside(arr(*p)) > round.radius - LAP);
        let partly = depth.filter(|d| *d < thick - 1e-6);
        let height = |p: &Vec3| self.plane.height(*p);
        let filled = |ring: Option<Body>| -> Result<[Vec<Body>; 2]> {
            let level = ring.is_none();
            let wall = self.wall(tube, &walls, thick, partly, long, ring)?;
            // the tube carried on to the other part, without what the cut leaves of it in there
            let mut carried: Vec<Body> = solidcraft_kernel::boolean(&wall, base, BoolOp::Cut)?.ok_or(NOT_CARRIED_ON)?.lumps()?;
            carried.retain(|piece| {
                let ends = ends(piece);
                if level { ends.iter().any(|p| height(p) < 1e-6) } else { tube.nearest_distances(&ends).into_iter().any(|d| d < TOUCH) }
            });
            if carried.iter().flat_map(ends).any(|p| height(&p) > long - 1e-6 && !runs_out(&p)) {
                return Err(HOLE_TOO_WIDE);
            }
            let mut bodies: Vec<Body> = Vec::new();
            for piece in &carried {
                let mut left = solidcraft_kernel::boolean(piece, tube, BoolOp::Cut)?;
                for (_, part) in parts.iter().enumerate().filter(|(i, _)| !self.on.contains(i)) {
                    left = match left {
                        Some(fill) if boxes_cross(&fill, part.1) => solidcraft_kernel::boolean(&fill, part.1, BoolOp::Cut)?,
                        left => left,
                    };
                }
                if let Some(fill) = left {
                    bodies.extend(fill.lumps()?);
                }
            }
            bodies.retain(|fill| fill.volume_at(1e-9).is_none_or(|v| v > CRUMB));
            if bodies.is_empty() { Err(NOTHING_TO_FILL) } else { Ok([carried, bodies]) }
        };
        // (a dip leaves half the metal at the least)
        let raised = raised(s);
        let ring = raised.filter(|(height, _)| !self.matched && -height <= partly.unwrap_or(thick) / 2.0).and_then(|face| {
            if self.bore.is_empty() {
                self.collar([tube, base], thick, face).map(|ring| (ring, None))
            } else {
                self.splayed([tube, base], &walls, [thick, long], face)
            }
        });
        let (ring, told) = ring.map_or((None, None), |(ring, told)| (Some(ring), told));
        let proud = ring.and_then(|ring| filled(Some(ring)).ok());
        let shown = proud.is_some();
        let [carried, mut bodies] = proud.map_or_else(|| filled(None), Ok)?;
        let mut notices: Vec<WeldNotice> = whole_depth(depth, thick).into_iter().collect();
        if s.add_fillet {
            let over = self.fillet(s, parts, &carried)?;
            notices.extend(over.notices.into_iter().filter(|n| matches!(n, WeldNotice::Fillet(_) | WeldNotice::Curved(_))));
            // (one body, as over a groove under an upright wall; side by side where the kernel does not join them)
            let all: Vec<Body> = bodies.into_iter().chain(over.bodies).collect();
            bodies = match solidcraft_kernel::union_all(&all.iter().collect::<Vec<_>>()) {
                Ok(one) => one.lumps()?,
                Err(_) => all,
            };
        } else if raised.is_some() && !shown {
            notices.push(WeldNotice::Curved(FACE_FLAT.to_owned()));
        } else {
            notices.extend(told);
        }
        if !s.both_sides && matches!(s.root.as_str(), "melt_through" | "backing_run") {
            notices.push(WeldNotice::Curved(NO_ROOT_IN_THE_BORE.to_owned()));
        }
        if wants_passes(s) {
            notices.push(WeldNotice::PassesNotShown);
        }
        Ok(BuiltWeld { bodies, notices })
    }

    /// The fillet added over the groove: the one a fillet weld lays round the tube `carried` on to the other part.
    fn fillet(&self, s: &WeldSettings, parts: &[(&str, &Body)], carried: &[Body]) -> Result<BuiltWeld> {
        let [on] = carried else { return Err(NOT_CARRIED_ON) };
        let [tube, base] = self.on;
        let now: Vec<(&str, &Body)> = parts.iter().enumerate().map(|(i, &(name, body))| (name, if i == tube { on } else { body })).collect();
        // its outer edges on the other part: beside a face past which the tube does not go on
        let outer = |face: usize, p: P3| {
            let way = normal(on, face, p)?;
            if !self.bore.is_empty() {
                return self.walls.iter().any(|w| dot(way, w.out) > SQUARE).then_some(());
            }
            let clear = on.face_hits_by_ray(vadd(p, vscale(way, TOUCH)), way).is_ok_and(|hits| hits.is_empty());
            (clear && dot(way, arr(self.plane.normal())).abs() < 1e-6).then_some(())
        };
        let mut line: Vec<WeldPick> = Vec::new();
        for (edge, (faces, points)) in on.edge_faces_and_points().iter().enumerate() {
            if parts[base].1.nearest_distances(points).into_iter().any(|d| d > 1e-3) {
                continue;
            }
            let Some(p) = solidcraft_kernel::edge_middle(on, edge).ok().flatten().map(arr) else { continue };
            if faces.iter().any(|&f| outer(f as usize, p).is_some()) {
                line.push(WeldPick {
                    point: None,
                    edge: Some(p),
                    face: None,
                    body: Some(parts[tube].0.to_owned()),
                    index: Some(edge),
                    name: None,
                    from_edges: None,
                    source: None,
                });
            }
        }
        if line.is_empty() {
            return Err(NOT_CARRIED_ON);
        }
        let mut asked = WeldSettings { weld_type: "fillet".into(), add_fillet: false, all_around: s.all_around || line.len() == 1, ..s.clone() };
        (asked.penetration, asked.root, asked.side) = ("full".into(), "as_welded".into(), "arrow".into());
        (asked.passes_shown, asked.root_height) = (false, None);
        asked.picks = [("line".to_owned(), line)].into_iter().collect();
        let leg = s.size.get("z").copied();
        asked.size = s.size.iter().filter(|(key, _)| key.as_str() == "h").map(|(key, h)| (key.clone(), *h)).collect();
        asked.size_by_leg = leg.is_some();
        let (key, own) = leg.map_or(("a", s.size.get("a").copied().unwrap_or(ADDED_THROAT)), |z| ("z", z));
        asked.size.insert(key.to_owned(), own);
        let _asking = Asking::start(&now);
        super::build_parts(&asked, &now, None, false).map(|(built, _)| built)
    }
}

/// How thick `tube`'s wall `w` is.
fn thick_at(tube: &Body, w: &Wall) -> Option<f64> {
    let hits = tube.face_hits_by_ray(vadd(w.at, vscale(w.out, OFF)), vscale(w.out, -1.0)).ok()?;
    let skin = hits.first()?.distance;
    hits.iter().map(|hit| hit.distance - skin).find(|d| *d > 1e-6)
}

/// Whether two flat walls lie in one plane.
fn one_plane(a: &Wall, b: &Wall) -> bool {
    dot(a.out, b.out) > SQUARE && dot(vsub(a.at, b.at), b.out).abs() < TOUCH
}

/// Flat `walls`, one for each plane.
fn planes(walls: &[Wall]) -> Vec<&Wall> {
    walls.iter().enumerate().filter(|(i, w)| !walls[..*i].iter().any(|o| one_plane(o, w))).map(|(_, w)| w).collect()
}

/// The way along a tube: its round side's axis, or its longest straight edge.
fn along(tube: &Body, edges: &[(Vec<u32>, Vec<Vec3>)]) -> Option<P3> {
    if let Some((_, axis, _)) = two_largest(tube).first().and_then(|&face| sawn::skin(tube, face)) {
        return Some(axis);
    }
    let straight = edges.iter().enumerate().filter(|(edge, _)| matches!(tube.edge_curve_kind(*edge), EdgeCurveKind::Line));
    let ends = straight.filter_map(|(_, (_, points))| Some([arr(*points.first()?), arr(*points.last()?)]));
    let [a, b] = ends.max_by(|x, y| run_length(*x).total_cmp(&run_length(*y)))?;
    vunit(vsub(b, a))
}

/// Places along an edge's `points`; its ends and its middle where it has its ends alone.
fn places(points: &[Vec3]) -> Vec<P3> {
    match points {
        &[a, b] => vec![arr(a), vscale(vadd(arr(a), arr(b)), 0.5), arr(b)],
        more => more.iter().step_by((more.len() / PLACES).max(1)).copied().map(arr).collect(),
    }
}

/// The points of a body's edges.
fn ends(body: &Body) -> Vec<Vec3> {
    body.edge_faces_and_points().into_iter().flat_map(|(_, points)| points).collect()
}

/// `region` of `plane` from the first to the second of `span` along its normal, one body.
fn solid(plane: &Plane, region: &Region2, [from, to]: [f64; 2]) -> Result<Body> {
    let mut made = solidcraft_kernel::extrude(plane, std::slice::from_ref(region), from, to)?;
    made.pop().filter(|_| made.is_empty()).ok_or(NOT_CARRIED_ON)
}

/// What of `body` lies past the plane through `at`, the way `way`.
fn beyond(body: &Body, at: P3, way: P3) -> Result<Body> {
    let plane = Plane::from_normal(Vec3::from(at), Vec3::from(way)).ok_or(NOT_CARRIED_ON)?;
    solidcraft_kernel::half_space(body, &plane, true)?.0.ok_or(NOT_CARRIED_ON)
}

/// The way out of the face `face` of `body` at `at`.
fn normal(body: &Body, face: usize, at: P3) -> Option<P3> {
    body.face_normal_at(face, at.into()).ok().flatten().map(arr)
}

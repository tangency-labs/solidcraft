//! Whether welded parts can be hot dip galvanised as they are drawn (#24180 W70): the hollow spaces they close
//! need holes that let the air out and the zinc drain, and so does an overlap welded shut all round. ISO
//! 14713-2:2009 (first edition), 4.4 and Annex A; BS EN 1090-2:2008+A1:2011 10.5 and 10.6 ask for the holes too.
//! A check of the exact model, not of the work of the galvaniser, who is to be asked where the holes go.

use solidcraft_kernel::api::topology::TopoShell;
use solidcraft_kernel::api::{Vec2, Vec3};
use solidcraft_kernel::{Body, FaceSurface, KernelError, PointClass, affine, cylinder, face_surface, union_all};

use crate::weld_grade::{Finding, Grade};

/// Holes in small fabrications: "a typical minimum … is 10 mm diameter" (Annex A, above Figure A.4).
const SMALLEST: f64 = 10.0;
/// Holes in larger fabrications: "about 25 % of the diameter of the member" (the same place).
const SHARE: f64 = 0.25;

const SEALED: &str = "ISO 14713-2:2009 4.4 and Annex A, Figures A.4 to A.6";
const SIZES: &str = "ISO 14713-2:2009 Annex A, text to Figure A.4";
const PLACES: &str = "ISO 14713-2:2009 Annex A, Figures A.4 to A.6";
const OVERLAPS: &str = "ISO 14713-2:2009 Annex A, Figure A.2; BS EN 1090-2:2008+A1:2011 10.6";

/// How far (mm) a plug reaches past the hole it fills, all round and at both ends, so that none of its faces lies
/// in one of the part's; and how near two faces are the same.
const PAST: f64 = 0.05;

/// Whether a finish, as the user typed it, is hot dip galvanising after fabrication: in English, French, Spanish,
/// German or Dutch, or by ISO 1461. Not zinc laid by electricity or as paint, nor sheet bought galvanised ("DX51D+Z275").
pub fn hot_dip(finish: &str) -> bool {
    // (what is said not to be galvanised, such as the threads, says nothing of the rest)
    let not = [
        "not hot dip galvani",
        "not hot dipped galvani",
        "not galvani",
        "not hdg",
        "non hot dip galvani",
        "non galvani",
        "no galvani",
        "ungalvani",
        "nicht feuerverzink",
        "nicht verzink",
        "unverzink",
        "niet thermisch verzink",
        "niet verzink",
    ];
    let finish = not.iter().fold(finish.to_lowercase().replace('-', " "), |finish, not| finish.replace(not, " "));
    let says = |words: &[&str]| words.iter().any(|word| finish.contains(word));
    let others = ["electro", "elektro", "galvanisch", "pre galv", "pregalv", "sendzimir", "10346", "+z", "cold galv"];
    says(&["galvani", "verzink", "1461", "hdg"]) && !says(&others)
}

/// A round hole through a wall: its mouth, the unit way in, how wide and how deep it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bore {
    pub at: [f64; 3],
    pub axis: [f64; 3],
    pub d: f64,
    pub depth: f64,
}

impl Bore {
    /// Its two ends on its axis, `past` farther out.
    fn ends(&self, past: f64) -> [[f64; 3]; 2] {
        [-past, self.depth + past].map(|t| on_from(self.at, self.axis, t))
    }

    /// Four points round its wall, [`PAST`] inside it, at the height of `end`.
    fn rim(&self, end: [f64; 3]) -> Vec<[f64; 3]> {
        let Some([u, v]) = AXES.into_iter().find_map(|hint| cad_geom::affine::frame_axes(self.axis, hint)) else { return Vec::new() };
        let r = self.d / 2.0 - PAST;
        [[r, 0.0], [0.0, r], [-r, 0.0], [0.0, -r]].map(|[a, b]| affine::parallelogram_point(end, u, v, a, b)).to_vec()
    }
}

/// A hole into a hollow space.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Vent {
    /// Its place among the holes: a hole between two spaces is one of each.
    hole: usize,
    d: f64,
    /// Where it lies along the space and across it, from its middle; `None` in a space whose shape is not read.
    place: Option<(f64, Vec2)>,
}

/// A hollow space that welded parts close but for its holes.
#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    /// The parts round it, by their places among those given.
    pub parts: Vec<usize>,
    /// How wide the member round it is outside, the smaller way (mm): its diameter. `None` where its shape is not read
    /// (its largest wall is no flat or round one).
    across: Option<f64>,
    vents: Vec<Vent>,
}

impl Space {
    /// What is wrong with its holes, the worst of it: none or one, too small, or not opposite each other. `names`:
    /// the names of all the parts.
    pub fn finding(&self, names: &[&str]) -> Option<Finding> {
        let of: Vec<String> = self.parts.iter().filter_map(|&i| names.get(i)).map(|name| format!("\"{name}\"")).collect();
        let space = format!("The hollow space {} {}", if of.len() > 1 { "between" } else { "in" }, of.join(", "));
        let row = |rule, grade, value: f64, limit: f64, unit, source, why: String| {
            let text = format!("{space} {why}. Ask the galvaniser where the holes are best.");
            Some(Finding { rule, grade, value: Some(value), limit: Some(limit), unit, source: Some(source), text })
        };
        let mut sizes: Vec<f64> = self.vents.iter().map(|v| tenth(v.d)).collect();
        sizes.sort_by(|a, b| b.total_cmp(a));
        let needed = self.across.map(|across| tenth((SHARE * across).max(SMALLEST)));
        let of_size = needed.map_or_else(String::new, |needed| format!(" of {needed:.1} mm or more"));
        let asked = format!("two holes{of_size}, diagonally opposite each other and as near its two ends as they can be");
        match (&sizes[..], self.across.zip(needed)) {
            ([], _) => {
                let why = format!("is closed: it can burst in the zinc bath. To be hot dip galvanised it needs {asked}");
                row("vent_missing", Grade::Fault, 0.0, 2.0, "", SEALED, why)
            }
            ([_], _) => row("vent_missing", Grade::Notice, 1.0, 2.0, "", SEALED, format!("has one hole. To be hot dip galvanised it needs {asked}")),
            (_, None) => {
                let text = format!("{space} has holes, but its shape could not be read: look at their size and place yourself.");
                Some(Finding::plain("vent_unread", Grade::Notice, text))
            }
            ([_, second, ..], Some((across, needed))) if *second < needed => {
                let why = format!(
                    "has holes too small to vent and drain it: {second:.1} mm. The standard gives {SMALLEST:.1} mm as the least in small fabrications \
                     and about a quarter of the member's width, here {across:.1} mm, in larger ones; it does not say where larger begins, so the \
                     larger of the two is asked here: {needed:.1} mm"
                );
                row("vent_size", Grade::Notice, *second, needed, "mm", SIZES, why)
            }
            (_, Some((_, needed))) => {
                let wide: Vec<(f64, Vec2)> = self.vents.iter().filter(|v| tenth(v.d) >= needed).filter_map(|v| v.place).collect();
                // (on opposite sides of the middle line: neither both on it nor beside each other)
                let across = |a: Vec2, b: Vec2| affine::distance_along([0.0; 3], flat(a), flat(b)) < -PAST;
                let paired = wide.iter().any(|a| wide.iter().any(|b| a.0 < 0.0 && b.0 > 0.0 && across(a.1, b.1)));
                let why = "has no two holes that vent and drain it: one belongs near each end, the two diagonally opposite each other";
                let text = format!("{space} {why}. Ask the galvaniser where the holes are best.");
                (!paired).then(|| Finding { source: Some(PLACES), ..Finding::plain("vent_place", Grade::Notice, text) })
            }
        }
    }

    /// Whether a hole leads from this space into `other`.
    fn opens_into(&self, other: &Self) -> bool {
        self.vents.iter().any(|v| other.vents.iter().any(|o| o.hole == v.hole))
    }
}

/// `spaces`, those that open only into each other made one with no hole: nothing leads out of them.
fn closed_together(spaces: Vec<Space>) -> Vec<Space> {
    let mut groups: Vec<Vec<Space>> = Vec::new();
    for space in spaces {
        let (joined, apart): (Vec<_>, Vec<_>) = groups.into_iter().partition(|group| group.iter().any(|other| other.opens_into(&space)));
        groups = apart;
        groups.push(joined.into_iter().flatten().chain([space]).collect());
    }
    let mut out = Vec::new();
    for group in groups {
        let spaces_of = |hole: usize| group.iter().filter(|space| space.vents.iter().any(|v| v.hole == hole)).count();
        if group.len() < 2 || group.iter().flat_map(|space| &space.vents).any(|v| spaces_of(v.hole) < 2) {
            out.extend(group);
            continue;
        }
        let mut parts: Vec<usize> = group.iter().flat_map(|space| space.parts.iter().copied()).collect();
        parts.sort_unstable();
        parts.dedup();
        let across = group.iter().filter_map(|space| space.across).max_by(f64::total_cmp);
        out.push(Space { parts, across, vents: Vec::new() });
    }
    out
}

/// The point `t` on from `at` along `way`.
fn on_from(at: [f64; 3], way: [f64; 3], t: f64) -> [f64; 3] {
    affine::parallelogram_point(at, way, [0.0; 3], t, 0.0)
}

/// A place in the plane across a space, as a point in space.
fn flat(v: Vec2) -> [f64; 3] {
    [v.x, v.y, 0.0]
}

/// `v` as it is told, to 0.1 mm.
fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// The hollow spaces `parts` and the `beads` between them close, the holes in their walls, among `bores`, left out:
/// each hole is filled with a plug, and what is closed then is a space with those holes. A space with an opening
/// that is no round hole (an open end, a cropped corner) is none. With them, whether the beads were joined: the kernel
/// may refuse them, and a space that only a bead closes is not found then.
///
/// # Errors
/// The errors of the kernel calls.
pub fn spaces(parts: &[&Body], beads: &[&Body], bores: &[Bore]) -> Result<(Vec<Space>, bool), KernelError> {
    let in_the_open = |p: [f64; 3]| parts.iter().all(|part| matches!(part.classify_point(p.into()), Ok(PointClass::Outside)));
    // (a tube's own bore ends at its end plates, also where a plate has a hole of its own in the middle: a hole
    // through a wall is open round its rim too)
    let open = |end: [f64; 3], bore: &Bore| {
        let rim = bore.rim(end);
        in_the_open(end) && 2 * rim.iter().filter(|p| in_the_open(**p)).count() >= rim.len()
    };
    // (a plug weld's hole is no hole any more)
    let filled = |bore: &Bore| {
        let middle = on_from(bore.at, bore.axis, bore.depth / 2.0);
        beads.iter().any(|bead| matches!(bead.classify_point(middle.into()), Ok(PointClass::Inside)))
    };
    let holes: Vec<&Bore> = bores.iter().filter(|&bore| bore.ends(PAST).into_iter().all(|end| open(end, bore)) && !filled(bore)).collect();
    let plug = |bore: &&Bore| cylinder(bore.ends(PAST)[0].into(), bore.axis.into(), bore.d / 2.0 + PAST, bore.depth + 2.0 * PAST);
    let plugs: Vec<Body> = holes.iter().map(plug).collect::<Result<_, _>>()?;
    let joined = |beads: &[&Body]| union_all(&parts.iter().copied().chain(&plugs).chain(beads.iter().copied()).collect::<Vec<_>>());
    let (whole, with_beads) = match joined(beads) {
        Ok(whole) => (whole, true),
        Err(_) if !beads.is_empty() => (joined(&[])?, false),
        Err(e) => return Err(e),
    };
    let mut found = Vec::new();
    for lump in whole.lumps()? {
        let shells = lump.topology().shells().into_iter().filter_map(|shell| match shell {
            TopoShell::Faces { faces, .. } => Some(Shell::of(&lump, faces.into_iter().map(|(face, _)| face).collect())),
            _ => None,
        });
        let mut shells: Vec<Shell> = shells.collect();
        // (the outside of the piece reaches farthest)
        shells.sort_by(|a, b| b.size().total_cmp(&a.size()));
        found.extend(shells.iter().skip(1).map(|shell| shell.space(&lump, parts, &holes)));
    }
    Ok((closed_together(found), with_beads))
}

/// One closed skin of a body: its faces, their edges' points, and its straight edges' ends.
struct Shell {
    faces: Vec<u32>,
    points: Vec<[f64; 3]>,
    straight: Vec<[[f64; 3]; 2]>,
}

impl Shell {
    fn of(body: &Body, faces: Vec<u32>) -> Self {
        let at = |p: &Vec3| [p.x, p.y, p.z];
        let (mut points, mut straight) = (Vec::new(), Vec::new());
        for (beside, along) in body.edge_faces_and_points() {
            if !beside.iter().any(|face| faces.contains(face)) {
                continue;
            }
            points.extend(along.iter().map(at));
            if let [a, b] = &along[..] {
                straight.push([at(a), at(b)]);
            }
        }
        Self { faces, points, straight }
    }

    /// How far its points reach along the unit `way`: the least and the most, from the origin.
    fn reach(&self, way: [f64; 3]) -> [f64; 2] {
        let along = self.points.iter().map(|&p| affine::distance_along([0.0; 3], way, p));
        along.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)])
    }

    /// Its box's three sides together.
    fn size(&self) -> f64 {
        let sides = AXES.map(|way| self.reach(way)).map(|[lo, hi]| (hi - lo).max(0.0));
        sides.iter().sum()
    }

    /// The space inside it, a shell in `body`.
    fn space(&self, body: &Body, parts: &[&Body], holes: &[&Bore]) -> Space {
        let frame = self.frame(body);
        let into = |(hole, bore): (usize, &&Bore)| {
            let end = bore.ends(PAST).into_iter().find(|&end| {
                body.nearest_face(end.into()).is_some_and(|(d, face)| d <= 1e-3 && u32::try_from(face).is_ok_and(|face| self.faces.contains(&face)))
            })?;
            let place = frame.map(|(centre, [way, u, v], _)| {
                let along = |dir: [f64; 3]| affine::distance_along(centre, dir, end);
                (along(way), Vec2::new(along(u), along(v)))
            });
            Some(Vent { hole, d: bore.d, place })
        };
        let points: Vec<Vec3> = self.points.iter().map(|&p| p.into()).collect();
        let round_it = |part: &&Body| part.nearest_distances(&points).into_iter().any(|d| d <= PAST);
        Space {
            parts: parts.iter().enumerate().filter(|(_, part)| round_it(part)).map(|(i, _)| i).collect(),
            across: frame.map(|(.., across)| across),
            vents: holes.iter().enumerate().filter_map(into).collect(),
        }
    }

    /// The middle of the space inside it, its three unit directions (the way it runs first) and how wide the member
    /// round it is outside, the smaller way; `None` where its shape is not read (no flat or round wall is its largest).
    fn frame(&self, body: &Body) -> Option<([f64; 3], [[f64; 3]; 3], f64)> {
        // it runs along its largest wall: a round one's axis, a flat one's longest straight edge
        let area = |face: &u32| body.face_area(*face as usize).ok().flatten().unwrap_or(0.0);
        let largest = self.faces.iter().max_by(|a, b| area(a).total_cmp(&area(b)))?;
        let (way, across) = match face_surface(body, *largest as usize)? {
            FaceSurface::Cylinder { axis, .. } => (axis.vec(), None),
            FaceSurface::Plane { normal, .. } => {
                let length = |[a, b]: &[[f64; 3]; 2]| {
                    let way = affine::directed_unit([b[0] - a[0], b[1] - a[1], b[2] - a[2]])?;
                    Some((affine::distance_along(*a, way, *b), way))
                };
                let (_, way) = self.straight.iter().filter_map(length).max_by(|a, b| a.0.total_cmp(&b.0))?;
                (way.into(), Some(normal.vec()))
            }
            _ => return None,
        };
        let way = [way.x, way.y, way.z];
        let across = across.map(|n: Vec3| [n.x, n.y, n.z]);
        let [u, v] = across.into_iter().chain(AXES).find_map(|hint| cad_geom::affine::frame_axes(way, hint))?;
        let to_middle = |at: [f64; 3], dir: [f64; 3]| {
            let [lo, hi] = self.reach(dir);
            on_from(at, dir, (lo + hi) / 2.0)
        };
        let centre = [way, u, v].into_iter().fold([0.0; 3], to_middle);
        // from its middle out through a wall and on to the wall's outside, both ways
        let wall = |dir: [f64; 3]| body.face_hits_by_ray(centre, dir).ok()?.get(1).map(|hit| hit.distance);
        let wide = |dir: [f64; 3]| {
            let [lo, hi] = self.reach(dir);
            wall(dir).zip(wall(dir.map(|c| -c))).map_or(hi - lo, |(a, b)| a + b)
        };
        Some((centre, [way, u, v], wide(u).min(wide(v))))
    }
}

const AXES: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Two parts lying flat on each other, welded all round, with no hole between them.
#[derive(Debug, Clone, PartialEq)]
pub struct Overlap {
    pub parts: [usize; 2],
    /// mm².
    area: f64,
}

impl Overlap {
    /// What the user is told of it.
    pub fn finding(&self, names: &[&str]) -> Finding {
        let [a, b] = self.parts.map(|i| names.get(i).copied().unwrap_or_default());
        let text = format!(
            "\"{a}\" and \"{b}\" lie on each other over {:.0} mm² and are welded shut all round: what is caught between them can burst in the \
             zinc bath. To be hot dip galvanised one of them needs a hole there, larger for a larger overlap. BS EN 1090-2 10.6 excepts \
             an overlap so small that the risk is assessed as not significant, but gives no size: ask the galvaniser.",
            self.area
        );
        Finding { source: Some(OVERLAPS), ..Finding::plain("vent_overlap", Grade::Fault, text) }
    }
}

/// The overlaps of `parts` that `beads` close all round and none of `bores` opens. A whole side of a plate only (not
/// the end of one that stands on another): shortcut: parts that overlap over a piece of their sides, as two crossed
/// channels do, are not read; cut the two sides' common piece out if they are asked for.
pub fn overlaps(parts: &[&Body], beads: &[&Body], bores: &[Bore]) -> Vec<Overlap> {
    let mut found: Vec<Overlap> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let mut faces: Vec<(f64, usize)> = (0..part.face_count()).map(|f| (part.face_area(f).ok().flatten().unwrap_or(0.0), f)).collect();
        faces.sort_by(|a, b| b.0.total_cmp(&a.0));
        let edges = part.edge_faces_and_points();
        for (area, face) in faces.into_iter().take(2).filter(|(_, f)| part.planar_face(*f).is_some()) {
            let Some((rim, inside)) = rim_and_inside(&edges, face) else { continue };
            let all: Vec<Vec3> = rim.iter().chain(&inside).map(|&p| p.into()).collect();
            let on = |other: &&Body| other.nearest_distances(&all).into_iter().all(|d| d <= PAST);
            let Some(j) = parts.iter().enumerate().find(|(j, other)| *j != i && on(other)).map(|(j, _)| j) else { continue };
            let rim: Vec<Vec3> = rim.iter().map(|&p| p.into()).collect();
            let from_beads: Vec<Vec<f64>> = beads.iter().map(|bead| bead.nearest_distances(&rim)).collect();
            let shut = (0..rim.len()).all(|k| from_beads.iter().any(|bead| bead.get(k).is_some_and(|d| *d <= PAST)));
            // (a hole's end on its axis lies in the hole, not on the face: found from the hole's rim)
            let opens = |bore: &Bore| {
                bore.ends(0.0).into_iter().any(|end| part.point_lies_on_face(face, end.into(), bore.d / 2.0 + PAST).is_ok_and(|on| on.is_some()))
            };
            let pair = [i.min(j), i.max(j)];
            if shut && !bores.iter().any(opens) && !found.iter().any(|o| o.parts == pair) {
                found.push(Overlap { parts: pair, area });
            }
        }
    }
    found
}

/// Points round the rim of face `face`, its edges' and halfway between them, and points between those and its
/// middle. `None` for a face with no edges.
fn rim_and_inside(edges: &[(Vec<u32>, Vec<Vec3>)], face: usize) -> Option<(Vec<[f64; 3]>, Vec<[f64; 3]>)> {
    let mut rim: Vec<[f64; 3]> = Vec::new();
    let halfway = |a: [f64; 3], b: [f64; 3]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
    for (_, points) in edges.iter().filter(|(beside, _)| beside.iter().any(|f| *f as usize == face)) {
        let points: Vec<[f64; 3]> = points.iter().map(|p| [p.x, p.y, p.z]).collect();
        rim.extend(points.windows(2).filter_map(|w| Some(halfway(*w.first()?, *w.last()?))));
        rim.extend(points);
    }
    let sum = rim.iter().copied().reduce(|a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]])?;
    let middle = sum.map(|c| c / rim.len() as f64);
    let inside = rim.iter().map(|&p| halfway(p, middle)).chain([middle]).collect();
    Some((rim, inside))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::weld_motion_tests::block;
    use solidcraft_kernel::{BoolOp, boolean};

    /// A square tube 100 x 100 x 5, 400 long along x, with an end plate 10 thick on each end, and `holes` drilled
    /// through its walls: each a point on the outside, the way in and the diameter.
    fn boxed(holes: &[([f64; 3], [f64; 3], f64)]) -> (Vec<Body>, Vec<Bore>) {
        let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let mut tube = cut(&block([0.0, -50.0, -50.0], [400.0, 50.0, 50.0]), &block([-1.0, -45.0, -45.0], [401.0, 45.0, 45.0]));
        for &(at, axis, d) in holes {
            tube = cut(&tube, &cylinder(on_from(at, axis, -1.0).into(), axis.into(), d / 2.0, 7.0).unwrap());
        }
        let plates = [block([-10.0, -60.0, -60.0], [0.0, 60.0, 60.0]), block([400.0, -60.0, -60.0], [410.0, 60.0, 60.0])];
        let bores = holes.iter().map(|&(at, axis, d)| Bore { at, axis, d, depth: 5.0 }).collect();
        (std::iter::once(tube).chain(plates).collect(), bores)
    }

    fn told(holes: &[([f64; 3], [f64; 3], f64)]) -> Vec<(&'static str, Grade, Option<f64>, Option<f64>)> {
        let (parts, bores) = boxed(holes);
        let found = read(&parts, &[], &bores);
        assert_eq!(found.len(), 1, "one hollow space, its holes filled");
        assert!(found[0].parts == [0, 1, 2] && found[0].across.is_some_and(|d| (d - 100.0).abs() < 1e-6), "{found:?}");
        rows(&found)
    }

    fn read(parts: &[Body], beads: &[&Body], bores: &[Bore]) -> Vec<Space> {
        spaces(&parts.iter().collect::<Vec<_>>(), beads, bores).unwrap_or_else(|e| panic!("{e}")).0
    }

    fn rows(found: &[Space]) -> Vec<(&'static str, Grade, Option<f64>, Option<f64>)> {
        found.iter().filter_map(|space| space.finding(&["A", "B", "C", "D"])).map(|f| (f.rule, f.grade, f.value, f.limit)).collect()
    }

    /// ISO 14713-2:2009 Annex A: two holes diagonally opposite each other near the two ends, 10 mm at least and
    /// about a quarter of the member: 25 mm for this one of 100.
    #[test]
    fn a_closed_box_section_wants_two_holes_opposite_each_other_w70() {
        let (down, up) = ([0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
        let (top, bottom) = (|x: f64, d: f64| ([x, 0.0, 50.0], down, d), |x: f64, d: f64| ([x, 0.0, -50.0], up, d));
        assert_eq!(told(&[]), [("vent_missing", Grade::Fault, Some(0.0), Some(2.0))]);
        assert_eq!(told(&[top(30.0, 25.0)]), [("vent_missing", Grade::Notice, Some(1.0), Some(2.0))]);
        assert_eq!(told(&[top(30.0, 25.0), bottom(370.0, 12.0)]), [("vent_size", Grade::Notice, Some(12.0), Some(25.0))]);
        // both at one end, or both on top
        let place = [("vent_place", Grade::Notice, None, None)];
        assert_eq!(told(&[top(30.0, 25.0), bottom(80.0, 25.0)]), place);
        assert_eq!(told(&[top(30.0, 25.0), top(370.0, 25.0)]), place);
        assert!(told(&[top(30.0, 25.0), bottom(370.0, 25.0)]).is_empty());
    }

    /// The tube with one end open closes nothing.
    #[test]
    fn a_box_section_open_at_one_end_is_no_closed_space_w70() {
        let (parts, bores) = boxed(&[]);
        assert!(read(&parts[..2], &[], &bores).is_empty());
    }

    /// The tube with a wall across its middle, a 20 hole in that: two spaces that open only into each other, so one
    /// closed one. With a hole of 25 to the outside in one half, that half has two holes, one under 25; the other
    /// half has the one in the wall.
    #[test]
    fn spaces_that_open_only_into_each_other_are_closed_w70() {
        let (top, way) = ([30.0, 0.0, 50.0], [1.0, 0.0, 0.0]);
        let with_wall = |holes: &[([f64; 3], [f64; 3], f64)]| {
            let (mut parts, mut bores) = boxed(holes);
            let drill = cylinder([194.0, 0.0, 0.0].into(), way.into(), 10.0, 12.0).unwrap();
            parts.push(boolean(&block([195.0, -45.0, -45.0], [205.0, 45.0, 45.0]), &drill, BoolOp::Cut).unwrap().unwrap());
            bores.push(Bore { at: [195.0, 0.0, 0.0], axis: way, d: 20.0, depth: 10.0 });
            read(&parts, &[], &bores)
        };
        let shut = with_wall(&[]);
        assert!(rows(&shut) == [("vent_missing", Grade::Fault, Some(0.0), Some(2.0))] && shut[0].parts == [0, 1, 2, 3], "{shut:?}");
        let mut open = rows(&with_wall(&[(top, [0.0, 0.0, -1.0], 25.0)]));
        open.sort_by_key(|row| row.0);
        assert_eq!(open, [("vent_missing", Grade::Notice, Some(1.0), Some(2.0)), ("vent_size", Grade::Notice, Some(20.0), Some(25.0))]);
    }

    /// A round tube 114 x 5 with a hole in the middle of both end plates: its own bore of 104 is no hole in a wall. A
    /// quarter of 114 is 28.5: holes of 10 are too small, holes of 30 not opposite each other.
    #[test]
    fn holes_in_the_middle_of_both_end_plates_are_told_w70() {
        let way = [1.0, 0.0, 0.0];
        let rod = |from: f64, d: f64, length: f64| cylinder([from, 0.0, 0.0].into(), way.into(), d / 2.0, length).unwrap();
        let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let told = |d: f64| {
            let plate = |x: f64| cut(&block([x, -60.0, -60.0], [x + 10.0, 60.0, 60.0]), &rod(x - 1.0, d, 12.0));
            let parts = [cut(&rod(0.0, 114.0, 400.0), &rod(-1.0, 104.0, 402.0)), plate(-10.0), plate(400.0)];
            let bore = |x: f64, d: f64, depth: f64| Bore { at: [x, 0.0, 0.0], axis: way, d, depth };
            rows(&read(&parts, &[], &[bore(0.0, 104.0, 400.0), bore(-10.0, d, 10.0), bore(400.0, d, 10.0)]))
        };
        assert_eq!(told(10.0), [("vent_size", Grade::Notice, Some(10.0), Some(28.5))]);
        assert_eq!(told(30.0), [("vent_place", Grade::Notice, None, None)]);
    }

    /// Two blocks with half a ball of 30 cut out of each: a space with no flat or round wall. Closed it is a fault as
    /// any other; with two holes the user is asked to look himself.
    #[test]
    fn a_closed_space_of_another_shape_is_told_w70() {
        let ball = solidcraft_kernel::sphere([0.0; 3].into(), 30.0).unwrap();
        let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
        let halves = |holes: &[f64]| {
            let mut left = cut(&block([-50.0; 3], [0.0, 50.0, 50.0]), &ball);
            for &x in holes {
                left = cut(&left, &cylinder([x, 0.0, 0.0].into(), [0.0, 0.0, 1.0].into(), 2.0, 60.0).unwrap());
            }
            [left, cut(&block([0.0, -50.0, -50.0], [50.0; 3]), &ball)]
        };
        assert_eq!(rows(&read(&halves(&[]), &[], &[])), [("vent_missing", Grade::Fault, Some(0.0), Some(2.0))]);
        // (through the ball's wall, which is at z 28.3 and 22.4 over x -10 and -20)
        let bore = |x: f64| Bore { at: [x, 0.0, 50.0], axis: [0.0, 0.0, -1.0], d: 4.0, depth: 30.0 };
        assert_eq!(rows(&read(&halves(&[-10.0, -20.0]), &[], &[bore(-10.0), bore(-20.0)])), [("vent_unread", Grade::Notice, None, None)]);
    }

    /// A bead the kernel does not join (a mesh) is said to be left out: a space it closes is not found without it.
    #[test]
    fn a_bead_that_does_not_join_is_not_passed_over_w70() {
        let (parts, bores) = boxed(&[]);
        let corners = [[0.0; 3], [9.0, 0.0, 0.0], [0.0, 9.0, 0.0], [0.0, 0.0, 9.0]].map(Vec3::from);
        let bead = solidcraft_kernel::mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).unwrap();
        let parts: Vec<&Body> = parts.iter().collect();
        let (found, with_beads) = spaces(&parts[..2], &[&bead], &bores).unwrap();
        assert!(found.is_empty() && !with_beads);
        assert!(spaces(&parts, &[], &bores).unwrap().1);
    }

    /// A cover plate 100 x 60 on a base with a bead of 5 on each side: shut, a fault as any closed space without a hole,
    /// also a small one of 10 x 60 (AlexanderMech, 24 Dec); not with a hole through the base, nor with no bead on one side.
    /// A web standing on the base so is no overlap.
    #[test]
    fn an_overlap_welded_all_round_wants_a_hole_w70() {
        let base = block([-100.0, -60.0, -8.0], [100.0, 60.0, 0.0]);
        let cover = block([-50.0, -30.0, 0.0], [50.0, 30.0, 8.0]);
        let beads = [
            block([-55.0, -35.0, 0.0], [55.0, -30.0, 5.0]),
            block([-55.0, 30.0, 0.0], [55.0, 35.0, 5.0]),
            block([-55.0, -30.0, 0.0], [-50.0, 30.0, 5.0]),
            block([50.0, -30.0, 0.0], [55.0, 30.0, 5.0]),
        ];
        let beads: Vec<&Body> = beads.iter().collect();
        let shut = overlaps(&[&base, &cover], &beads, &[]);
        assert!(matches!(&shut[..], [Overlap { parts: [0, 1], area }] if (area - 6000.0).abs() < 1e-6), "{shut:?}");
        let row = shut[0].finding(&["Base", "Cover"]);
        assert!((row.rule, row.grade) == ("vent_overlap", Grade::Fault) && row.text.contains("10.6 excepts"), "{row:?}");
        let small =
            [block([-5.0, -30.0, 0.0], [5.0, 30.0, 8.0]), block([5.0, -30.0, 0.0], [10.0, 30.0, 5.0]), block([-10.0, -30.0, 0.0], [-5.0, 30.0, 5.0])];
        let found = overlaps(&[&base, &small[0]], &[beads[0], beads[1], &small[1], &small[2]], &[]);
        assert_eq!(found.iter().map(|lap| lap.finding(&["Base", "Cover"]).grade).collect::<Vec<_>>(), [Grade::Fault]);
        assert!(overlaps(&[&base, &cover], &beads[..3], &[]).is_empty());
        let drill = cylinder([0.0, 0.0, -9.0].into(), [0.0, 0.0, 1.0].into(), 5.0, 10.0).unwrap();
        let drilled = boolean(&base, &drill, BoolOp::Cut).unwrap().unwrap();
        let hole = Bore { at: [0.0, 0.0, -8.0], axis: [0.0, 0.0, 1.0], d: 10.0, depth: 8.0 };
        assert!(overlaps(&[&drilled, &cover], &beads, &[hole]).is_empty());
        let web = block([-50.0, -30.0, 0.0], [50.0, 30.0, 200.0]);
        assert!(overlaps(&[&base, &web], &beads, &[]).is_empty());
    }

    #[test]
    fn a_finish_says_hot_dip_galvanised_w70() {
        assert!(["Hot dip galvanised", "HDG 85 µm", "ISO 1461", "feuerverzinkt", "Galvanisé à chaud"].into_iter().all(hot_dip));
        let others =
            ["", "Powder coat, RAL 9005", "Zinc plate", "Electro-galvanized", "galvanisch verzinkt", "DX51D+Z275 galvanized", "Not galvanised"];
        assert!(!others.into_iter().any(hot_dip));
        let not = ["Not hot dip galvanised", "not HDG", "nicht feuerverzinkt", "Non galvanisé", "no galvanizado", "niet thermisch verzinkt"];
        assert!(!not.into_iter().any(hot_dip) && !hot_dip("non-galvanised") && !hot_dip("Pre-galvanised"));
        let but = ["feuerverzinkt, nicht lackiert", "Hot-dip galvanised, threads not hot dipped", "HDG, threads not galvanised"];
        assert!(but.into_iter().all(hot_dip));
    }
}

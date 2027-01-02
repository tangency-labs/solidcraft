//! A corner's fill that runs on up the seam between its walls in one weld (AlexanderMech, 26 Dec 2026: "from the corner
//! going up vertically ... in 1 weld ... and it needs to connect seamless"). The two were a corner's fill and a seam's, each
//! with a face of its own, and met in a step. Here one section lies up the seam, from the one wall's end to the other's, and is
//! drawn in evenly round the bends to the bottom of the corner ([`SeamBead`]); what of the cutout lies beside it is flush.
//!
//! The faces, his words of 26 Dec: Convex "like a real bend", the open edge rounded off level with both sheets, a height typed
//! standing above that; Flat straight and Concave hollow from sheet edge to sheet edge; Blended "a little over the
//! ground material", as a dressed weld ("C, wide and flat"). Over the sheets only there, or where a width is typed. The inside is
//! flat ("yes, make the inside flat"): straight from the one sheet's inner edge to the other's.
//!
//! The corner clicked alone, or the seam's walls' ends alone, is that part of the same weld (W848).
//!
//! Partial penetration fills it from the inside, its root, wherever it is clicked (AlexanderMech, 26 Dec 2026: "always from inside"): the same
//! weld in a layer of both sheets on their insides, as thick as its depth reaches up the walls' ends ([`Plan::from_root`]).

use cad_geom::seam_bead::{FlatInside, Plan, SeamBead, SeamCurve, SeamFace, deepest, highest_crown, highest_rise, toe_of, width};
use cad_values::MAX_BEZIER_CTRL;
use solidcraft_geom::bspline::{HPoint, NurbsSurface};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, extrude_planar_regions, face_surface};

use super::super::relief;
use super::super::{Deviation, FACE_HEIGHT, GAP_SLACK, Joint, Sizes, edge_end_of, end_shapes, level};
use super::{
    ALIKE, Arm, BuiltWeld, Carried, Edges, GROUPS, P3, Picked, Place, SAME, TOUCH, Turned, WeldNotice, WeldPick, WeldSettings, all_arms, along_sheet,
    arr, base_of, bowed, carried, closed, cross, dot, faces_picked, laid_in, lines, near_round, near_the_origin, picked, points_of, relief_face,
    round, vadd, vscale, vsub, vunit, wants_passes, within,
};
use crate::weld_edge::{EdgeEnd, EdgeNotice, FLUSH_MARK};
use lean::Lean;

mod lean;

/// Told where the two are not laid as one.
const APART: &str = "The weld's face could not be carried on from this corner into the seam above it: each is drawn with a face of its own, and they \
     do not run into each other.";

/// Told where the kernel does not cut the flat inside round the bends.
const SHARP: &str = "Round the bends the inside of this weld could not be laid flat: there it runs on into the corner, flush with both sheets.";

/// Told where a butt weld's height is the one saved for every butt weld.
const ROUNDED: &str = "The weld rounds this corner off level with both sheets. The 1 mm height every butt weld starts with is not added: type \
     another height to raise it.";

/// Told of blended toes asked on a weld that fills only the root of the corner.
const SHARP_TOES: &str = "Partial penetration ends inside this corner, with no sheet beside its face to run out on: its toes are sharp, not blended.";

/// A blended face's toes, as a dressed weld's (AlexanderMech, 26 Dec: "C, wide and flat", 2.4 and 8 on a 2 mm sheet): how far they
/// run onto each sheet and the radius of the hollow they start with, both for each millimetre of the thinner sheet, how far that
/// turns away from the sheet (rad), and how thin the metal is that is left off along the toe, for each millimetre again: the
/// face leaves the sheet at 2 degrees there, for the kernel to find the line.
const TOES: [f64; 4] = [1.2, 4.0, std::f64::consts::PI / 20.0, 0.0025];

/// How deep a hollow face with no height typed dips, for each millimetre of the thinner sheet: 0.35 on a 2 mm sheet, as in the picture
/// AlexanderMech approved (26 Dec 2026).
const HOLLOW: f64 = 0.175;

/// The picks that are left, each with its group.
type Rest<'a> = Vec<(&'static str, &'a WeldPick)>;

/// Where a wall ends at the seam: the face, how far from the crossing it stands where it is nearest, how far up its wall it goes from the
/// bend, and whether it stands square to the bend.
struct End {
    face: usize,
    stands: f64,
    top: f64,
    square: bool,
}

/// The open seam over a corner between two bends alike, its walls upright, at any angle in plan.
struct Seam<'a> {
    bends: [Carried<'a>; 2],
    /// How the bends' axes cross, and how far along each the other's inside and outside lie.
    plan: Plan,
    inner: f64,
    skin: f64,
    /// The way out of each wall.
    outs: [P3; 2],
    /// Where the axes cross.
    crossing: P3,
    ends: [End; 2],
    /// How far from the crossing each wall's end stands on its outside, and the farther of the bends' ends.
    stands: [f64; 2],
    toes: f64,
    /// How high over the axes both walls go.
    top: f64,
    /// Whether a wall's end is picked: the weld runs on up the seam.
    up: bool,
}

fn op(a: &Body, b: &Body, op: BoolOp) -> Option<Body> {
    solidcraft_kernel::boolean(a, b, op).ok().flatten()
}

/// The flat ends of the wall on side `side` of `c`'s bend that look into the corner, square to the sheet, through the
/// whole of it and with a rim along the bend. How far along the bends' axes the walls' outsides lie: `skin` this one's, `other` the other's.
fn ends_of(body: &Body, edges: &Edges, c: &Carried, side: usize, (plan, [skin, other]): (Plan, [f64; 2])) -> Vec<End> {
    let (arm, [r, big]) = (c.arm, c.arm.radii);
    let Some(wall) = arm.sides.get(side) else { return Vec::new() };
    // up along the wall, which may lean
    let Some(up) = vunit(vsub(vscale(wall.out, dot(c.down, wall.out)), c.down)) else { return Vec::new() };
    let end = |face: usize| {
        let Some(FaceSurface::Plane { normal, .. }) = face_surface(body, face) else { return None };
        let normal = arr(normal.vec());
        let way = dot(normal, arm.w);
        // (a rim that slopes looks into the corner too, but not half as much)
        if way < 0.5 || dot(normal, wall.out).abs() > ALIKE {
            return None;
        }
        // (each point: how far through the sheet, how far up the wall)
        let on = points_of(edges, &[face]);
        let at = |p: &P3| (dot(vsub(*p, arm.origin), wall.out), dot(vsub(*p, arm.origin), up));
        let in_wall = |&(deep, high): &(f64, f64)| (r - SAME..=big + SAME).contains(&deep) && high > -SAME;
        let places: Vec<(f64, f64)> = on.iter().map(at).filter(in_wall).collect();
        let top = places.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        let rim = |skin: f64| places.iter().any(|&(deep, high)| (deep - skin).abs() < SAME && top - high < SAME);
        (top > TOUCH && rim(r) && rim(big)).then_some(())?;
        let near = on.iter().filter(|p| in_wall(&at(p))).map(|p| dot(*p, arm.w)).fold(f64::INFINITY, f64::min);
        Some(End { face, stands: near - c.crossing - plan.cos * skin, top, square: way > 1.0 - ALIKE })
    };
    // (past the other wall's outside it is no end at this seam)
    (0..body.face_count()).filter_map(end).filter(|e| e.stands < other + SAME).collect()
}

/// The seam over the corner between the bends `arms`, that the faces `named` may be on; an error where they are and it is not
/// carried on as one weld with the corner. `None` where they name no wall's end there and there is no such seam either.
fn over<'a>(body: &Body, edges: &Edges, arms: [&'a Arm; 2], named: &[usize]) -> Option<Result<Seam<'a>, ()>> {
    match any_over(body, edges, arms, named)? {
        Ok(seam) => Some(Ok(seam)),
        Err(lean) => lean.is_none_or(|lean| lean.up).then_some(Err(())),
    }
}

/// How thick a layer of the sheets, on their insides, a weld `deep` up from its root fills in the corner between the bends `arms`. `None`
/// where no open seam runs up from it: there it lies on the side clicked.
pub(super) fn from_root(body: &Body, arms: [&Arm; 2], deep: f64) -> Option<f64> {
    let plan = match any_over(body, &body.edge_faces_and_points(), arms, &[])? {
        Ok(seam) => Some(seam.plan),
        Err(lean) => lean.and_then(|lean| lean.plan()),
    };
    Some(plan.map_or(deep, |plan| plan.from_root(deep)))
}

/// [`over`], and any other open seam there: an error, with what [`Lean`] reads of it, or nothing where a wall's end is named at none.
fn any_over<'a>(body: &Body, edges: &Edges, arms: [&'a Arm; 2], named: &[usize]) -> Option<Result<Seam<'a>, Option<Lean<'a>>>> {
    let [i, j] = base_of(arms[0], arms[1])?;
    let (bends, turned, past) = carried(body, edges, arms)?;
    let plan = Plan::between(arms[0].w, arms[1].w);
    let [inner, skin] = arms[0].radii.map(|radius| radius / plan.sin.max(SAME));
    let skins = arms.map(|arm| arm.radii[1] / plan.sin.max(SAME));
    let both = [ends_of(body, edges, &bends[0], 1 - i, (plan, skins)), ends_of(body, edges, &bends[1], 1 - j, (plan, [skins[1], skins[0]]))];
    let on = |e: &End| named.contains(&e.face);
    let up = both.iter().flatten().any(on);
    // (the end picked, else the one nearest to the corner)
    let nearest = |ends: Vec<End>| ends.into_iter().max_by(|a, b| on(a).cmp(&on(b)).then(a.stands.total_cmp(&b.stands)));
    let [Some(p), Some(q)] = both.map(nearest) else { return up.then_some(Err(None)) };
    let square = |c: &Carried| (c.turn - std::f64::consts::FRAC_PI_2).abs() < ALIKE;
    let alike = [0, 1].iter().all(|&k| (arms[0].radii[k] - arms[1].radii[k]).abs() < SAME);
    let plain = alike && bends.iter().all(square) && plan.sin > SAME && p.square && q.square;
    let toe = |c: &Carried| {
        let skin = c.arm.radii[1] / plan.sin.max(SAME);
        c.arm.end.iter().map(|&e| dot(e, c.arm.w) - c.crossing - plan.cos * skin).fold(f64::NEG_INFINITY, f64::max)
    };
    let (stands, toes, top) = ([p.stands, q.stands], toe(&bends[0]).max(toe(&bends[1])), p.top.min(q.top));
    // (walls that end behind the crossing, as over a wide cutout or beside bends sharp inside, are made up flush to there: no
    // farther off than the cutout goes, or a gap as wide as the sheet)
    let back = past.max(arms[0].radii[1] - arms[0].radii[0]);
    // (cut square between walls that lean towards each other in plan, their outsides end so much farther back)
    let back = back + (plan.cos * skin).max(0.0);
    let open = stands.iter().zip([skins[1], skins[0]]).all(|(&s, skin)| s < skin - TOUCH && s > -back - SAME && toes < s.max(0.0) + SAME);
    let two =
        closed::third(body, edges, arms).is_none() && !closed::turned_away(body, edges, arms) && round::at(body, edges, &arms[0].faces).is_none();
    if turned != Turned::In || !open || !two {
        return up.then_some(Err(None));
    }
    if !plain {
        return Some(Err(Some(Lean { bends, ends: [p, q], up, corner: true, under: 0.0 })));
    }
    let outs = [&bends[0], &bends[1]].map(|c| vscale(c.along, -1.0));
    Some(Ok(Seam { crossing: bowed::crossing_of(&bends[0]), bends, plan, inner, skin, outs, ends: [p, q], stands, toes, top, up }))
}

/// Whether `s` asks for a weld not shown in its passes.
fn in_one(s: &WeldSettings) -> bool {
    !(s.weld_type == "butt" && wants_passes(s))
}

/// Whether `s` asks for lengths of it.
fn in_lengths(s: &WeldSettings) -> bool {
    s.extent.is_some() || s.spans.is_some()
}

/// Whether `s` asks for shaped ends.
pub(super) fn shaped(s: &WeldSettings) -> bool {
    end_shapes(s).map(edge_end_of) != [EdgeEnd::Square; 2]
}

/// Told where the ends asked for are shaped at the rim alone.
const AT_THE_RIM: &str = "The weld closes to a point at the foot of this corner: only its end at the walls' rim is tapered or rounded.";

/// Told where the end asked for is the one at the foot.
const NO_END_AT_THE_FOOT: &str = "The weld closes to a point at the foot of this corner: it has no end there to taper or round.";

/// What is told of the ends of a weld `whole` that closes at the foot, `made` with them cut: a body left as it was has its rim square.
fn ends_told(whole: &Body, made: &Body) -> WeldNotice {
    WeldNotice::Curved(if made.solid_id() == whole.solid_id() { NO_END_AT_THE_FOOT } else { AT_THE_RIM }.to_owned())
}

/// Tells in `notices` that a weld in the corner alone has no end to shape, where `s` asks for one: it runs on into the open seam.
pub(super) fn no_end_told(s: &WeldSettings, notices: &mut Vec<WeldNotice>) {
    let told = WeldNotice::Curved(NO_END_AT_THE_FOOT.to_owned());
    if shaped(s) && !notices.contains(&told) {
        notices.push(told);
    }
}

/// Whether the corner between `arms` has an open seam over it and is laid with that seam's face, clicked alone too.
pub(super) fn is_under_one(s: &WeldSettings, body: &Body, edges: &Edges, arms: [&Arm; 2]) -> bool {
    match any_over(body, edges, arms, &[]) {
        Some(Ok(_)) => in_one(s) && !in_lengths(s),
        Some(Err(Some(_))) => lean::takes(s, false),
        _ => false,
    }
}

/// The two walls' ends at an open seam that a weld is picked on, and on nothing else.
struct Rip {
    part: usize,
    edges: Vec<(Vec<u32>, Vec<Vec3>)>,
    /// The faces each pick is on.
    faces: [Vec<usize>; 2],
    /// The part's bends.
    arms: Vec<Arm>,
}

impl Rip {
    /// `None` where `s` is picked on no two such ends, or asks for what only the seam's own builder lays.
    fn picked(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Self> {
        let plain = !s.both_sides && s.side != "other" && !s.all_around && !s.add_fillet && s.root == "as_welded" && s.root_gap.is_none();
        if !plain || !in_one(s) {
            return None;
        }
        let line: Vec<Picked> = GROUPS.into_iter().filter_map(|group| picked(s, group, parts).ok()).flatten().collect();
        let [a, b] = &line[..] else { return None };
        // (an edge of a wall's end is on its inside too, where a fillet is the inside corner's)
        if a.part != b.part || (s.weld_type == "fillet" && (a.edge || b.edge)) {
            return None;
        }
        let body = parts.get(a.part)?.1;
        let edges = body.edge_faces_and_points();
        let faces = [a, b].map(|p| faces_picked(&edges, p));
        if !near_round(body, &edges, &faces.concat()) {
            return None;
        }
        let arms = all_arms(body, &edges);
        // (one face can be a wall's end and its bend's: that is the corner's, but clicked on the walls over a wide cutout)
        if arms.iter().any(|arm| arm.faces.iter().any(|f| faces.concat().contains(f))) && !super::walls_clicked(s, parts) {
            return None;
        }
        Some(Self { part: a.part, edges, faces, arms })
    }

    fn pairs(&self) -> Vec<[&Arm; 2]> {
        self.arms.iter().enumerate().flat_map(|(k, p)| self.arms.iter().skip(k + 1).map(move |q| [p, q])).collect()
    }

    /// Whether one pick is on each of the walls' `ends`.
    fn both(&self, ends: &[End; 2]) -> bool {
        let on = |pick: usize, end: usize| self.faces[pick].contains(&ends[end].face);
        (on(0, 0) && on(1, 1)) || (on(0, 1) && on(1, 0))
    }

    /// The seam between them in `body`, their part, where [`Seam`] does not take it.
    fn lean(&self, body: &Body) -> Option<Lean<'_>> {
        let faces = self.faces.concat();
        self.pairs().into_iter().find_map(|pair| any_over(body, &self.edges, pair, &faces)?.err().flatten().filter(|lean| self.both(&lean.ends)))
    }
}

/// Whether `s` is picked on such ends alone, at a seam that [`Lean`] lays.
fn lean_rip(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let whole = WeldSettings { extent: None, spans: None, ..s.clone() };
    lean::takes(&whole, true) && Rip::picked(&whole, parts).is_some_and(|rip| parts.get(rip.part).is_some_and(|(_, body)| rip.lean(body).is_some()))
}

/// The weld `s` picked on the two walls' ends at the open seam over a corner between bends, and on nothing else: the seam's own part
/// of the weld of both. `None` where they are no such ends, or it is asked for with what only the seam's own builder lays.
pub(in crate::weld_build) fn rip_alone(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<super::Result<BuiltWeld>> {
    if in_lengths(s) {
        return None;
    }
    let rip = Rip::picked(s, parts)?;
    let (part, edges) = (rip.part, &rip.edges);
    let body = parts.get(part)?.1;
    if let Some(lean) = rip.lean(body)
        && let Some(built) = (Lean { corner: false, ..lean }).laid(s, (parts, part), || None)
    {
        return Some(Ok(built));
    }
    if shaped(s) && s.weld_type == "butt" {
        return None;
    }
    let faces = rip.faces.concat();
    let seam = rip.pairs().into_iter().filter_map(|pair| over(body, edges, pair, &faces)?.ok()).find(|seam| rip.both(&seam.ends))?;
    // (a wall cut away over its bend: the seam starts farther up)
    let down = seam.bends[0].down;
    let from = |end: &End| points_of(edges, &[end.face]).iter().map(|&p| dot(vsub(seam.crossing, p), down)).fold(f64::INFINITY, f64::min);
    if seam.ends.iter().any(|end| from(end) > SAME) {
        return None;
    }
    let built = seam.laid(s, (parts, part), None)?;
    let normals = [seam.bends[0].arm.w, seam.bends[1].arm.w];
    // (a fillet on a seam too short for its ends is laid, square, as with the corner)
    let square = (s.weld_type == "fillet").then(|| BuiltWeld { bodies: built.bodies.clone(), notices: built.notices.clone() });
    Some(match (super::super::seam_face::ended(s, parts, built, vscale(down, -1.0), normals), square) {
        (Err(why), Some(mut square)) => {
            square.notices.push(WeldNotice::Curved(format!("The ends of this weld are drawn square: {why}.")));
            Ok(square)
        }
        (ended, _) => ended,
    })
}

/// The faces a cutout leaves under the walls where they start, level with the axes of the square bends `arms`: a cutout
/// wider than the seam ends there (SM10), and they are its own, no foot of a wall.
pub(super) fn ledges(edges: &Edges, arms: [&Arm; 2]) -> Vec<usize> {
    let Some(sides) = base_of(arms[0], arms[1]) else { return Vec::new() };
    let one = |k: usize| {
        let (arm, other, base) = (arms[k], arms[1 - k], sides[k]);
        let (down, out) = (arm.sides[base].out, arm.sides[1 - base].out);
        let level = move |p: &P3| {
            let from = vsub(*p, arm.origin);
            dot(from, down).abs() < SAME && dot(from, out) > arm.radii[0] - SAME
        };
        let faces = if dot(down, out).abs() < ALIKE { along_sheet(edges, arm, 1 - base, None, &other.faces) } else { Vec::new() };
        faces.into_iter().map(|(f, _)| f).filter(move |&f| points_of(edges, &[f]).iter().all(level))
    };
    one(0).chain(one(1)).collect()
}

impl Seam<'_> {
    /// Where both walls' ends stand, or the one nearer to the sharp corner: the face starts there.
    fn from(&self) -> f64 {
        self.stands[0].max(self.stands[1]).max(0.0)
    }

    /// How thick the sheets are.
    fn sheet(&self) -> f64 {
        let [inner, skin] = self.bends[0].arm.radii;
        skin - inner
    }

    /// The seam's own weld under `bead`, from the axes up to the walls' rims.
    fn carried_up(&self, bead: &SeamBead) -> Option<Body> {
        let [p, q] = &self.bends;
        let on = |[x, y]: [f64; 2]| Vec2::new(x, y);
        let piece = |piece: SeamCurve| match piece {
            SeamCurve::Line([a, b]) => Seg2::Line { a: on(a), b: on(b) },
            SeamCurve::Arc { centre, radius, start, sweep } => Seg2::Arc { center: on(centre), radius, start, sweep },
            SeamCurve::Quartic(points) => {
                let mut p = [on([0.0; 2]); MAX_BEZIER_CTRL];
                p.iter_mut().zip(points).for_each(|(to, point)| *to = on(point));
                Seg2::Bezier { n: 4, p }
            }
            SeamCurve::Conic { points: [a, apex, b], weight } => Seg2::Conic { a: on(a), apex: on(apex), b: on(b), w: weight },
        };
        let mut segs: Vec<Seg2> = self.plan.curve(bead).into_iter().map(piece).collect();
        let under = self.plan.under([bead.skin, self.inner], bead.edge(), self.stands);
        segs.extend(lines(&under.into_iter().map(|at| on(self.plan.on(at))).collect::<Vec<Vec2>>()));
        let frame = Plane { origin: Vec3::from(self.crossing), x: Vec3::from(p.arm.w), y: Vec3::from(self.outs[0]) };
        let (from, to) = if dot(cross(p.arm.w, q.arm.w), p.down) < 0.0 { (0.0, self.top) } else { (-self.top, 0.0) };
        extrude_planar_regions(&frame, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], from, to).ok()
    }

    /// [`Self::carried_up`] with the end that `s` asks for at the rim; square and told where the seam is too short for it.
    fn ended_up(&self, s: &WeldSettings, parts: &[(&str, &Body)], bead: &SeamBead, told: &mut Vec<WeldNotice>) -> Option<Body> {
        let square = self.carried_up(bead)?;
        if !shaped(s) {
            return Some(square);
        }
        let ([w, _, down], other) = (self.axes(0), self.axes(1)[0]);
        let built = BuiltWeld { bodies: vec![square.clone()], notices: Vec::new() };
        match super::super::seam_face::ended_where(s, parts, built, vscale(down, -1.0), [w, other], [false, true]) {
            Ok(mut built) => {
                told.extend(built.bodies.first().map(|made| ends_told(&square, made)));
                told.append(&mut built.notices);
                built.bodies.pop()
            }
            Err(why) => {
                told.push(WeldNotice::Curved(format!("The end of this weld at the walls' rim is drawn square: {why}.")));
                Some(square)
            }
        }
    }

    /// Along the bend `k`'s axis into the corner, out through its wall, and down.
    fn axes(&self, k: usize) -> [P3; 3] {
        [self.bends[k].arm.w, self.outs[k], self.bends[k].down]
    }

    /// How far down from the axes `bead` goes.
    fn foot(&self, bead: &SeamBead) -> f64 {
        bead.foot() * self.plan.sin
    }

    /// The wedge from the axes' crossing out through both walls' outsides `start` from it, `far` long and `foot` down.
    fn wedge(&self, start: f64, [far, foot]: [f64; 2]) -> Option<Body> {
        let toe = far * start / self.skin;
        let outline = [[0.0, 0.0], [far, toe], [far, far], [toe, far]].map(|at| self.plan.on(at));
        bowed::prism(self.crossing, self.axes(0), &outline, [0.0, foot])
    }

    /// The corner under `bead`, solid to the axes, under one face, between the bends' outsides `start` from the crossing.
    fn round_the_bends(&self, bead: &SeamBead, start: f64) -> Option<Body> {
        let [p, q] = &self.bends;
        // (as far down as the bends go, which lie farther off along the axes where these are not square)
        let way = |[a, b, down]: P3| vadd(vadd(vscale(p.arm.w, a), vscale(q.arm.w, b)), vscale(p.down, down * self.plan.sin));
        let place = |h: HPoint| {
            let [x, y, z] = vadd(vscale(self.crossing, h.w), way([h.x, h.y, h.z]));
            HPoint { x, y, z, w: h.w }
        };
        let face = bead.surface();
        let net = face.net.into_iter().map(place).collect();
        let sheet = solidcraft_kernel::nurbs_sheet(&NurbsSurface::from_homogeneous(face.degree, face.knots, net).ok()?).ok()?;
        let inside = vadd(self.crossing, way([0.1 * bead.skin; 3]));
        bowed::piece(&self.wedge(start, [2.0 * bead.skin, self.foot(bead)])?, &sheet, inside)
    }

    /// `flush` beside [`Self::wedge`]: by either bend, and what of it stands over the axes. Each a body of its own: the two by the
    /// bends meet in one line, where the wedge starts, and the kernel makes no sound body with such an edge.
    fn beside(&self, flush: &Body, start: f64, [far, foot]: [f64; 2]) -> Option<Vec<Body>> {
        let down = self.bends[0].down;
        let by = [[0.0, 0.0], [-far, -far], [far, -far], [far, far * start / self.skin]].map(|at| self.plan.on(at));
        let mut rooms = vec![(self.axes(0), by, [0.0, foot]), (self.axes(1), by, [0.0, foot])];
        let edges = flush.edge_faces_and_points();
        if edges.iter().flat_map(|(_, points)| points).any(|&at| dot(vsub(arr(at), self.crossing), down) < -TOUCH) {
            rooms.push((self.axes(0), [[-far, -far], [far, -far], [far, far], [-far, far]], [-far, 0.0]));
        }
        let mut pieces = Vec::new();
        for (axes, outline, deep) in rooms {
            let room = bowed::prism(self.crossing, axes, &outline, deep)?;
            pieces.extend(solidcraft_kernel::boolean(flush, &room, BoolOp::Intersect).ok()?);
        }
        Some(pieces)
    }

    /// All on the inner side of the `flat` inside round the bends, `far` about the crossing.
    fn inside_of(&self, flat: &FlatInside, far: f64) -> Option<Body> {
        let [w, out, down] = self.axes(0);
        let across = vadd(vscale(w, flat.across[0]), vscale(out, flat.across[1]));
        let [a, apex, b, past] = flat.round.map(|[x, y]| Vec2::new(x, y));
        let mut segs = vec![Seg2::Conic { a, apex, b, w: flat.weight }];
        segs.extend(lines(&[b, past, Vec2::new(-far, past.y), Vec2::new(-far, -far), Vec2::new(a.x, -far), a]));
        let frame = Plane { origin: Vec3::from(self.crossing), x: Vec3::from(across), y: Vec3::from(down) };
        extrude_planar_regions(&frame, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], -far, far).ok()
    }

    /// `flush`, the corner's fill, under `bead` and, where that is picked, one body with `up`, the weld on up the seam; round the bends `flat`
    /// inside, else flush.
    fn joined(&self, body: &Body, flush: &Body, bead: &SeamBead, flat: Option<&FlatInside>, up: Option<&Body>) -> Option<Body> {
        let volume = |b: &Body| b.volume_at(1e-9);
        let [p, q] = &self.bends;
        let far = 8.0 * bead.skin + 2.0 * (self.top + p.base + q.base + (p.crossing - p.start).abs() + (q.crossing - q.start).abs()) / self.plan.sin;
        // (flush with the bends' insides, inside both it is open, up to the flat between their edges; inside two sharp ones only over
        // the axes, where none of this lies)
        let open = if p.arm.radii[0] < SAME {
            None
        } else {
            let open = op(&within(p, p.arm.radii[0], far, false)?, &within(q, q.arm.radii[0], far, false)?, BoolOp::Intersect)?;
            Some(match flat {
                Some(flat) => op(&open, &self.inside_of(flat, far)?, BoolOp::Intersect)?,
                None => open,
            })
        };
        // (a blended face over bends that end square starts on their metal, which is cut off it; anywhere else where it leaves
        // the skin, or the thin rest under the skin were laid twice, here and flush)
        let square = |c: &Carried| c.arm.end.iter().all(|&e| (dot(e, c.arm.w) - c.crossing - self.toes).abs() < SAME);
        let over = self.plan.square() && bead.edge() < self.toes + SAME && self.bends.iter().all(square);
        let start = if over { bead.toe } else { bead.edge() };
        let bent = self.round_the_bends(bead, start)?;
        let bent = if let Some(open) = &open { op(&bent, open, BoolOp::Cut)? } else { bent };
        // (where the face is wider than the cutout it lies over the bends' ends too: their metal stays the part's. So it does over
        // ends cut square to bends askew, which run into it)
        let bent = if !self.plan.square() || self.toes > SAME || start < self.toes + SAME { op(&bent, body, BoolOp::Cut)? } else { bent };
        // beside the face the corner stays flush
        let beside = if over { Vec::new() } else { self.beside(flush, start, [far, self.foot(bead)])? };
        let (mut whole, mut want) = (bent.clone(), volume(&bent)?);
        for piece in beside.iter().chain(up) {
            whole = op(&whole, piece, BoolOp::Union)?;
            want += volume(piece)?;
        }
        // (they only touch: more or less metal than theirs is no such weld)
        let sound = whole.open_edge_count().ok() == Some(0) && whole.lumps().is_ok_and(|l| l.len() == 1);
        (sound && (volume(&whole)? - want).abs() <= 1e-3 * want).then_some(whole)
    }

    /// The layer of the sheets that a weld `deep` up from its root fills here; `None` where it reaches their outsides.
    fn layer(&self, deep: f64) -> Option<relief::Layer> {
        let thick = self.plan.from_root(deep);
        let [r, big] = self.bends[0].arm.radii;
        (thick < big - r - SAME).then_some(relief::Layer::Inner(thick))
    }

    /// This seam between only that layer of its sheets that `arms`, its bends', are thinned to.
    fn thinned<'b>(&self, arms: &'b [Arm; 2]) -> Seam<'b> {
        let skin = arms[0].radii[1] / self.plan.sin.max(SAME);
        // (walls cut square end nearer to the corner there, where they lean towards each other in plan)
        let lower = self.plan.cos * (self.skin - skin);
        let carried = |k: usize| {
            let c = &self.bends[k];
            Carried { arm: &arms[k], down: c.down, along: c.along, turn: c.turn, start: c.start, crossing: c.crossing, base: c.base, wall: c.wall }
        };
        let end = |k: usize| End { face: self.ends[k].face, stands: self.ends[k].stands + lower, top: self.ends[k].top, square: self.ends[k].square };
        Seam {
            bends: [carried(0), carried(1)],
            plan: self.plan,
            inner: self.inner,
            skin,
            outs: self.outs,
            crossing: self.crossing,
            ends: [end(0), end(1)],
            stands: self.stands.map(|at| at + lower),
            toes: self.toes + lower,
            top: self.top,
            up: self.up,
        }
    }

    /// The face `s` asks for on a weld that fills only the root here ([`Self::thinned`]): from wall's end to wall's end, `h` over or under the
    /// straight line, as between two sheets; no higher or deeper than keeps it off those ends, told.
    fn low_bead(&self, s: &WeldSettings, told: &mut Vec<WeldNotice>) -> SeamBead {
        let ([inner, skin], toe) = ([self.inner, self.skin], self.from());
        let middle = self.plan.stretch()[0];
        if s.blend_toes {
            told.push(WeldNotice::Curved(SHARP_TOES.to_owned()));
        }
        let (raised, hollow) = (s.blend_toes || s.face == "convex", s.face == "concave");
        let asked = s.size.get("h").copied().unwrap_or(FACE_HEIGHT);
        let most = middle * if raised { highest_crown(skin, toe) } else { deepest(skin, toe, inner, FLUSH_MARK / middle) };
        let high = asked.min(most);
        let face = if raised {
            SeamFace::Crown(high / middle)
        } else if hollow {
            SeamFace::Hollow(high / middle)
        } else {
            SeamFace::Hollow(0.0)
        };
        if (raised || hollow) && asked > most + SAME {
            told.push(if raised {
                WeldNotice::FaceHeightReduced { asked, height: high }
            } else {
                WeldNotice::FaceDepthReduced { asked, depth: high }
            });
        }
        SeamBead { skin, toe, face }
    }

    /// The face `s` asks for here, what cannot be is told. The one place that chooses it.
    fn bead(&self, s: &WeldSettings, told: &mut Vec<WeldNotice>) -> SeamBead {
        let ([inner, skin], from) = ([self.inner, self.skin], self.from());
        let sheet = self.sheet();
        // (what is worked out as if the walls were square, in millimetres here)
        let [middle, across] = self.plan.stretch();
        let (edge, butt) = (s.weld_type == "edge", s.weld_type == "butt");
        let hollow = !s.blend_toes && s.face == "concave";
        let raised = s.blend_toes || s.face == "convex";
        // how far the face runs onto the sheets: a width typed, or a blended one's; no farther than round the bends it still
        // looks out of the corner
        let least = -0.5 * skin;
        let wide = s.size.get("w").copied().filter(|_| edge);
        let toe = match wide {
            Some(asked) if raised => toe_of(skin, asked / across).max(least).min(from),
            _ if s.blend_toes => (from - s.overlap.unwrap_or(TOES[0] * sheet).max(0.0)).max(least),
            _ => from,
        };
        let spans = width(skin, toe) * across;
        if let Some(asked) = wide {
            if asked > spans + SAME {
                told.push(WeldNotice::Edge(EdgeNotice::Wider { asked, spans }));
            } else if asked < spans - SAME {
                told.push(WeldNotice::Curved(format!(
                    "The weld is asked {asked:.2} mm wide, but the walls' ends stand {spans:.2} mm apart round the corner: it is as wide as that."
                )));
            }
        }
        // the height typed. (A butt weld is saved with one where none was: the default is no height typed)
        let (h, c) = (s.size.get("h").copied(), s.size.get("c").copied().filter(|_| edge));
        let (h, filled_in) = if butt && h == Some(FACE_HEIGHT) { (None, true) } else { (h, false) };
        let typed = if hollow { c.or(h) } else { h.or(c) };
        if filled_in && raised {
            told.push(WeldNotice::Curved(ROUNDED.to_owned()));
        }
        let most = if hollow {
            (deepest(skin, from, inner, FLUSH_MARK / middle) * middle).min(sheet - FLUSH_MARK).max(0.0)
        } else {
            highest_rise(skin, from) * across
        };
        let high = match typed {
            // (what does not fit, or lies deeper than the weld's level allows, is told as on every filled corner)
            Some(high) if raised || hollow => {
                let mut asked = s.clone();
                asked.size.insert("h".to_owned(), high);
                let (face, notices) = relief::fitted_to(&asked, sheet, most);
                told.extend(notices);
                Some(face.map_or(0.0, |face| bowed::rise_of(face).0.abs()))
            }
            _ => None,
        };
        match s.face.as_str() {
            // (over the sheets a face has a blended one's toes: a round would run into them)
            _ if raised && toe < from - SAME => {
                SeamBead::toed([skin, toe], from, [TOES[1] * sheet, TOES[2], TOES[3] * sheet], high.map(|high| high / middle))
            }
            "concave" if hollow => SeamBead { skin, toe, face: SeamFace::Hollow(high.unwrap_or((HOLLOW * sheet).min(most)) / middle) },
            "flat" if !raised => SeamBead { skin, toe, face: SeamFace::Hollow(0.0) },
            _ => SeamBead { skin, toe, face: self.plan.rounded(skin, toe, high.filter(|_| raised).unwrap_or(0.0)) },
        }
    }

    /// The weld `s` in the corner whose flush fill is `flush`, and on up this seam where that is picked; on the seam alone without one.
    fn laid(&self, s: &WeldSettings, (parts, part): (&[(&str, &Body)], usize), flush: Option<BuiltWeld>) -> Option<BuiltWeld> {
        let depth = relief::depth_asked(s);
        // (with the corner its flush fill tells that)
        let through = depth.filter(|&deep| flush.is_none() && self.layer(deep).is_none());
        let (fills, mut told) = flush.map_or_else(Default::default, |flush| (flush.bodies, flush.notices));
        told.extend(through.map(relief::right_through));
        // partial penetration: the same weld in the sheets' inner layer alone
        let layer = depth.and_then(|deep| self.layer(deep));
        let arms = [0, 1].map(|k| self.bends[k].arm.thinned(layer.unwrap_or(relief::Layer::Whole)));
        let low = layer.map(|_| self.thinned(&arms));
        let on = low.as_ref().unwrap_or(self);
        let bead = if low.is_some() { on.low_bead(s, &mut told) } else { self.bead(s, &mut told) };
        let whole = match &fills[..] {
            [fill] => {
                let up = if self.up { Some(on.ended_up(s, parts, &bead, &mut told)?) } else { None };
                on.in_the_corner(parts.get(part)?.1, fill, (&bead, up.as_ref()), &mut told)?
            }
            [] => on.carried_up(&bead)?,
            _ => return None,
        };
        // (a gap no wider than the sheet beside like ends is told as a gap, below)
        let sheet = self.sheet();
        if (self.stands[0] - self.stands[1]).abs() > SAME || self.stands.iter().any(|&stands| stands < -sheet - SAME) {
            let [one, other] = self.stands.map(|stands| self.skin - stands);
            told.push(WeldNotice::Curved(format!(
                "The walls end {one:.2} and {other:.2} mm from the sharp corner here: the weld's face runs between the points that lie {:.2} mm \
                 from it on both, and a wall that ends farther off is carried on to the corner, made up flush to there.",
                self.skin - self.from()
            )));
        }
        if self.up {
            told.extend(self.gap_told(s));
            let course = if fills.is_empty() { None } else { on.course(&bead) };
            let long = course.as_ref().and_then(|course| course.last()).map_or(self.top, |last| last.0);
            told.push(WeldNotice::PathLength { length: long });
            // (From/To and lengths run down the seam and on round the bends)
            told.extend(course.map(|points| WeldNotice::PathCourse { points }));
        }
        Some(laid_in(s, parts, part, whole, told))
    }

    /// The way down the middle of the weld's face under `bead`, from the walls' rim to the foot of the corner.
    fn course(&self, bead: &SeamBead) -> Option<Vec<(f64, P3)>> {
        let ([w, _, down], other) = (self.axes(0), self.axes(1)[0]);
        let out = vunit(vadd(w, other))?;
        let place = |[far, deep]: [f64; 2]| vadd(self.crossing, vadd(vscale(out, far), vscale(down, deep)));
        Some(bead.course(&self.plan, self.top).into_iter().map(|(along, at)| (along, place(at))).collect())
    }

    /// What is told where the walls' ends stand off each other: the wider of the two gaps, from a wall's end to the other wall, by
    /// the bands the seam's own builder reads ([`super::super::notch_pair`]).
    fn gap_told(&self, s: &WeldSettings) -> Option<WeldNotice> {
        let ends = self.plan.inner_ends([self.skin, self.inner], self.stands);
        Self::gap_over(s, ends.iter().fold(0.0_f64, |gap, at| gap.max((self.inner - at) * self.plan.sin)), self.sheet())
    }

    /// [`Self::gap_told`] of walls `sheet` thick, a wall's end `gap` off the other wall.
    fn gap_over(s: &WeldSettings, gap: f64, sheet: f64) -> Option<WeldNotice> {
        let edge = s.weld_type == "edge";
        if !edge && s.weld_type != "butt" {
            return None;
        }
        let joint = if edge { Joint::Edge } else { Joint::Butt };
        let band = s.tolerance(joint, Deviation::Gap, Sizes { t: sheet, reach: Some(sheet), ..Sizes::default() }, level(s))?;
        if let Some(past) = band.refused_past
            && gap > past + GAP_SLACK
        {
            let (what, standard) = if edge {
                ("an edge weld", "proposed: the walls' own sheet; a wider gap is filled wider than the walls it joins")
            } else {
                ("a butt weld", band.source)
            };
            return Some(WeldNotice::Curved(format!(
                "The walls' ends stand {gap:.2} mm off each other at this corner, more than the {past:.2} mm {what} bridges ({standard}): the \
                 weld closes all of it."
            )));
        }
        (edge && gap > band.silent.max(crate::weld_tolerance::ACCURACY)).then_some(WeldNotice::Edge(EdgeNotice::Gap { by: gap }))
    }

    /// [`Self::joined`], flat inside, or sharp there and told where the kernel does not cut that.
    fn in_the_corner(&self, body: &Body, fill: &Body, (bead, up): (&SeamBead, Option<&Body>), told: &mut Vec<WeldNotice>) -> Option<Body> {
        let flat = self.plan.flat_inside([bead.skin, self.inner], bead.edge(), self.stands);
        if let Some(whole) = self.joined(body, fill, bead, flat.as_ref(), up) {
            return Some(whole);
        }
        flat?;
        told.push(WeldNotice::Curved(SHARP.to_owned()));
        self.joined(body, fill, bead, None, up)
    }
}

/// The faces each of the picks `rest` of `s` is on.
fn faces_of(s: &WeldSettings, parts: &[(&str, &Body)], edges: &Edges, rest: &[(&'static str, &WeldPick)]) -> Vec<Vec<usize>> {
    let faces = |pick: &WeldPick| {
        let place = |group: &str| s.picks.get(group)?.iter().position(|p| std::ptr::eq(p, pick)).map(|at| (group.to_owned(), at));
        let (group, at) = GROUPS.into_iter().find_map(place)?;
        Some(faces_picked(edges, picked(s, &group, parts).ok()?.get(at)?))
    };
    rest.iter().map(|&(_, pick)| faces(pick).unwrap_or_default()).collect()
}

/// Whether `s` is picked on one corner between bends and the walls' ends at the seam over it, and on nothing else: one weld along one
/// path ([`Seam::course`]), which its lengths are cut from. So is the seam alone where [`Lean`] lays it.
pub(in crate::weld_build) fn one_run(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if !matches!(s.weld_type.as_str(), "fillet" | "edge" | "butt") || !(s.weld_type == "fillet" || in_one(s)) {
        return false;
    }
    if lean_rip(s, parts) {
        return true;
    }
    let Some(named) = super::named(s, parts) else { return false };
    let ([corner], Some((_, body))) = (&named.corners[..], parts.get(named.part)) else { return false };
    let faces = faces_of(s, parts, &named.edges, &named.rest);
    let whole = WeldSettings { extent: None, spans: None, ..s.clone() };
    let (up, ends) = match any_over(body, &named.edges, corner.bends.map(|k| &named.arms[k]), &faces.concat()) {
        Some(Ok(seam)) => (seam.up, seam.ends),
        Some(Err(Some(lean))) => (lean.up && lean::takes(&whole, true), lean.ends),
        _ => return false,
    };
    up && faces.iter().all(|on| on.iter().any(|f| ends.iter().any(|end| end.face == *f)))
}

/// Whether `s` is picked on corners between bends with an open seam over each, with or without the walls' ends there, and on nothing else:
/// each is welded once, right through or from its root, the same from either side.
pub(in crate::weld_build) fn once(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Some(named) = super::named(s, parts) else { return false };
    let Some((_, body)) = parts.get(named.part) else { return false };
    let faces = faces_of(s, parts, &named.edges, &named.rest);
    let mut ends = Vec::new();
    for corner in &named.corners {
        match any_over(body, &named.edges, corner.bends.map(|k| &named.arms[k]), &faces.concat()) {
            Some(Ok(seam)) => ends.extend(seam.ends.map(|end| end.face)),
            Some(Err(Some(lean))) => ends.extend(lean.ends.map(|end| end.face)),
            _ => return false,
        }
    }
    faces.iter().all(|on| on.iter().any(|f| ends.contains(f)))
}

/// The corner of `part` (its place in the parts) between the bends `arms` and the seam over it as one weld, where picks in
/// `rest` lie on its walls' ends there, and the picks left; where none does, the corner's part of that weld alone. `flush` fills
/// the corner alone, flush. `None` where there is no such seam, or it is a weld of its own: told where it is picked and the two
/// do not run into each other. It is made [`near_the_origin`].
pub(super) fn run_on<'a>(
    s: &WeldSettings,
    (parts, part): (&[(&str, &Body)], usize),
    edges: &Edges,
    arms: [&Arm; 2],
    rest: &[(&'static str, &'a WeldPick)],
    flush: impl Fn(&Place) -> Option<BuiltWeld>,
    notices: &mut Vec<WeldNotice>,
) -> Option<(BuiltWeld, Rest<'a>)> {
    let named = faces_of(s, parts, edges, rest);
    let lay = |at: &Place| laid_at(&at.settings(s), at, part, &named.concat(), || flush(at), notices);
    let (weld, ends) = near_the_origin((parts, part), edges, arms, lay)?;
    // the picks on none of the faces of the walls' ends
    let beside = rest.iter().zip(&named).filter(|(_, faces)| !faces.iter().any(|f| ends.contains(f))).map(|(pick, _)| *pick).collect();
    Some((weld, beside))
}

/// The weld of [`run_on`] with the picks left on the faces `named`, and the faces of the walls' ends it runs on between.
fn laid_at(
    s: &WeldSettings,
    at: &Place,
    part: usize,
    named: &[usize],
    flush: impl Fn() -> Option<BuiltWeld>,
    notices: &mut Vec<WeldNotice>,
) -> Option<(BuiltWeld, [usize; 2])> {
    let on = (at.parts, part);
    let seam = match any_over(at.parts.get(part)?.1, at.edges, at.arms, named)? {
        Ok(seam) => Ok(seam),
        Err(lean) => {
            if let Some(lean) = &lean
                && let Some(weld) = lean.laid(s, on, &flush)
            {
                return Some((weld, if lean.up { [lean.ends[0].face, lean.ends[1].face] } else { [usize::MAX; 2] }));
            }
            if lean.is_some_and(|lean| !lean.up) {
                if lean::takes(s, false) {
                    notices.push(WeldNotice::Curved(APART.to_owned()));
                }
                return None;
            }
            Err(())
        }
    };
    let up = seam.as_ref().map_or(true, |seam| seam.up);
    // shortcut: passes shown are the seam's own weld's; upgrade when a corner is welded so.
    // (Lengths are cut from the one weld whole ([`one_run`]); here they are only asked where that is not cut)
    let one = (s.weld_type == "fillet" && up) || (in_one(s) && !in_lengths(s) && (!shaped(s) || !up || s.weld_type == "edge"));
    // (flat faces do not run into each other either: the seam's own weld fills the sharp corner)
    let refused = one && seam.is_ok();
    let laid = match seam {
        Ok(seam) if one => flush().and_then(|fill| seam.laid(s, on, Some(fill))).map(|weld| (weld, seam.ends.map(|e| e.face))),
        _ => None,
    };
    let Some((weld, ends)) = laid else {
        if up && (s.weld_type == "fillet" || relief_face(s).is_some() || refused) {
            notices.push(WeldNotice::Curved(APART.to_owned()));
        }
        return None;
    };
    Some((weld, ends))
}

//! The arrows the Weld panel shows in the view for a weld's sizes (W63), one a size, each from where that size is
//! measured.

use cad_geom::vector::direction_between;
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{Body, PathSeg, affine};

use super::size_arrows::{SizeArrows, middle, plane_at, size_arrows};
use super::{
    FACE_HEIGHT, FilletFace, FilletSize, SpotPlace, TOUCH, Up, WeldNotice, arr, arrow_up, bent_sides, corner_fill, cross, distance_within,
    fillet_face, fillet_size, fixed, holes_over, leaning, left_out, mitre, mitre_picked, named, nearest_point, on_face, openings, other_plate,
    picked, plate_sides, plug_mouth, read_plate, relief, relief_run, run_length, spot_places, stack, t_cut_one_face, to_segment, vadd, vscale, vsub,
    vunit, whole_depth,
};
use crate::up_to;
use crate::weld::{FLARE_GROOVES, WeldSettings};
use crate::weld_fillet_apart::FilletNotice as ApartNotice;
use crate::weld_float::{FloatPath, FloatSection, exact_path, legs_along, on_path, path_length, start_up, sub_path, up_at};
use crate::weld_joints::joint_group;
use crate::weld_mitre::{MITRE_TOES, straight_seams};
use crate::weld_symbol_place::{Tie, weld_tie};

type P3 = [f64; 3];

/// One size's arrow in the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeArrow {
    /// The size it shows and sets, by its letter.
    pub letter: &'static str,
    /// Where the size is measured from.
    pub base: P3,
    /// The unit way it is measured.
    pub way: P3,
    /// How long the arrow is for each mm of the size: 1; 1/2 for a diameter, shown from its middle to its rim; more for
    /// the face of a filled corner, whose two skins each rise by the height and the crease between them by more.
    pub per_size: f64,
}

fn arrow(letter: &'static str, base: P3, way: P3) -> SizeArrow {
    SizeArrow { letter, base, way, per_size: 1.0 }
}

/// What a weld's size arrows stand on, read from its picks before it is built ([`Self::laid`]).
#[derive(Debug, Clone, PartialEq)]
pub enum SizesShown {
    /// A fillet's joint.
    Fillet(SizeArrows),
    /// The seam between the plates of a butt or an edge weld.
    Seam(Seam),
    /// A box corner's cutout, filled.
    Corner(CornerFilled),
    /// A place clicked: a spot's, a stud's or a plug's, whose arrows are known already.
    Place(Vec<SizeArrow>),
}

/// A box corner's cutout, filled as if it were never cut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerFilled {
    /// The middle of the crease between its two bends' skins, or of the ball between three, and the unit ways out of the
    /// corner and across the crease.
    crease: Option<[P3; 3]>,
    /// Where a partial depth is measured between: the skin on the side clicked, and the one across the sheet.
    skins: Option<[P3; 2]>,
}

/// The seam between two plates, level with the face the weld is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seam {
    /// The seam as the weld's symbol points at it: on the arrow side, and out of the plates there, also for a weld on
    /// the other side alone (W625).
    tie: Tie,
    /// From there to the middle between the plates.
    aside: P3,
    /// Whether the weld is one side of two ([`SizesShown::one_of_two`]).
    paired: bool,
    /// Where the joint turns: its bead is read at this one place alone.
    turn: Option<Turn>,
}

/// How a [`Seam`]'s joint turns.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Turn {
    /// The plates are bent: the seam lies in the face the weld is on, on the other side too.
    Bend,
    /// The plates meet in a mitre: the bead covers its seam, and no depth of it is drawn.
    Mitre,
}

/// What the size arrows of the weld `s` stand on. `None` for a weld on a sketch ([`sizes_on_path`]), one with no size to
/// drag in the view, and where no place is read for one.
pub fn sizes_shown(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<SizesShown> {
    if s.path.is_some() {
        return None;
    }
    if matches!(s.weld_type.as_str(), "fillet" | "butt" | "edge")
        && let Some(corner) = corner_filled(s, parts)
    {
        return Some(SizesShown::Corner(corner));
    }
    match s.weld_type.as_str() {
        "fillet" => size_arrows(s, parts).map(SizesShown::Fillet),
        "butt" | "edge" => {
            let turned = mitred(s, parts).or_else(|| leaning_wall(s, parts)).or_else(|| bent(s, parts));
            turned.or_else(|| seam(s, parts)).or_else(|| cut_groove(s, parts)).map(SizesShown::Seam)
        }
        "plug" => plug(s, parts).map(SizesShown::Place),
        "spot" | "stud" => diameter(s, parts).map(|d| SizesShown::Place(vec![d])),
        _ => None,
    }
}

/// How far to each side of a place on a sketch's path its direction there is read, mm.
const BESIDE: f64 = 0.01;

/// [`sizes_shown`] of a weld laid along the first of a sketch's paths, `path`: in the middle of what is welded of it, the
/// ways its section has there ([`FloatSection`]).
pub fn sizes_on_path(s: &WeldSettings, path: &FloatPath) -> Option<SizesShown> {
    let along = exact_path(path.paths.first()?).ok()?;
    let long = path_length(&along).ok()?;
    let [from, to] = s.extent.map_or([0.0, long], |[start, length]| [start, start + length]);
    let mid = on_path(&along, (from + to) / 2.0).ok()?;
    let point = |p: Vec3| [p.x, p.y, p.z];
    let little = sub_path(&along, [mid - BESIDE, mid + BESIDE]).ok()?;
    let ends = [point(little.first()?.start()), point(little.last()?.end())];
    let up = up_at(&along, start_up(&along, path.up).ok()?, mid, false).ok()?;
    let stretch = match sub_path(&along, [from, to]).ok()?[..] {
        [PathSeg::Line { a, b }] => [point(a), point(b)],
        _ => [middle(ends); 2],
    };
    let lift = if s.flip_up { -1.0 } else { 1.0 };
    let out = match s.weld_type.as_str() {
        "fillet" => {
            let angle = s.angle.unwrap_or(90.0).to_radians();
            let section = FloatSection::Fillet { legs: [1.0; 2], angle, flip_side: s.side == "other", flip_up: s.flip_up };
            let [left, _] = affine::frame_axes(direction_between(ends[0], ends[1])?, up).ok()?;
            let legs = legs_along(&section)?.map(|leg| vadd(vscale(left, leg.x), vscale(up, leg.y)));
            return SizeArrows::along(stretch, legs).map(SizesShown::Fillet);
        }
        // (a groove opens on the sketch's plane and runs its depth up off it, an edge weld's cap stands on it)
        "butt" => vscale(up, -lift),
        "edge" => vscale(up, lift),
        _ => return None,
    };
    // (the other side is left and right of the path here: the face looks the same way)
    let side = if s.side == "other" && !s.both_sides { vscale(out, -1.0) } else { out };
    // (a groove on a sketch is filled from its face in, as one of two is)
    Some(SizesShown::Seam(Seam { tie: Tie::new(stretch, side)?, aside: [0.0; 3], paired: true, turn: None }))
}

/// The diameter of the first spot laid, or of the first stud placed by a click, in the face it lies on.
fn diameter(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<SizeArrow> {
    let (part, face, at) = if s.weld_type == "spot" {
        let skipped = left_out(s);
        (1u32..).zip(spot_places(s, parts).ok()?.2).find(|(n, _)| !skipped.contains(n))?.1
    } else {
        stud_place(s, parts)?
    };
    let normal = parts.get(part)?.1.face_normal_at(face, at.into()).ok().flatten()?;
    let way = arr(Plane::from_normal(Vec3::from(at), normal)?.x);
    Some(SizeArrow { letter: "d", base: at, way, per_size: 0.5 })
}

/// The first place a stud of size `d` is clicked for, as its builder takes the picks: on a flat face, else at a point.
fn stud_place(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<SpotPlace> {
    let mut picks = Vec::new();
    for kind in ["ring", "point", "area"] {
        picks.extend(picked(s, kind, parts).ok()?);
    }
    let flat = picks.iter().find(|p| !p.edge && parts[p.part].1.planar_face(p.index).is_some());
    flat.and_then(|p| Some((p.part, p.index, p.at?))).or_else(|| {
        let q = fixed(s, "point").first().copied()?;
        let part = (0..parts.len()).find(|&i| distance_within(parts[i].1, q, TOUCH) <= TOUCH)?;
        Some((part, parts[part].1.face_within(q.into(), TOUCH).ok().flatten()?, q))
    })
}

/// The depth of filling of the first hole a plug weld names, up from the part below, and its face's height on that.
fn plug(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<SizeArrow>> {
    let (mouth, up) = plug_mouth(s, parts)?;
    let (mut arrows, mut top) = (Vec::new(), mouth);
    if let Some(&deep) = s.size.get("s") {
        let (hole, area) = (picked(s, "hole", parts).ok()?, picked(s, "area", parts).ok()?);
        let (upper, below, wall) = stack::plug_asked(&hole, &area, parts).ok()?.0.first().copied()?;
        let rim = holes_over(parts, upper, below)?.iter().find(|h| h.faces.contains(&wall))?.at;
        let floor = up_to::foot(&plane_at(rim, up)?, mouth)?;
        arrows.push(arrow("s", floor, up));
        // (a depth past the hole's own fills it to its mouth)
        if deep < run_length([floor, mouth]) {
            top = vadd(floor, vscale(up, deep));
        }
    }
    arrows.push(arrow("h", top, if s.face == "concave" { vscale(up, -1.0) } else { up }));
    Some(arrows)
}

/// The straight seam of a butt or an edge weld between plates whose faces beside it are level there.
fn seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Seam> {
    let tie = weld_tie(s, parts).ok().flatten()?;
    // (a click, no seam read)
    if tie.run[0] == tie.run[1] {
        return None;
    }
    let at = tie.at(tie.rest);
    let skin = plane_at(at, tie.side)?;
    let (group, _) = joint_group(&s.weld_type)?;
    let mut plates = named(&[&picked(s, group, parts).ok()?]);
    let level = |body: &Body| {
        (0..body.face_count()).any(|face| {
            body.planar_face(face).is_some_and(|p| {
                let plane = [p.origin, p.x, p.y].map(arr);
                up_to::across_to(&plane, &skin).is_none() && up_to::on_plane(&plane, at, None, TOUCH)
            })
        })
    };
    if !plates.iter().any(|&i| level(parts[i].1)) {
        return None;
    }
    if plates.len() == 1 {
        plates.extend(other_plate(s, group, parts).ok().flatten().map(|(part, _)| part));
    }
    // (a flare's may be read off an edge of its round side, which looks at the other part: no way out of both)
    let behind =
        |body: &Body| solidcraft_kernel::levels_along_direction(body, Vec3::from(at), Vec3::from(tie.side)).is_ok_and(|[_, top]| top <= TOUCH);
    if FLARE_GROOVES.contains(&s.groove.as_str()) && !plates.iter().all(|&i| behind(parts[i].1)) {
        return None;
    }
    // (the seam may be read along one plate's edge)
    let aside = if let [a, b] = plates[..] {
        let beside = [nearest_point(parts[a].1, at)?.1, nearest_point(parts[b].1, at)?.1];
        vsub(up_to::foot(&skin, middle(beside))?, at)
    } else {
        [0.0; 3]
    };
    Some(Seam { tie, aside, paired: false, turn: None })
}

/// The seam of a butt or an edge weld on a mitre, as its builder takes the picks: the straight stretch of it nearest the
/// click, its way out between the two outer faces there (in the corner, between the two inner ones).
fn mitred(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Seam> {
    let (cuts, inside, groups) = if s.weld_type == "butt" {
        let (cuts, inside) = mitre::butt_seam(&picked(s, "groove", parts).ok()?, parts)?;
        (cuts, inside, &["groove"][..])
    } else {
        let (cuts, seam) = mitre_picked(s, parts)?;
        (cuts, seam.unwrap_or(false), &["line", "area"][..])
    };
    let clicked = groups.iter().find_map(|group| picked(s, group, parts).ok()?.iter().find_map(|p| p.at))?;
    let far = s.side == "other" && !s.both_sides;
    let seams = straight_seams(cuts.map(|(part, face)| (parts[part].1, face)), inside != far)?;
    let (run, out) = seams.into_iter().min_by(|(x, _), (y, _)| to_segment(clicked, *x).total_cmp(&to_segment(clicked, *y)))?;
    let side = if far { vscale(out, -1.0) } else { out };
    Some(Seam { tie: Tie::new(run, side)?, aside: [0.0; 3], paired: false, turn: Some(Turn::Mitre) })
}

/// The seam along the wall picked of a butt weld on a hollow end whose walls lean (a hopper on its spout): its bead is a
/// mitre's.
fn leaning_wall(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Seam> {
    if s.weld_type != "butt" || s.add_fillet {
        return None;
    }
    let mut picks = picked(s, "groove", parts).ok()?;
    picks.extend(picked(s, "area", parts).ok()?);
    let (run, out) = leaning::Joint::of(&picks, parts)?.seam(s, parts)?;
    let side = if s.side == "other" && !s.both_sides { vscale(out, -1.0) } else { out };
    Some(Seam { tie: Tie::new(run, side)?, aside: [0.0; 3], paired: false, turn: Some(Turn::Mitre) })
}

/// The corner whose cutout the picks fill, the first of several: its crease as the fill's texture runs down it
/// ([`relief_run`]), or the middle of the ball where three bends meet ([`corner_fill::first_run`]), and the skins at the click. `None` with the walls' faces picked, which weld their seam.
fn corner_filled(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<CornerFilled> {
    if corner_fill::walls_clicked(s, parts) {
        return None;
    }
    let crease = relief_run(s, parts).or_else(|| corner_fill::first_run(s, parts)).and_then(|(path, way, _)| {
        let middle = path.len() / 2;
        let along = direction_between(*path.get(middle.checked_sub(1)?)?, *path.get(middle + 1)?)?;
        let way = vunit(way)?;
        Some([*path.get(middle)?, way, vunit(cross(way, along))?])
    });
    let skins = corner_fill::skins_clicked(s, parts).map(|(_, skins)| skins);
    (crease.is_some() || skins.is_some()).then_some(CornerFilled { crease, skins })
}

/// The opening of a groove between bent plates, or under a bent one that stands on a plate, at the place clicked: a
/// weld round a bend has no one line to stand on. `None` for a fillet over the groove, whose face is another.
fn bent(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Seam> {
    if s.weld_type != "butt" || s.add_fillet || FLARE_GROOVES.contains(&s.groove.as_str()) {
        return None;
    }
    let groove = picked(s, "groove", parts).ok()?;
    let first = groove.first()?;
    let (a, clicked) = (first.part, first.at?);
    let other = || other_plate(s, "groove", parts).ok().flatten().map(|(part, _)| part);
    let b = named(&[&groove]).into_iter().find(|&part| part != a).or_else(other)?;
    let far = s.side == "other" && !s.both_sides;
    let ((outer, walls), (mate, mate_walls)) = bent_sides(parts, &groove, [a, b], far)?;
    let (cut, on) = (parts.get(a)?.1, parts.get(b)?.1);
    let nearest = |faces: &[usize], p: P3| cut.closest_to_point(faces, &[], p).ok().flatten().map(|near| near.to);
    let toe = nearest(&outer, nearest(&walls, clicked)?)?;
    let (_, out) = outer.iter().find_map(|&face| on_face(cut, face, toe, TOUCH))?;
    // (the other plate's own outer face: down its bevel lies nearer)
    let across = on.closest_to_point(&mate, &[], toe).ok().flatten()?.to;
    // (a plate stood on has its one face for both)
    let at = up_to::foot(&plane_at(toe, out)?, if mate == mate_walls { across } else { middle([toe, across]) })?;
    let side = if far { vscale(out, -1.0) } else { out };
    Some(Seam { tie: Tie::new([at; 2], side)?, aside: [0.0; 3], paired: false, turn: Some(Turn::Bend) })
}

/// The opening of a groove cut in a part whose own face beside it the weld's face lies in, where [`seam`] finds none
/// level with the joint: a T's, at the stem's face over the part it stands on; round a tube, at the place clicked, in the
/// middle between the two ends. `None` for a fillet over the groove, whose face is another, and in a bore: the far wall
/// of the bead lies further out there than its face.
fn cut_groove(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Seam> {
    if s.weld_type != "butt" || s.add_fillet || FLARE_GROOVES.contains(&s.groove.as_str()) {
        return None;
    }
    let groove = picked(s, "groove", parts).ok()?;
    let first = groove.first()?;
    let (a, clicked) = (first.part, first.at?);
    let other = || other_plate(s, "groove", parts).ok().flatten().map(|(part, _)| part);
    let b = named(&[&groove]).into_iter().find(|&part| part != a).or_else(other)?;
    let bodies = [parts.get(a)?.1, parts.get(b)?.1];
    let reads = [read_plate(bodies[0], bodies[1]), read_plate(bodies[1], bodies[0])];
    // the part cut, and whether it stands on the other one, which shows no groove (or only a hole the pipe stands over)
    let (cut, stands) = match &reads {
        [Some(one), Some(two)] if one.round.is_some() == two.round.is_some() => (usize::from(two.gap.len() > one.gap.len()), false),
        [Some(one), Some(_)] => (usize::from(one.round.is_none()), true),
        [Some(_), None] => (0, true),
        [None, Some(_)] => (1, true),
        [None, None] => return None,
    };
    let read = reads[cut].as_ref()?;
    let mate = if stands { read } else { reads[1 - cut].as_ref()? };
    // (a stem cut from one face has its bead there, whichever side the arrow is on)
    let one_face = stands && t_cut_one_face(s, parts);
    let up = arrow_up(read, mate, (!one_face).then_some(clicked))?;
    let far = s.side == "other" && !s.both_sides;
    let round = match up {
        Up::Along(_) => false,
        Up::Round { sign, .. } if far || sign < 0.0 => return None,
        Up::Round { .. } => true,
    };
    let [arrow, _] = plate_sides(read, up);
    let (outer, walls) = arrow?;
    let tie = weld_tie(s, parts).ok().flatten().filter(|tie| !round && tie.run[0] != tie.run[1]);
    let on = tie.map_or(clicked, |tie| tie.at(tie.rest));
    // the groove's edge on the part's face, beside there, and the other part across from it
    let nearest = |faces: &[usize], p: P3| bodies[cut].closest_to_point(faces, &[], p).ok().flatten().map(|near| near.to);
    let toe = nearest(&[outer], nearest(&walls, on)?)?;
    let facing = if stands { None } else { plate_sides(mate, up)[0].as_ref().map(|side| side.0) };
    let across = match facing {
        Some(face) => bodies[1 - cut].closest_to_point(&[face], &[], toe).ok().flatten()?.to,
        None => nearest_point(bodies[1 - cut], toe)?.1,
    };
    let (_, out) = on_face(bodies[cut], outer, toe, TOUCH)?;
    let at = up_to::foot(&plane_at(toe, out)?, if stands { across } else { middle([toe, across]) })?;
    let side = if far && one_face { vscale(out, -1.0) } else { out };
    Some(match tie {
        Some(tie) => Seam { tie: Tie { side, ..tie }, aside: vsub(at, on), paired: false, turn: None },
        None => Seam { tie: Tie::new([at; 2], side)?, aside: [0.0; 3], paired: false, turn: None },
    })
}

impl SizesShown {
    /// The same for one side's own weld ([`WeldSettings::sides_apart`]): the other side is welded too, so its groove is
    /// filled from its own face in, not from the root up.
    #[must_use]
    pub fn one_of_two(self) -> Self {
        match self {
            Self::Seam(seam) => Self::Seam(Seam { paired: true, ..seam }),
            other => other,
        }
    }

    /// The arrows of the weld `s` as its builder laid it: `told` its notices, `beads` its bodies (neither where it was
    /// refused).
    #[must_use]
    pub fn laid(self, s: &WeldSettings, told: &[WeldNotice], beads: &[Body]) -> Vec<SizeArrow> {
        match self {
            Self::Fillet(arrows) => fillet(&arrows.where_laid(s, told), s, told),
            Self::Seam(seam) => seam.laid(s, told, beads),
            Self::Corner(corner) => corner.laid(s, told, beads),
            Self::Place(arrows) => arrows,
        }
    }
}

/// A fillet's throat, its equal leg, its two legs and its face's height.
fn fillet(on: &SizeArrows, s: &WeldSettings, told: &[WeldNotice]) -> Vec<SizeArrow> {
    // (across a gap the legs grow by it from where the faces' planes meet: a size as asked begins past it)
    let grown = told.iter().find_map(|notice| match notice {
        WeldNotice::FilletApart(ApartNotice::Gap { asked, legs, .. }) => Some(legs - asked),
        _ => None,
    });
    let grown = grown.unwrap_or(0.0);
    let out = |from: P3, legs: [f64; 2]| [0, 1].map(|i| vadd(from, vscale(on.legs[i], grown + legs[i])));
    let feet = out(on.base, [0.0; 2]);
    let mut arrows = vec![
        arrow("a", middle(feet), on.throat),
        arrow("z", feet[1], on.legs[1]),
        arrow("z1", feet[0], on.legs[0]),
        arrow("z2", feet[1], on.legs[1]),
    ];
    // the face's height, a quarter along where the root is straight: the throat's arrow stands in the middle
    let from = openings::between(on.stretch, 0.25);
    let dips = matches!(fillet_face(s), FilletFace::Concave { .. });
    arrows.extend(match fillet_size(s) {
        // (a throat is measured to the lowest place of a face that dips: the height goes out from there, so that
        // this end keeps its place as the height is dragged)
        Ok(FilletSize::Throat(a)) => Some(arrow("h", vadd(middle(out(from, [0.0; 2])), vscale(on.throat, a)), on.throat)),
        Ok(FilletSize::Legs(legs)) => {
            let toes = out(from, legs);
            // (square to the line between the toes, away from the root)
            let face = vunit(cross(vsub(toes[1], toes[0]), cross(on.legs[0], on.legs[1])));
            face.map(|face| arrow("h", middle(toes), if dips { vscale(face, -1.0) } else { face }))
        }
        Err(_) => None,
    });
    arrows
}

/// How far beside the crease of a filled corner its height is read, mm: on it two faces of the bead meet.
const OFF_CREASE: f64 = 0.001;

/// How far a crease between two skins rises for each mm they do, at most and at least: past these it is not the fill's
/// (a wall rolled round the corner).
const CREASE_RISE: std::ops::RangeInclusive<f64> = 0.5..=2.0;

impl CornerFilled {
    /// The depth of a partial weld, in from the skin it lies level with, and the face's height.
    fn laid(&self, s: &WeldSettings, told: &[WeldNotice], beads: &[Body]) -> Vec<SizeArrow> {
        let far = s.side == "other" && !s.both_sides;
        let depth = self.skins.filter(|_| s.size.contains_key("s")).and_then(|[here, there]| {
            let [from, to] = if far { [there, here] } else { [here, there] };
            Some(arrow("s", from, direction_between(from, to)?))
        });
        depth.into_iter().chain(self.height(s, told, beads)).collect()
    }

    /// The face's height, out from the skins' crease in its middle (in, for one that dips) to where the bead's own lies.
    /// `None` where the fill is flush there.
    fn height(&self, s: &WeldSettings, told: &[WeldNotice], beads: &[Body]) -> Option<SizeArrow> {
        let [on, out, across] = self.crease?;
        // (a layer on the corner's inside is flat; one as deep as the sheet is all of it, its face outside)
        let sheet = self.skins.map_or(f64::INFINITY, run_length);
        let layer = relief::depth_asked(s).is_some_and(|depth| !s.both_sides && whole_depth(Some(depth), sheet).is_none());
        if layer && told.iter().any(|notice| matches!(notice, WeldNotice::Curved(text) if text == relief::FLAT_INSIDE)) {
            return None;
        }
        let fits = told.iter().find_map(|notice| match notice {
            WeldNotice::FaceHeightReduced { height, .. } => Some(*height),
            WeldNotice::FaceDepthReduced { depth, .. } => Some(*depth),
            _ => None,
        });
        let high = fits.unwrap_or_else(|| s.size.get("h").copied().unwrap_or(FACE_HEIGHT));
        let (above, back) = (3.0 * high + 1.0, vscale(out, -1.0));
        let from = vadd(vadd(on, vscale(out, above)), vscale(across, OFF_CREASE));
        let top = |bead: &Body| bead.face_hits_by_ray(from, back).ok()?.first().map(|hit| above - hit.distance);
        let rise = beads.iter().filter_map(top).max_by(f64::total_cmp)?;
        let per_size = rise.abs() / high;
        CREASE_RISE.contains(&per_size).then_some(SizeArrow { letter: "h", base: on, way: if rise < 0.0 { back } else { out }, per_size })
    }
}

impl Seam {
    /// The depth and the face's height. A partial weld from one side fills its groove from the root up (W412): its
    /// depth goes up from there, on every other one down from the plates' face, a flare's too. What hangs on the beads
    /// is read as built, not as asked: a size past what fits would move its own arrow's start, and run away dragged.
    fn laid(&self, s: &WeldSettings, told: &[WeldNotice], beads: &[Body]) -> Vec<SizeArrow> {
        let far = s.side == "other" && !s.both_sides;
        let turned = vscale(self.tie.side, -1.0);
        let (out, back) = if far { (turned, self.tie.side) } else { (self.tie.side, turned) };
        let rest = self.tie.on_beads(s, told).rest;
        let at = |t: f64, level: f64| vadd(vadd(self.tie.at(t), self.aside), vscale(out, level));
        let one_sided = !s.both_sides && !self.paired;
        let from_root = s.weld_type == "butt" && s.penetration == "partial" && one_sided && !FLARE_GROOVES.contains(&s.groove.as_str());
        let dips = s.face == "concave" && !s.blend_toes;
        // (a face higher than fits is built lower)
        let fits = told.iter().find_map(|notice| if let WeldNotice::FaceHeightReduced { height, .. } = notice { Some(*height) } else { None });
        let high = fits.unwrap_or_else(|| s.size.get("h").copied().unwrap_or(FACE_HEIGHT));
        // how far out the bead's lowest place and the weld's face lie from the seam: a weld on the other side, or from
        // the root up, as laid
        let read = from_root || self.turn.map_or(far, |turn| turn == Turn::Mitre);
        let [low, face] = if read {
            // (a bead that turns reaches farther out elsewhere: along the one line in from outside it here, a hair beside
            // the seam, where two faces of the bead may meet)
            let above = high + 2.0 * s.size.get("w").copied().unwrap_or(MITRE_TOES) + 1.0;
            let from = vadd(at(rest, above), vscale(self.tie.frame()[2], BESIDE));
            let reach = |bead: &Body| {
                if self.turn.is_none() {
                    return solidcraft_kernel::levels_along_direction(bead, Vec3::from(at(rest, 0.0)), Vec3::from(out)).ok();
                }
                let hits = bead.face_hits_by_ray(from, back).ok()?;
                let top = hits.first()?.distance;
                let low = hits.iter().map(|hit| hit.distance).find(|d| *d > top + TOUCH)?;
                Some([above - low, above - top])
            };
            let Some([low, top]) = beads.iter().filter_map(reach).max_by(|a, b| a[1].total_cmp(&b[1])) else { return Vec::new() };
            [low, if s.blend_toes || s.face == "convex" { top - high } else { top }]
        } else {
            [0.0; 2]
        };
        let mut arrows = Vec::new();
        if let Some(&deep) = s.size.get("s").filter(|_| self.turn != Some(Turn::Mitre)) {
            // (a depth past the groove's fills it whole: from its bottom still)
            arrows.push(if from_root { arrow("s", at(rest, (face - deep).max(low)), out) } else { arrow("s", at(rest, face), back) });
        }
        // (beside the depth's, where the weld is laid all along)
        let beside = if s.extent.is_none() && s.spans.is_none() { rest / 2.0 } else { rest };
        arrows.push(arrow("h", at(beside, face), if dips { back } else { out }));
        arrows
    }
}

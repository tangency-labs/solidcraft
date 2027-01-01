//! Plug and slot welds through a stack of plates, and in several holes (guide PL19, W425): which
//! holes the picks mean, where the stack over and under each begins, and the fill down through it.

use solidcraft_kernel::{Body, BoolOp, DomeRefusal, DomeShape};

use super::{
    BELOW_REACH, NEIGHBOUR_REACH, OpenHole, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, box_beyond, boxes_beyond, covered, distance, dot,
    faces_named, hole_above, holes_over, named, off_opening, open_hole, plug_site, stands_in, vscale, vsub,
};
use crate::weld_edge::FLUSH_MARK;
use crate::weld_plug::{
    PlugFace, PlugFill, PlugHole, PlugRefusal, PlugStyle, curved_openings, fill_over_gap, floors_under, gap_below, holes_either_way, is_bore,
    open_beside, past_widest, plug_among, plug_holes, plug_on_floor, runs_on, shut_weld, through_holes, under_least,
};
use crate::weld_tolerance::{Deviation, Family, Joint, Level, Sizes, tolerance};

/// A plug's top part, the part below it and a face of its hole ([`plug_site`]).
pub(super) type PlugSite = (usize, usize, usize);

/// One plug, from its top plate down to the part it stands on.
pub(super) struct Stack {
    /// One body; one more under each gap in the stack, which is not filled.
    pub(super) bodies: Vec<Body>,
    pub(super) gaps: Vec<f64>,
    /// The most a part on its way is tilted under it, in degrees.
    pub(super) tilt: f64,
    /// The parts whose holes it fills.
    through: Vec<usize>,
    /// The part it stands on, or the parts where its hole lies over several (W130).
    on: Vec<usize>,
    /// The holes on its way that stay open (W510).
    pub(super) left: Vec<LeftOpen>,
    /// The wider holes it is laid in: the sheet, a point of the rim, and the first of the bodies in it.
    wide: Vec<(usize, [f64; 3], usize)>,
    /// What else the user is told of it, in whole sentences.
    pub(super) told: Vec<String>,
    /// No part lies under its sheets: their hole is filled shut (W135).
    pub(super) shut: bool,
}

/// One of the sheets that a hole with nothing under it runs through ([`open_sheets`]).
struct OpenSheet {
    sheet: usize,
    /// A face of the hole, and how far under the sheet before it begins.
    wall: usize,
    gap: f64,
    /// A point of its rim: on the first sheet's lower face, on the upper face of the others.
    at: [f64; 3],
}

/// A hole on a plug's way that it does not fill: its sheet, a point of its rim, and why, in words that go on
/// from its name.
#[derive(Clone)]
pub(super) struct LeftOpen {
    pub(super) sheet: usize,
    pub(super) at: [f64; 3],
    pub(super) why: String,
}

/// The wider holes a plug meets on its way down: those left open, and those it was tried through.
#[derive(Default)]
struct Spill {
    left: Vec<LeftOpen>,
    met: Vec<Wider>,
    /// The parts under the hole could not be read together.
    unread: bool,
}

/// A hole that carries another one on, on the part over it ([`hole_on`]).
struct Carried {
    /// How far apart the two are, a point of this hole's rim and a face of it.
    gap: f64,
    at: [f64; 3],
    face: usize,
    up: [f64; 3],
    /// Where this hole is the narrower, so that nothing of the other's part lies under its rim: how far the
    /// other's walls stand back from it.
    step: Option<f64>,
    /// That it is then too small to weld the other through it ([`under_least`]).
    small: Option<String>,
}

/// A sheet whose wider hole a plug's opens into ([`opens_into`]).
struct Wider {
    sheet: usize,
    /// A point of its hole's rim, and how far under the plate it begins and ends.
    at: [f64; 3],
    gap: f64,
    deep: f64,
    /// What keeps the plug from running on into it.
    why: Option<String>,
}

impl Stack {
    /// Whether this plug fills the hole `open`, left open by another.
    pub(super) fn holds(&self, open: &LeftOpen) -> bool {
        self.through.contains(&open.sheet) && self.bodies.iter().any(|b| distance(b, open.at) <= TOUCH)
    }

    /// The sheets this plug fills more holes of than those of `sites`, the holes clicked: another one opens
    /// into the wider hole it is laid in.
    pub(super) fn others(&self, parts: &[(&str, &Body)], sites: &[PlugSite]) -> Vec<usize> {
        if self.wide.is_empty() {
            return Vec::new();
        }
        // (a little way into the hole: its rim lies on a fill that ends flush under it too)
        let filled = |h: &PlugHole| self.bodies.iter().any(|b| distance(b, vsub(h.at, vscale(h.up, -2.0 * TOUCH))) <= TOUCH);
        let more = |i: usize| {
            let holes: Vec<PlugHole> = through_holes(parts[i].1).unwrap_or_default().into_iter().filter(filled).collect();
            let clicked = holes.iter().filter(|h| sites.iter().any(|t| t.0 == i && h.faces.contains(&t.2))).count();
            holes.len() > clicked.max(1)
        };
        self.through.iter().copied().filter(|&i| more(i)).collect()
    }

    /// Leaves out what fills a wider hole of `laid`, filled by a plug before this one through another hole
    /// over it, and all below, which is the same; then adds its own to `laid`.
    pub(super) fn leave_out(&mut self, laid: &mut Vec<(usize, [f64; 3])>) {
        if let Some(&(.., first)) = self.wide.iter().find(|(sheet, at, _)| laid.contains(&(*sheet, *at))) {
            self.bodies.truncate(first);
        }
        laid.extend(self.wide.iter().map(|&(sheet, at, _)| (sheet, at)));
    }

    /// Whether this plug fills the hole of `site` too.
    pub(super) fn fills(&self, parts: &[(&str, &Body)], (top, below, wall): PlugSite) -> bool {
        self.through.contains(&top)
            && holes_over(parts, top, below)
                .and_then(|holes| holes.iter().find(|h| h.faces.contains(&wall)).map(|h| h.at))
                .is_some_and(|rim| self.bodies.iter().any(|b| distance(b, rim) <= TOUCH))
    }
}

/// The holes a plug weld's picks mean, each once and from the top of its stack: those over a part,
/// and those with nothing under them. Both empty: the picks name no hole.
///
/// # Errors
/// As [`plug_site`].
pub(super) fn plug_asked(hole: &[Picked], area: &[Picked], parts: &[(&str, &Body)]) -> Result<(Vec<PlugSite>, Vec<OpenHole>)> {
    let one_part = named(&[hole, area]).len() == 1;
    let mut open: Vec<OpenHole> = Vec::new();
    // each site with the pick that names it, and whether that pick is on the plate filled
    let mut found: Vec<(PlugSite, Picked, bool)> = Vec::new();
    let mut unnamed = false;
    for p in hole {
        let alone = plug_site(std::slice::from_ref(p), area, parts);
        // with the picks on the other parts: they say which part lies below, or which hole of the
        // plate clicked
        let mut others: Vec<Picked> = hole.iter().filter(|q| q.part != p.part).copied().collect();
        let with = if others.is_empty() {
            None
        } else {
            others.push(*p);
            plug_site(&others, area, parts).ok().flatten()
        };
        let site = match (&alone, with) {
            // (a part below clicked through a hole names that hole, whatever else is picked; a
            // strap's face names the strap's own, not the next strap's)
            (Ok(Some(a)), Some(w)) if a.0 == p.part && w.0 == p.part => Some(w),
            // (a post clicked with a plate it stands in means the gap in that plate)
            (Ok(Some(a)), Some(w)) if a.1 == p.part && w.1 == p.part && stands_in(parts, w) => Some(w),
            (Ok(Some(a)), _) => Some(*a),
            (_, w) => w,
        };
        if let Some(site) = site {
            found.push((site, *p, site.0 == p.part));
        } else if hole.len() > 1
            && one_part
            && matches!(alone, Ok(None))
            && let Ok(Some(o)) = open_hole(std::slice::from_ref(p), area, parts)
        {
            if !open.iter().any(|q| q.wall == o.wall) {
                open.push(o);
            }
        } else {
            unnamed = true;
        }
    }
    // (picks on the plates first: a hole named by one and by the part under it is the plate's)
    found.sort_by_key(|(_, _, on_plate)| !on_plate);
    let mut sites: Vec<PlugSite> = Vec::new();
    let mut seen: Vec<PlugSite> = Vec::new();
    for (site, p, on_plate) in found {
        if seen.iter().any(|t| t.0 == site.0 && t.2 == site.2) {
            continue;
        }
        seen.push(site);
        let start = stack_start(parts, site, p.at.filter(|_| !on_plate));
        if !sites.iter().any(|t| t.0 == start.0 && t.2 == start.2) {
            sites.push(start);
        }
    }
    let count = sites.len() + open.len();
    if count > 1 || (count == 1 && !unnamed) {
        return Ok((sites, open));
    }
    // the hole found from all that was clicked
    if let Some(site) = plug_site(hole, area, parts)? {
        let mut all = hole.iter().chain(area);
        let click = if all.clone().any(|p| p.part == site.0) { None } else { all.find(|p| p.part == site.1).and_then(|p| p.at) };
        return Ok((vec![stack_start(parts, site, click)], Vec::new()));
    }
    // (a tab standing in its slot is found by plug_holes and filled round: F12 ruling, 19 Dec)
    Ok((Vec::new(), open_hole(hole, area, parts)?.into_iter().collect()))
}

/// What a plug weld clicked at a tube's bore is told (W510).
pub(super) const IN_A_TUBE: &str = "the inside of a tube is no hole in a sheet: to weld the tube to the part it stands on, \
     use a fillet weld and click the tube's inside and that part";

/// Whether one of `picks`, which name no hole, is at a tube's bore ([`is_bore`]): on its wall, on the tube's end,
/// or on another part inside it.
pub(super) fn in_a_tube(parts: &[(&str, &Body)], picks: &[Picked]) -> bool {
    let bores =
        |i: usize| -> Vec<PlugHole> { holes_either_way(parts[i].1).unwrap_or_default().into_iter().filter(|h| is_bore(parts[i].1, h)).collect() };
    picks.iter().any(|p| {
        let body = parts[p.part].1;
        let faces: Vec<usize> = faces_named(std::slice::from_ref(p), p.part, body).into_iter().flat_map(|(faces, _)| faces).collect();
        if bores(p.part).iter().any(|h| faces.iter().any(|f| h.faces.contains(f) || h.ends.contains(f))) {
            return true;
        }
        let Some(q) = p.at else { return false };
        (0..parts.len()).filter(|&i| i != p.part && !box_beyond(parts[i].1, q, NEIGHBOUR_REACH)).any(|i| {
            let mut over = bores(i);
            // (anywhere in the tube, not at its end alone: a seat stands up in it)
            let deep = |h: &PlugHole| parts[i].1.face_square_level(h.ends[0], h.up.into(), h.at.into()).ok().flatten().map_or(0.0, |l| l.level);
            over.retain(|h| dot(vsub(h.at, q), h.up) + deep(h) >= -TOUCH && !covered(body, q, h.up));
            hole_above(parts[i].1, &over, q).is_some()
        })
    })
}

/// The hole of part `i` that carries `hole` of `top` on, within [`NEIGHBOUR_REACH`] of it: its rim on
/// that hole's walls (moved over the gap between the parts), or the hole that `click`, on a part under
/// both, is seen through; else a narrower one that opens into it (W510).
fn hole_on(parts: &[(&str, &Body)], i: usize, top: usize, hole: &PlugHole, click: Option<[f64; 3]>) -> Option<Carried> {
    let body = parts[top].1;
    let listed = holes_over(parts, i, top).and_then(|holes| {
        let near = |h: &PlugHole| !h.standing && distance(body, h.at) <= NEIGHBOUR_REACH;
        let in_line = |h: &PlugHole| {
            let rim = vsub(h.at, vscale(h.up, distance(body, h.at)));
            body.closest_to_point(&hole.faces, &[], rim).ok().flatten().is_some_and(|c| c.distance <= TOUCH)
        };
        let seen = || click.and_then(|q| hole_above(parts[i].1, &holes, q)).map(|(_, k)| &holes[k]).filter(|h| near(h));
        let h = holes.iter().find(|h| near(h) && in_line(h)).or_else(seen)?;
        Some(Carried { gap: distance(body, h.at), at: h.at, face: *h.faces.first()?, up: h.up, step: None, small: None })
    });
    listed.or_else(|| {
        let opens = |h: PlugHole| {
            let (_, [gap, _], step) = wider_under(body, std::slice::from_ref(hole), &h)?;
            (gap <= NEIGHBOUR_REACH).then_some((h, (gap, step)))
        };
        let (holes, below): (Vec<PlugHole>, Vec<(f64, f64)>) =
            holes_either_way(parts[i].1).ok()?.into_iter().filter_map(opens).filter(|(h, _)| !is_bore(parts[i].1, h)).unzip();
        let small = |h: &PlugHole| h.faces.first().and_then(|&f| under_least(parts[i].1, f));
        // the one clicked through, else the first a plug can be laid through
        let seen = click.and_then(|q| hole_above(parts[i].1, &holes, q)).map(|(_, k)| k);
        let k = seen.or_else(|| holes.iter().position(|h| small(h).is_none())).unwrap_or(0);
        let (h, &(gap, step)) = (holes.get(k)?, below.get(k)?);
        let small = if step > TOUCH { small(h) } else { None };
        Some(Carried { gap, at: h.at, face: *h.faces.first()?, up: h.up, step: Some(step), small })
    })
}

/// Which of `holes` of `sheet` the hole `over`, of a plate above it, opens into with none of `sheet`
/// under its rim, how far under that rim it begins and ends, and how far back its walls stand from it.
fn wider_under(sheet: &Body, holes: &[PlugHole], over: &PlugHole) -> Option<(usize, [f64; 2], f64)> {
    let down = vscale(over.up, -1.0);
    let seen: Vec<PlugHole> = holes.iter().map(|h| PlugHole { up: down, ..h.clone() }).collect();
    let (_, k) = hole_above(sheet, &seen, over.at)?;
    let level = |face: usize| sheet.face_square_level(face, over.up.into(), over.at.into()).ok().flatten().map(|l| l.level);
    let hole = holes.get(k)?;
    let (one, other) = (level(hole.ends[0])?, level(hole.ends[1])?);
    if one.max(other) > TOUCH {
        return None;
    }
    let [gap, deep] = [one.max(other), one.min(other)].map(|l| (-l).max(0.0));
    // (measured at its own rim: the gap between the two is no step)
    let step = sheet.closest_to_point(&hole.faces, &[], vsub(over.at, vscale(over.up, gap))).ok().flatten()?.distance;
    Some((k, [gap, deep], step))
}

/// The hole of part `sheet` that `over`, of a plate above it, opens into with nothing of the sheet under its
/// rim, less than `far` under it, and what keeps a plug from running on into it: a hole past what the
/// standard allows ([`past_widest`]), what `small` says of the plug's own, or a curved sheet.
fn opens_into(parts: &[(&str, &Body)], sheet: usize, over: &PlugHole, far: f64, small: impl Fn() -> Option<String>) -> Option<Wider> {
    let body = parts[sheet].1;
    let holes: Vec<PlugHole> = through_holes(body).unwrap_or_default().into_iter().filter(|h| !is_bore(body, h)).collect();
    if let Some((k, [gap, deep], step)) = wider_under(body, &holes, over) {
        if gap >= far - TOUCH {
            return None;
        }
        let h = holes.get(k)?;
        // (one as wide as the plug's own is no wider hole)
        let why = if step > TOUCH { past_widest(body, *h.faces.first()?).or_else(small) } else { None };
        return Some(Wider { sheet, at: h.at, gap, deep, why });
    }
    let near = |faces: &[usize]| body.closest_to_point(faces, &[], over.at).ok().flatten().map(|c| c.distance);
    let first = body.face_hits_by_ray(over.at, vscale(over.up, -1.0)).ok()?.into_iter().map(|h| h.distance).fold(f64::INFINITY, f64::min);
    if first <= far {
        return None;
    }
    curved_openings(body).ok()?.into_iter().find_map(|o| {
        let [one, other] = o.rims.map(|p| dot(vsub(p, over.at), over.up));
        let rest: Vec<usize> = (0..body.face_count()).filter(|f| !o.faces.contains(f) && !o.ends.contains(f)).collect();
        let step = near(&o.faces)?;
        let within = one.max(other) <= TOUCH && one.min(other) > -far && step > TOUCH && near(&rest).is_none_or(|r| step < r);
        let why = "is wider than the plug's and in a curved sheet".to_owned();
        let [gap, deep] = [one.max(other), one.min(other)].map(|l| (-l).max(0.0));
        within.then(|| Wider { sheet, at: o.rims[0], gap, deep, why: Some(why) })
    })
}

/// The nearest sheet between `plate` and the part `under` its hole with face `wall` that the plug runs on
/// into though its hole is wider ([`opens_into`]). Those it does not are added to `spill`; the parts of
/// `through` are passed over.
fn wider_between(parts: &[(&str, &Body)], plate: &Body, under: usize, wall: usize, through: &[usize], spill: &mut Spill) -> Option<Wider> {
    let skip = |i: usize| i == under || through.contains(&i) || spill.left.iter().any(|l| l.sheet == i);
    let near: Vec<usize> = (0..parts.len()).filter(|&i| !skip(i) && !boxes_beyond(plate, parts[i].1, NEIGHBOUR_REACH)).collect();
    if near.is_empty() {
        return None;
    }
    let holes = plug_holes(plate, parts[under].1).ok()?;
    let hole = holes.iter().find(|h| h.faces.contains(&wall) && !h.standing)?;
    let far = gap_below(plate, parts[under].1, wall).ok()??;
    // the hole it comes out of, in the lowest sheet filled so far: `plate` may be several joined
    let small = || {
        let body = parts[*through.last()?].1;
        let on = |h: &PlugHole| body.closest_to_point(&h.faces, &[], hole.at).ok().flatten().is_some_and(|c| c.distance <= TOUCH);
        let own = through_holes(body).ok()?.into_iter().find(on)?;
        under_least(body, *own.faces.first()?).map(|why| format!("is wider, and the plug's own {why}"))
    };
    let mut found: Vec<Wider> = near
        .into_iter()
        .filter(|&i| !box_beyond(parts[i].1, hole.at, NEIGHBOUR_REACH))
        .filter_map(|i| opens_into(parts, i, hole, far, small))
        .collect();
    found.sort_by(|a, b| a.gap.total_cmp(&b.gap));
    for w in found {
        match w.why {
            Some(why) => spill.left.push(LeftOpen { sheet: w.sheet, at: w.at, why: format!("under this plug {why}") }),
            None => return Some(w),
        }
    }
    None
}

/// The holes over the one of `site` that are too small to weld it through ([`under_least`]): the plug does not
/// run up into them.
fn too_small_over(parts: &[(&str, &Body)], (top, below, wall): PlugSite) -> Vec<LeftOpen> {
    let holes = holes_over(parts, top, below);
    let Some(hole) = holes.as_ref().and_then(|holes| holes.iter().find(|h| h.faces.contains(&wall) && !h.standing)) else { return Vec::new() };
    (0..parts.len())
        .filter(|&i| i != top && i != below && !boxes_beyond(parts[top].1, parts[i].1, BELOW_REACH))
        .filter_map(|i| hole_on(parts, i, top, hole, None).filter(|h| h.gap <= BELOW_REACH && dot(h.up, hole.up) > 0.0).map(|h| (i, h)))
        .filter_map(|(sheet, h)| Some(LeftOpen { sheet, at: h.at, why: format!("over this plug {}", h.small?) }))
        .collect()
}

/// The parts with a wider hole beside the one of `open`, which has no part under it: they are not filled
/// with it, and named (W510), nor is one that runs on past [`NEIGHBOUR_REACH`].
pub(super) fn wider_beside(parts: &[(&str, &Body)], open: &OpenHole) -> Vec<usize> {
    let holes: Vec<PlugHole> = holes_either_way(parts[open.top].1).unwrap_or_default().into_iter().filter(|h| h.faces.contains(&open.wall)).collect();
    (0..parts.len())
        .filter(|&i| i != open.top && !boxes_beyond(parts[open.top].1, parts[i].1, NEIGHBOUR_REACH))
        .filter(|&i| holes.iter().any(|h| opens_into(parts, i, h, NEIGHBOUR_REACH, || None).is_some_and(|w| w.deep <= NEIGHBOUR_REACH)))
        .collect()
}

/// `site` moved to the top plate of its stack: up through each plate whose hole carries this one on
/// ([`hole_on`]), up to [`BELOW_REACH`] apart (of sheets farther apart the lower one, clicked, is filled
/// alone: ruling of 24 Dec) and with no other part between (W510), so a plug is the same whichever plate's
/// wall, or the part under them all, was
/// clicked. A site read upside down, its plate against the hole of the next one up and a part
/// without a hole on its other side, is turned over first.
fn stack_start(parts: &[(&str, &Body)], site: PlugSite, click: Option<[f64; 3]>) -> PlugSite {
    let (mut top, mut below, mut wall) = site;
    let mut turned = false;
    while let Some(holes) = holes_over(parts, top, below) {
        let Some(hole) = holes.iter().find(|h| h.faces.contains(&wall) && !h.standing) else { break };
        let near: Vec<usize> =
            (0..parts.len()).filter(|&i| i != top && i != below && !boxes_beyond(parts[top].1, parts[i].1, NEIGHBOUR_REACH)).collect();
        let above = near
            .iter()
            .filter_map(|&i| hole_on(parts, i, top, hole, click).filter(|h| h.gap <= BELOW_REACH && dot(h.up, hole.up) > 0.0).map(|h| (i, h)))
            .min_by(|(_, a), (_, b)| a.gap.total_cmp(&b.gap))
            .filter(|(i, h)| {
                let between = |j: usize| part_under(parts, (*i, j, h.face), h.gap - TOUCH).is_some_and(|(_, up)| dot(up, h.up) > 0.0);
                h.gap <= TOUCH || !(0..parts.len()).any(|j| j != *i && j != top && between(j))
            })
            // (over a wider hole the part below stays the one named: it is what lies under this rim; one a plug
            // does not spill into, but clicked, is a plug of its own (W425), and so is one under a hole too small to
            // weld it through)
            .filter(|(i, h)| {
                let past = |step: f64| step > TOUCH && past_widest(parts[top].1, wall).is_some();
                let runs = |step: f64| h.small.is_none() && !past(step);
                h.step.is_none_or(|step| runs(step) && part_under(parts, (*i, below, h.face), f64::INFINITY).is_some())
            });
        if let Some((i, h)) = above {
            if h.step.is_none() {
                below = top;
            }
            (top, wall) = (i, h.face);
            continue;
        }
        if turned || hole_on(parts, below, top, hole, None).is_none() {
            break;
        }
        let under = near.iter().filter_map(|&i| {
            let (gap, up) = part_under(parts, (top, i, wall), NEIGHBOUR_REACH)?;
            (dot(up, hole.up) < 0.0).then_some((gap, i))
        });
        let Some((gap, floor)) = under.min_by(|a, b| a.0.total_cmp(&b.0)) else { break };
        // (a part farther off than faying surfaces lie, a shelf over the plate say, is the floor only
        // where the stack reaches none the way it was read)
        if gap > BELOW_REACH
            && plug_through(parts, (top, below, wall), &PlugStyle::default(), &mut Spill::default()).is_ok_and(|stack| stack.is_some())
        {
            break;
        }
        below = floor;
        turned = true;
    }
    (top, below, wall)
}

/// How far under the hole of `site` its part below lies, within `reach`, and the hole's way up from it;
/// `None` where the part is not under it.
fn part_under(parts: &[(&str, &Body)], (top, below, wall): PlugSite, reach: f64) -> Option<(f64, [f64; 3])> {
    let holes = holes_over(parts, top, below)?;
    let hole = holes.iter().find(|h| h.faces.contains(&wall) && !h.standing)?;
    let gap = distance(parts[below].1, hole.at);
    (gap <= reach).then_some((gap, hole.up))
}

/// What `build` makes in `style`, or in the nearest one that fits the hole, `told` what was changed: a
/// weld bigger than its parts allow gets the size that fits (design rules, #24180). A concave face
/// leaves [`FLUSH_MARK`] of weld under it, as in a relief corner; a depth of filling past the hole's top
/// fills it; a curved plate takes a flush and full plug only (B24-9, B24-12, B24-13).
///
/// # Errors
/// What keeps the hole from being filled in any style.
pub(super) fn fitted<T>(style: &PlugStyle, told: &mut Vec<WeldNotice>, build: impl Fn(&PlugStyle) -> Result<T>) -> Result<T> {
    let oval = || WeldNotice::Curved("The plug's face could not be drawn as part of a ball: it is drawn as an oval dome of the same height.".into());
    let mut style = *style;
    let mut changed = Vec::new();
    loop {
        let why = match build(&style) {
            Err(WeldBuildRefusal::Plug(why)) => why,
            built => {
                if built.is_ok() {
                    changed.retain(|notice| !told.contains(notice));
                    told.append(&mut changed);
                }
                return built;
            }
        };
        match (why, style.fill, style.face) {
            // (on a partial fill the dip is measured against that depth itself: a dip too deep is lowered
            // first, the depth asked is not at fault)
            (PlugRefusal::TooDeep { max }, PlugFill::Partial { depth }, face)
                if depth >= max && !matches!(face, PlugFace::Concave { depth: dip, .. } if dip > max - FLUSH_MARK) =>
            {
                style.fill = PlugFill::Full;
                changed.push(WeldNotice::Curved(format!(
                    "The depth of filling s, {depth:.2} mm, reaches the top of the hole, {max:.2} mm deep: the hole is filled full."
                )));
            }
            (PlugRefusal::TooDeep { max }, _, PlugFace::Concave { depth: asked, shape }) => {
                let depth = (max - FLUSH_MARK).max(0.0);
                style.face = if depth > 0.0 { PlugFace::Concave { depth, shape } } else { PlugFace::Flush };
                changed.push(WeldNotice::FaceDepthReduced { asked, depth });
            }
            // round a part standing in the hole
            (PlugRefusal::CrownTooHigh { fits }, _, PlugFace::Convex { height: asked, shape }) if fits < asked => {
                style.face = PlugFace::Convex { height: fits, shape };
                changed.push(WeldNotice::FaceHeightReduced { asked, height: fits });
            }
            (PlugRefusal::Dome(DomeRefusal::Holes), _, PlugFace::Convex { .. }) => {
                style.face = PlugFace::Flush;
                changed.push(WeldNotice::Curved(
                    "A convex face could not be laid between the hole's walls and the part standing in it: the plug is drawn flat there.".into(),
                ));
            }
            (PlugRefusal::CurvedPlate, ..) if style != PlugStyle::default() => {
                style = PlugStyle::default();
                changed.push(WeldNotice::Curved("The hole is in a curved plate: the plug is drawn flush with it and to the full depth.".into()));
            }
            // the oval dome is asked for by name, so this comes up once
            (PlugRefusal::BallCap, _, PlugFace::Convex { height, shape: None }) => {
                style.face = PlugFace::Convex { height, shape: Some(DomeShape::Elliptical) };
                changed.push(oval());
            }
            (PlugRefusal::BallCap, _, PlugFace::Concave { depth, shape: None }) => {
                style.face = PlugFace::Concave { depth, shape: Some(DomeShape::Elliptical) };
                changed.push(oval());
            }
            (why, ..) => return Err(why.into()),
        }
    }
}

/// Whether a smaller face or depth may cure `why` ([`fitted`]).
fn unfit(why: &WeldBuildRefusal) -> bool {
    matches!(why, WeldBuildRefusal::Plug(PlugRefusal::TooDeep { .. } | PlugRefusal::CurvedPlate | PlugRefusal::BallCap))
}

/// The plug of `site`, through the wider holes on its way too, up to the size a plug weld's may have; those
/// it is not laid in are named in [`Stack::left`] (W510).
///
/// # Errors
/// What keeps the hole from being filled.
pub(super) fn fill_stack(parts: &[(&str, &Body)], site: PlugSite, style: &PlugStyle) -> Result<Stack> {
    if let Some(stack) = shut_sheets(parts, site, style)? {
        return Ok(stack);
    }
    let mut spill = Spill::default();
    loop {
        match fill_down(parts, site, style, &mut spill) {
            Ok(mut stack) if spill.met.iter().all(|w| stack.through.contains(&w.sheet)) => {
                stack.left = spill.left;
                stack.left.extend(too_small_over(parts, site));
                return Ok(stack);
            }
            Err(why) if spill.met.is_empty() || unfit(&why) => return Err(why),
            _ => {
                let why = "under this plug is wider than the plug's and could not be filled with it";
                spill.left.extend(spill.met.drain(..).map(|w| LeftOpen { sheet: w.sheet, at: w.at, why: why.to_owned() }));
            }
        }
    }
}

/// The parts but those `joined` in the plate and the one `under` it: what else may stand in a hole of it, a plate over it
/// that is filled already too.
fn beside<'a>(parts: &[(&str, &'a Body)], joined: &[usize], under: usize) -> Vec<&'a Body> {
    let left = |i: &usize| *i != under && !joined.contains(i);
    (0..parts.len()).filter(left).map(|i| parts[i].1).collect()
}

/// Whether one of the parts `i` and `j` stands in the hole of the other that the point `at` of the plug's hole lies over.
fn stands_in_other(parts: &[(&str, &Body)], i: usize, j: usize, at: [f64; 3]) -> bool {
    [(i, j), (j, i)].into_iter().any(|(plate, post)| {
        holes_over(parts, plate, post).is_some_and(|holes| holes.iter().any(|h| h.standing && off_opening(parts[plate].1, h, at) <= 0.0))
    })
}

/// The sheets the hole of `site` runs through with one outline ([`runs_on`]) where no part lies under the last of them,
/// from the top one down, and the way up; `None` where a part does, or a hole on the way is another.
fn open_sheets(parts: &[(&str, &Body)], (top, below, wall): PlugSite) -> Option<([f64; 3], Vec<OpenSheet>)> {
    let (mut on, mut under, mut wall) = (top, below, wall);
    let mut way: Option<[f64; 3]> = None;
    let mut sheets: Vec<OpenSheet> = Vec::new();
    loop {
        let holes = holes_over(parts, on, under)?;
        let hole = holes.iter().find(|h| h.faces.contains(&wall) && !h.standing)?;
        let up = *way.get_or_insert(hole.up);
        if sheets.is_empty() {
            sheets.push(OpenSheet { sheet: on, wall, gap: 0.0, at: hole.at });
        }
        let (next, gap) = runs_on(parts[on].1, hole, parts[under].1)?;
        sheets.push(OpenSheet { sheet: under, wall: next, gap, at: vsub(hole.at, vscale(up, gap)) });
        let lowest = parts[under].1;
        let nearest = (0..parts.len())
            .filter(|&i| sheets.iter().all(|s| s.sheet != i) && !boxes_beyond(lowest, parts[i].1, NEIGHBOUR_REACH))
            .filter_map(|i| part_under(parts, (under, i, next), NEIGHBOUR_REACH).filter(|(_, u)| dot(*u, up) > 0.0).map(|(gap, _)| (gap, i)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, i)) = nearest else { return Some((up, sheets)) };
        (on, under, wall) = (under, i, next);
    }
}

/// Whether the hole of `site` runs through its sheets with no part under them ([`open_sheets`]).
pub(super) fn is_open(parts: &[(&str, &Body)], site: PlugSite) -> bool {
    open_sheets(parts, site).is_some()
}

/// The hole of `site` filled shut where no part lies under its sheets (W135): from end to end through those that touch,
/// a body each across a gap up to [`BELOW_REACH`], the weld's face on the top one. A sheet farther off is left open and
/// named: it is filled where it is clicked. `None` where a part lies under them.
fn shut_sheets(parts: &[(&str, &Body)], site: PlugSite, style: &PlugStyle) -> Result<Option<Stack>> {
    let Some((up, sheets)) = open_sheets(parts, site) else { return Ok(None) };
    let tol = solidcraft_kernel::profiles::zone_tolerance().map_err(PlugRefusal::from)?;
    let mut stack = Stack {
        bodies: Vec::new(),
        gaps: Vec::new(),
        tilt: 0.0,
        through: Vec::new(),
        on: Vec::new(),
        left: Vec::new(),
        wide: Vec::new(),
        told: Vec::new(),
        shut: true,
    };
    // the sheets one on the other, as one plate, a face of its hole and a point of that hole's rim
    let mut plates: Vec<(Body, Vec<usize>, usize, [f64; 3])> = Vec::new();
    for s in &sheets {
        let body = parts[s.sheet].1;
        if s.gap > BELOW_REACH + tol {
            let why = format!("in line with this one lies {:.2} mm from it, too far to be filled with it", s.gap);
            stack.left.push(LeftOpen { sheet: s.sheet, at: s.at, why });
            break;
        }
        stack.through.push(s.sheet);
        match plates.last_mut() {
            Some((plate, joined, wall, _)) if s.gap <= tol => {
                if joined.iter().any(|&i| stands_in_other(parts, i, s.sheet, s.at)) {
                    return Err(PlugRefusal::Held.into());
                }
                let Some(both) = solidcraft_kernel::boolean(plate, body, BoolOp::Union).map_err(PlugRefusal::from)? else { return Ok(None) };
                let on = |h: &PlugHole| both.closest_to_point(&h.faces, &[], s.at).ok().flatten().is_some_and(|c| c.distance <= TOUCH);
                let holes = through_holes(&both)?;
                let Some(&face) = holes.iter().find(|h| on(h)).and_then(|h| h.faces.first()) else { return Ok(None) };
                (*plate, *wall) = (both, face);
                joined.push(s.sheet);
            }
            last => {
                if last.is_some() {
                    stack.gaps.push(s.gap);
                }
                plates.push((body.clone(), vec![s.sheet], s.wall, s.at));
            }
        }
    }
    let mut style = *style;
    for (plate, joined, wall, at) in &plates {
        // (its upper end is the weld's face)
        let [_, high] = solidcraft_kernel::levels_along_direction(plate, (*at).into(), up.into()).map_err(PlugRefusal::from)?;
        let from = vsub(*at, vscale(up, -high));
        stack.bodies.push(shut_weld(plate, &beside(parts, joined, joined[0]), *wall, Some(from), &style)?);
        style.face = PlugFace::Flush;
    }
    Ok(Some(stack))
}

/// The plug of `site`: down through the stack; else over the floor that is there (W130).
fn fill_down(parts: &[(&str, &Body)], site: PlugSite, style: &PlugStyle, spill: &mut Spill) -> Result<Stack> {
    let (top, below, wall) = site;
    if let Some(stack) = through_to_picked(parts, site, style, spill) {
        return stack;
    }
    if let Some(stack) = plug_through(parts, site, style, spill)? {
        return Ok(stack);
    }
    let p = plug_on_floor(parts[top].1, parts[below].1, &beside(parts, &[top], below), wall, style)?;
    // (PL20, PL28; shortcut: through one plate only, a slot through more that runs past its floor is not told; tell it at the end of
    // [`plug_through`] too where that is asked for)
    let told = if spill.unread { vec![laid_over_one(parts[below].0)] } else { open_over_one(parts, site) };
    let gaps = p.gap.into_iter().collect();
    Ok(Stack { bodies: vec![p.body], gaps, tilt: p.tilt, through: vec![top], on: vec![below], left: Vec::new(), wide: Vec::new(), told, shut: false })
}

/// Told of each stretch of the hole of `site` that stays open, its weld standing on the one part under it.
fn open_over_one(parts: &[(&str, &Body)], (top, below, wall): PlugSite) -> Vec<String> {
    let near: Vec<usize> = (0..parts.len()).filter(|i| *i != top && !boxes_beyond(parts[top].1, parts[*i].1, NEIGHBOUR_REACH)).collect();
    let Some(on) = near.iter().position(|i| *i == below) else { return Vec::new() };
    let bodies: Vec<&Body> = near.iter().map(|&i| parts[i].1).collect();
    open_beside(parts[top].1, &bodies, on, wall, NEIGHBOUR_REACH).unwrap_or_default().into_iter().map(left_open).collect()
}

/// Told of a stretch of a hole with no part under it.
fn left_open([width, length]: [f64; 2]) -> String {
    format!("No part lies under {width:.2} mm by {length:.2} mm of the hole, between the parts there or beside them: the weld is left open there.")
}

/// Told where only the part `name` of those under a hole has its weld.
fn laid_over_one(name: &str) -> String {
    format!("The parts under the hole could not be read together: the weld is laid over \"{name}\" alone.")
}

/// The widest gap between two parts under a hole that its weld runs on over (AlexanderMech, 24 Dec): the most a plug weld's
/// parts may stand apart. One limit for both families: ISO 5817 has no row for a plug.
fn gap_run_over() -> f64 {
    tolerance(Family::Aws, Joint::Plug, Deviation::Gap, Sizes::default(), Level::default()).and_then(|band| band.outside).unwrap_or(0.0)
}

/// The plug of a hole of `plate`, the plates of `stack` as one, laid over all the parts under it (W130): `under` and at
/// least one more floor, or a deeper part beside it. False, `stack` as it was, where there is only one, or a part stands in
/// the hole.
fn on_floors(
    parts: &[(&str, &Body)],
    (plate, under, wall, style): (&Body, usize, usize, &PlugStyle),
    joined: &[usize],
    stack: &mut Stack,
    spill: &mut Spill,
) -> Result<bool> {
    let near: Vec<usize> = (0..parts.len()).filter(|i| !joined.contains(i) && !boxes_beyond(plate, parts[*i].1, NEIGHBOUR_REACH)).collect();
    let bodies: Vec<&Body> = near.iter().map(|&i| parts[i].1).collect();
    let bridge = gap_run_over();
    let floors = match floors_under(plate, parts[under].1, &bodies, wall, NEIGHBOUR_REACH, bridge) {
        Ok(Some(floors)) => floors,
        got => {
            spill.unread |= got.is_err() && near.len() > 1;
            return Ok(false);
        }
    };
    stack.bodies.extend(floors.fill(plate, style)?);
    stack.on = floors.on.iter().map(|&k| near[k]).collect();
    stack.gaps.extend(&floors.gaps);
    let lower = |gap: &f64| format!("Beside the part the weld stands on, another lies {gap:.2} mm lower: the weld goes down to it too.");
    let run_over = |width: &f64| {
        format!("The parts under the hole lie {width:.2} mm apart: the weld runs on over that gap (up to {bridge:.2} mm, AWS D1.1:2025 7.21.1.1).")
    };
    let open = |([width, length], under): &([f64; 2], Option<f64>)| match under {
        None => left_open([*width, *length]),
        Some(under) => format!(
            "The next part under {width:.2} mm by {length:.2} mm of the hole lies {under:.2} mm down, too deep to weld down to: the weld is left \
             open there."
        ),
    };
    stack.told.extend(floors.lower.iter().map(lower));
    stack.told.extend(floors.run_over.iter().map(run_over));
    stack.told.extend(floors.open.iter().map(open));
    Ok(true)
}

/// The plug where plates with holes of their own lie between the plate of `site` and the part below
/// it (that part picked, B24-7), however far apart (told, never refused for it: T52, W30 Q2). `None` where none does, or the plug through them does not reach it.
fn through_to_picked(parts: &[(&str, &Body)], (top, below, wall): PlugSite, style: &PlugStyle, spill: &mut Spill) -> Option<Result<Stack>> {
    let holes = holes_over(parts, top, below)?;
    let hole = holes.iter().find(|h| h.faces.contains(&wall) && !h.standing)?;
    let far = distance(parts[below].1, hole.at);
    if far <= TOUCH {
        return None;
    }
    let (_, next) = (0..parts.len())
        .filter(|&i| i != top && i != below && !boxes_beyond(parts[top].1, parts[i].1, NEIGHBOUR_REACH))
        .filter_map(|i| {
            part_under(parts, (top, i, wall), NEIGHBOUR_REACH)
                .filter(|(gap, up)| *gap < far - TOUCH && dot(*up, hole.up) > 0.0)
                .map(|(gap, _)| (gap, i))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    match plug_through(parts, (top, next, wall), style, spill) {
        // (a face or depth that does not fit is lowered by the caller: the picks were read right)
        Err(why) if unfit(&why) => Some(Err(why)),
        built => built.ok().flatten().filter(|stack| stack.on.contains(&below)).map(Ok),
    }
}

/// A plug through a stack of plates (guide PL19): where the floor under the hole of `site` is a hole
/// of the part below lined up under it, the two taken as one plate (their union; the parts are only
/// read) and the hole that holds the picked hole's rim filled through both, down to the nearest
/// other part under it; again while that floor is another hole. Across a gap between two plates,
/// which a plug does not fill, each has a body of its own, the weld's face on the top one. A sheet on the
/// way whose hole is wider is filled with them where it may be (`spill`, W510). Where several parts lie side by
/// side under the hole, on all of them ([`on_floors`]); where one lies under a part of it, over that part. `None` where no
/// part lies under the joined hole.
fn plug_through(parts: &[(&str, &Body)], (top, below, wall): PlugSite, style: &PlugStyle, spill: &mut Spill) -> Result<Option<Stack>> {
    let (mut plate, mut under, mut wall, mut style) = (parts[top].1.clone(), below, wall, *style);
    let mut stack = Stack {
        bodies: Vec::new(),
        gaps: Vec::new(),
        tilt: 0.0,
        through: vec![top],
        on: vec![below],
        left: Vec::new(),
        wide: Vec::new(),
        told: Vec::new(),
        shut: false,
    };
    // the parts that are one in `plate`
    let mut joined = vec![top];
    // the rim of the first hole of the plates joined so far
    let mut rim: Option<[f64; 3]> = None;
    let tol = solidcraft_kernel::profiles::zone_tolerance().map_err(PlugRefusal::from)?;
    loop {
        let wider = wider_between(parts, &plate, under, wall, &stack.through, spill);
        if wider.is_none() {
            match plug_among(&plate, parts[under].1, &beside(parts, &joined, under), wall, &style) {
                Err(PlugRefusal::FloorShort { .. }) => {}
                // (the floor of another part there may be flat)
                Err(why @ PlugRefusal::FloorNotFlat { .. }) => {
                    let laid = on_floors(parts, (&plate, under, wall, &style), &joined, &mut stack, spill)?;
                    return if laid { Ok(Some(stack)) } else { Err(why.into()) };
                }
                got => {
                    let p = got?;
                    stack.bodies.push(p.body);
                    stack.gaps.extend(p.gap);
                    stack.tilt = stack.tilt.max(p.tilt);
                    stack.on = vec![under];
                    return Ok(Some(stack));
                }
            }
        }
        let holes = plug_holes(&plate, parts[under].1)?;
        let Some(hole) = holes.iter().find(|h| h.faces.contains(&wall)) else { return Ok(None) };
        let next = wider.as_ref().map_or(under, |w| w.sheet);
        // the hole as it is over what lies here, for where no hole carries it on
        let here = (plate.clone(), under, wall, style, joined.clone());
        let laid = [stack.bodies.len(), stack.gaps.len(), stack.through.len()];
        stack.through.push(next);
        // (a wider hole is told by its own rim: the step up to the narrower one reads as a hole too)
        if let Some(w) = &wider {
            spill.met.push(Wider { why: None, ..*w });
            rim = Some(w.at);
        }
        let first = *rim.get_or_insert(hole.at);
        let over_gap = match &wider {
            Some(w) if w.gap <= tol => None,
            _ => fill_over_gap(&plate, parts[under].1, &beside(parts, &joined, under), wall, &style)?,
        };
        let apart = over_gap.is_some() && wider.is_none();
        if let Some(p) = over_gap {
            stack.bodies.push(p.body);
            stack.gaps.extend(wider.as_ref().map(|w| w.gap).or(p.gap));
            stack.tilt = stack.tilt.max(p.tilt);
            style = PlugStyle { face: PlugFace::Flush, ..style };
            plate = parts[next].1.clone();
            joined = vec![next];
            rim = wider.as_ref().map(|w| w.at);
        } else {
            // (as one body, a pin of the one in the other's hole would be of its walls: told, not filled round so)
            if joined.iter().any(|&i| stands_in_other(parts, i, next, hole.at)) {
                return Err(PlugRefusal::Held.into());
            }
            let Some(both) = solidcraft_kernel::boolean(&plate, parts[next].1, BoolOp::Union)? else { return Ok(None) };
            plate = both;
            joined.push(next);
        }
        stack.wide.extend(wider.as_ref().map(|w| (w.sheet, w.at, stack.bodies.len())));
        let mut nearest: Option<(f64, usize, usize)> = None;
        for i in (0..parts.len()).filter(|i| !stack.through.contains(i) && !boxes_beyond(&plate, parts[*i].1, NEIGHBOUR_REACH)) {
            let Ok(next) = plug_holes(&plate, parts[i].1) else { continue };
            let held = next.iter().find(|h| {
                // (a part over the plates is not the one under them, W507)
                if dot(h.up, hole.up) <= 0.0 {
                    false
                } else if apart {
                    // across the gap: the hole whose rim lies straight under the body just built
                    let drop = dot(vsub(hole.at, h.at), hole.up);
                    stack.bodies.last().is_some_and(|b| distance(b, h.at) <= drop + TOUCH)
                } else {
                    plate.closest_to_point(&h.faces, &[], first).ok().flatten().is_some_and(|c| c.distance <= TOUCH)
                }
            });
            let Some(&face) = held.and_then(|h| h.faces.first()) else { continue };
            let Ok(Some(gap)) = gap_below(&plate, parts[i].1, face) else { continue };
            if gap <= NEIGHBOUR_REACH && nearest.is_none_or(|(g, ..)| gap < g) {
                nearest = Some((gap, i, face));
            }
        }
        let Some((_, next, face)) = nearest else {
            if wider.is_some() {
                return Ok(None);
            }
            stack.bodies.truncate(laid[0]);
            stack.gaps.truncate(laid[1]);
            stack.through.truncate(laid[2]);
            let (plate, under, wall, style, joined) = here;
            if on_floors(parts, (&plate, under, wall, &style), &joined, &mut stack, spill)? {
                return Ok(Some(stack));
            }
            // (through the top plate alone it is the caller's; through more, over what lies under them of the last part, W130)
            if stack.through.len() < 2 {
                return Ok(None);
            }
            return match plug_on_floor(&plate, parts[under].1, &beside(parts, &joined, under), wall, &style) {
                Ok(p) => {
                    stack.bodies.push(p.body);
                    stack.on = vec![under];
                    stack.gaps.extend(p.gap);
                    stack.told.extend(spill.unread.then(|| laid_over_one(parts[under].0)));
                    Ok(Some(stack))
                }
                Err(why) => {
                    let why = WeldBuildRefusal::from(why);
                    if unfit(&why) { Err(why) } else { Ok(None) }
                }
            };
        };
        (under, wall) = (next, face);
    }
}

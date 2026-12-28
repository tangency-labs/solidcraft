//! The weld of a weld-on part: one stud weld record whose picks are the feet of the part's placements,
//! each with the face it stands on.

use std::collections::BTreeMap;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::weld::{MeltedSpots, OnPart, OnPartWhat, Outside, Under, WeldPick, WeldSettings};
use solidcraft_doc::weld_build::{TOUCH, WeldNotice};
use solidcraft_doc::{Mat, ModelState, apply_point, mat_inverse};
use solidcraft_feature_weld::symbol_drawing::{Kind, Weld};
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{Body, EdgeCurveKind};

use super::build::Ends;
use super::{LeftOut, Made, Seat, Solid, WeldKind, What};
use crate::params::bad;
use crate::{Result, Session};

const CMD: &str = "weld.part.place (Weld-on Parts)";
/// How far the points an edge of a foot is read by may leave its curve (mm).
const SAG: f64 = 1e-3;

/// The weld [`lay`] made or changed.
pub(crate) struct Laid {
    /// The weld's identity in the design.
    pub id: u64,
    /// Its number as weld.create gives it, `W3`.
    pub number: String,
    /// What the user should know of the weld, in the design's unit.
    pub notes: Vec<String>,
    /// The places whose part has no weld, each with why; `place` counts the seats given, from 1.
    pub left_out: Vec<LeftOut>,
}

/// The foot of one placement of the part.
struct Foot {
    /// The middle of the foot, in the world.
    middle: Vec3,
    /// The outer edge of the foot.
    edge: WeldPick,
}

/// Lays the weld of component `comp`, a part of kind `k` made as `m`, round its foot at each of
/// `seats`. With `replace` that weld is laid anew on the feet as they are now, and keeps all that is the user's: its
/// identity, number, label, the place of its symbol, its tail and colour.
///
/// The process is the one saved with the part (`doc.weld_parts`), else the replaced weld's, else the kind's first.
///
/// # Errors
/// A part with no foot at any of the seats, and what weld.create refuses. The weld to replace is then as it was.
pub(crate) fn lay(s: &mut Session, comp: u64, seats: &[Seat], k: &WeldKind, m: &Made, replace: Option<u64>) -> Result<Laid> {
    let saved = match replace {
        Some(id) => Some(s.doc.welds.iter().find(|w| w.id == id).cloned().ok_or_else(|| bad(CMD, "the weld to replace does not exist"))?),
        None => None,
    };
    let world = s.world_state()?;
    let feet = feet(s, comp, &world)?;
    let own = own_feet(seats, &feet, m.foot / 2.0 + TOUCH);
    let (mut ring, mut area, mut places, mut left_out) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (place, (seat, foot)) in (1..).zip(seats.iter().zip(own)) {
        let Some(foot) = foot else {
            left_out.push(LeftOut { place, why: "the part does not stand at this place: it has no weld here".into() });
            continue;
        };
        ring.push(foot.edge.clone());
        // (one face for each foot: a face more would be taken as a click for a stud with no part)
        area.push(WeldPick { face: Some(seat.beside.into()), ..pick(&seat.body, seat.face) });
        places.push(place);
    }
    if ring.is_empty() {
        return Err(bad(CMD, "the part stands at none of its places, so there is nothing to weld"));
    }
    // (a row of them has one symbol, n (e); switched off by the user it stays off)
    let mut settings = saved.as_ref().map_or_else(
        || WeldSettings { weld_type: "stud".into(), size: BTreeMap::new(), spots_grouped: true, ..WeldSettings::default() },
        |weld| weld.settings.clone(),
    );
    settings.size.insert("d".into(), m.foot);
    settings.picks = BTreeMap::from([("ring".to_owned(), ring), ("area".to_owned(), area)]);
    settings.process = process(s, comp, k, settings.process.as_deref());
    settings.on_part = Some(on_part(s, comp, k, m, settings.process.as_deref().unwrap_or_default()));
    settings.validate().map_err(|why| bad(CMD, why))?;
    let symbol = settings.symbol().ok().map(|symbol| sign(symbol, m)).or_else(|| saved.as_ref().and_then(|weld| weld.symbol.clone()));
    // The saved picks name faces of the part as it was before it was built again. Taken out first, so that the weld
    // is built and named afresh: else a foot of the same size at the same place would keep its old name, which no
    // face has any more, and the weld would be lost at the next change.
    if let Some(id) = replace
        && let Some(weld) = s.doc_mut().welds.iter_mut().find(|w| w.id == id)
    {
        weld.settings.picks.clear();
    }
    let made = match crate::cmd::weld::create_parsed(s, settings, symbol, replace, &[]) {
        Ok(made) => made,
        Err(why) => {
            if let Some(was) = saved
                && let Some(weld) = s.doc_mut().welds.iter_mut().find(|w| w.id == was.id)
            {
                *weld = was;
            }
            return Err(why);
        }
    };
    let id = made["id"].as_u64().ok_or_else(|| bad(CMD, "the weld has no id"))?;
    let number = made["number"].as_str().unwrap_or_default().to_owned();
    let mut notes: Vec<String> = made["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    // a stud the builder left out is told by its place, not a second time by its number among the feet; both in the words
    // for the part
    let told_of_part = |s: &Session, text: &str| {
        let weld = s.doc.welds.iter().find(|w| w.id == id);
        s.weld_text(&weld.map_or_else(|| text.to_owned(), |w| w.settings.told_of_part(text)))
    };
    for notice in s.weld_notices(id).iter().flat_map(|told| told.iter()) {
        let WeldNotice::StudLeftOut { stud, why } = notice else { continue };
        let Some(&place) = usize::try_from(*stud).ok().and_then(|n| places.get(n.checked_sub(1)?)) else { continue };
        if let Some(text) = notice.text() {
            let text = told_of_part(s, &text);
            notes.retain(|note| *note != text);
        }
        left_out.push(LeftOut { place, why: told_of_part(s, why) });
    }
    left_out.sort_by_key(|left| left.place);
    Ok(Laid { id, number, notes, left_out })
}

/// `symbol`, a stud weld's, for the part it holds: a flat bar has no diameter to tell.
fn sign(mut symbol: Weld, m: &Made) -> Weld {
    if let Some(side) = symbol.arrow_side.as_mut().filter(|side| side.kind == Kind::Stud && matches!(m.solid, Solid::Block(_))) {
        side.size = None;
    }
    symbol
}

/// A pick of member `index` of part `body`, with no point yet.
fn pick(body: &str, index: usize) -> WeldPick {
    WeldPick { point: None, edge: None, face: None, body: Some(body.to_owned()), index: Some(index), name: None, from_edges: None, source: None }
}

/// The foot of every placement of `comp` in `world`.
fn feet(s: &Session, comp: u64, world: &ModelState) -> Result<Vec<Foot>> {
    let own = s.model.state();
    let mut feet = Vec::new();
    for (name, _, owner, _, frame) in s.placed_document().body_frames_with_source(&own) {
        if owner != comp {
            continue;
        }
        let Some(part) = world.body(&name) else { continue };
        let (index, at) = foot_edge(&part.body, &frame)?.ok_or_else(|| bad(CMD, format!("part `{name}` has no edge round its foot")))?;
        feet.push(Foot { middle: apply_point(&frame, Vec3::ZERO), edge: WeldPick { edge: Some(at.into()), ..pick(&name, index) } });
    }
    Ok(feet)
}

/// The outer edge of the foot of `body`, a part placed by `frame`, and its middle: of the edges that lie in the
/// part's plane z = 0, on the plate, the one reaching farthest from its axis (a bore, a pilot or a shank through
/// that plane lies within it). Of the sides of a square, a hexagon or a tab, the first. A foot with a straight side is told by one,
/// also where its round ends or corners reach farther: an arc would be read as a round foot.
fn foot_edge(body: &Body, frame: &Mat) -> Result<Option<(usize, Vec3)>> {
    let Some(to_part) = mat_inverse(frame) else { return Ok(None) };
    let query = Query::of(body);
    let mut widest: Option<(f64, usize, bool)> = None;
    for edge in 0..body.edge_count() {
        let Some(points) = query.edge_points(edge, SAG).filter(|points| !points.is_empty()) else { continue };
        let points: Vec<Vec3> = points.into_iter().map(|(_, p)| apply_point(&to_part, p)).collect();
        if points.iter().any(|p| p.z.abs() > TOUCH) {
            continue;
        }
        let reach = points.into_iter().map(|p| cad_geom::vector::length(p.into())).fold(0.0, f64::max);
        let straight = matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line);
        if widest.is_none_or(|(most, _, was)| (straight && !was) || (straight == was && reach > most + SAG)) {
            widest = Some((reach, edge, straight));
        }
    }
    let Some((_, edge, _)) = widest else { return Ok(None) };
    let middle = solidcraft_kernel::edge_middle(body, edge).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(middle.map(|at| (edge, at)))
}

/// For each of `seats` the foot standing there, the nearest pairs first and each foot once: its middle at most
/// `within` from the seat, which is a point under it or on the rim of the hole it covers.
fn own_feet<'a>(seats: &[Seat], feet: &'a [Foot], within: f64) -> Vec<Option<&'a Foot>> {
    let mut near: Vec<(f64, usize, usize)> = Vec::new();
    for (n, seat) in seats.iter().enumerate() {
        for (i, foot) in feet.iter().enumerate() {
            let by = cad_geom::vector::length((seat.at - foot.middle).into());
            if by <= within {
                near.push((by, n, i));
            }
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut own, mut taken) = (vec![None; seats.len()], vec![false; feet.len()]);
    for (_, n, i) in near {
        if own[n].is_none() && !taken[i] {
            own[n] = Some(&feet[i]);
            taken[i] = true;
        }
    }
    own
}

/// The process component `comp` is welded by: as saved with it, else `had`, else the first its kind allows.
fn process(s: &Session, comp: u64, k: &WeldKind, had: Option<&str>) -> Option<String> {
    let saved = s.doc.weld_parts.get(&comp).map(|part| part.process.as_str());
    let allowed = |p: &&str| k.processes.contains(p);
    saved.filter(allowed).or(had.filter(allowed)).or(k.processes.first().copied()).map(str::to_owned)
}

/// What the weld saves of the part it holds (`WeldSettings::on_part`): what it is, its name in the tail, "M8 ISO
/// 21670", or "M8 typed" for one of typed sizes, and how its weld by `process` looks.
fn on_part(s: &Session, comp: u64, k: &WeldKind, m: &Made, process: &str) -> OnPart {
    let what = match k.what {
        What::Stud => OnPartWhat::Stud,
        What::Nut => OnPartWhat::Nut,
        What::Screw => OnPartWhat::Screw,
        What::Tab => OnPartWhat::Tab,
        What::Pin => OnPartWhat::Pin,
    };
    // (a listed screw welded on its head is still that size of the standard)
    let typed = s.doc.weld_parts.get(&comp).is_some_and(|part| part.typed.iter().any(|(key, v)| key != "under" || *v != 0.0));
    let size = s.doc.parts.get(&comp).map(|part| part.size.as_str()).filter(|size| !size.is_empty() && *size != "typed");
    let by = if typed { "typed" } else { k.standard };
    let name: Vec<&str> = size.into_iter().chain([by]).filter(|word| !word.is_empty()).collect();
    let (outside, under) = look(k.what, m, process);
    // (of a kind with no standard and one size without a name)
    let name = if name.is_empty() { k.name.to_owned() } else { name.join(" ") };
    OnPart { what, name, outside, under }
}

/// How the weld of a part looks: what stands round its foot and what is melted under it (AlexanderMech, 26 Dec 2026).
///
/// The spots of an M8, 2.6 wide and 1.1 thick, the layer of 0.3, the rings and the leg of an arc weld, 0.15 of the foot between 3 and
/// 8, are sizes to draw by. No standard gives them.
pub(super) fn look(what: What, m: &Made, process: &str) -> (Outside, Option<Under>) {
    let high = foot_height(m);
    if process.starts_with('1') {
        return (Outside::Ring([(0.15 * m.foot).clamp(3.0, 8.0).min(high); 2]), None);
    }
    let [wide, up] = if process == "784" { [0.075, 0.15] } else { [0.025, 0.05] };
    let ring = match m.collar {
        Some([outer, up]) if outer > m.foot => [(outer - m.foot) / 2.0, up.min(high)],
        _ => [wide * m.foot, (up * m.foot).min(high)],
    };
    let layer = Some(Under::Layer((high / 2.0).min(0.3)));
    match (what, &m.solid) {
        (What::Nut, Solid::Prism { sides, flange: None, .. }) => (Outside::None, Some(spots(m, if *sides == 4 { 4 } else { 3 }, high))),
        // (two projections, four from M8 on; no ring is built round straight sides and arcs)
        (_, Solid::Oval { bore, .. }) => (Outside::None, Some(spots(m, if *bore < 8.0 { 2 } else { 4 }, high))),
        // (a spot in each of its tabs, one where it has one tab)
        (What::Nut, Solid::Slab(slab)) => (Outside::None, Some(spots(m, if slab.ends == Ends::Arcs { 1 } else { 2 }, high))),
        // (two projections on its upright leg)
        (What::Nut, Solid::Tab(_)) => (Outside::None, Some(spots(m, 2, high))),
        (_, Solid::Block(_) | Solid::Slab(_)) => (Outside::Ring(ring), None),
        (What::Nut | What::Screw, _) => (Outside::Ring(ring), Some(spots(m, 3, high))),
        (What::Tab, _) => (Outside::Ring(ring), layer),
        (What::Stud | What::Pin, _) if matches!(process, "784" | "786") => (Outside::Ring(ring), layer),
        (What::Stud | What::Pin, _) => (m.collar.map_or(Outside::Usual, Outside::Collar), None),
    }
}

/// How high the foot of `m` stands on the plate before the part changes its width: its flange, its disc, its sheet.
fn foot_height(m: &Made) -> f64 {
    match &m.solid {
        Solid::Turned { outline, .. } => {
            let tops = outline.iter().filter(|p| p[1] > TOUCH && (2.0 * p[0] - m.foot).abs() < TOUCH).map(|p| p[1]);
            tops.fold(f64::INFINITY, f64::min)
        }
        Solid::Prism { h, flange, .. } => flange.map_or(*h, |flange| flange[1]),
        Solid::Oval { flange, .. } => flange[2],
        Solid::Tab(tab) => tab.t,
        Solid::Block(block) => block.size[2],
        Solid::Slab(slab) => slab.size[2],
    }
}

/// `count` spots melted under the foot of `m`, halfway between its outside and what stands in its middle: a pilot, a
/// bore, a screw's shank; of a plate with its thread at one end halfway from that to the other end. They take at most half the room there, and half their thickness lies in a foot `high`.
fn spots(m: &Made, count: u32, high: f64) -> Under {
    // how far the middle of the foot lies from the thread
    let mut off = 0.0;
    let (outer, inner) = match &m.solid {
        Solid::Prism { sides, af, bore, flange, pilot, .. } => {
            let outer = flange.map_or_else(|| cad_geom::point_layout::across_corners(*af, *sides), |flange| flange[0]);
            (outer, pilot.map_or(*bore, |pilot| pilot[0]))
        }
        // (under its head the shank goes down through the plate: the outline begins with it)
        Solid::Turned { outline, .. } => {
            let shank = outline.get(1).filter(|p| p[1] < -TOUCH).map_or(0.0, |p| 2.0 * p[0]);
            // (a nut without a pilot has its thread there)
            let thread = m.thread.filter(|_| m.inside).map_or(0.0, |(d, _)| d);
            (m.foot, shank.max(thread))
        }
        // (within its straight sides, so within its outline whichever way they lie)
        Solid::Oval { flange, bore, .. } => (flange[1], *bore),
        Solid::Slab(slab) => {
            off = slab.middle;
            (slab.size[0] + 2.0 * off, slab.pilot.map_or(slab.bore, |pilot| pilot[0]))
        }
        Solid::Tab(tab) => (tab.wide.min(tab.foot[1] - tab.foot[0]), 0.0),
        Solid::Block(_) => (m.foot, 0.0),
    };
    let d = m.thread.map_or(m.foot / 2.0, |(d, _)| d);
    let size = [(0.325 * d).min((outer - inner) / 2.0), (0.1375 * d).min(high)];
    Under::Spots(MeltedSpots { count, circle: (outer + inner) / 2.0 - 2.0 * off, size })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::build::made as made_of;
    use super::super::{Dims, dims, kind};
    use super::*;

    /// A flanged stud M8, flange `foot` wide and 0.8 high, 19.7 over all, built into the active component.
    // (a command's points are the world's: the middle of the part is where its component stands)
    fn build(s: &mut Session, foot: f64) {
        let [x, y, z, _] = s.active_component_frame()[3];
        let flange = json!({"base": [x, y, z], "radius": foot / 2.0, "height": 0.8, "operation": "new", "body_name": "Stud"});
        s.execute("solid.cylinder", &flange).unwrap();
        let shank = json!({"base": [x, y, z], "radius": 4, "height": 19.7, "operation": "join"});
        s.execute("solid.cylinder", &shank).unwrap();
    }

    fn made(foot: f64) -> Made {
        Made {
            solid: Solid::Turned { outline: Vec::new(), bore: None },
            thread: None,
            thread_from_to: [0.0; 2],
            inside: false,
            collar: None,
            foot,
            len: Some(20.0),
        }
    }

    /// A plate 80 x 40 x 8, its top at z = 0, and a stud with a 9 mm foot placed at x = -15 and at x = 15.
    fn two_studs() -> (Session, u64) {
        let mut s = Session::default();
        let plate = json!({"length": 80, "width": 40, "height": 8, "corner": [-40, -20, -8], "operation": "new", "body_name": "Plate"});
        s.execute("solid.box", &plate).unwrap();
        let active = s.active_component;
        let made = s.execute("component.create", &json!({"name": "Stud", "grounded": false})).unwrap();
        let (comp, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        build(&mut s, 9.0);
        s.execute("component.activate", &json!({"component": active})).unwrap();
        let second = s.execute("occurrence.copy", &json!({"component": comp})).unwrap()["occurrence"].as_u64().unwrap();
        for (id, x) in [(first, -15.0), (second, 15.0)] {
            let o = s.doc_mut().occurrences.iter_mut().find(|o| o.id == id).unwrap();
            o.transform = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
        }
        s.refresh();
        (s, comp)
    }

    fn seat(s: &Session, x: f64) -> Seat {
        let beside = Vec3::new(x, 8.0, 0.0);
        let (_, face) = s.world_state().unwrap().body("Plate").unwrap().body.nearest_face(beside).unwrap();
        Seat { at: Vec3::new(x, 0.0, 0.0), body: "Plate".into(), face, beside }
    }

    /// How far each foot edge picked lies from its stud's axis, x = -15 and x = 15 in the order of the seats.
    fn radii(s: &Session, id: u64) -> Vec<f64> {
        let weld = s.doc.welds.iter().find(|w| w.id == id).unwrap();
        let at = weld.settings.picks["ring"].iter().map(|p| p.edge.unwrap());
        at.zip([-15.0, 15.0]).map(|(p, x)| cad_geom::det::hypot(p[0] - x, p[1])).collect()
    }

    /// One weld for two placements: its picks are the outer edges of the feet (9 / 2 = 4.5 from the axis, not the
    /// shank's 4), a face of the plate for each. Built again with a foot of 11 (5.5 from the axis) it keeps its id,
    /// number, tail, colour and the place of its symbol, and every pick finds the new part.
    #[test]
    fn weld_on_one_weld_round_all_feet_follows_a_resize_w907() {
        let (mut s, comp) = two_studs();
        let k = kind("stud_pt").unwrap();
        let seats = [seat(&s, -15.0), seat(&s, 15.0)];
        let laid = lay(&mut s, comp, &seats, k, &made(9.0), None).unwrap();
        assert!(laid.left_out.is_empty() && laid.number == "W1", "{}", laid.number);
        assert_eq!(s.doc.welds.len(), 1);
        let radius = |r: Vec<f64>, want: f64| r.len() == 2 && r.iter().all(|r| (r - want).abs() < 1e-6);
        assert!(radius(radii(&s, laid.id), 4.5), "{:?}", radii(&s, laid.id));
        let weld = &s.doc.welds[0];
        assert_eq!(weld.settings.picks["area"].len(), 2);
        assert_eq!(weld.settings.process.as_deref(), Some("786"));
        assert!(weld.settings.on_part.is_some());
        let old: Vec<_> = weld.settings.picks["ring"].iter().map(|p| p.name.clone().unwrap()).collect();

        s.execute("weld.symbol.place", &json!({"id": laid.id, "offset": [10, 20, 30]})).unwrap();
        let weld = &mut s.doc_mut().welds[0];
        (weld.settings.tail_text, weld.settings.bead_colour) = (Some("mine".into()), Some([1, 2, 3]));
        let place = weld.symbol_place;
        assert!(place.is_some());
        let active = s.active_component;
        let ids: Vec<u64> = s.doc.features.iter().filter(|f| f.component == comp).map(|f| f.id).collect();
        for id in ids.into_iter().rev() {
            s.doc_mut().delete_feature(id).unwrap();
        }
        s.execute("component.activate", &json!({"component": comp})).unwrap();
        build(&mut s, 11.0);
        s.execute("component.activate", &json!({"component": active})).unwrap();
        s.refresh();

        let again = lay(&mut s, comp, &seats, k, &made(11.0), Some(laid.id)).unwrap();
        assert!(again.left_out.is_empty() && (again.id, again.number.as_str()) == (laid.id, "W1"));
        assert_eq!(s.doc.welds.len(), 1);
        assert!(radius(radii(&s, laid.id), 5.5), "{:?}", radii(&s, laid.id));
        let weld = &s.doc.welds[0];
        assert_eq!((weld.settings.tail_text.as_deref(), weld.settings.bead_colour), (Some("mine"), Some([1, 2, 3])));
        assert_eq!(weld.symbol_place, place);
        assert!(weld.settings.picks["ring"].iter().all(|p| p.name.as_ref().is_some_and(|name| !old.contains(name))));
        assert!(s.weld_to_edit(laid.id).unwrap().1.is_empty());
    }

    /// The seat with no part (x = 0, the feet stand 15 away, past half a foot of 4.5) is told by its place, 2; the
    /// other two are welded. A weld with a foot at none of its seats is refused, and the one it was to replace stays.
    #[test]
    fn weld_on_a_seat_without_its_part_is_told_w907() {
        let (mut s, comp) = two_studs();
        let k = kind("stud_pt").unwrap();
        let seats = [seat(&s, -15.0), seat(&s, 0.0), seat(&s, 15.0)];
        let laid = lay(&mut s, comp, &seats, k, &made(9.0), None).unwrap();
        assert_eq!(laid.left_out.iter().map(|left| left.place).collect::<Vec<_>>(), [2]);
        assert!(radius_of_two(&radii(&s, laid.id)));
        let was = s.doc.welds[0].clone();
        assert!(lay(&mut s, comp, &seats[1..2], k, &made(9.0), Some(laid.id)).is_err());
        assert!(s.doc.welds[0] == was);
    }

    /// The second pin stands at x = 45, past the end of the plate at 40: the builder leaves it out. That is told once, by
    /// its place, and of a pin, not of a stud.
    #[test]
    fn weld_on_a_pin_left_out_is_told_once_w907() {
        let (mut s, comp) = two_studs();
        let second = s.doc.occurrences.iter().filter(|o| o.component == comp).map(|o| o.id).max().unwrap();
        s.doc_mut().occurrences.iter_mut().find(|o| o.id == second).unwrap().transform[3][0] = 45.0;
        s.refresh();
        let seats = [seat(&s, -15.0), Seat { at: Vec3::new(45.0, 0.0, 0.0), ..seat(&s, 38.0) }];
        let laid = lay(&mut s, comp, &seats, kind("pin_cup").unwrap(), &made(9.0), None).unwrap();
        assert_eq!(laid.left_out.iter().map(|left| left.place).collect::<Vec<_>>(), [2]);
        assert!(!laid.left_out[0].why.contains("stud"), "{}", laid.left_out[0].why);
        assert!(laid.notes.iter().all(|note| !note.contains("left out")), "{:?}", laid.notes);
    }

    /// A stud weld changed in the Weld panel goes on holding its part, which weld.create has no parameter for.
    #[test]
    fn weld_on_an_edited_weld_keeps_its_part_w907() {
        let (mut s, comp) = two_studs();
        let seats = [seat(&s, -15.0), seat(&s, 15.0)];
        let laid = lay(&mut s, comp, &seats, kind("stud_pt").unwrap(), &made(9.0), None).unwrap();
        let was = s.doc.welds[0].settings.clone();
        let mut new = WeldSettings { on_part: None, ..was.clone() };
        crate::cmd::weld::keep_unsaid(&mut new, &was, |_| true);
        assert!(new.on_part.is_some() && new.on_part == was.on_part, "{}", laid.number);
        new.weld_type = "spot".into();
        new.on_part = None;
        crate::cmd::weld::keep_unsaid(&mut new, &was, |_| true);
        assert!(new.on_part.is_none(), "only a stud weld holds a part");
    }

    /// The looks by hand. DIN 929 M8, 14 across flats, pilot 10.5: 14 x 2 / sqrt 3 = 16.166 across the corners, so spots
    /// on (16.166 + 10.5) / 2 = 13.333; 0.325 x 8 = 2.6 wide, under the room of 5.666 / 2 = 2.833; 0.1375 x 8 = 1.1 thick.
    /// DIN 928 M8: 14 x sqrt 2 = 19.799, bore 8: circle 13.899. ISO 21670 M8, flange 22.5: ring 0.5625 out, 1.125 up;
    /// circle (22.5 + 8) / 2 = 15.25. Tab, flat foot 8 x 8: ring 0.2, 0.4. PT M8, flange 9: 0.225, 0.45. PS M8 by 784:
    /// 0.675 out and 1.35 up, cut to the flange's 1.05 or 1.1. Screw M6, head 12 x 3, under its head: (12 + 6) / 2 = 9,
    /// 1.95 wide; on its head (12 + 0) / 2 = 6. An FD stud M8 has the collar of its table, 11 x 4, and nothing under it.
    #[test]
    fn weld_on_each_part_has_its_look_w907() {
        let of = |id: &str, size: Option<&str>, typed: &[(&str, f64)], length: Option<f64>| {
            let k = kind(id).unwrap();
            let typed: Dims = typed.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect();
            let m = made_of(k, &dims(k, size, &typed, length).unwrap()).unwrap();
            look(k.what, &m, k.processes[0])
        };
        let near = |got: &[f64], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3);
        let spots = |under: Option<Under>, count: u32, want: [f64; 3]| match under {
            Some(Under::Spots(s)) => s.count == count && near(&[s.circle, s.size[0], s.size[1]], &want),
            _ => false,
        };
        let ring = |outside: Outside, want: [f64; 2]| matches!(outside, Outside::Ring(r) if near(&r, &want));

        let (outside, under) = of("nut_hexagon", Some("M8"), &[], None);
        assert!(outside == Outside::None && spots(under, 3, [13.333, 2.6, 1.1]), "{outside:?} {under:?}");
        let (outside, under) = of("nut_square", Some("M8"), &[], None);
        assert!(outside == Outside::None && spots(under, 4, [13.899, 2.6, 1.1]), "{outside:?} {under:?}");
        let (outside, under) = of("nut_flanged", Some("M8"), &[], None);
        assert!(ring(outside, [0.5625, 1.125]) && spots(under, 3, [15.25, 2.6, 1.1]), "{outside:?} {under:?}");
        // oval flange: circle (9 + 4) / 2 = 6.5, 0.325 x 4 = 1.3 wide, 0.55 thick; M12 (20.5 + 12) / 2 = 16.25, 0.325 x 12 = 3.9
        let (outside, under) = of("nut_flange_oval", Some("M4"), &[], None);
        assert!(outside == Outside::None && spots(under, 2, [6.5, 1.3, 0.55]), "{outside:?} {under:?}");
        assert!(spots(of("nut_flange_oval", Some("M12"), &[], None).1, 4, [16.25, 3.9, 1.65]));
        let (outside, under) = of("earth_tab", Some("6.3"), &[], None);
        assert!(ring(outside, [0.2, 0.4]) && under == Some(Under::Layer(0.3)), "{outside:?} {under:?}");
        let (outside, under) = of("stud_pt", Some("M8"), &[], None);
        assert!(ring(outside, [0.225, 0.45]) && under == Some(Under::Layer(0.3)), "{outside:?} {under:?}");
        let (outside, under) = of("stud_ps", Some("M8"), &[], None);
        assert!(matches!(outside, Outside::Ring([wide, up]) if (wide - 0.675).abs() < 1e-3 && (1.0..1.2).contains(&up)), "{outside:?}");
        assert_eq!(under, Some(Under::Layer(0.3)));
        let screw = [("d", 6.0), ("pitch", 1.0), ("head_d", 12.0), ("head_h", 3.0)];
        let (outside, under) = of("screw_weld", None, &screw, Some(16.0));
        assert!(ring(outside, [0.3, 0.6]) && spots(under, 3, [9.0, 1.95, 0.825]), "{outside:?} {under:?}");
        let on_head = [screw[0], screw[1], screw[2], screw[3], ("under", 0.0)];
        assert!(spots(of("screw_weld", None, &on_head, Some(16.0)).1, 3, [6.0, 1.95, 0.825]));
        assert_eq!(of("stud_fd", Some("M8"), &[], None), (Outside::Collar([11.0, 4.0]), None));
        // a closed nut's screw comes from below: circle (23 + 8) / 2; a flat stud's collar goes round it, (18 - 15) / 2 = 1.5 out
        assert!(spots(of("nut_closed", Some("M8"), &[], None).1, 3, [15.5, 2.6, 1.1]));
        let (outside, under) = of("stud_flat", Some("15x3"), &[], None);
        assert!(ring(outside, [1.5, 4.0]) && under.is_none(), "{outside:?} {under:?}");
        // nuts of plate: two tabs M8, 38 long, pilot 9.2: (38 + 9.2) / 2 = 23.6; one tab M8, 25 long, the thread 7.14 from its end: its
        // projection halfway from the pilot, 4.6 out, to the far end, 17.86 out, is 11.23 from the thread and 11.23 - 5.36 = 5.87 from the
        // middle. Corner nut M8: its upright leg is flat for 25.4 - 5.4 = 20 and 16.1 wide: 16.1 / 2 = 8.05
        for (id, count, circle) in [("nut_tab_double", 2, 23.6), ("nut_tab_single", 1, 11.74), ("nut_angle", 2, 8.05)] {
            let (outside, under) = of(id, Some("M8"), &[], None);
            assert!(outside == Outside::None && spots(under, count, [circle, 2.6, 1.1]), "{id}: {outside:?} {under:?}");
        }
        // arc welds: 0.15 x 50 = 7.5; 0.15 x 9 = 1.35, so the least, 3; on a plate 3 thick no more than that
        for (id, size, leg) in
            [("boss_blind", "M12 50x50", 7.5), ("boss_thread", "M4 9x6", 3.0), ("plate_clamp", "M6 light 1", 3.0), ("plate_threaded", "150 M10", 8.0)]
        {
            let (outside, under) = of(id, Some(size), &[], None);
            assert!(ring(outside, [leg; 2]) && under.is_none(), "{id}: {outside:?} {under:?}");
        }
    }

    fn radius_of_two(r: &[f64]) -> bool {
        r.len() == 2 && r.iter().all(|r| (r - 4.5).abs() < 1e-6)
    }
}

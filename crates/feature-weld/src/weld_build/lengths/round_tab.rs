//! The lengths of a butt or an edge weld round a flush tab whose cap goes as far onto the tab as its middle (W789, W824):
//! there the caps of two opposite sides meet all along the tab, so no cut across one side parts the ring. A butt weld's fill in
//! the gap, which lies at the slot's walls alone, is cut to the lengths as ever, and each length's cap is laid along that
//! length alone. An edge weld is such a cap and nothing else, so its lengths are laid so round any tab.
//!
//! shortcut: not for several tabs in one slot, nor a round tab; upgrade when one of them has such a cap.

use solidcraft_kernel::Body;

use super::{
    ALONG, Path, Placement, Whole, first_pick, lay, of_path, off_bead, path_told, picked, placement, shaped, slot_of, turns_at, whole, whole_of,
};
use crate::weld::WeldSettings;
use crate::weld_build::{
    BuiltWeld, WeldNotice, WeldTask, across_a_butt, corner_of, edge_face, face_round_a_tab, let_in, out_of_parts, round_groove, sharp_told, slots,
    tells_sharp,
};
use crate::weld_tab_slot::{TabInSlot, slot_cap_beside, slot_groove};

/// The lengths of the butt weld `s` laid so, `built` the weld whole. `None` where it is no such weld, or one of them does
/// not build.
pub(super) fn laid(s: &WeldSettings, parts: &[(&str, &Body)], (task, curved): (&WeldTask, bool), built: &Whole) -> Option<BuiltWeld> {
    // (a partial one has its face between the slot's walls)
    if s.penetration == "partial" || (s.face == "flat" && !s.blend_toes) {
        return None;
    }
    let (tabs, _) = round_groove::butt_slots(parts, &picked(s, "groove", parts).ok()?);
    // (with no gap there is no fill, only a mark on top)
    if tabs.is_empty() || !tabs.iter().all(|(slot, _)| matches!(slot_groove(slot, None), Ok(Some(_)))) {
        return None;
    }
    let fill = WeldSettings { face: "flat".to_owned(), blend_toes: false, ..whole_of(s) };
    let fill = whole(&fill, parts, task, curved).ok()?;
    let mut made = lay(s, parts, Some((task, curved)), &fill.bodies, &built.notices, &built.paths, 0.0, false, None).ok()?;

    let Placement { paths, spans, .. } = placed(s, parts, built, (0.0, false, None))?;
    let mut fills = std::mem::take(&mut made.bodies);
    for (k, [from, to]) in spans {
        let stretch = stretch_of(paths.get(k)?, [from, to]);
        let (slot, plate) = tab_beside(&tabs, parts, stretch[1])?;
        let cap = slot_cap_beside(&slot, plate, None, face_round_a_tab(s), corner_of(s), stretch).ok()?;
        // on its own fill: the cap of another length may touch it over the tab
        let own = fills.iter().position(|fill| off_bead(std::slice::from_ref(fill), stretch[1]) <= ALONG)?;
        let mut one = vec![fills.remove(own)];
        for cap in out_of_parts(vec![cap], &across_a_butt(s, parts)).0 {
            slots::lay(&mut one, cap);
        }
        made.bodies.append(&mut one);
    }
    made.bodies.append(&mut fills);
    Some(made)
}

/// Where a row of lengths starts: `shift`, `second` and `from` as [`lay`] has them.
type Begin = (f64, bool, Option<[f64; 3]>);

/// The lengths of the edge weld `s` round a flush tab, `built` the weld whole: each a cap of its own along it, its ends square
/// where they were asked, over the gap left open below. `None` where it is no weld round a tab, or one of them does not build
/// (all the way round, or an end a hair past a corner): cut from the whole cap.
pub(super) fn caps_laid(s: &WeldSettings, parts: &[(&str, &Body)], built: &Whole, from: Begin) -> Option<BuiltWeld> {
    let mut tops = picked(s, "line", parts).ok()?;
    tops.extend(picked(s, "area", parts).ok()?);
    let (tabs, _) = slots::slots_of(parts, &tops, slot_of);
    // (else a lid between a folded box's walls, read from its own sides as the whole weld's builder reads it, W833)
    let lid = if tabs.is_empty() { Some(let_in::capped(s, parts, &tops)?) } else { None };
    let Placement { paths, spans, ends, sections, told } = placed(s, parts, built, from)?;
    let mut bodies = Vec::new();
    for &(k, span) in &spans {
        let stretch = stretch_of(paths.get(k)?, span);
        let (slot, plate) = match &lid {
            Some((slot, walls)) => (slot.clone(), parts.get(*walls)?.1),
            None => tab_beside(&tabs, parts, stretch[1])?,
        };
        bodies.push(slot_cap_beside(&slot, plate, s.size.get("w").copied(), edge_face(s), corner_of(s), stretch).ok()?);
    }
    if bodies.is_empty() {
        return None;
    }
    // told as [`lay`] tells the lengths it cuts
    let mut notices: Vec<WeldNotice> = built.notices.iter().filter(|n| !of_path(n)).cloned().collect();
    notices.extend(path_told(s, &paths, sections, told, from.1));
    if ends.iter().any(shaped::asked) {
        notices.push(WeldNotice::LengthEndsSquare);
    }
    if notices.iter().any(tells_sharp) {
        notices.retain(|n| !tells_sharp(n));
        sharp_told(s, &mut notices, |at| turns_at(&paths, &spans, at));
    }
    Some(BuiltWeld { bodies, notices })
}

/// Where the lengths of `s` lie along the paths of `built`, the weld whole.
fn placed(s: &WeldSettings, parts: &[(&str, &Body)], built: &Whole, (shift, second, from): Begin) -> Option<Placement> {
    let start = picked(s, "start", parts).ok()?.into_iter().next();
    let start = start.as_ref().and_then(|p| Some((parts.get(p.part)?.1, p)));
    placement(s, &built.paths, start, from.or_else(|| first_pick(s, parts)), shift, second).ok()
}

/// The two ends of the length `from` to `to` along `path`, and its middle between them.
fn stretch_of(path: &Path, [from, to]: [f64; 2]) -> [[f64; 3]; 3] {
    [from, 0.5 * (from + to), to].map(|s| path.at(s))
}

/// The one of `tabs`, flush in their slots, whose rim `at` lies on, and its plate. `None` where another stands in its slot too.
fn tab_beside<'a>(tabs: &[(TabInSlot, usize)], parts: &[(&str, &'a Body)], at: [f64; 3]) -> Option<(TabInSlot, &'a Body)> {
    let off = |slot: &TabInSlot| slot.rim_distance(at).unwrap_or(f64::INFINITY);
    let tab = slots::once(tabs).min_by(|a, b| off(&a.0).total_cmp(&off(&b.0)))?;
    let mut around = slots::tabs_in(parts, tab);
    let slot = around.pop()?;
    if around.is_empty() { Some((slot, parts.get(tab.1)?.1)) } else { None }
}

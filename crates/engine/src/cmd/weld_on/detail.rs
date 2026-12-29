//! The small edges of the weld-on parts: chamfers, rounded rims and countersinks. A kind has only those a source shows on the real
//! part; every figure that is not printed there is told where it stands.

use std::f64::consts::FRAC_1_SQRT_2;

use super::{Made, Solid, WeldKind, What};

/// Two sizes closer than this are one.
const SAME: f64 = 1e-9;
/// How far a cut runs out past the face it opens in.
const CLEAR: f64 = 1.0;

/// What is done to a corner of a turned part's outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Edge {
    /// This much off along both sides.
    Cut(f64),
    /// An arc of this radius, on an outer corner or in an inner one.
    Round(f64),
    /// A sharp point this long, at the free end.
    Point(f64),
    /// A pilot tip at the free end, on which a nut finds its way.
    Pilot(Pilot),
}

/// The figures of a pilot tip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pilot {
    /// Its diameter, its whole length, how much of that is its cone, and the flat the cone ends in.
    pub wide: f64,
    pub long: f64,
    pub cone: f64,
    pub flat: f64,
    /// How high the thread narrows down to it.
    pub rise: f64,
}

/// How a nut ends at its free end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Top {
    /// Its corners are turned off at 30 degrees from a circle of this diameter on.
    Corners(f64),
    /// It ends in a round neck of this diameter and height, and its upright corners are blunt: a circle of `blunt` goes round them.
    Neck { wide: f64, high: f64, blunt: f64 },
}

/// The small edges of one part.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Detail {
    /// Of a turned outline: the corner, and what is done to it.
    pub edges: Vec<([f64; 2], Edge)>,
    /// The countersinks of its hole at its lower and its upper end: the diameter and the whole angle in degrees.
    pub mouths: [Option<[f64; 2]>; 2],
    /// The flat recess round its upper countersink: diameter and depth.
    pub recess: Option<[f64; 2]>,
    /// Its blind hole ends in a drill point.
    pub point: bool,
    /// The widest disc of a turned part has this many flats, its diameter across them.
    pub sides: Option<u32>,
    pub top: Option<Top>,
}

impl Detail {
    /// How much of the thread is taken off at the corner `at`.
    pub fn off(&self, at: [f64; 2]) -> f64 {
        self.edges.iter().find(|(corner, _)| near(*corner, at)).map_or(0.0, |(_, edge)| match edge {
            Edge::Cut(by) | Edge::Round(by) | Edge::Point(by) => *by,
            Edge::Pilot(tip) => tip.long + tip.rise,
        })
    }
}

/// The ends of a thread that is cut into the part: `solid.thread` makes them itself, with its last teeth running into them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct CutEnd {
    /// The chamfer or countersink where the thread starts: its angle to the axis in degrees, and its depth across it where that is not
    /// the usual one, down to the core.
    pub chamfer: Option<(f64, Option<f64>)>,
    /// The thread starts at its lower end.
    pub from_below: bool,
}

/// `m` without the edge where its thread starts, and what `solid.thread` is told of it instead. A hole is made at the thread's core.
pub(crate) fn for_cut(m: &Made) -> (Made, CutEnd) {
    let mut m = m.clone();
    let mut end = CutEnd::default();
    let Some((dia, pitch)) = m.thread else { return (m, end) };
    if m.inside {
        let core = dia - 1.082_532 * pitch;
        // (the thread of a closed nut starts at the plate)
        end.from_below = matches!(m.solid, Solid::Turned { bore: None, .. });
        if let Some([wide, angle]) = m.detail.mouths[1].take() {
            end.chamfer = Some((angle / 2.0, Some((wide - core) / 2.0)));
        }
        match &mut m.solid {
            Solid::Turned { bore: Some([bore, _]), .. } | Solid::Prism { bore, .. } | Solid::Oval { bore, .. } => *bore = core,
            _ => {}
        }
    } else {
        end.from_below = m.thread_from_to[0] < -SAME;
        let at = [dia / 2.0, m.thread_from_to[usize::from(!end.from_below)]];
        let edges = m.detail.edges.len();
        // (a pilot tip stays, and the thread starts under it)
        m.detail.edges.retain(|(corner, edge)| !near(*corner, at) || matches!(edge, Edge::Pilot(_)));
        end.chamfer = (m.detail.edges.len() < edges).then_some((45.0, None));
        if !end.from_below {
            m.thread_from_to[1] -= m.detail.off(at);
        }
    }
    (m, end)
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < SAME && (a[1] - b[1]).abs() < SAME
}

/// ISO 21670:2014 Table 1, thread: countersink `da`, rim radius `r2`.
const FLANGED: &[(f64, f64, f64)] =
    &[(5.0, 6.0, 0.3), (6.0, 7.0, 0.5), (8.0, 9.5, 0.8), (10.0, 11.5, 1.0), (12.0, 14.0, 1.2), (14.0, 16.0, 1.2), (16.0, 18.0, 1.2)];
/// A maker's collar nut, thread: countersink, the rim's radius, both the greatest allowed.
const COLLAR: &[(f64, f64, f64)] =
    &[(5.0, 6.0, 1.0), (6.0, 7.0, 1.0), (8.0, 9.5, 1.1), (10.0, 11.5, 1.1), (12.0, 14.0, 1.25), (14.0, 16.0, 1.25), (16.0, 18.0, 1.25)];
/// DIN 928, thread: the neck's least diameter, the middle of its least and greatest height, the least width across the corners.
const SQUARE: &[(f64, f64, f64, f64)] = &[
    (4.0, 6.4, 0.85, 9.0),
    (5.0, 8.2, 1.05, 12.0),
    (6.0, 9.1, 1.25, 13.0),
    (8.0, 12.8, 1.55, 18.0),
    (10.0, 15.6, 1.725, 22.0),
    (12.0, 17.4, 2.375, 25.0),
    (14.0, 20.4, 2.475, 28.0),
    (16.0, 22.4, 3.0, 32.0),
];
/// Locking hexagon nuts, width across flats: the circle its corners are turned off from, the least countersink in its pilot.
const LOCKING: &[(f64, f64, f64)] = &[(13.0, 11.0, 6.8), (15.0, 12.7, 8.8), (18.0, 15.3, 11.0), (21.0, 17.8, 13.0)];
/// GOST 21130-75 Annex 2, thread and width of the boss: the leg of the 45 degrees at the thread's free end.
const BOSS: &[(f64, f64, f64)] =
    &[(4.0, 9.0, 0.5), (5.0, 11.0, 1.0), (6.0, 12.0, 1.0), (8.0, 17.0, 1.6), (10.0, 21.0, 1.6), (12.0, 24.0, 1.6), (16.0, 35.0, 1.6)];
/// Earthing bosses with a rounded rim, thread and width; all of 2 mm.
const ROUNDED: &[(f64, f64)] = &[(10.0, 30.0), (10.0, 45.0), (12.0, 50.0), (16.0, 50.0)];

/// Earthing studs with an eight-sided collar: thread, width across its flats.
const EIGHT: &[(f64, f64)] = &[(6.0, 12.0), (8.0, 15.0)];
/// The pilot tip of an M6 stud with a large flange, measured in its maker's drawing.
const PILOT: Pilot = Pilot { wide: 4.5, long: 2.3, cone: 1.45, flat: 1.8, rise: 1.25 };

/// How large the rounding of a rim is drawn, by the thickness of its disc: about what ISO 13918 Figure 8 shows. No source prints one.
const RIM: f64 = 0.2;

/// The rim of a turned part's widest disc: its lower and its upper corner and its thickness, and the inner corner under it.
pub(crate) fn disc(outline: &[[f64; 2]]) -> Option<([[f64; 2]; 2], f64, [f64; 2])> {
    let wide = outline.iter().fold(0.0_f64, |a, p| a.max(p[0]));
    let at = outline.iter().position(|p| same(p[0], wide))?;
    let (under, low, high) = (outline.get(at.checked_sub(1)?)?, outline.get(at)?, outline.get(at + 1)?);
    Some(([*low, *high], high[1] - low[1], *under))
}

/// The free end of a stud, a pin or a screw: the outer corner of its shank there.
fn free_end(outline: &[[f64; 2]], down: bool) -> Option<[f64; 2]> {
    if down { outline.get(1).copied() } else { outline.len().checked_sub(2).and_then(|at| outline.get(at).copied()) }
}

/// The small edges of a stud, a pin or a screw. All are drawn in ISO 13918 or by its makers and none has a printed size, but for the
/// thread's end: chamfered to its core, as ISO 4753 type CH has it. PS and PT end square in the standard and at most makers, the plain
/// studs everywhere; the countersink some makers give an internal thread is left out.
fn stud(id: &str, m: &Made, outline: &[[f64; 2]], bore: Option<[f64; 2]>) -> Detail {
    let mut out = Detail::default();
    let mut edges = Vec::new();
    let d = m.thread.map_or(m.foot, |(d, _)| d);
    let end = free_end(outline, m.thread_from_to[0] < -SAME);
    let disc = disc(outline);
    match id {
        "earth_flange" | "earth_paint" if same(d, 6.0) => edges.extend(end.map(|end| (end, Edge::Pilot(PILOT)))),
        "stud_fd" | "stud_md" | "stud_pd" | "stud_rd" | "stud_paint" | "stud_collar" | "stud_weld_end" | "screw_weld" | "earth_collar"
        | "earth_flange" | "earth_paint" | "earth_base" => edges.extend(end.zip(m.thread).map(|(end, (_, pitch))| (end, Edge::Cut(0.6 * pitch)))),
        // (its thread is no metric one: what its core is, no source says)
        "stud_fir" | "stud_fir_tip" => edges.extend(end.map(|end| (end, Edge::Cut(0.3 * end[0])))),
        "pin_insulation" => edges.extend(end.map(|end| (end, Edge::Point(0.7 * d)))),
        "pin_nail" => edges.extend(end.map(|end| (end, Edge::Point(1.5 * d)))),
        "stud_id" | "stud_is" | "stud_it" => {
            let top = outline.iter().fold(0.0_f64, |a, p| a.max(p[1]));
            out.point = bore.is_some_and(|[dia, deep]| top - deep - drill_point(dia) > CLEAR);
        }
        _ => {}
    }
    if let Some((rim, high, under)) = disc {
        match id {
            // (a half circle over the whole collar)
            "stud_collar" | "stud_collar_plain" => edges.extend(rim.map(|at| (at, Edge::Round(high / 2.0)))),
            "stud_sd" | "pin_t" => {
                edges.extend(rim.map(|at| (at, Edge::Round(RIM * high))));
                let over = rim[0][0] - under[0];
                edges.push((under, Edge::Round((0.3 * under[0]).min(0.45 * over))));
            }
            // (those that come with a nut have eight flats, by which the stud is held)
            "earth_collar" if EIGHT.iter().any(|row| same(row.0, d) && same(row.1, 2.0 * rim[0][0])) => out.sides = Some(8),
            "earth_collar" | "earth_flange" | "earth_paint" => edges.extend(rim.map(|at| (at, Edge::Round(RIM * high)))),
            // (its lower side lies on the plate)
            "earth_base" | "screw_weld" => edges.push((rim[1], Edge::Round(RIM * high))),
            _ => {}
        }
    }
    out.edges = edges;
    out
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < SAME
}

/// The small edges of a part of the kind `k` that came to `m`. A size typed past the tables goes without those the tables give.
pub(crate) fn detail(k: &WeldKind, m: &Made) -> Detail {
    if let Solid::Turned { outline, bore } = &m.solid
        && k.what != What::Nut
        && !matches!(k.id, "boss_thread" | "boss_blind")
    {
        return stud(k.id, m, outline, *bore);
    }
    let mut out = Detail::default();
    let Some((dia, pitch)) = m.thread else { return out };
    match (k.id, &m.solid) {
        // The angle is 90 to 120 there. How its corners are turned off is drawn, without a figure: this circle, just within its flats, is
        // proposed. (One that touched them would leave a point of each edge.) The fillet over the flange, 0.5 at most, is left out.
        ("nut_flanged", Solid::Prism { af, flange: Some([wide, high]), .. }) => {
            out.top = Some(Top::Corners(0.95 * af));
            if let Some((_, sink, rim)) = FLANGED.iter().find(|row| same(row.0, dia)) {
                out.mouths = [Some([*sink, 90.0]); 2];
                out.edges.push(([wide / 2.0, *high], Edge::Round(*rim)));
            }
        }
        // The angle at its free end is not given: 90 as at its other, whose diameter two sources disagree on and which is left out.
        ("nut_square", Solid::Prism { .. }) => {
            if let Some((_, wide, high, blunt)) = SQUARE.iter().find(|row| same(row.0, dia)) {
                out.mouths[1] = Some([1.05 * dia, 90.0]);
                out.top = Some(Top::Neck { wide: *wide, high: *high, blunt: *blunt });
            }
        }
        // DIN 929 prints the 30 and the 120 degrees, not the circle: 0.9 is measured in its figure. The countersink in its pilot has no
        // diameter and is left out.
        ("nut_hexagon", Solid::Prism { af, pilot, .. }) => {
            out.top = Some(Top::Corners(0.9 * af));
            out.mouths[1] = Some([1.05 * dia, 120.0]);
            out.recess = pilot.map(|[wide, _]| [wide, 0.2]);
        }
        // (the four sizes of one maker's sheet, which gives the circle but no angle; of the others no source shows an edge)
        ("nut_hexagon_lock", Solid::Prism { af, .. }) => {
            if let Some((_, circle, sink)) = LOCKING.iter().find(|row| same(row.0, *af)) {
                out.top = Some(Top::Corners(*circle));
                out.mouths[0] = Some([*sink, 90.0]);
            }
        }
        ("nut_round_collar", Solid::Turned { outline, .. }) => {
            if let (Some((_, sink, rim)), [_, _, flange, collar, ..]) = (COLLAR.iter().find(|row| same(row.0, dia)), outline.as_slice()) {
                out.mouths = [Some([*sink, 90.0]); 2];
                out.edges = vec![(*flange, Edge::Round(*rim)), (*collar, Edge::Round(1.0))];
            }
        }
        // (the 45 degrees begin at the thread's core)
        ("boss_thread", Solid::Turned { .. }) => {
            if let Some((_, _, leg)) = BOSS.iter().find(|row| same(row.0, dia) && same(row.1, m.foot)) {
                let core = dia - 1.082_532 * pitch;
                out.mouths[1] = Some([core + 2.0 * leg, 90.0]);
            }
        }
        ("boss_blind", Solid::Turned { outline, .. }) => {
            if let [.., rim, _] = outline.as_slice()
                && ROUNDED.iter().any(|row| same(row.0, dia) && same(row.1, m.foot))
            {
                out.edges.push((*rim, Edge::Round(2.0)));
            }
        }
        _ => {}
    }
    out
}

/// A closed outline with its small edges on it: each point, and where an arc goes on from it to the next one, a point of that arc. An
/// edge that takes more than half a side of its corner is left out; two that take a half each leave nothing between them.
pub(crate) fn shaped(outline: &[[f64; 2]], edges: &[([f64; 2], Edge)]) -> Vec<([f64; 2], Option<[f64; 2]>)> {
    let count = outline.len();
    let mut out: Vec<([f64; 2], Option<[f64; 2]>)> = Vec::with_capacity(count + 2 * edges.len());
    for (i, at) in outline.iter().enumerate() {
        let edge = edges.iter().find(|(corner, _)| near(*corner, *at)).map(|(_, edge)| *edge);
        let (Some(edge), Some(before), Some(after)) = (edge, outline.get((i + count - 1) % count), outline.get((i + 1) % count)) else {
            out.push((*at, None));
            continue;
        };
        let by = match edge {
            Edge::Cut(by) | Edge::Round(by) | Edge::Point(by) => by,
            Edge::Pilot(tip) => {
                if tip.long + tip.rise < (at[1] - before[1]) / 2.0 && tip.wide < 2.0 * at[0] - SAME {
                    let (r, flat, top) = (tip.wide / 2.0, tip.flat / 2.0, at[1]);
                    let points = [[at[0], top - tip.long - tip.rise], [r, top - tip.long], [r, top - tip.cone], [flat, top]];
                    out.extend(points.map(|p| (p, None)));
                } else {
                    out.push((*at, None));
                }
                continue;
            }
        };
        let towards = |to: &[f64; 2]| {
            let (x, z) = (to[0] - at[0], to[1] - at[1]);
            let long = cad_geom::det::hypot(x, z);
            (by < long / 2.0 + SAME).then(|| [x / long * by, z / long * by])
        };
        if let (Edge::Point(_), Some(back)) = (edge, towards(before)) {
            out.push(([at[0] + back[0], at[1] + back[1]], None));
            continue;
        }
        let (Some(back), Some(on)) = (towards(before), towards(after)) else {
            out.push((*at, None));
            continue;
        };
        // (its sides stand square to each other: the arc's middle lies this far in from the corner)
        let part = 1.0 - FRAC_1_SQRT_2;
        let through = [at[0] + part * (back[0] + on[0]), at[1] + part * (back[1] + on[1])];
        let begins = [at[0] + back[0], at[1] + back[1]];
        if out.last().is_some_and(|(last, _)| near(*last, begins)) {
            out.pop();
        }
        out.push((begins, matches!(edge, Edge::Round(_)).then_some(through)));
        out.push(([at[0] + on[0], at[1] + on[1]], None));
    }
    out
}

/// What is turned out of a part for its hole of the diameter `dia` from `from` up to `to`, as a closed (r, z) outline: a hole that is
/// not `blind` runs out below. `None`: a plain round hole. A countersink no wider than its hole is none.
pub(crate) fn hole(d: &Detail, dia: f64, [from, to]: [f64; 2], blind: bool) -> Option<Vec<[f64; 2]>> {
    let r = dia / 2.0;
    let mouth = |mouth: Option<[f64; 2]>| {
        let [wide, angle] = mouth?;
        let deep = (wide / 2.0 - r) / cad_geom::det::tan((angle / 2.0).to_radians());
        (deep > SAME && deep < (to - from) / 4.0).then_some([wide / 2.0, deep])
    };
    let (low, high) = (mouth(d.mouths[0]).filter(|_| !blind), mouth(d.mouths[1]));
    let point = d.point && blind;
    if low.is_none() && high.is_none() && d.recess.is_none() && !point {
        return None;
    }
    let mut points = Vec::new();
    match low {
        _ if point => points.extend([[0.0, from - drill_point(dia)], [r, from]]),
        _ if blind => points.extend([[0.0, from], [r, from]]),
        Some([wide, deep]) => points.extend([[0.0, from - CLEAR], [wide, from - CLEAR], [wide, from], [r, from + deep]]),
        None => points.extend([[0.0, from - CLEAR], [r, from - CLEAR]]),
    }
    let end = to + CLEAR;
    let wide = high.map_or(r, |[wide, _]| wide);
    let recess = d.recess.map(|[across, down]| [across / 2.0, down]).filter(|[across, _]| *across > wide + SAME);
    let face = to - recess.map_or(0.0, |[_, down]| down);
    if let Some([wide, deep]) = high {
        points.extend([[r, face - deep], [wide, face]]);
    } else if recess.is_some() {
        points.push([r, face]);
    }
    match recess {
        Some([across, _]) => points.extend([[across, face], [across, end], [0.0, end]]),
        None => points.extend([[wide, end], [0.0, end]]),
    }
    Some(points)
}

/// How far the point of a drill goes on past its hole: drawn at 120 degrees, without a figure.
pub(crate) fn drill_point(dia: f64) -> f64 {
    dia / 2.0 / 3.0_f64.sqrt()
}

/// What is turned off a nut `past` its corners and `high` from its foot to its free end, `over` its flange, as (r, z) points. `None` where
/// the nut is too low for that.
pub(crate) fn turned_off(top: Top, past: f64, over: f64, high: f64) -> Option<Vec<[f64; 2]>> {
    let (out, end) = (past + 0.1, high + CLEAR);
    match top {
        Top::Corners(circle) => {
            let within = circle / 2.0;
            let low = high - (out - within) / 3.0_f64.sqrt();
            (low > (over + high) / 2.0).then(|| vec![[within, high], [out, low], [out, end], [within, end]])
        }
        Top::Neck { wide, high: neck, blunt } => {
            let (within, under) = (wide / 2.0, high - neck);
            let corner = blunt / 2.0;
            (under > (over + high) / 2.0 && within < corner - SAME && corner < past - SAME)
                .then(|| vec![[within, end], [within, under], [corner, under], [corner, -CLEAR], [out, -CLEAR], [out, end]])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::build::made;
    use super::super::{Dims, dims, kind, kinds};
    use super::*;

    /// Every edge listed for a size fits on it: none is left out, and no two points of the outline fall together.
    #[test]
    fn weld_on_every_listed_size_takes_its_small_edges() {
        for k in kinds() {
            for row in k.rows {
                let length = row.lengths.first().copied();
                let m = made(k, &dims(k, Some(row.size), &Dims::new(), length).unwrap()).unwrap();
                let of = format!("{} {}", k.id, row.size);
                let Solid::Turned { outline, .. } = &m.solid else { continue };
                let points = shaped(outline, &m.detail.edges);
                for (corner, _) in &m.detail.edges {
                    assert!(outline.iter().any(|p| near(*p, *corner)), "{of}: {corner:?} is no corner");
                    assert!(points.iter().all(|(p, _)| !near(*p, *corner)), "{of}: the edge at {corner:?} does not fit");
                }
                for (a, b) in points.iter().zip(points.iter().skip(1)) {
                    assert!(!near(a.0, b.0), "{of}: {a:?} twice");
                }
            }
        }
    }

    /// What the sources say: FD chamfered and PT square; the square nut has a neck and no cut corners; of the locking nuts only those of the
    /// sheet; a boss M12 50x50 has its rim rounded with 2, 40x40 has not.
    #[test]
    fn weld_on_only_the_edges_a_source_shows() {
        let of = |id: &str, size: &str, length: Option<f64>| {
            let k = kind(id).unwrap();
            made(k, &dims(k, Some(size), &Dims::new(), length).unwrap()).unwrap().detail
        };
        assert_eq!(of("stud_fd", "M8", Some(20.0)).edges, [([4.0, 20.0], Edge::Cut(0.75))]);
        assert_eq!(of("stud_pt", "M8", Some(20.0)), Detail::default());
        assert_eq!(of("nut_square", "M8", None).top, Some(Top::Neck { wide: 12.8, high: 1.55, blunt: 18.0 }));
        assert_eq!(of("nut_hexagon_lock", "M8 af 15", None).top, Some(Top::Corners(12.7)));
        assert_eq!(of("nut_hexagon_lock", "M8", None), Detail::default());
        assert_eq!(of("boss_blind", "M12 50x50", None).edges, [([25.0, 50.0], Edge::Round(2.0))]);
        assert_eq!(of("boss_blind", "M12 40x40", None), Detail::default());
        // an earthing stud with a nut has eight flats on its collar, one with a cap is round
        assert_eq!(["M6x18", "M8x21", "M6x17.5"].map(|size| of("earth_collar", size, None).sides), [Some(8), Some(8), None]);
        assert_eq!(of("earth_paint", "M6x23 disc 13", Some(23.0)).edges[0], ([3.0, 23.0], Edge::Pilot(PILOT)));
    }
}

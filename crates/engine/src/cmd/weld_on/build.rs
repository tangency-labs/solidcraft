//! The solids of the weld-on parts: what a part's sizes come to ([`made`]), and its body, built from the
//! commands Standard Parts builds with ([`build`]).
//!
//! Part frame: z = 0 lies on the plate and +z points away from it. What stands in the plate's hole, a nut's
//! pilot or the shank of a screw welded under its head, is below z = 0.

use std::f64::consts::FRAC_1_SQRT_2;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::thread_forms::ThreadItem;
use solidcraft_kernel::threads as kernel_threads;

use super::{Dims, Made, Solid, WeldKind, What};
use crate::cmd::sketch_store;
use crate::{Result, Session};

/// Two sizes closer than this are one: a sketch holds no shorter line.
const SAME: f64 = 1e-9;
/// How far a cut runs out past the face it opens in.
const CLEAR: f64 = 1.0;
/// What a stud welded with tip ignition loses of its length (ISO 13918:2017, Tables 14 to 16: l2 = l1 - 0.3).
const TIP_LOSS: f64 = 0.3;

/// The thread length `b` of a partially threaded stud (ISO 13918:2017, Table 5): thread, the length it holds
/// from, `b`. A shorter stud is threaded down to its plain part `y + 2P`, the row's `plain`.
const PD_THREADS: &[(f64, f64, f64)] = &[
    (6.0, 35.0, 20.0),
    (8.0, 50.0, 40.0),
    (10.0, 50.0, 40.0),
    (10.0, 140.0, 80.0),
    (12.0, 50.0, 40.0),
    (12.0, 140.0, 80.0),
    (16.0, 55.0, 40.0),
    (16.0, 70.0, 50.0),
    (16.0, 100.0, 80.0),
    (20.0, 50.0, 35.0),
    (20.0, 55.0, 40.0),
    (20.0, 70.0, 50.0),
    (20.0, 100.0, 70.0),
    (24.0, 70.0, 50.0),
    (24.0, 100.0, 70.0),
    (24.0, 150.0, 100.0),
];

/// The thread length `b` of a weld screw (DIN 34817, a dealer's table): thread, `b`. The table does not say from which length on a
/// screw has a plain shank: over `b` + 5 is proposed.
const SCREW_THREADS: &[(f64, f64)] = &[(5.0, 35.0), (6.0, 37.0), (8.0, 41.0), (10.0, 45.0), (12.0, 49.0), (14.0, 53.0)];

/// The size `key`, where the part has it: nothing, or 0, is a part without that detail.
fn has(d: &Dims, key: &str) -> Option<f64> {
    d.get(key).copied().filter(|v| *v > 0.0)
}

fn need(k: &WeldKind, d: &Dims, key: &str) -> std::result::Result<f64, String> {
    has(d, key).ok_or_else(|| format!("{} needs `{key}` in mm", k.name))
}

/// Two sizes that only mean something together, as a flange's diameter and thickness.
fn pair(d: &Dims, a: &str, b: &str) -> Option<[f64; 2]> {
    Some([has(d, a)?, has(d, b)?])
}

/// The turned outline as it grows from the bottom up: (r, z) points, the first one on the axis.
struct Outline {
    points: Vec<[f64; 2]>,
    z: f64,
}

impl Outline {
    fn from(z: f64) -> Self {
        Self { points: vec![[0.0, z]], z }
    }

    /// Goes on up to `to` at the diameter `dia`.
    fn up(&mut self, dia: f64, to: f64) -> std::result::Result<(), String> {
        if to < self.z + SAME {
            return Err(format!("the part is too short: its foot, flange and head reach {} mm, and {to} mm is left for them", self.z));
        }
        let (r, begun) = (dia / 2.0, self.points.len() > 1);
        match self.points.last_mut() {
            // One cylinder, not two on top of each other.
            Some(last) if begun && (last[0] - r).abs() < SAME => last[1] = to,
            _ => self.points.extend([[r, self.z], [r, to]]),
        }
        self.z = to;
        Ok(())
    }

    fn closed(mut self) -> Vec<[f64; 2]> {
        self.points.push([0.0, self.z]);
        self.points
    }
}

/// What the sizes `d` of a part of the kind `k` come to: its solid, its thread, its weld collar and its foot.
pub(crate) fn made(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    if let Some((key, v)) = d.iter().find(|(_, v)| !v.is_finite() || **v < 0.0 || **v > 2000.0) {
        return Err(format!("`{key}` must be 0 to 2000 mm, not {v}"));
    }
    match k.id {
        "boss_thread" | "boss_blind" => return round_nut(k, d),
        "stud_flat" | "stud_flat_hole" | "stud_flat_split" | "stud_flat_slot" => return flat(k, d),
        "plate_clamp" => return plate(k, d),
        "plate_threaded" => return threaded_plate(k, d),
        _ => {}
    }
    match k.what {
        What::Stud | What::Pin => stud(k, d),
        What::Nut => nut(k, d),
        What::Screw => screw(k, d),
        What::Tab => tab(k, d),
    }
}

/// The weld collar the kind lists: `weld_d` and `weld_h`, else `collar_d` and `collar_h`.
fn weld_collar(d: &Dims) -> Option<[f64; 2]> {
    pair(d, "weld_d", "weld_h").or_else(|| pair(d, "collar_d", "collar_h"))
}

/// Studs, pins and earthing studs, from the plate up: a foot, a flange, a plain part, the shank, a head.
fn stud(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let dia = need(k, d, "d")?;
    let (foot, under, head_d) = (has(d, "foot"), has(d, "under"), has(d, "head_d"));
    // A collar stud's own collar stands clear of the plate and is no weld collar.
    let raised = under.filter(|_| head_d.is_none());
    let disc = pair(d, "flange_d", "flange_h").or_else(|| raised.and_then(|_| pair(d, "collar_d", "collar_h")));
    let own_collar = raised.is_some() && has(d, "flange_d").is_none();
    let loss = if matches!(k.id, "stud_pt" | "stud_ut" | "stud_it") { TIP_LOSS } else { 0.0 };
    let len = has(d, "len");
    let total = match (has(d, "height").or(len.map(|l| l - loss)), raised, disc) {
        // A collar stud is named by the length above its collar.
        (Some(l), Some(u), Some(c)) => u + c[1] + l,
        (Some(l), _, _) => l,
        (None, _, _) => match (under, has(d, "head_h")) {
            (Some(u), Some(h)) => u + h,
            _ => return Err(format!("{} needs `len` in mm", k.name)),
        },
    };
    let bore_l = has(d, "bore_l");
    // With a threaded hole the shank is wider than the thread: `foot` is the shank's diameter then, or `d` is
    // where the hole has its own `bore`.
    let (shank, hole) = match bore_l {
        Some(deep) => {
            let hole = has(d, "bore").unwrap_or(dia);
            let shank = if hole < dia - SAME { dia } else { need(k, d, "foot")? };
            if hole > shank - SAME {
                return Err(format!("{}: a hole of {hole} mm does not fit a stud of {shank} mm", k.name));
            }
            if deep > total - SAME {
                return Err(format!("{}: a hole {deep} mm deep does not fit a stud {total} mm long", k.name));
            }
            (shank, Some([hole, deep]))
        }
        None => (dia, None),
    };

    let mut outline = Outline::from(0.0);
    if let Some(h) = has(d, "foot_h") {
        outline.up(need(k, d, "foot")?, h)?;
    }
    if let Some(u) = raised {
        outline.up(foot.unwrap_or(shank), u)?;
    }
    if let Some([wide, high]) = disc {
        outline.up(wide, outline.z + high)?;
    }
    if hole.is_none()
        && let Some(plain) = plain_part(k, d, dia, total).filter(|p| *p > outline.z + SAME)
    {
        outline.up(foot.unwrap_or(shank), plain)?;
    }
    let shank_from = outline.z;
    let shank_to = match (head_d, under) {
        (None, _) => total,
        (Some(_), Some(u)) => u,
        (Some(_), None) => total - need(k, d, "head_h")?,
    };
    outline.up(shank, shank_to)?;
    if let Some(head) = head_d {
        outline.up(head, total)?;
    }

    let points = outline.closed();
    let thread = has(d, "pitch").map(|p| (hole.map_or(dia, |h| h[0]), p));
    Ok(Made {
        foot: points.get(1).map_or(dia, |p| 2.0 * p[0]),
        solid: Solid::Turned { outline: points, bore: hole },
        thread,
        thread_from_to: hole.map_or([shank_from, shank_to], |h| [total - h[1], total]),
        inside: hole.is_some(),
        collar: if own_collar { pair(d, "weld_d", "weld_h") } else { weld_collar(d) },
        len,
    })
}

/// Where a stud's plain part ends. A listed partially threaded stud has it by its length, one with a thread length by that.
fn plain_part(k: &WeldKind, d: &Dims, dia: f64, total: f64) -> Option<f64> {
    if let Some(threaded) = has(d, "thread_l") {
        return Some(total - threaded);
    }
    let plain = has(d, "plain")?;
    let listed = |key: &str, v: f64| k.rows.iter().any(|r| r.dims.contains(&("d", dia)) && r.dims.contains(&(key, v)));
    if k.id != "stud_pd" || !listed("plain", plain) {
        return Some(plain);
    }
    let threaded = PD_THREADS.iter().rfind(|(thread, from, _)| *thread == dia && total >= *from);
    Some(threaded.map_or(plain, |(_, _, b)| total - b))
}

/// A round nut: a disc on the plate with its pilot in the hole, turned as one, or a collar on a wider flange. A round boss is one
/// too, threaded right through or `bore_l` deep from its free end.
fn round_nut(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let (dia, od, h) = (need(k, d, "d")?, need(k, d, "od")?, need(k, d, "height")?);
    let (pilot, flange) = (pair(d, "pilot_d", "pilot_h"), pair(d, "flange_d", "flange_h"));
    let deep = has(d, "bore_l").filter(|deep| *deep < h - SAME);
    let within = pilot.map_or(od, |p| p[0]);
    if dia > within - SAME || pilot.is_some_and(|p| p[0] > od - SAME) {
        return Err(format!("{}: the thread must be narrower than the collar in the hole, and that narrower than the nut ({od} mm)", k.name));
    }
    if flange.is_some_and(|[wide, high]| wide < od + SAME || high > h - SAME) {
        return Err(format!("{}: its flange must be wider than its collar ({od} mm) and lower than the nut ({h} mm)", k.name));
    }
    let low = pilot.map_or(0.0, |p| -p[1]);
    let mut outline = Outline::from(low);
    if let Some([wide, _]) = pilot {
        outline.up(wide, 0.0)?;
    }
    if let Some([wide, high]) = flange {
        outline.up(wide, high)?;
    }
    outline.up(od, h)?;
    Ok(Made {
        // (the bore runs out past the end of the pilot)
        solid: Solid::Turned { outline: outline.closed(), bore: Some([dia, deep.unwrap_or(h - low + CLEAR)]) },
        thread: has(d, "pitch").map(|p| (dia, p)),
        thread_from_to: [deep.map_or(low, |deep| h - deep), h],
        inside: true,
        collar: weld_collar(d),
        foot: flange.map_or(od, |f| f[0]),
        len: None,
    })
}

/// A closed nut: a flange on the plate and a barrel shut at its top, its thread from the plate's side. The hole is drilled two
/// pitches deeper than its thread, which no source says.
fn closed_nut(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let of = |key| need(k, d, key);
    let (dia, pitch, od, h) = (of("d")?, of("pitch")?, of("od")?, of("height")?);
    let (wide, high, deep) = (of("flange_d")?, of("flange_h")?, of("bore_l")?);
    let hole = deep + 2.0 * pitch;
    if dia > od - SAME || od > wide - SAME || high > h - SAME || hole > h - SAME {
        return Err(format!("{}: a barrel {od} mm wide and {h} mm high must close over a hole of {dia} x {hole} mm and stand on its flange", k.name));
    }
    let [r, barrel, foot] = [dia, od, wide].map(|wide| wide / 2.0);
    let outline = vec![[r, 0.0], [foot, 0.0], [foot, high], [barrel, high], [barrel, h], [0.0, h], [0.0, hole], [r, hole]];
    Ok(Made {
        solid: Solid::Turned { outline, bore: None },
        thread: Some((dia, pitch)),
        thread_from_to: [0.0, deep],
        inside: true,
        collar: None,
        foot: wide,
        len: None,
    })
}

/// A round nut on an oval flange: straight sides `flange_w` apart, its ends arcs of the diameter `flange_l` about its middle.
fn oval_nut(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let of = |key| need(k, d, key);
    let (dia, od, h, flange) = (of("d")?, of("od")?, of("height")?, [of("flange_l")?, of("flange_w")?, of("flange_h")?]);
    let [long, wide, high] = flange;
    if dia > od - SAME || od > wide - SAME || wide > long - SAME || high > h - SAME {
        return Err(format!(
            "{}: a nut {od} mm wide and {h} mm high must go round its thread and stand on its flange ({long} x {wide} x {high} mm)",
            k.name
        ));
    }
    Ok(Made {
        solid: Solid::Oval { flange, od, h, bore: dia },
        thread: has(d, "pitch").map(|p| (dia, p)),
        thread_from_to: [0.0, h],
        inside: true,
        collar: None,
        foot: long,
        len: None,
    })
}

fn nut(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    match k.id {
        "nut_round" | "nut_round_collar" | "nut_barrel_round" => return round_nut(k, d),
        "nut_tab_double" | "nut_tab_single" | "nut_rect" => return plate_nut(k, d),
        "nut_angle" => return angle_nut(k, d),
        "nut_closed" => return closed_nut(k, d),
        "nut_flange_oval" => return oval_nut(k, d),
        _ => {}
    }
    let pilot = pair(d, "pilot_d", "pilot_h");
    let (af, whole) = (need(k, d, "af")?, need(k, d, "height")?);
    // (DIN 929 measures the height from the end of the pilot, which stands in the hole)
    let h = whole - pilot.map_or(0.0, |p| p[1]);
    if h < SAME {
        return Err(format!("{}: the collar in the hole is as high as the nut ({whole} mm)", k.name));
    }
    let sides = if k.id == "nut_square" { 4 } else { 6 };
    let bore = match has(d, "bore") {
        Some(bore) => bore,
        None => need(k, d, "d")?,
    };
    if bore > af - SAME {
        return Err(format!("{}: a thread of {bore} mm does not fit a nut {af} mm across its flats", k.name));
    }
    let flange = pair(d, "flange_d", "flange_h");
    if let Some([wide, high]) = flange {
        // The circle round the corners, squared: 2 for a square's flats, 4/3 for a hexagon's.
        let round = if sides == 4 { 2.0 } else { 4.0 / 3.0 };
        if wide * wide < af * af * round {
            return Err(format!("{}: a flange of {wide} mm does not reach round the nut's corners", k.name));
        }
        if high > h - SAME {
            return Err(format!("{}: a flange {high} mm thick is as high as the nut ({h} mm)", k.name));
        }
    }
    if let Some([wide, _]) = pilot
        && (wide < bore + SAME || wide > af - SAME)
    {
        return Err(format!("{}: the collar in the hole ({wide} mm) must be wider than the thread and narrower than the nut", k.name));
    }
    let thread = has(d, "pitch").and_then(|p| Some((has(d, "d")?, p)));
    Ok(Made {
        solid: Solid::Prism { sides, af, h, bore, flange, pilot },
        thread,
        thread_from_to: [pilot.map_or(0.0, |p| -p[1]), h],
        inside: true,
        collar: weld_collar(d),
        foot: flange.map_or(af, |f| f[0]),
        len: None,
    })
}

/// A weld screw: the head on the plate, and the shank through its hole or, with `under` typed as 0, up from the
/// head.
fn screw(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let (dia, head, h, len) = (need(k, d, "d")?, need(k, d, "head_d")?, need(k, d, "head_h")?, need(k, d, "len")?);
    if head < dia + SAME {
        return Err(format!("{}: a head of {head} mm is no wider than the thread", k.name));
    }
    let through = d.get("under").is_none_or(|u| *u > 0.0);
    // (only a listed size has a plain part, as wide as its thread)
    let listed = has(d, "pitch").is_some_and(|p| k.rows.iter().any(|r| r.dims.contains(&("d", dia)) && r.dims.contains(&("pitch", p))));
    let b = SCREW_THREADS.iter().find(|(thread, b)| listed && *thread == dia && len > b + 5.0).map_or(len, |(_, b)| *b);
    let (outline, from_to) = if through {
        let mut o = Outline::from(-len);
        o.up(dia, 0.0)?;
        o.up(head, h)?;
        (o, [-len, b - len])
    } else {
        let mut o = Outline::from(0.0);
        o.up(head, h)?;
        o.up(dia, h + len)?;
        (o, [h + len - b, h + len])
    };
    Ok(Made {
        solid: Solid::Turned { outline: outline.closed(), bore: None },
        thread: has(d, "pitch").map(|p| (dia, p)),
        thread_from_to: from_to,
        inside: false,
        collar: weld_collar(d),
        foot: head,
        len: Some(len),
    })
}

/// A rectangular part: a flat bar standing on its end, or a plate lying on the sheet with two round bosses on it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Block {
    /// Along x, along y and upwards.
    pub size: [f64; 3],
    /// A round hole through it along y: its diameter, and how far its middle lies below the top.
    pub hole: Option<[f64; 2]>,
    /// A slit through it along y, from its top down: how wide and how deep.
    pub slit: Option<[f64; 2]>,
    /// A slot through it along y that opens at its side.
    pub slot: Option<Slot>,
    pub bosses: Option<Bosses>,
}

/// An upright slot in the middle of a bar, and the mouth from its middle to the bar's side at +x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Slot {
    pub wide: f64,
    pub high: f64,
    /// How far its lower end lies below the bar's top.
    pub at: f64,
    /// How high the mouth is.
    pub mouth: f64,
}

impl Slot {
    /// Of a bar `top` high: where the slot begins and ends, and between them the mouth.
    pub(super) fn levels(&self, top: f64) -> [f64; 4] {
        let from = top - self.at;
        let middle = from + self.high / 2.0;
        [from, middle - self.mouth / 2.0, middle + self.mouth / 2.0, from + self.high]
    }
}

/// The bosses of a plate, each with a bore through it and the plate.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bosses {
    pub wide: f64,
    pub high: f64,
    pub bore: f64,
    /// Where they stand on x.
    pub at: [f64; 2],
}

/// A flat plate on the sheet, threaded right through: a nut with tabs, or a plate to bolt on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Slab {
    /// Along x, along y and upwards.
    pub size: [f64; 3],
    /// Its middle on x: a nut has its thread at x = 0.
    pub middle: f64,
    pub ends: Ends,
    pub bore: f64,
    /// Where its threads stand.
    pub at: Vec<[f64; 2]>,
    /// The collar round its thread in the sheet's hole: diameter and height.
    pub pilot: Option<[f64; 2]>,
}

/// How a plate ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ends {
    /// Its four corners are rounded with this radius; 0: sharp.
    Corners(f64),
    /// Each end is one arc about the plate's middle, and its corners stay.
    Arcs,
}

/// A nut of plate with a tab on both sides of its thread, or, where the thread is `hole_at` from one end, on the other side only.
fn plate_nut(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let of = |key| need(k, d, key);
    let (dia, long, wide, t) = (of("d")?, of("plate_l")?, of("width")?, of("t")?);
    let pilot = pair(d, "pilot_d", "pilot_h");
    let ends = if k.id == "nut_tab_single" { Ends::Arcs } else { Ends::Corners(has(d, "corner_r").unwrap_or(0.0)) };
    let near = if ends == Ends::Arcs { of("hole_at")? } else { long / 2.0 };
    let within = pilot.map_or(dia, |p| p[0]);
    if pilot.is_some_and(|p| p[0] < dia + SAME) || within > wide - SAME || within > 2.0 * near - SAME {
        return Err(format!("{}: a thread of {dia} mm with its collar in the hole does not fit a plate of {long} x {wide} mm there", k.name));
    }
    let shape = match ends {
        Ends::Corners(r) => 2.0 * r < wide.min(long) - SAME,
        Ends::Arcs => wide < long - SAME && 2.0 * near < long + SAME,
    };
    if !shape {
        return Err(format!("{}: the ends of a plate of {long} x {wide} mm cannot be rounded so", k.name));
    }
    Ok(Made {
        solid: Solid::Slab(Slab { size: [long, wide, t], middle: long / 2.0 - near, ends, bore: dia, at: vec![[0.0; 2]], pilot }),
        thread: has(d, "pitch").map(|p| (dia, p)),
        thread_from_to: [pilot.map_or(0.0, |p| -p[1]), t],
        inside: true,
        collar: None,
        foot: long.max(wide),
        len: None,
    })
}

/// A square plate with four threads in a square about its middle.
fn threaded_plate(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let of = |key| need(k, d, key);
    let (dia, wide, t, apart) = (of("d")?, of("width")?, of("t")?, of("holes_apart")?);
    let r = has(d, "corner_r").unwrap_or(0.0);
    // (the threads keep within the straight sides, or the rounded corners stay outside the square of their middles)
    if dia > apart - SAME || apart + dia > wide - SAME || 2.0 * r > wide - SAME || (2.0 * r > wide - apart && apart + dia > wide - 2.0 * r) {
        return Err(format!("{}: four threads of {dia} mm, {apart} mm apart, do not fit a plate of {wide} mm", k.name));
    }
    let half = apart / 2.0;
    let at = vec![[half, half], [-half, half], [-half, -half], [half, -half]];
    Ok(Made {
        solid: Solid::Slab(Slab { size: [wide, wide, t], middle: 0.0, ends: Ends::Corners(r), bore: dia, at, pilot: None }),
        thread: has(d, "pitch").map(|p| (dia, p)),
        thread_from_to: [0.0, t],
        inside: true,
        collar: None,
        foot: wide,
        len: None,
    })
}

/// A flat bar welded on its end, plain, with a hole, with a slot from its side or with a slit from its top. A slit one is as long as its solid part.
fn flat(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let (wide, t, len) = (need(k, d, "width")?, need(k, d, "t")?, need(k, d, "len")?);
    let slit = pair(d, "slit", "slit_l");
    let hole = has(d, "hole").map(|hole| Ok::<_, String>([hole, need(k, d, "hole_at")?])).transpose()?;
    let slot = has(d, "slot_w")
        .map(|wide| Ok::<_, String>(Slot { wide, high: need(k, d, "slot_h")?, at: need(k, d, "slot_at")?, mouth: need(k, d, "mouth")? }));
    let slot = slot.transpose()?;
    let high = len + slit.map_or(0.0, |s| s[1]);
    if let Some([hole, at]) = hole
        && (hole > wide - SAME || at < hole / 2.0 + SAME || at > high - hole / 2.0 - SAME)
    {
        return Err(format!("{}: a hole of {hole} mm, {at} mm below the top, does not fit a bar {wide} mm wide and {high} mm high", k.name));
    }
    if let Some([open, _]) = slit
        && open > wide - SAME
    {
        return Err(format!("{}: a slit of {open} mm does not fit a bar {wide} mm wide", k.name));
    }
    if let Some(Slot { wide: open, high: tall, at, mouth }) = slot
        && (open > wide - SAME || tall > at - SAME || at > high - SAME || mouth > tall - SAME)
    {
        return Err(format!(
            "{}: a slot of {open} x {tall} mm, down to {at} mm below the top, does not fit a bar {wide} mm wide and {high} mm high",
            k.name
        ));
    }
    Ok(Made {
        solid: Solid::Block(Block { size: [wide, t, high], hole, slit, slot, bosses: None }),
        thread: None,
        thread_from_to: [0.0; 2],
        inside: false,
        collar: weld_collar(d),
        foot: wide.max(t),
        len: Some(len),
    })
}

/// A plate with two threaded bosses, `apart` from each other about its middle.
fn plate(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let of = |key| need(k, d, key);
    let (dia, long, wide, t) = (of("d")?, of("plate_l")?, of("width")?, of("t")?);
    let (apart, boss, high) = (of("apart")?, of("boss_d")?, of("boss_h")?);
    if dia > boss - SAME || boss > wide + SAME || boss > apart - SAME || apart + boss > long + SAME {
        return Err(format!(
            "{}: two bosses of {boss} mm, {apart} mm apart, must go round their thread and fit a plate of {long} x {wide} mm",
            k.name
        ));
    }
    Ok(Made {
        solid: Solid::Block(Block {
            size: [long, wide, t],
            hole: None,
            slit: None,
            slot: None,
            bosses: Some(Bosses { wide: boss, high, bore: dia, at: [-apart / 2.0, apart / 2.0] }),
        }),
        thread: has(d, "pitch").map(|p| (dia, p)),
        thread_from_to: [0.0, t + high],
        inside: true,
        collar: None,
        foot: long.max(wide),
        len: None,
    })
}

/// An earth tab as it is bent: a flat foot on the plate, a blade up from its end or from both, x along the foot, x = 0 where it
/// is welded. The bend is `r` wide inside and `r + t` outside.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tab {
    pub t: f64,
    pub r: f64,
    /// The width of the strip, and of its blade over the last `tab_l`.
    pub wide: f64,
    pub tab_w: f64,
    pub tab_l: f64,
    /// How much is cut off each corner of the blade's end.
    pub tip: f64,
    /// The hole: its diameter and how far from the end.
    pub hole: Option<[f64; 2]>,
    /// Where the flat foot begins and ends.
    pub foot: [f64; 2],
    /// The blade leans away, 45 degrees over the plate: no upright one.
    pub leaning: bool,
    /// A blade at both ends.
    pub both: bool,
    /// How long the blade is, straight, from its bend to its end.
    pub long: f64,
    /// The collar round a nut's thread on the inside of its blade: diameter and height.
    pub pilot: Option<[f64; 2]>,
}

impl Tab {
    pub(super) fn bend(&self) -> f64 {
        self.r + self.t
    }

    /// Which way each blade lies from the foot.
    pub(super) fn ways(&self) -> &'static [f64] {
        if self.both { &[1.0, -1.0] } else { &[1.0] }
    }

    /// Sine and cosine of the angle it is bent by.
    pub(super) fn turn(&self) -> [f64; 2] {
        turn(self.leaning)
    }

    /// The point (x, z) of the blade `way` from the foot, `along` it from its bend, `inwards` from its outside.
    pub(super) fn blade(&self, way: f64, along: f64, inwards: f64) -> [f64; 2] {
        let [sin, cos] = self.turn();
        let end = if way > 0.0 { self.foot[1] } else { self.foot[0] };
        let out = self.bend() * sin + along * cos - inwards * sin;
        [end + way * out, self.bend() * (1.0 - cos) + along * sin + inwards * cos]
    }
}

fn turn(leaning: bool) -> [f64; 2] {
    if leaning { [FRAC_1_SQRT_2; 2] } else { [1.0, 0.0] }
}

/// An earth tab: a strip with its foot on the plate and its blade bent up at the foot's end, or at both.
fn tab(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let [t, foot_w, foot_l, height, tab_w, tab_l] = {
        let of = |key| need(k, d, key);
        [of("t")?, of("foot_w")?, of("foot_l")?, of("height")?, of("tab_w")?, of("tab_l")?]
    };
    let both = matches!(k.id, "earth_tab_double" | "earth_tab_double_135");
    let leaning = matches!(k.id, "earth_tab_135" | "earth_tab_double_135");
    let (r, [sin, cos]) = (has(d, "r").unwrap_or(0.0), turn(leaning));
    let bend = r + t;
    // (the foot of a leaning one is measured where it is flat, that of the others over the blades)
    let flat = foot_l - if leaning { 0.0 } else { bend * if both { 2.0 } else { 1.0 } };
    if flat < SAME {
        return Err(format!("{}: a foot of {foot_l} mm has no flat part left to weld beside its bend ({bend} mm)", k.name));
    }
    let long = (height - bend * (1.0 - cos) - t * cos) / sin;
    if tab_w > foot_w + SAME || tab_l > long + SAME {
        return Err(format!("{}: the tab ({tab_w} x {tab_l} mm) must fit the strip above its bend ({foot_w} x {long} mm)", k.name));
    }
    let hole = has(d, "hole").map(|hole| Ok::<_, String>([hole, need(k, d, "hole_at")?])).transpose()?;
    if let Some([hole, at]) = hole
        && (hole > tab_w - SAME || at < hole / 2.0 + SAME || at > tab_l - hole / 2.0 - SAME)
    {
        return Err(format!("{}: a hole of {hole} mm, {at} mm from the end, does not fit the tab ({tab_w} x {tab_l} mm)", k.name));
    }
    let tip = has(d, "tip").unwrap_or(0.0);
    if tip > tab_w / 2.0 - SAME || tip > tab_l - SAME {
        return Err(format!("{}: {tip} mm off each corner leaves no end on a tab {tab_w} mm wide", k.name));
    }
    // (typed smaller, a foot may end before the place its size is welded at: then its middle)
    let left = has(d, "weld_at").filter(|at| !both && *at < flat).unwrap_or(flat / 2.0);
    let foot = [-left, flat - left];
    Ok(Made {
        solid: Solid::Tab(Tab { t, r, wide: foot_w, tab_w, tab_l, tip, hole, foot, leaning, both, long, pilot: None }),
        thread: None,
        thread_from_to: [0.0, 0.0],
        inside: false,
        collar: None,
        foot: foot_w.max(flat),
        len: None,
    })
}

/// A corner nut: a strip bent once, welded with its one leg, its thread through the other, `hole_at` from that one's end.
fn angle_nut(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let of = |key| need(k, d, key);
    let (dia, t, wide, foot_l, height, at) = (of("d")?, of("t")?, of("foot_w")?, of("foot_l")?, of("height")?, of("hole_at")?);
    let (r, pilot) = (has(d, "r").unwrap_or(0.0), pair(d, "pilot_d", "pilot_h"));
    let (flat, long) = (foot_l - r - t, height - r - t);
    if flat < SAME || long < SAME {
        return Err(format!("{}: legs of {foot_l} and {height} mm have no flat part beside a bend of {} mm", k.name, r + t));
    }
    let within = pilot.map_or(dia, |p| p[0]);
    if pilot.is_some_and(|p| p[0] < dia + SAME) || within > wide - SAME || at < within / 2.0 + SAME || at > long - within / 2.0 - SAME {
        return Err(format!("{}: a thread of {dia} mm, {at} mm from the end, does not fit a leg {wide} mm wide and {long} mm long", k.name));
    }
    Ok(Made {
        solid: Solid::Tab(Tab {
            t,
            r,
            wide,
            tab_w: wide,
            tab_l: long,
            tip: 0.0,
            hole: Some([dia, at]),
            foot: [-flat / 2.0, flat / 2.0],
            leaning: false,
            both: false,
            long,
            pilot,
        }),
        thread: has(d, "pitch").map(|p| (dia, p)),
        thread_from_to: [0.0; 2],
        inside: true,
        collar: None,
        foot: wide.max(flat),
        len: None,
    })
}

/// Builds the part in the active component, in the part's own frame, with its cosmetic thread.
pub(crate) fn build(s: &mut Session, m: &Made, body: Option<&str>) -> Result<()> {
    let _frame = crate::frames::local_geometry();
    match &m.solid {
        Solid::Turned { outline, bore } => {
            revolve(s, outline, "new", body)?;
            if let Some([dia, deep]) = bore {
                let top = outline.iter().fold(f64::NEG_INFINITY, |a, p| a.max(p[1]));
                drill(s, *dia, [0.0, 0.0, top - deep], [0.0, 0.0, 1.0], deep + CLEAR)?;
            }
        }
        Solid::Prism { sides, af, h, bore, flange, pilot } => {
            // The round parts are one turned body and the prism starts inside it, so that no two faces have to
            // be joined flat on flat.
            let mut round = Outline { points: Vec::new(), z: 0.0 };
            if let Some([wide, deep]) = pilot {
                round.points.extend([[0.0, -deep], [wide / 2.0, -deep], [wide / 2.0, 0.0]]);
            }
            match flange {
                Some([wide, high]) => {
                    if pilot.is_none() {
                        round.points.push([0.0, 0.0]);
                    }
                    round.points.extend([[wide / 2.0, 0.0], [wide / 2.0, *high], [0.0, *high]]);
                    revolve(s, &round.points, "new", body)?;
                    prism(s, *sides, *af, high / 2.0, *h, "join", None)?;
                }
                None => {
                    prism(s, *sides, *af, 0.0, *h, "new", body)?;
                    if let Some([wide, deep]) = pilot {
                        let half = h / 2.0;
                        revolve(s, &[[0.0, -deep], [wide / 2.0, -deep], [wide / 2.0, half], [0.0, half]], "join", None)?;
                    }
                }
            }
            let below = pilot.map_or(0.0, |p| p[1]) + CLEAR;
            drill(s, *bore, [0.0, 0.0, -below], [0.0, 0.0, 1.0], h + below + CLEAR)?;
        }
        Solid::Oval { flange: [long, wide, high], od, h, bore } => {
            // (turned about z from its section at +x: its seam goes with what is cut off, so that each end stays one arc)
            let (end, r) = (long / 2.0, od / 2.0);
            revolve(s, &[[0.0, 0.0], [end, 0.0], [end, *high], [r, *high], [r, *h], [0.0, *h]], "new", body)?;
            for way in [1.0, -1.0] {
                let (from, to, top) = (way * wide / 2.0, way * (end + CLEAR), h + CLEAR);
                run(s, "sketch.create", json!({"plane": "XZ", "offset": mm(-end - CLEAR)}))?;
                closed_line(s, &[[from, -CLEAR], [to, -CLEAR], [to, top], [from, top]])?;
                run(s, "solid.extrude", json!({"distance": mm(long + 2.0 * CLEAR), "direction": "positive", "operation": "cut"}))?;
            }
            drill(s, *bore, [0.0, 0.0, -CLEAR], [0.0, 0.0, 1.0], h + 2.0 * CLEAR)?;
        }
        Solid::Tab(tab) => strip(s, tab, body)?,
        Solid::Block(block) => bar(s, block, body)?,
        Solid::Slab(slab) => lying(s, slab, body)?,
    }
    match m.thread {
        Some(thread) => cosmetic(s, m, thread),
        None => Ok(()),
    }
}

/// The plate, drawn from above with its round corners or ends and extruded, then its collar and its bores.
fn lying(s: &mut Session, slab: &Slab, body: Option<&str>) -> Result<()> {
    let (high, [x, y]) = (slab.size[2], [slab.size[0] / 2.0, slab.size[1] / 2.0]);
    run(s, "sketch.create", json!({"plane": "XY"}))?;
    // round once from its lower side: where each straight side begins and ends, and the middle of the arc that goes on from there
    let sides: Vec<[[f64; 2]; 3]> = match slab.ends {
        Ends::Corners(r) => {
            let (a, b, in_by) = (x - r, y - r, r * (1.0 - FRAC_1_SQRT_2));
            let (c, e) = (x - in_by, y - in_by);
            vec![[[-a, -y], [a, -y], [c, -e]], [[x, -b], [x, b], [c, e]], [[a, y], [-a, y], [-c, e]], [[-x, b], [-x, -b], [-c, -e]]]
        }
        Ends::Arcs => {
            let half = (x * x - y * y).max(0.0).sqrt();
            vec![[[-half, -y], [half, -y], [x, 0.0]], [[half, y], [-half, y], [-x, 0.0]]]
        }
    };
    let on = |[x, y]: [f64; 2]| [x + slab.middle, y];
    for ([from, to, through], [next, ..]) in sides.iter().zip(sides.iter().cycle().skip(1)) {
        run(s, "sketch.line", json!({"points": [on(*from), on(*to)], "closed": false}))?;
        if slab.ends != Ends::Corners(0.0) {
            run(s, "sketch.arc.three_point", json!({"start": on(*to), "through": on(*through), "end": on(*next)}))?;
        }
    }
    finish(s)?;
    run(s, "solid.extrude", json!({"distance": mm(high), "direction": "positive", "operation": "new", "body_name": body}))?;
    let low = slab.pilot.map_or(0.0, |p| p[1]);
    for [x, y] in &slab.at {
        if let Some([collar, deep]) = slab.pilot {
            // (it ends inside the plate, so that no two faces have to be joined flat on flat)
            let collar = json!({"diameter": mm(collar), "height": mm(deep + high / 2.0), "base": [x, y, -deep], "operation": "join"});
            run(s, "solid.cylinder", collar)?;
        }
    }
    for [x, y] in &slab.at {
        drill(s, slab.bore, [*x, *y, -low - CLEAR], [0.0, 0.0, 1.0], high + low + 2.0 * CLEAR)?;
    }
    Ok(())
}

/// The bar or the plate, drawn from the side with its slit or its slot and extruded over its width, then its hole or its bosses.
fn bar(s: &mut Session, block: &Block, body: Option<&str>) -> Result<()> {
    let ([_, wide, high], x) = (block.size, block.size[0] / 2.0);
    let mut side = vec![[-x, 0.0], [x, 0.0]];
    if let Some(slot) = &block.slot {
        let (half, [from, low, up, to]) = (slot.wide / 2.0, slot.levels(high));
        side.extend([[x, low], [half, low], [half, from], [-half, from], [-half, to], [half, to], [half, up], [x, up]]);
    }
    side.push([x, high]);
    if let Some([open, deep]) = block.slit {
        let (half, from) = (open / 2.0, high - deep);
        side.extend([[half, high], [half, from], [-half, from], [-half, high]]);
    }
    side.push([-x, high]);
    run(s, "sketch.create", json!({"plane": "XZ", "offset": mm(-wide / 2.0)}))?;
    closed_line(s, &side)?;
    run(s, "solid.extrude", json!({"distance": mm(wide), "direction": "positive", "operation": "new", "body_name": body}))?;
    if let Some([hole, at]) = block.hole {
        drill(s, hole, [0.0, -wide / 2.0 - CLEAR, high - at], [0.0, 1.0, 0.0], wide + 2.0 * CLEAR)?;
    }
    if let Some(bosses) = &block.bosses {
        for at in bosses.at {
            // (begun inside the plate, so that no two faces have to be joined flat on flat)
            let boss =
                json!({"diameter": mm(bosses.wide), "height": mm(high / 2.0 + bosses.high), "base": [at, 0.0, high / 2.0], "operation": "join"});
            run(s, "solid.cylinder", boss)?;
        }
        for at in bosses.at {
            drill(s, bosses.bore, [at, 0.0, -CLEAR], [0.0, 0.0, 1.0], high + bosses.high + 2.0 * CLEAR)?;
        }
    }
    Ok(())
}

/// The earth tab: drawn from the side with sharp bends and extruded over the foot's width, the bends rounded, then the blade cut
/// narrower where the tab is, its hole and the corners of its end.
fn strip(s: &mut Session, tab: &Tab, body: Option<&str>) -> Result<()> {
    let (w, bend, long) = (tab.wide, tab.bend(), tab.long);
    run(s, "sketch.create", json!({"plane": "XZ", "offset": mm(-w / 2.0)}))?;
    // Its bends are drawn, not filleted: the weld reads the foot's outline, and a fillet's edge is no plain line.
    let at = |[x, z]: [f64; 2]| [x, -z];
    let line = |s: &mut Session, points: &[[f64; 2]]| {
        let points: Vec<[f64; 2]> = points.iter().copied().map(at).collect();
        run(s, "sketch.line", json!({"points": points, "closed": false}))
    };
    let [foot_from, foot_to] = tab.foot;
    let cos = tab.turn()[1];
    // half the angle it is bent by
    let (half_sin, half_cos) = (((1.0 - cos) / 2.0).sqrt(), ((1.0 + cos) / 2.0).sqrt());
    for way in tab.ways() {
        let end = if *way > 0.0 { foot_to } else { foot_from };
        for (radius, z, inwards) in [(bend, 0.0, 0.0), (tab.r, tab.t, tab.t)] {
            if radius > SAME {
                let through = [end + way * radius * half_sin, bend - radius * half_cos];
                let arc = json!({"start": at([end, z]), "through": at(through), "end": at(tab.blade(*way, 0.0, inwards))});
                run(s, "sketch.arc.three_point", arc)?;
            }
        }
        line(s, &[tab.blade(*way, 0.0, 0.0), tab.blade(*way, long, 0.0), tab.blade(*way, long, tab.t), tab.blade(*way, 0.0, tab.t)])?;
    }
    line(s, &[[foot_from, 0.0], [foot_to, 0.0]])?;
    line(s, &[[foot_from, tab.t], [foot_to, tab.t]])?;
    if !tab.both {
        line(s, &[[foot_from, 0.0], [foot_from, tab.t]])?;
    }
    finish(s)?;
    run(s, "solid.extrude", json!({"distance": mm(w), "direction": "positive", "operation": "new", "body_name": body}))?;
    // (by its name: the part is made where another may have an edge at the same point)
    let own = s.model.state().bodies.iter().rfind(|b| s.doc.model_body_component(b) == s.active_component).map(|b| b.name.clone());
    let beside = (w - tab.tab_w) / 2.0;
    // (two upright blades are cut and drilled in one go, leaning ones each on its own)
    let one = tab.both && !tab.leaning;
    let ways: &[f64] = if one { &[1.0] } else { tab.ways() };
    if beside > SAME {
        let from = long - tab.tab_l;
        for &way in ways {
            let (last, inwards) = if one { (-1.0, -CLEAR) } else { (way, tab.t + CLEAR) };
            let past = [
                tab.blade(way, from, -CLEAR),
                tab.blade(way, long + CLEAR, -CLEAR),
                tab.blade(last, long + CLEAR, inwards),
                tab.blade(last, from, inwards),
            ];
            for y in [-w / 2.0 - CLEAR, w / 2.0 - beside] {
                run(s, "sketch.create", json!({"plane": "XZ", "offset": mm(y)}))?;
                closed_line(s, &past)?;
                run(s, "solid.extrude", json!({"distance": mm(beside + CLEAR), "direction": "positive", "operation": "cut"}))?;
            }
        }
    }
    if let Some([hole, at]) = tab.hole {
        let [sin, cos] = tab.turn();
        if let Some([wide, high]) = tab.pilot {
            // (begun inside the blade, so that no two faces have to be joined flat on flat)
            let [x, z] = tab.blade(1.0, long - at, tab.t / 2.0);
            let collar =
                json!({"diameter": mm(wide), "height": mm(high + tab.t / 2.0), "base": [x, 0.0, z], "axis": [-1.0, 0.0, 0.0], "operation": "join"});
            run(s, "solid.cylinder", collar)?;
        }
        let through = if one { tab.foot[1] - tab.foot[0] + 2.0 * bend } else { tab.t + tab.pilot.map_or(0.0, |p| p[1]) };
        for &way in ways {
            let [x, z] = tab.blade(way, long - at, -CLEAR);
            drill(s, hole, [x, 0.0, z], [-way * sin, 0.0, cos], through + 2.0 * CLEAR)?;
        }
    }
    if tab.tip > SAME {
        let ends = tab.ways().iter().map(|way| tab.blade(*way, long, tab.t / 2.0));
        let edges: Vec<[f64; 3]> = ends.flat_map(|[x, z]| [-0.5, 0.5].map(|half| [x, half * tab.tab_w, z])).collect();
        run(s, "solid.chamfer", json!({"edges": edges, "distance": mm(tab.tip), "tangent_chain": false, "body": own}))?;
    }
    Ok(())
}

/// The thread as a note on its face, as Standard Parts has it: one the thread tables do not have is left off.
fn cosmetic(s: &mut Session, m: &Made, (dia, pitch): (f64, f64)) -> Result<()> {
    let Ok(designation) = kernel_threads::write_size(ThreadItem::IsoMetricCoarse, dia, pitch) else { return Ok(()) };
    let ([from, to], r) = (m.thread_from_to, dia / 2.0);
    // The face runs on past the thread where a plain part is as thick as the thread, below it, or above it on a screw hung in its
    // hole: the thread then begins at its other end.
    let begins = match &m.solid {
        Solid::Turned { outline, .. } if !m.inside => outline.iter().zip(outline.iter().skip(1)).find_map(|(a, b)| {
            let on = (a[0] - r).abs() < SAME && (b[0] - r).abs() < SAME;
            if on && a[1] < from - SAME && b[1] > from + SAME { Some(to) } else { (on && a[1] < to - SAME && b[1] > to + SAME).then_some(from) }
        }),
        // (a closed nut's hole goes on past its thread)
        Solid::Turned { bore: None, .. } => Some(from),
        _ => None,
    };
    let middle = (from + to) / 2.0;
    let faces: Vec<Vec3> = match &m.solid {
        Solid::Block(Block { bosses: Some(bosses), .. }) => bosses.at.iter().map(|x| Vec3::new(x + r, 0.0, middle)).collect(),
        Solid::Slab(slab) => slab.at.iter().map(|[x, y]| Vec3::new(x + r, *y, middle)).collect(),
        // (a corner nut's lies along x)
        Solid::Tab(tab) => tab.hole.iter().map(|[_, at]| tab.blade(1.0, tab.long - at, tab.t / 2.0)).map(|[x, z]| Vec3::new(x, r, z)).collect(),
        _ => vec![Vec3::new(r, 0.0, middle)],
    };
    for face in faces {
        let mut p = json!({"face": face, "designation": designation});
        if let Some(z) = begins {
            p["from"] = json!(Vec3::new(face.x, face.y, z));
            p["length"] = json!(mm(to - from));
        }
        let _ = run(s, "solid.thread", p);
    }
    Ok(())
}

fn run(s: &mut Session, id: &str, p: Value) -> Result<Value> {
    s.execute(id, &p)
}

fn mm(v: f64) -> String {
    format!("{v} mm")
}

/// A round hole of the diameter `dia`, from `base` along `axis`.
fn drill(s: &mut Session, dia: f64, base: [f64; 3], axis: [f64; 3], deep: f64) -> Result<()> {
    run(s, "solid.cylinder", json!({"diameter": mm(dia), "height": mm(deep), "base": base, "axis": axis, "operation": "cut"}))?;
    Ok(())
}

/// A solid of revolution about z from a closed (r, z) outline.
fn revolve(s: &mut Session, outline: &[[f64; 2]], op: &str, body: Option<&str>) -> Result<()> {
    run(s, "sketch.create", json!({"plane": "XZ"}))?;
    closed_line(s, outline)?;
    run(s, "solid.revolve", json!({"axis": "y", "operation": op, "body_name": body}))?;
    Ok(())
}

/// Draws a closed outline of (x, z) points in the open XZ sketch, where a point's y is -z, and finishes it.
fn closed_line(s: &mut Session, outline: &[[f64; 2]]) -> Result<()> {
    let points: Vec<[f64; 2]> = outline.iter().map(|[x, z]| [*x, -*z]).collect();
    run(s, "sketch.line", json!({"points": points, "closed": true}))?;
    finish(s)
}

/// A prism with `sides` flats, `af` across them, from z0 up to z1.
fn prism(s: &mut Session, sides: u32, af: f64, z0: f64, z1: f64, op: &str, body: Option<&str>) -> Result<()> {
    run(s, "sketch.create", json!({"plane": "XY", "offset": mm(z0)}))?;
    run(s, "sketch.polygon.circumscribed", json!({"center": [0, 0], "radius": af / 2.0, "sides": sides}))?;
    finish(s)?;
    run(s, "solid.extrude", json!({"distance": mm(z1 - z0), "direction": "positive", "operation": op, "body_name": body}))?;
    Ok(())
}

/// Holds the open sketch where it is drawn, and finishes it.
fn finish(s: &mut Session) -> Result<()> {
    let sketch = sketch_store::active(s).and_then(|id| sketch_store::read(&s.doc, id).ok());
    let entities: Vec<String> =
        sketch.map(|sk| sk.points.iter().map(|p| p.id.clone()).chain(sk.curves.iter().map(|c| c.id.clone())).collect()).unwrap_or_default();
    if !entities.is_empty() {
        run(s, "sketch.constraint.fix", json!({"entities": entities, "fixed": true}))?;
    }
    run(s, "sketch.finish", json!({}))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use serde_json::json;
    use solidcraft_geom::MeshGeom;

    use super::super::{Dims, Group, Made, Row, WeldKind, What, kinds};
    use super::{Solid, build, made};
    use crate::Session;

    fn kind(id: &'static str, what: What) -> WeldKind {
        WeldKind {
            id,
            name: id,
            label: id,
            standard: "",
            source: "",
            one_maker: false,
            group: Group::Stud,
            what,
            processes: &["783"],
            materials: super::super::STEELS,
            keys: &[],
            proposed: &[],
            rows: &[],
        }
    }

    fn dims(of: &[(&str, f64)]) -> Dims {
        of.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    /// The part's volume, its lowest and highest point, and the threads noted on it.
    fn built(m: &Made) -> (f64, [f64; 2], usize) {
        let mut s = Session::default();
        build(&mut s, m, None).unwrap();
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 1);
        let b = st.bodies[0].mesh().bounds();
        let threads = format!("{:?}", s.doc.features).matches("designation: Some").count();
        let volume = s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        (volume, [b.min.z, b.max.z], threads)
    }

    #[track_caller]
    fn is(m: &Made, volume: f64, z: [f64; 2], threaded: bool) {
        let (v, at, threads) = built(m);
        assert!((v - volume).abs() < 1e-3 * volume, "{v} mm3, by hand {volume}");
        assert!((at[0] - z[0]).abs() < 1e-3 && (at[1] - z[1]).abs() < 1e-3, "{at:?}, by hand {z:?}");
        assert_eq!(threads > 0, threaded);
    }

    /// PT M8x20: 20 - 0.3 = 19.7 high, of that a flange 9 wide and 1.1 high, so 18.6 of M8.
    /// 4.5² x 1.1 + 4² x 18.6 = 22.275 + 297.6 = 319.875, times pi. It stays called 20 long.
    #[test]
    fn weld_on_a_flanged_stud_loses_its_tip() {
        let d = dims(&[("d", 8.0), ("pitch", 1.25), ("flange_d", 9.0), ("flange_h", 1.1), ("len", 20.0)]);
        let m = made(&kind("stud_pt", What::Stud), &d).unwrap();
        assert_eq!((m.foot, m.len, m.inside, m.collar), (9.0, Some(20.0), false, None));
        is(&m, 319.875 * PI, [0.0, 19.7], true);
    }

    /// ID M8 on 12, 25 long, thread 12 deep: 6² x 25 - 4² x 12 = 900 - 192 = 708, times pi.
    #[test]
    fn weld_on_a_stud_with_an_internal_thread() {
        let mut d = dims(&[("d", 8.0), ("pitch", 1.25), ("foot", 12.0), ("bore_l", 12.0), ("collar_d", 16.0), ("collar_h", 5.0), ("len", 25.0)]);
        let k = kind("stud_id", What::Stud);
        let m = made(&k, &d).unwrap();
        assert_eq!((m.foot, m.inside, m.thread_from_to, m.collar), (12.0, true, [13.0, 25.0], Some([16.0, 5.0])));
        is(&m, 708.0 * PI, [0.0, 25.0], true);
        d.insert("len".into(), 12.0);
        assert!(made(&k, &d).is_err(), "the hole would come out at the foot");
    }

    /// PD M10 (ISO 13918 Table 5): 45 long it is plain up to 9.5; 50 long it has 40 of thread, so 10 plain.
    /// 4.515² x 10 + 5² x 40 = 203.85225 + 1000 = 1203.85225, times pi. A typed plain part is kept.
    #[test]
    fn weld_on_a_partly_threaded_stud_goes_by_its_length() {
        const M10: &[(&str, f64)] = &[("d", 10.0), ("pitch", 1.5), ("foot", 9.03), ("plain", 9.5)];
        let mut k = kind("stud_pd", What::Stud);
        k.rows = &[Row { size: "M10", dims: M10, lengths: &[45.0, 50.0] }];
        let of = |len: f64, plain: f64| {
            let mut d = dims(M10);
            d.insert("len".into(), len);
            d.insert("plain".into(), plain);
            made(&k, &d).unwrap()
        };
        assert_eq!(of(45.0, 9.5).thread_from_to, [9.5, 45.0]);
        assert_eq!(of(50.0, 15.0).thread_from_to, [15.0, 50.0]);
        assert_eq!(of(150.0, 9.5).thread_from_to, [70.0, 150.0]);
        let m = of(50.0, 9.5);
        assert_eq!((m.foot, m.thread_from_to), (9.03, [10.0, 50.0]));
        is(&m, 1203.85225 * PI, [0.0, 50.0], true);
    }

    /// Collar stud M8 with 20 of thread: 7.1 wide for 13, a collar 14 x 2.5, then the thread, 35.5 in all.
    /// 3.55² x 13 + 7² x 2.5 + 4² x 20 = 163.8325 + 122.5 + 320 = 606.3325, times pi.
    #[test]
    fn weld_on_a_collar_stud_and_a_t_pin() {
        let d = dims(&[("d", 8.0), ("pitch", 1.25), ("foot", 7.1), ("under", 13.0), ("collar_d", 14.0), ("collar_h", 2.5), ("len", 20.0)]);
        let m = made(&kind("stud_collar", What::Stud), &d).unwrap();
        assert_eq!((m.foot, m.collar), (7.1, None), "its collar is no weld collar");
        is(&m, 606.3325 * PI, [0.0, 35.5], true);
        // T-pin 3: shank 3 up to 3, head 5.05 up to 4: 1.5² x 3 + 2.525² x 1 = 6.75 + 6.375625 = 13.125625.
        let d = dims(&[("d", 3.0), ("height", 4.0), ("head_d", 5.05), ("under", 3.0)]);
        is(&made(&kind("pin_t", What::Pin), &d).unwrap(), 13.125625 * PI, [0.0, 4.0], false);
    }

    /// Hexagon area = af² x √3 / 2 = af² x 0.8660254; square area = af².
    #[test]
    fn weld_on_nuts_with_flange_and_collar_in_the_hole() {
        // Flanged M8: disc 11.25² x 2.5 pi = 316.40625 pi, hexagon 13 above it 169 x 0.8660254 x 7.5 = 1097.6872,
        // less the thread 4² x 10 pi = 160 pi.
        let d = dims(&[("d", 8.0), ("pitch", 1.25), ("af", 13.0), ("height", 10.0), ("flange_d", 22.5), ("flange_h", 2.5)]);
        let m = made(&kind("nut_flanged", What::Nut), &d).unwrap();
        assert_eq!((m.foot, m.len), (22.5, None));
        is(&m, 156.40625 * PI + 1097.6872, [0.0, 10.0], true);
        // Hexagon M8, 6.5 high with its collar: 196 x 0.8660254 x 6 = 1018.4459, collar 5.25² x 0.5 pi = 13.78125 pi, thread
        // 4² x 6.5 pi = 104 pi.
        let d = dims(&[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5), ("pilot_d", 10.5), ("pilot_h", 0.5)]);
        is(&made(&kind("nut_hexagon", What::Nut), &d).unwrap(), 1018.4459 - 90.21875 * PI, [-0.5, 6.0], true);
        // Square M8: 196 x 6.5 = 1274, thread 4² x 6.5 pi = 104 pi.
        let d = dims(&[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5)]);
        is(&made(&kind("nut_square", What::Nut), &d).unwrap(), 1274.0 - 104.0 * PI, [0.0, 6.5], true);
    }

    /// Round M8: 7.3² x 6.6 + 4.725² x 1.27 - 4² x 7.87 = 351.714 + 28.353544 - 125.92 = 254.147544, times pi.
    #[test]
    fn weld_on_a_round_nut_has_its_pilot_in_the_hole() {
        let k = super::super::kind("nut_round").unwrap();
        let mut d = super::super::dims(k, Some("M8"), &Dims::new(), None).unwrap();
        let m = made(k, &d).unwrap();
        assert_eq!((m.foot, m.inside), (14.6, true));
        is(&m, 254.147_544 * PI, [-1.27, 6.6], true);
        d.insert("pilot_d".into(), 15.0);
        assert!(made(k, &d).is_err(), "a pilot wider than the nut");
    }

    /// Oval flange M8: 18 between the sides of a disc of 26: 2 x (9 x the root of 13² - 9² + 13² x asin 9/13) = 427.317544 mm2, 1.8
    /// thick; a barrel 10.1 wide and 8.2 high, less the thread 4² x 10 pi: 923.488180 mm3. 26 along y and 18 along x.
    #[test]
    fn weld_on_a_nut_with_an_oval_flange() {
        let k = super::super::kind("nut_flange_oval").unwrap();
        let mut d = super::super::dims(k, Some("M8"), &Dims::new(), None).unwrap();
        let m = made(k, &d).unwrap();
        assert_eq!((m.foot, m.inside, m.collar, m.len), (26.0, true, None, None));
        is(&m, 923.488_180, [0.0, 10.0], true);
        let mut s = Session::default();
        build(&mut s, &m, None).unwrap();
        let b = s.model.state().bodies[0].body.exact_bounds().unwrap();
        assert!((b.max.x - b.min.x - 18.0).abs() < 1e-6 && (b.max.y - b.min.y - 26.0).abs() < 1e-6, "{b:?}");
        for (key, bad) in [("flange_w", 26.0), ("flange_w", 10.0), ("flange_h", 10.0), ("flange_l", 0.0), ("od", 8.0)] {
            let was = d.insert(key.into(), bad).unwrap();
            assert!(made(k, &d).is_err(), "{key} {bad}");
            d.insert(key.into(), was);
        }
    }

    /// M6x50, 13 longer than its thread of 37: the thread runs from its tip, -50 to -13 under the head, 15.5 to 52.5 on a head 2.5
    /// high. 40 long, or of a typed pitch, it is all thread. 6² x 2.5 + 3² x 50 = 540, times pi.
    #[test]
    fn weld_on_a_long_screw_has_a_plain_shank() {
        let k = super::super::kind("screw_weld").unwrap();
        let of = |length: f64, typed: &[(&str, f64)]| made(k, &super::super::dims(k, Some("M6"), &dims(typed), Some(length)).unwrap()).unwrap();
        let (hung, up) = (of(50.0, &[]), of(50.0, &[("under", 0.0)]));
        assert_eq!((hung.thread_from_to, up.thread_from_to), ([-50.0, -13.0], [15.5, 52.5]));
        is(&hung, 540.0 * PI, [-50.0, 2.5], true);
        is(&up, 540.0 * PI, [0.0, 52.5], true);
        assert_eq!(of(40.0, &[]).thread_from_to, [-40.0, 0.0]);
        assert_eq!(of(50.0, &[("pitch", 0.75)]).thread_from_to, [-50.0, 0.0]);
    }

    /// M6x16 with a head 12 x 3, either way up: 6² x 3 + 3² x 16 = 108 + 144 = 252, times pi.
    #[test]
    fn weld_on_a_screw_under_or_on_its_head() {
        let mut d = dims(&[("d", 6.0), ("pitch", 1.0), ("head_d", 12.0), ("head_h", 3.0), ("len", 16.0)]);
        let k = kind("screw_weld", What::Screw);
        is(&made(&k, &d).unwrap(), 252.0 * PI, [-16.0, 3.0], true);
        d.insert("under".into(), 0.0);
        is(&made(&k, &d).unwrap(), 252.0 * PI, [0.0, 19.0], true);
    }

    /// Sheet of 0.8, bent 0.5 inside and 1.3 outside: a bend's section is (1.3² - 0.5²) x pi / 4 = 1.130973. One blade: a foot of
    /// 9.3 - 1.3 = 8 and a blade of 11.3 - 1.3 = 10, so 6.4 + 1.130973 + 8 = 15.530973, 8 wide. Less 1.7 x 8 x 0.8 = 10.88 beside
    /// the tab, 0.825² x 0.8 pi = 1.710597 for the hole and 0.8 for two corners of 1 x 1 / 2: 110.857190. Two blades: a foot of 7.5, 6 +
    /// 2 x 9.130973 = 24.261947, 8 wide, less twice 13.390597: 167.314379. Leaning: half the bend, 0.565487, a foot of 8.4 and a blade
    /// of (8.4 - 1.3 x 0.292893 - 0.8 x 0.707107) / 0.707107 = 10.540916: 15.718220, 8 wide, less 13.390597: 112.355160. Two leaning: a
    /// foot of 9.8 and blades of 11.460156: 7.84 + 2 x 9.733612 = 27.307223, 8 wide, less twice 11.016 + 1.815841 + 0.8: 191.194105.
    #[test]
    fn weld_on_the_earth_tabs_have_the_volume_of_their_strip() {
        for (id, volume, high, foot, flat) in [
            ("earth_tab", 110.857_190, 11.3, 8.0, [-4.25, 3.75]),
            ("earth_tab_double", 167.314_379, 11.3, 8.0, [-3.75, 3.75]),
            ("earth_tab_135", 112.355_160, 8.4, 8.4, [-4.25, 4.15]),
            ("earth_tab_double_135", 191.194_105, 9.05, 9.8, [-4.9, 4.9]),
        ] {
            let k = super::super::kind(id).unwrap();
            let mut d = super::super::dims(k, Some("6.3"), &Dims::new(), None).unwrap();
            let m = made(k, &d).unwrap();
            is(&m, volume, [0.0, high], false);
            let Solid::Tab(tab) = &m.solid else { panic!("{id}") };
            let near = tab.foot.iter().zip(flat).all(|(a, b)| (a - b).abs() < 1e-9);
            assert!((m.foot - foot).abs() < 1e-9 && near, "{id}: {} {:?}", m.foot, tab.foot);
            for (key, bad) in [("tab_w", 9.0), ("tip", 3.2), ("foot_l", 0.0), ("hole_at", 0.5), ("tab_l", 12.0)] {
                let was = d.insert(key.into(), bad).unwrap();
                assert!(made(k, &d).is_err(), "{id} {key} {bad}");
                d.insert(key.into(), was);
            }
        }
    }

    /// Turned: a closed nut M8 is 11.5² x 3.8 + 5.65² x 21.2 less its hole 4² x 16.8 = 910.507, a collar nut M8 11.25² x 6.25 + 6.25² x 3.75
    /// less 4² x 10 = 777.5, a boss M12 50x50 25² x 50 less 6² x 30 = 30170, a threaded end M8 4² x 140 = 2240, all times pi. Flat bars: 15
    /// x 3 x 50 less 3² x 3 pi = 2165.177; 15 x 3 x 94 less 3.5 x 3 x 44 = 3768. Clamp plate: 74 x 30 x 8 + 2 x 9² x 8 pi less 2 x 5² x 16 pi =
    /// 17760 + 496 pi.
    #[test]
    fn weld_on_the_new_kinds_have_the_volume_of_their_figures() {
        let of = |id: &str, size: &str, length: Option<f64>| {
            let k = super::super::kind(id).unwrap();
            made(k, &super::super::dims(k, Some(size), &Dims::new(), length).unwrap()).unwrap()
        };
        let closed = of("nut_closed", "M8", None);
        assert_eq!((closed.foot, closed.inside, closed.thread_from_to), (23.0, true, [0.0, 14.3]));
        is(&closed, 910.507 * PI, [0.0, 25.0], true);
        is(&of("nut_round_collar", "M8", None), 777.5 * PI, [0.0, 10.0], true);
        let boss = of("boss_blind", "M12 50x50", None);
        assert_eq!((boss.foot, boss.thread_from_to), (50.0, [20.0, 50.0]));
        is(&boss, 30170.0 * PI, [0.0, 50.0], true);
        let end = of("stud_weld_end", "M8", None);
        assert_eq!((end.foot, end.thread_from_to), (8.0, [100.0, 140.0]));
        is(&end, 2240.0 * PI, [0.0, 140.0], true);
        is(&of("stud_flat_hole", "15x3", Some(50.0)), 2165.177, [0.0, 50.0], false);
        is(&of("stud_flat_split", "15x3", Some(50.0)), 3768.0, [0.0, 94.0], false);
        is(&of("plate_clamp", "M10 heavy 1", None), 17760.0 + 496.0 * PI, [0.0, 16.0], true);
    }

    /// Flat bar 15 x 3 x 50 less its slot of 5 x 10 and the mouth from there to its side, 5 x 4: 45 x 50 - 3 x 70 = 2040. Barrel nut M8: 11.1²
    /// x 1.4 + 4.7² x 9.5 - 4² x 10.9 = 172.494 + 209.855 - 174.4 = 207.949, times pi. Locking nut M8: 14.7² x 0.8660254 x 6.6 + (5.45² - 4²)
    /// x pi - 4² x 6.6 pi = 1235.1202 - 91.8975 pi. Two tabs M8: 38 x 16 less (4 - pi) x 7.2² at its corners, 3.6 thick, pilot 4.6² x 2, less 4² x 5.6:
    /// 563.500108 x 3.6 + (42.32 - 89.6) pi. The short one, 25 long: 355.500108 x 3.6 the same way. One tab M8: between sides 16 apart of a disc
    /// of 25: 2 x (8 x the root of 12.5² - 8² + 12.5² x asin 8/12.5) = 370.705690, 3.6 thick, less the same 47.28 pi. Plate 150: 150² less
    /// (4 - pi) x 10² at its corners, less four times 5² pi, 20 thick. Corner nut M8: a section of 20 + 20 flat and a bend (5.4² - 1.8²) x pi / 4 =
    /// 20.357520, so 164.357520 x 16.1, and the pilot 4.6² x 2 less 4² x 5.6.
    #[test]
    fn weld_on_the_nuts_of_plate_have_the_volume_of_their_figures() {
        let of = |id: &str, size: &str, length: Option<f64>| {
            let k = super::super::kind(id).unwrap();
            made(k, &super::super::dims(k, Some(size), &Dims::new(), length).unwrap()).unwrap()
        };
        is(&of("stud_flat_slot", "15x3", Some(50.0)), 2040.0, [0.0, 50.0], false);
        is(&of("nut_barrel_round", "M8", None), 207.949 * PI, [0.0, 10.9], true);
        is(&of("nut_hexagon_lock", "M8", None), 1235.1202 - 91.8975 * PI, [-1.0, 6.6], true);
        let less = 47.28 * PI;
        is(&of("nut_tab_double", "M8", None), 563.500_108 * 3.6 - less, [-2.0, 3.6], true);
        is(&of("nut_rect", "M8", None), 355.500_108 * 3.6 - less, [-2.0, 3.6], true);
        is(&of("nut_tab_single", "M8", None), 370.705_690 * 3.6 - less, [-2.0, 3.6], true);
        let four = (22500.0 - (4.0 - PI) * 100.0 - 100.0 * PI) * 20.0;
        is(&of("plate_threaded", "150 M10", None), four, [0.0, 20.0], true);
        is(&of("nut_angle", "M8", None), 164.357_520 * 16.1 - less, [0.0, 25.4], true);
    }

    /// Figures that do not go together are refused: a hole wider than its bar, a slit as wide, bosses past the plate's end, a closed nut
    /// whose hole comes out at its top.
    #[test]
    fn weld_on_figures_of_the_new_kinds_that_do_not_fit_are_refused() {
        for (id, key, bad) in [
            ("stud_flat_hole", "hole", 15.0),
            ("stud_flat_hole", "hole_at", 2.0),
            ("stud_flat_split", "slit", 10.0),
            ("plate_clamp", "apart", 30.0),
            ("plate_clamp", "boss_d", 5.0),
            ("nut_closed", "bore_l", 10.0),
            ("nut_round_collar", "flange_d", 8.0),
            ("stud_flat_slot", "slot_h", 15.0),
            ("stud_flat_slot", "slot_w", 10.0),
            ("nut_tab_double", "corner_r", 5.5),
            ("nut_tab_single", "hole_at", 2.0),
            ("nut_tab_single", "hole_at", 9.0),
            ("nut_angle", "hole_at", 12.0),
            ("plate_threaded", "holes_apart", 145.0),
        ] {
            let k = super::super::kind(id).unwrap();
            let size = k.rows[0].size;
            assert!(made(k, &super::super::dims(k, Some(size), &Dims::new(), None).unwrap()).is_ok(), "{id}");
            assert!(made(k, &super::super::dims(k, Some(size), &dims(&[(key, bad)]), None).unwrap()).is_err(), "{id} {key} {bad}");
        }
    }

    /// Every listed size in every listed length comes to a part, with a thread wherever the size has a pitch.
    #[test]
    fn weld_on_every_listed_size_makes_a_part() {
        for k in kinds() {
            for row in k.rows {
                let lengths: Vec<Option<f64>> = if row.lengths.is_empty() { vec![None] } else { row.lengths.iter().copied().map(Some).collect() };
                for length in lengths {
                    let d = super::super::dims(k, Some(row.size), &Dims::new(), length).unwrap();
                    let m = made(k, &d).unwrap_or_else(|why| panic!("{} {} {length:?}: {why}", k.id, row.size));
                    assert!(m.foot > 0.0 && m.len == length, "{} {}", k.id, row.size);
                    assert_eq!(m.thread.is_some(), d.contains_key("pitch"), "{} {}", k.id, row.size);
                }
            }
        }
    }

    /// Sizes that make no part are refused, and none of them stops the program.
    #[test]
    fn weld_on_sizes_that_make_no_part_are_refused() {
        let k = kind("stud_ps", What::Stud);
        let d = dims(&[("d", 8.0), ("flange_d", 9.0), ("flange_h", 1.1), ("len", 1.0)]);
        assert!(made(&k, &d).is_err(), "shorter than its flange");
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            for what in [What::Stud, What::Pin, What::Nut, What::Screw, What::Tab] {
                let d = dims(&[("d", bad), ("af", 13.0), ("height", 10.0), ("len", 20.0), ("head_d", 12.0), ("head_h", 3.0)]);
                assert!(made(&kind("any", what), &d).is_err());
            }
        }
    }
}

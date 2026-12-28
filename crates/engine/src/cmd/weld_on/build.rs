//! The solids of the weld-on parts: what a part's sizes come to ([`made`]), and its body, built from the
//! commands Standard Parts builds with ([`build`]).
//!
//! Part frame: z = 0 lies on the plate and +z points away from it. What stands in the plate's hole, a nut's
//! pilot or the shank of a screw welded under its head, is below z = 0.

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

/// Where a stud's plain part ends. A listed partially threaded stud has it by its length.
fn plain_part(k: &WeldKind, d: &Dims, dia: f64, total: f64) -> Option<f64> {
    let plain = has(d, "plain")?;
    let listed = |key: &str, v: f64| k.rows.iter().any(|r| r.dims.contains(&("d", dia)) && r.dims.contains(&(key, v)));
    if k.id != "stud_pd" || !listed("plain", plain) {
        return Some(plain);
    }
    let threaded = PD_THREADS.iter().rfind(|(thread, from, _)| *thread == dia && total >= *from);
    Some(threaded.map_or(plain, |(_, _, b)| total - b))
}

fn nut(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let (af, h) = (need(k, d, "af")?, need(k, d, "height")?);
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
    let pilot = pair(d, "pilot_d", "pilot_h");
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
    let (outline, from_to) = if through {
        let mut o = Outline::from(-len);
        o.up(dia, 0.0)?;
        o.up(head, h)?;
        (o, [-len, 0.0])
    } else {
        let mut o = Outline::from(0.0);
        o.up(head, h)?;
        o.up(dia, h + len)?;
        (o, [h, h + len])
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

/// An earth tab: a strip with its foot on the plate and its blade bent up at the foot's end.
fn tab(k: &WeldKind, d: &Dims) -> std::result::Result<Made, String> {
    let [t, foot_w, foot_l, height, tab_w, tab_l] = {
        let of = |key| need(k, d, key);
        [of("t")?, of("foot_w")?, of("foot_l")?, of("height")?, of("tab_w")?, of("tab_l")?]
    };
    if foot_l < t + SAME || height < t + SAME {
        return Err(format!("{}: the foot and the tab must be longer than the sheet is thick ({t} mm)", k.name));
    }
    if tab_w > foot_w + SAME || tab_l > height - t + SAME {
        return Err(format!("{}: the tab ({tab_w} x {tab_l} mm) must fit the strip above the foot ({foot_w} x {} mm)", k.name, height - t));
    }
    if let Some(hole) = has(d, "hole") {
        let at = need(k, d, "hole_at")?;
        if hole > tab_w - SAME || at < hole / 2.0 + SAME || at > tab_l - hole / 2.0 - SAME {
            return Err(format!("{}: a hole of {hole} mm, {at} mm from the end, does not fit the tab ({tab_w} x {tab_l} mm)", k.name));
        }
    }
    Ok(Made {
        solid: Solid::Tab(d.clone()),
        thread: None,
        thread_from_to: [0.0, 0.0],
        inside: false,
        collar: None,
        foot: foot_w.max(foot_l),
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
                drill(s, *dia, [0.0, 0.0, top - deep], [0, 0, 1], deep + CLEAR)?;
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
            drill(s, *bore, [0.0, 0.0, -below], [0, 0, 1], h + below + CLEAR)?;
        }
        Solid::Tab(d) => strip(s, d, body)?,
    }
    match m.thread {
        Some(thread) => cosmetic(s, m, thread),
        None => Ok(()),
    }
}

/// The earth tab: its L drawn from the side and extruded over the foot's width, then the blade cut narrower
/// where the tab is, and its hole.
fn strip(s: &mut Session, d: &Dims, body: Option<&str>) -> Result<()> {
    let of = |key: &str| d.get(key).copied().unwrap_or_default();
    let (t, w, height) = (of("t"), of("foot_w"), of("height"));
    let end = of("foot_l") / 2.0;
    run(s, "sketch.create", json!({"plane": "XZ", "offset": mm(-w / 2.0)}))?;
    let side = [[-end, 0.0], [end, 0.0], [end, height], [end - t, height], [end - t, t], [-end, t]];
    closed_line(s, &side)?;
    run(s, "solid.extrude", json!({"distance": mm(w), "direction": "positive", "operation": "new", "body_name": body}))?;
    let beside = (w - of("tab_w")) / 2.0;
    if beside > SAME {
        for y in [-w / 2.0 - CLEAR, w / 2.0 - beside] {
            run(
                s,
                "solid.box",
                json!({
                    "corner": [end - t - CLEAR, y, height - of("tab_l")],
                    "length": mm(t + 2.0 * CLEAR), "width": mm(beside + CLEAR), "height": mm(of("tab_l") + CLEAR),
                    "operation": "cut",
                }),
            )?;
        }
    }
    if let Some(hole) = has(d, "hole") {
        drill(s, hole, [end - t - CLEAR, 0.0, height - of("hole_at")], [1, 0, 0], t + 2.0 * CLEAR)?;
    }
    Ok(())
}

/// The thread as a note on its face, as Standard Parts has it: one the thread tables do not have is left off.
fn cosmetic(s: &mut Session, m: &Made, (dia, pitch): (f64, f64)) -> Result<()> {
    let Ok(designation) = kernel_threads::write_size(ThreadItem::IsoMetricCoarse, dia, pitch) else { return Ok(()) };
    let ([from, to], r) = (m.thread_from_to, dia / 2.0);
    // The face runs on past the thread where a plain part is as thick as the thread.
    let part_of_face = match &m.solid {
        Solid::Turned { outline, .. } if !m.inside => outline
            .iter()
            .zip(outline.iter().skip(1))
            .any(|(a, b)| (a[0] - r).abs() < SAME && (b[0] - r).abs() < SAME && a[1] < from - SAME && b[1] > from + SAME),
        _ => false,
    };
    let mut p = json!({"face": Vec3::new(r, 0.0, (from + to) / 2.0), "designation": designation});
    if part_of_face {
        p["from"] = json!(Vec3::new(r, 0.0, to));
        p["length"] = json!(mm(to - from));
    }
    let _ = run(s, "solid.thread", p);
    Ok(())
}

fn run(s: &mut Session, id: &str, p: Value) -> Result<Value> {
    s.execute(id, &p)
}

fn mm(v: f64) -> String {
    format!("{v} mm")
}

/// A round hole of the diameter `dia`, from `base` along `axis`.
fn drill(s: &mut Session, dia: f64, base: [f64; 3], axis: [i32; 3], deep: f64) -> Result<()> {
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
    use super::{build, made};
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
        // Hexagon M8: 196 x 0.8660254 x 6.5 = 1103.3164, collar 5.25² x 0.5 pi = 13.78125 pi, thread 4² x 7 pi = 112 pi.
        let d = dims(&[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5), ("pilot_d", 10.5), ("pilot_h", 0.5)]);
        is(&made(&kind("nut_hexagon", What::Nut), &d).unwrap(), 1103.3164 - 98.21875 * PI, [-0.5, 6.5], true);
        // Square M8: 196 x 6.5 = 1274, thread 4² x 6.5 pi = 104 pi.
        let d = dims(&[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5)]);
        is(&made(&kind("nut_square", What::Nut), &d).unwrap(), 1274.0 - 104.0 * PI, [0.0, 6.5], true);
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

    /// Foot 9.3 x 8 x 0.8 = 59.52; blade 10.5 x 8 x 0.8 = 67.2; beside the tab 1.7 x 8 x 0.8 = 10.88 less;
    /// hole 0.825² x 0.8 pi = 1.7106 less: 114.1294.
    #[test]
    fn weld_on_an_earth_tab() {
        let mut d =
            dims(&[("t", 0.8), ("foot_w", 8.0), ("foot_l", 9.3), ("height", 11.3), ("tab_w", 6.3), ("tab_l", 8.0), ("hole", 1.65), ("hole_at", 4.0)]);
        let k = kind("earth_tab", What::Tab);
        is(&made(&k, &d).unwrap(), 114.1294, [0.0, 11.3], false);
        d.insert("tab_w".into(), 9.0);
        assert!(made(&k, &d).is_err(), "a tab wider than its strip");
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

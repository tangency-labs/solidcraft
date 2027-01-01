//! What a hole's stack asks of a fastener's length (#24115): `parts.fastener` with `auto_length`
//! picks the shortest standard length that reaches the thread, and `inspect.fastener_rationalize`
//! checks that a longer screw still fits where one is already seated.
//!
//! The stack is the kernel's: [`solidcraft_feature_holes::hole_stacks_route::hole_stacks`] finds the bores that line up
//! through touching bodies (and the holes in no stack, as a stack of one layer) from the exact
//! faces; this module reads its layers (a seat along the axis, the layers beyond it, the
//! narrowest bore of each) and does bookkeeping on lengths. What is computed here, and how:
//! along-axis distances and the offset of a seat from an axis by
//! [`solidcraft_kernel::affine::distance_along`] (the dot product, from the kernel) and the unit
//! axes square to a hole's axis by [`solidcraft_kernel::affine::frame_axes`]; the offset is
//! then the square root of the sum of the squares of two such distances. The rest is Vec3
//! addition and scaling for sample points, and point classification
//! ([`solidcraft_kernel::Body::classify_points`]) against the exact bodies. No vector method
//! (dot, cross, normalize, distance, angle) is called here.
//!
//! A blind tapped hole is given a bottoming clearance of two thread pitches: the longest screw
//! stops that far short of the floor.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_kernel::affine::distance_along;

use super::{Head, HoleWall, Shape, cone_offset, is_inch, shape, unified};
use crate::params::{bad, bool_, num};
use crate::{Result, Session, Vec3};

/// The largest gap between the layers of one stack the kernel joins (mm): `inspect.hole_stacks`'s.
const TOUCHING: f64 = 0.05;
/// The largest offset between the axes of one line of holes (mm): `inspect.hole_stacks`'s.
const AXIS_TOLERANCE: f64 = 0.1;
/// How far off a stack's axis a seat may sit and still be in the stack (mm).
const OFF_AXIS: f64 = 0.25;
/// How far before its first layer a seat may sit (mm): a washer's thickness, so that a pick on a
/// placed washer's rim, or a placed screw seated on one, finds its stack.
pub(crate) const WASHER_SLACK: f64 = 6.0;
/// The length tolerance (mm): an exact fit such as 5 + 3 + 12 = 20 is not tipped over by rounding.
pub(crate) const LENGTH_EPS: f64 = 1e-6;
/// The bottoming clearance of a blind tapped hole, in thread pitches.
const BOTTOMING_PITCHES: f64 = 2.0;

/// A length in mm as text, to 0.01 and without trailing zeros.
fn mm(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The unit axes square to a hole's axis.
fn square_axes(axis: Vec3) -> Option<[Vec3; 2]> {
    let reference = if axis.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let [x, y] = solidcraft_kernel::affine::frame_axes(axis.into(), reference.into()).ok()?;
    Some([Vec3::from(x), Vec3::from(y)])
}

/// The options of `parts.fastener`'s `auto_length` and its companions.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Opts {
    /// `auto_length`: size the screw from the stack.
    pub auto: bool,
    /// `min_engagement_d`: the thread's engagement, in nominal diameters.
    pub engagement: f64,
    /// `washer_thickness_mm`: washers under the head that are not placed in the model, in mm.
    pub washer: f64,
    /// `offset`: how far the part is moved out of its hole (mm, negative into it). Not read here: the caller sets it.
    pub offset: f64,
    /// `through_bolt`: with no tapped layer, size for a nut and two pitches of protrusion.
    pub through_bolt: bool,
}

impl Opts {
    pub(crate) fn parse(p: &Value, cmd: &str) -> Result<Self> {
        let defaults = Self { auto: false, engagement: 1.5, washer: 0.0, offset: 0.0, through_bolt: false };
        // The companions are read only with `auto_length`: a call without it behaves as before.
        match p.get("auto_length") {
            None | Some(Value::Null) => return Ok(defaults),
            Some(_) if bool_(p, "auto_length") == Some(false) => return Ok(defaults),
            _ => {}
        }
        let flag = |k: &str| match p.get(k) {
            None | Some(Value::Null) => Ok(false),
            Some(_) => bool_(p, k).ok_or_else(|| bad(cmd, format!("`{k}` must be true or false"))),
        };
        let amount = |k: &str, default: f64, positive: bool, max: f64| match p.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(_) => num(p, k)
                .filter(|x| *x <= max && if positive { *x > 0.0 } else { *x >= 0.0 })
                .ok_or_else(|| bad(cmd, format!("`{k}` must be a number {} 0 to {max}", if positive { "above" } else { "from" }))),
        };
        Ok(Self {
            auto: flag("auto_length")?,
            engagement: amount("min_engagement_d", 1.5, true, 10.0)?,
            washer: amount("washer_thickness_mm", 0.0, false, 100.0)?,
            offset: 0.0,
            through_bolt: flag("through_bolt")?,
        })
    }
}

/// One bore of a run: the extent along the run's axis and the narrowest diameter.
#[derive(Clone, Copy, Debug)]
struct Layer {
    t0: f64,
    t1: f64,
    d: f64,
}

/// A line of holes: a stack of two or more bodies, or one hole in no stack.
#[derive(Debug)]
struct Run {
    axis: Vec3,
    start: Vec3,
    layers: Vec<Layer>,
}

/// The assembly's runs of holes, with the bodies to look through.
pub(crate) struct Scene {
    st: Arc<solidcraft_doc::ModelState>,
    /// The bodies that are not standard parts.
    solids: Vec<usize>,
    runs: Vec<Run>,
}

/// A seat in a run.
struct Hit<'a> {
    run: &'a Run,
    /// The shank goes along the run's axis (else against it).
    forward: bool,
    /// The seat's place along the axis, from the run's start.
    t: f64,
}

/// A layer as the shank meets it: mm from the seat, and where its far end is in the world.
#[derive(Clone, Copy, Debug)]
struct Rel {
    t0: f64,
    t1: f64,
    d: f64,
    far: Vec3,
}

/// What the stack under a seat is made of, from the seat along the shank.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fit {
    /// The thickness to clamp (mm from the seat): up to the first tapped layer, or the whole stack.
    pub grip: f64,
    /// A layer narrower than the screw's thread holds it.
    pub tapped: bool,
    /// The stack ends in a floor, this far from the seat (mm); `None`: it opens onto air.
    pub floor: Option<f64>,
    /// Where the last bore ends, mm from the seat.
    pub end: f64,
    /// Where the tapped layer ends, mm from the seat (the last bore's end when no layer is
    /// tapped): the thread holds the screw only from `grip` to here.
    pub tapped_end: f64,
    /// How far the seat is before the first layer (mm): a placed washer's thickness.
    pub gap: f64,
}

fn along(origin: Vec3, direction: Vec3, point: Vec3) -> f64 {
    distance_along(origin.into(), direction.into(), point.into())
}

impl Scene {
    pub(crate) fn new(s: &Session) -> Result<Self> {
        let cmd = "hole stacks";
        let st = s.world_state()?;
        let mut solids = Vec::new();
        let mut bodies = Vec::new();
        for (i, b) in st.bodies.iter().enumerate() {
            if !s.doc.parts.contains_key(&s.doc.model_body_component(b)) {
                solids.push(i);
                bodies.push(b);
            }
        }
        let o = solidcraft_feature_holes::hole_stacks_data::Options {
            touching: TOUCHING,
            axis_tolerance: AXIS_TOLERANCE,
            slots: true,
            diameters: Vec::new(),
        };
        let out = crate::cmd::holes::stacks_of(&s.doc, &st, &bodies, &o).map_err(|e| bad(cmd, e.to_string()))?;
        let mut runs = Vec::new();
        for stack in &out.stacks {
            let mut layers: Vec<Layer> =
                stack.layers.iter().filter(|l| solids.get(l.body).is_some()).map(|l| Layer { t0: l.t[0], t1: l.t[1], d: l.d }).collect();
            layers.sort_by(|a, b| a.t0.total_cmp(&b.t0));
            runs.push(Run { axis: stack.axis, start: stack.start, layers });
        }
        for h in &out.lone {
            if solids.get(h.body).is_some() {
                runs.push(Run { axis: h.axis, start: h.at, layers: vec![Layer { t0: 0.0, t1: h.depth, d: h.d }] });
            }
        }
        drop(bodies);
        Ok(Self { st, solids, runs })
    }

    /// The run a seat at `seat` is in, with a shank going `shank` (a unit direction) into it.
    fn locate(&self, seat: Vec3, shank: Vec3, slack: f64) -> Option<Hit<'_>> {
        // Ranked by: the seat inside the run's extent first, then the shorter gap before it, then
        // the smaller offset from its axis, so a coaxial run that starts ahead of a seat does not
        // win a tie against the one the seat is in.
        let mut best: Option<((bool, f64, f64), Hit<'_>)> = None;
        for run in &self.runs {
            let cos = along(Vec3::ZERO, run.axis, shank);
            if cos.abs() < 1.0 - 1e-4 {
                continue;
            }
            let t = along(run.start, run.axis, seat);
            let Some([ax, ay]) = square_axes(run.axis) else { continue };
            let (u, w) = (along(run.start, ax, seat), along(run.start, ay, seat));
            let off = (u * u + w * w).sqrt();
            let lo = run.layers.iter().map(|l| l.t0).fold(f64::INFINITY, f64::min);
            let hi = run.layers.iter().map(|l| l.t1).fold(f64::NEG_INFINITY, f64::max);
            let forward = cos > 0.0;
            let placed = if forward { t >= lo - slack && t <= hi - 1e-3 } else { t <= hi + slack && t >= lo + 1e-3 };
            let gap = if forward { (lo - t).max(0.0) } else { (t - hi).max(0.0) };
            let rank = (gap > 1e-3, gap, off);
            let better =
                |o: &(bool, f64, f64)| (!rank.0 && o.0) || (rank.0 == o.0 && (rank.1 < o.1 - 1e-6 || (rank.1 <= o.1 + 1e-6 && rank.2 < o.2)));
            if off <= OFF_AXIS && placed && best.as_ref().is_none_or(|(o, _)| better(o)) {
                best = Some((rank, Hit { run, forward, t }));
            }
        }
        best.map(|(_, h)| h)
    }

    /// The layers a shank meets from the seat on, nearest first.
    fn beyond(hit: &Hit<'_>) -> Vec<Rel> {
        let run = hit.run;
        let mut out = Vec::new();
        if hit.forward {
            for l in run.layers.iter().filter(|l| l.t1 > hit.t + 1e-6) {
                out.push(Rel { t0: (l.t0 - hit.t).max(0.0), t1: l.t1 - hit.t, d: l.d, far: run.start + run.axis * l.t1 });
            }
        } else {
            for l in run.layers.iter().rev().filter(|l| l.t0 < hit.t - 1e-6) {
                out.push(Rel { t0: (hit.t - l.t1).max(0.0), t1: hit.t - l.t0, d: l.d, far: run.start + run.axis * l.t0 });
            }
        }
        out
    }

    /// The stack under a seat for a screw of nominal diameter `d`, `shank` going into it; `None`
    /// when no hole of the assembly lies under the seat on that line.
    pub(crate) fn fit(&self, seat: Vec3, shank: Vec3, d: f64, slack: f64) -> Option<Fit> {
        let hit = self.locate(seat, shank, slack)?;
        let layers = Self::beyond(&hit);
        let last = layers.last()?;
        // The far end of the last bore opens onto air, or runs into a floor. Probes just past the
        // wall's end (a flat floor, however thin) and on to a bore diameter beyond (a drill
        // point's apex is within d for any tip angle of 53 degrees or more): open only if all
        // are free of every body of the assembly.
        let dir = if hit.forward { hit.run.axis } else { hit.run.axis * -1.0 };
        let probes: Vec<Vec3> = [0.0, 0.25, 0.5, 0.75, 1.0].iter().map(|f| last.far + dir * (0.05 + last.d * f)).collect();
        let open = self.free_at(&probes);
        let floor = (!open).then_some(last.t1);
        Some(Self::classify(&layers, d, floor))
    }

    /// What the layers under a seat (nearest first, at least one) make of a screw of nominal
    /// diameter `d`, the stack ending in `floor`: the first layer narrower than the thread is the
    /// tapped one, and the engagement it can give ends where that layer ends.
    fn classify(layers: &[Rel], d: f64, floor: Option<f64>) -> Fit {
        let end = layers.last().map_or(0.0, |l| l.t1);
        let gap = layers.first().map_or(0.0, |l| l.t0);
        match layers.iter().find(|l| l.d < d - 1e-3) {
            Some(tapped) => Fit { grip: tapped.t0, tapped: true, floor, end, tapped_end: tapped.t1, gap },
            None => Fit { grip: end, tapped: false, floor, end, tapped_end: end, gap },
        }
    }

    /// Whether every point is outside every body of the assembly (standard parts apart).
    fn free_at(&self, points: &[Vec3]) -> bool {
        self.solids.iter().all(|i| {
            self.st
                .bodies
                .get(*i)
                .is_some_and(|b| b.body.classify_points(points).is_ok_and(|c| c.iter().all(|c| matches!(c, solidcraft_kernel::PointClass::Outside))))
        })
    }

    /// Whether a screw of diameter `d` is free to be longer, between `a` and `b` mm from `from`
    /// along `dir`: samples every millimetre or less along the way (and just short of `b`), each
    /// on the axis and four on the screw's radius, are all outside the assembly's bodies.
    pub(crate) fn free_span(&self, from: Vec3, dir: Vec3, a: f64, b: f64, d: f64) -> bool {
        let Some([x, y]) = square_axes(dir) else { return false };
        let steps = (b - a).max(0.0).ceil().max(1.0) as usize;
        let mut stations: Vec<f64> = (0..steps).map(|i| a + (b - a) * (i as f64 + 0.5) / steps as f64).collect();
        stations.push(b - 0.01);
        let r = d / 2.0;
        let points: Vec<Vec3> = stations
            .into_iter()
            .flat_map(|t| {
                let c = from + dir * t;
                [c, c + x * r, c - x * r, c + y * r, c - y * r]
            })
            .collect();
        self.free_at(&points)
    }
}

/// A placed part's seat (the point its seating plane puts on the axis) and the direction its
/// shank runs in the world: −z of its frame.
pub(crate) fn seat_of(s: &Session, occurrence: u64) -> (Vec3, Vec3) {
    let m = super::world_of(s, occurrence);
    (solidcraft_doc::apply_point(&m, Vec3::ZERO), solidcraft_doc::apply_vector(&m, Vec3::Z) * -1.0)
}

/// A screw's nominal diameter, for the thread test, and its thread pitch.
pub(crate) fn screw_dims(family: &str, size: &str, length: f64) -> Option<(f64, f64)> {
    match shape(family, size, Some(length)) {
        Ok(Shape::Screw { d, pitch, .. }) => Some((d, pitch.or_else(|| unified(size).map(|u| u.2)).unwrap_or(0.15 * d))),
        _ => None,
    }
}

/// A SKU's size with its length, as part numbers write them (`M6x20`).
pub(crate) fn size_label(family: &str, size: &str, length: f64) -> String {
    super::size_with_length(family, size, length)
}

/// What the stack asks of a length (mm).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Need {
    /// The shortest length that does the job.
    pub min: f64,
    /// The longest that fits (a blind floor), when there is one.
    pub max: Option<f64>,
    /// What the length clamps, head side included.
    pub grip: f64,
}

/// Where a screw begins to engage a tapped layer, mm from the seat: where the layer starts or, for a
/// screw moved down past that by its `offset`, where the screw itself starts.
fn engages_from(fit: &Fit, o: &Opts) -> f64 {
    fit.grip.max(-(o.washer + o.offset))
}

/// The thread engagement a tapped fit is sized for (mm): the requested `min_engagement_d`, but no
/// more than the tapped layer holds under the screw (a thin plate between clearance plates is
/// engaged over its own thickness, not over the layers beyond it).
fn engaged(fit: &Fit, d: f64, o: &Opts) -> f64 {
    let wanted = o.engagement * d;
    let held = fit.tapped_end - engages_from(fit, o);
    if held > LENGTH_EPS { wanted.min(held) } else { wanted }
}

/// What a fit asks of a screw: `lead` is the length from the head's top to the seat (a
/// countersunk head sunk in its countersink), `nut` the nut's height.
fn need(fit: &Fit, lead: f64, d: f64, pitch: f64, nut: Option<f64>, o: &Opts) -> std::result::Result<Need, String> {
    let head = lead + o.washer + o.offset;
    if fit.tapped {
        // A blind tapped hole's floor, less the bottoming clearance of two pitches.
        let max = fit.floor.map(|f| f + head - BOTTOMING_PITCHES * pitch);
        let from = engages_from(fit, o);
        if from > fit.grip && from > fit.tapped_end - LENGTH_EPS {
            return Err("the offset puts the screw past the tapped layer".into());
        }
        return Ok(Need { grip: from + head, min: from + head + engaged(fit, d, o), max });
    }
    if fit.floor.is_some() {
        return Err("the stack ends in a blind hole with no thread to hold a screw".into());
    }
    if !o.through_bolt {
        return Err("the stack has no tapped layer: pass `through_bolt: true` to size the screw for a nut".into());
    }
    let nut = nut.ok_or("no nut of this size to size the screw for")?;
    let grip = fit.grip + head;
    Ok(Need { grip, min: grip + nut + 2.0 * pitch, max: None })
}

/// Whether a screw of length `to` fits a blind hole whose floor is `floor` mm from the seat: a
/// tapped hole keeps the bottoming clearance of two pitches.
pub(crate) fn clears_floor(to: f64, floor: f64, tapped: bool, pitch: f64) -> bool {
    to <= floor - if tapped { BOTTOMING_PITCHES * pitch } else { 0.0 } + LENGTH_EPS
}

/// The standard lengths of a family with one, shortest first.
pub(crate) fn lengths_of(family: &str) -> Option<Vec<f64>> {
    let mut l = super::family_lengths(family)?;
    l.sort_by(f64::total_cmp);
    Some(l)
}

/// How a length was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pick {
    /// The shortest standard length that gives the engagement (or clears the nut).
    Fits(f64),
    /// The longest that fits above a blind floor, short of the engagement.
    Short(f64),
    /// The longest standard length, which is still short of the need.
    Long(f64),
    /// None can be used.
    Nothing,
}

pub(crate) fn pick(lengths: &[f64], min: f64, max: Option<f64>, grip: f64) -> Pick {
    let fits = |l: f64| max.is_none_or(|m| l <= m + LENGTH_EPS);
    match lengths.iter().copied().find(|l| *l >= min - LENGTH_EPS) {
        Some(l) if fits(l) => Pick::Fits(l),
        Some(_) => lengths.iter().copied().rfind(|l| fits(*l) && *l > grip + LENGTH_EPS).map_or(Pick::Nothing, Pick::Short),
        None => match lengths.last() {
            Some(l) if fits(*l) => Pick::Long(*l),
            _ => Pick::Nothing,
        },
    }
}

/// The nut that goes on a screw of `family` and `size`: its height.
fn nut_height(family: &str, size: &str) -> Option<f64> {
    let nuts: &[&str] = match family {
        "hex_bolt_gost" | "socket_head_cap_screw_gost" => &["hex_nut_gost"],
        "hex_bolt_din" => &["hex_nut_din"],
        // The hex nuts start at 1/4; the number sizes take a machine screw nut.
        _ if is_inch(family) => &["hex_nut_inch", "machine_screw_nut_inch"],
        _ => &["hex_nut"],
    };
    nuts.iter().find_map(|nut| match shape(nut, size, None) {
        Ok(Shape::Nut { m, .. }) => Some(m),
        _ => None,
    })
}

/// The length `auto_length` found, and what to tell the caller.
pub(super) struct Chosen {
    pub length: Option<f64>,
    pub warnings: Vec<String>,
}

/// The length for the screw of `family` and `size` (`sh`, at its default length) seated at each of
/// `walls`: one length for all (the part is one component), the shortest that serves every hole.
pub(super) fn resolve(s: &Session, o: &Opts, family: &str, size: &str, sh: &Shape, walls: &[&HoleWall]) -> Chosen {
    let mut warnings = Vec::new();
    let done = |length: Option<f64>, warnings: Vec<String>| Chosen { length, warnings };
    let Shape::Screw { d, pitch, head, .. } = *sh else {
        warnings.push(format!("auto_length: a {family}'s length is not chosen from the stack (screws and bolts only)"));
        return done(None, warnings);
    };
    let Some(lengths) = lengths_of(family) else {
        warnings.push(format!("auto_length: {family} has no catalog of lengths"));
        return done(None, warnings);
    };
    if walls.is_empty() {
        warnings.push("auto_length: pass `at` (a hole's rim) to measure its stack".into());
        return done(None, warnings);
    }
    let scene = match Scene::new(s) {
        Ok(scene) => scene,
        Err(e) => {
            warnings.push(format!("auto_length: the stacks could not be measured: {e}"));
            return done(None, warnings);
        }
    };
    let pitch = pitch.or_else(|| unified(size).map(|u| u.2)).unwrap_or(0.15 * d);
    let nut = nut_height(family, size);
    let mut needs: Vec<Need> = Vec::new();
    for (i, wall) in walls.iter().enumerate() {
        let n = i + 1;
        let (Some(axis), Some([e0, e1])) = (wall.axis, wall.ends) else {
            warnings.push(format!("auto_length: pick {n} is not on a hole"));
            continue;
        };
        if !wall.open {
            warnings.push(format!("auto_length: pick {n} is on a hole's floor: pick its open rim"));
            continue;
        }
        // The head sits at the end of the wall the pick is nearest, the shank runs to the other.
        let (near, far) = if along(e0, axis, wall.at).abs() <= along(e1, axis, wall.at).abs() { (e0, e1) } else { (e1, e0) };
        let shank = if along(near, axis, far) >= 0.0 { axis } else { axis * -1.0 };
        let Some(fit) = scene.fit(wall.flat_support.unwrap_or(near), shank, d, WASHER_SLACK) else {
            warnings.push(format!("auto_length: no hole stack found at pick {n}"));
            continue;
        };
        let lead = match head {
            Head::Countersunk { k, .. } => k + cone_offset(head, d, wall.radius),
            _ => 0.0,
        };
        // A pick on a placed washer already counts its thickness as grip.
        let mut here = *o;
        if fit.gap > 1e-3 && o.washer > 0.0 {
            warnings.push(format!("auto_length: pick {n}: washer already placed, washer_thickness_mm ignored"));
            here.washer = 0.0;
        }
        let sized = need(&fit, lead, d, pitch, nut, &here);
        // A blind hole whose floor stops the screw short is already warned of below: no doubling.
        let floor_short = fit.floor.is_some() && sized.as_ref().is_ok_and(|need| need.max.is_some_and(|max| max < need.min - LENGTH_EPS));
        if fit.tapped && !floor_short && engaged(&fit, d, &here) < here.engagement * d - LENGTH_EPS {
            warnings.push(format!(
                "auto_length: pick {n}: the tapped layer leaves {} mm of thread, short of the {} mm of engagement asked: sized for the {} mm it holds",
                mm(fit.tapped_end - engages_from(&fit, &here)),
                mm(here.engagement * d),
                mm(engaged(&fit, d, &here))
            ));
        }
        match sized {
            Ok(need) => needs.push(need),
            Err(why) => warnings.push(format!("auto_length: pick {n}: {why}")),
        }
    }
    if needs.is_empty() {
        warnings.push("auto_length: the length is the default".into());
        return done(None, warnings);
    }
    let min = needs.iter().map(|n| n.min).fold(0.0, f64::max);
    let grip = needs.iter().map(|n| n.grip).fold(0.0, f64::max);
    let max = needs.iter().filter_map(|n| n.max).reduce(f64::min);
    match pick(&lengths, min, max, grip) {
        Pick::Fits(l) => done(Some(l), warnings),
        Pick::Short(l) => {
            warnings.push(format!(
                "auto_length: a blind hole's floor (less the bottoming clearance of two pitches) allows {} mm at most, short of the {} mm that gives the engagement: {} mm engages {} mm less than asked",
                mm(max.unwrap_or(l)),
                mm(min),
                mm(l),
                mm(min - l)
            ));
            done(Some(l), warnings)
        }
        Pick::Long(l) => {
            warnings.push(format!("auto_length: {} mm is longer than the longest standard length ({} mm): using {} mm", mm(min), mm(l), mm(l)));
            done(Some(l), warnings)
        }
        Pick::Nothing => {
            warnings.push(format!(
                "auto_length: no standard length gives {} mm within the hole's {} mm: the length is the default",
                mm(min),
                max.map_or_else(|| "reach".to_string(), mm)
            ));
            done(None, warnings)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn rel(t0: f64, t1: f64, d: f64) -> Rel {
        Rel { t0, t1, d, far: Vec3::ZERO }
    }

    fn opts() -> Opts {
        Opts { auto: true, engagement: 1.5, washer: 0.0, offset: 0.0, through_bolt: false }
    }

    #[test]
    fn a_thin_tapped_plate_between_clearance_plates_is_engaged_over_its_own_thickness() {
        // 5 mm clearance plate, 3 mm tapped plate (M6 core 5 mm), 5 mm clearance plate, open beyond.
        let layers = [rel(0.0, 5.0, 6.6), rel(5.0, 8.0, 5.0), rel(8.0, 13.0, 6.6)];
        let fit = Scene::classify(&layers, 6.0, None);
        assert!(fit.tapped);
        assert!((fit.grip - 5.0).abs() < 1e-9);
        assert!((fit.tapped_end - 8.0).abs() < 1e-9, "the tapped layer ends at 8 mm, not at the last bore's 13 mm");
        assert!((fit.end - 13.0).abs() < 1e-9);
        let need = need(&fit, 0.0, 6.0, 1.0, None, &opts()).unwrap();
        // 1.5 d = 9 mm asked, only 3 mm held: reach the far face of the plate, not 9 mm past the grip.
        assert!((need.min - 8.0).abs() < 1e-9, "{need:?}");
        assert!((need.grip - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_thick_tapped_layer_keeps_the_requested_engagement() {
        let layers = [rel(0.0, 5.0, 6.6), rel(5.0, 25.0, 5.0)];
        let fit = Scene::classify(&layers, 6.0, None);
        assert!((fit.tapped_end - 25.0).abs() < 1e-9);
        let need = need(&fit, 0.0, 6.0, 1.0, None, &opts()).unwrap();
        assert!((need.min - 14.0).abs() < 1e-9, "{need:?}");
    }

    /// A negative offset sinks the screw into its hole (#31199): it engages the tapped layer only from
    /// where it starts, so its length does not count thread above it. An offset that leaves the screw's
    /// start above the layer only shortens it, and one past the layer leaves nothing to hold it.
    #[test]
    fn a_screw_sunk_into_the_tapped_layer_engages_only_from_where_it_starts() {
        let layers = [rel(0.0, 5.0, 6.6), rel(5.0, 23.0, 5.0)];
        let fit = Scene::classify(&layers, 6.0, None);
        // (offset, grip, shortest length): 1.5 d = 9 mm asked, less where 23 mm leaves less.
        for (offset, grip, min) in [(2.0, 7.0, 16.0), (-3.0, 2.0, 11.0), (-5.0, 0.0, 9.0), (-10.0, 0.0, 9.0), (-17.0, 0.0, 6.0)] {
            let need = need(&fit, 0.0, 6.0, 1.0, None, &Opts { offset, ..opts() }).unwrap();
            assert!((need.min - min).abs() < 1e-9 && (need.grip - grip).abs() < 1e-9, "{offset}: {need:?}");
        }
        // A washer lifts the screw, and a countersunk head's 3 mm above the shank stays counted.
        let washer = need(&fit, 3.0, 6.0, 1.0, None, &Opts { offset: -10.0, washer: 2.0, ..opts() }).unwrap();
        assert!((washer.min - 12.0).abs() < 1e-9 && (washer.grip - 3.0).abs() < 1e-9, "{washer:?}");
        assert!(need(&fit, 0.0, 6.0, 1.0, None, &Opts { offset: -23.0, ..opts() }).is_err());
    }

    #[test]
    fn a_stack_without_a_tapped_layer_ends_where_its_last_bore_ends() {
        let layers = [rel(0.0, 5.0, 6.6), rel(5.0, 9.0, 6.6)];
        let fit = Scene::classify(&layers, 6.0, None);
        assert!(!fit.tapped);
        assert!((fit.tapped_end - 9.0).abs() < 1e-9 && (fit.grip - 9.0).abs() < 1e-9);
    }
}

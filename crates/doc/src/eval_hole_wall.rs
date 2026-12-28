//! The least wall a hole was asked to leave (its `min_wall`, #12378): measured on the bodies it is
//! drilled into, before the cut, and said on the hole when there is less. A hole that asks for none
//! costs nothing here.

use super::*;
use cad_geom::hole_wall::{Between, Drilled, Recess, between_holes, drill_shoulder, reach, slanted_gaps};

/// What to say of hole `f`, drilled at `spots` along `dir`, when it leaves less than its `min_wall`
/// beside it, under it or between two of its own holes. `None` when it asks for no wall or leaves
/// enough. A hole that cannot be measured says so, rather than pass for one that was.
pub(super) fn hole_wall_warning(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    spots: &[HoleSpot<'_>],
    dir: Vec3,
    spotted: bool,
) -> Result<Option<String>> {
    let FeatureKind::Hole { min_wall: Some(least), .. } = &f.kind else { return Ok(None) };
    let least = val(vals, least, Kind::Length)?;
    if !(least.is_finite() && least > 0.0) {
        return Err(DocError::Invalid(format!("the least wall must be more than 0 mm, not {} mm", show_mm(least))));
    }
    let not_checked = |why: &str| Ok(Some(format!("the wall round the hole is not checked: {why}")));
    if !spotted {
        return not_checked("the hole cuts bodies of another component");
    }
    // The bodies where the spots are given: as shown, for a hole that is placed in its component.
    let shown = targets_as_shown(st, f, &[])?;
    let targets = hole_targets(&shown, f);
    if targets.iter().any(|b| b.body.is_mesh()) {
        return not_checked("it cuts a mesh body");
    }
    // A wall of the very size asked for is enough: what the measure rounds is not said.
    let under = least * (1.0 - 1e-9) - 1e-7;
    let found = match measured(doc, vals, &shown, f, spots, dir, under, &targets) {
        Ok(found) => found,
        Err(DocError::Kernel(why)) if !matches!(why, kernel::KernelError::Stopped(_)) => return not_checked(&why.to_string()),
        Err(why) => return Err(why),
    };
    Ok(found.words(least, spots.len()))
}

/// The thinnest walls of the holes looked at, where they are under what was asked for.
#[derive(Default)]
struct Walls {
    side: Option<f64>,
    floor: Option<f64>,
    between: Option<f64>,
    /// Whether something may lie too near the bridge layers of a printed counterbore. The room
    /// they are looked at in is the least round one that holds them, so what is nearer than that
    /// is not measured.
    bridge: bool,
    /// Which spots leave too little.
    thin: std::collections::BTreeSet<usize>,
}

impl Walls {
    fn words(&self, least: f64, spots: usize) -> Option<String> {
        let part = |what: &str, open: &str, wall: Option<f64>| {
            wall.map(|w| if w <= 0.0 { open.to_string() } else { format!("{what} is {} mm", show_mm((w * 1e3 + 1e-3).floor() / 1e3)) })
        };
        let parts: Vec<String> = [
            part("the wall beside the hole", "the hole breaks out through its side", self.side),
            part("the floor under the hole", "the hole breaks out through its floor", self.floor),
            part("the wall between two of the holes", "two of the holes run into each other", self.between),
        ]
        .into_iter()
        .flatten()
        .chain(self.bridge.then(|| "something may be nearer to the bridge layers under the counterbore".to_string()))
        .collect();
        // Spots past the ones looked at are said, not passed over, also when the others are fine.
        let unchecked = spots > HOLE_OPENING_SPOTS;
        if parts.is_empty() {
            return unchecked.then(|| format!("only the first {HOLE_OPENING_SPOTS} of {spots} holes are checked for the wall round them"));
        }
        let which = if spots > 1 { format!("{} of {spots} holes: ", self.thin.len()) } else { String::new() };
        let rest = if unchecked { format!(" (only the first {HOLE_OPENING_SPOTS} holes are checked)") } else { String::new() };
        Some(format!("{which}{}, and {} mm was asked for{rest}", parts.join(", "), show_mm(least)))
    }
}

/// Measures the hole at each of `spots` against `targets`, and against the others. `st` is the
/// model the targets are of, where the cut finds the hole's end too.
#[allow(clippy::too_many_arguments)]
fn measured(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    spots: &[HoleSpot<'_>],
    dir: Vec3,
    least: f64,
    targets: &[&ModelBody],
) -> Result<Walls> {
    let mut walls = Walls::default();
    let to_at = hole_to_at(doc, vals, st, f)?;
    let shifts = hole_measure_shifts(doc, vals, st, f, spots, dir)?;
    let mut drilled: Vec<(usize, Vec3, Outline)> = Vec::new();
    for (i, spot) in spots.iter().enumerate().take(HOLE_OPENING_SPOTS) {
        let Some(outline) = hole_outline(doc, vals, st, f, spot.at, dir, to_at.as_ref(), shifts.get(i).copied().unwrap_or(0.0), targets)? else {
            continue;
        };
        for b in targets {
            let measure = |points: &[[f64; 2]]| kernel::hole_wall(&b.body, spot.at, dir, points, outline.through, least);
            let mut wall = measure(outline.widest())?;
            // Too near the round room of its bridge layers: the hole without them tells what is sure.
            if outline.bridged.is_some() && (wall.side.is_some() || wall.floor.is_some()) {
                let sure = measure(&outline.points)?;
                if under(wall.side, sure.side) || under(wall.floor, sure.floor) {
                    walls.bridge = true;
                    walls.thin.insert(i);
                }
                wall = sure;
            }
            for (thinnest, now) in [(&mut walls.side, wall.side), (&mut walls.floor, wall.floor)] {
                if let Some(now) = now {
                    *thinnest = Some(thinnest.map_or(now, |t| t.min(now)));
                    walls.thin.insert(i);
                }
            }
        }
        drilled.push((i, spot.at, outline));
    }
    for (n, (i, a, outline_a)) in drilled.iter().enumerate() {
        for (j, b, outline_b) in drilled.iter().skip(n + 1) {
            let measure = |of_a: &[[f64; 2]], of_b: &[[f64; 2]]| {
                let (a, b) = ((*a, of_a), (*b, of_b));
                shared_wall(targets, &between_holes(dir, a, b), &slanted_gaps(dir, a, b, least), least)
            };
            let mut wall = measure(outline_a.widest(), outline_b.widest())?;
            if wall.is_some() && (outline_a.bridged.is_some() || outline_b.bridged.is_some()) {
                let sure = measure(&outline_a.points, &outline_b.points)?;
                if under(wall, sure) {
                    walls.bridge = true;
                    walls.thin.extend([*i, *j]);
                }
                wall = sure;
            }
            if let Some(wall) = wall {
                walls.between = Some(walls.between.map_or(wall, |t| t.min(wall)));
                walls.thin.extend([*i, *j]);
            }
        }
    }
    Ok(walls)
}

/// Whether the wall `found` is less than `sure`, where there is one.
fn under(found: Option<f64>, sure: Option<f64>) -> bool {
    found.is_some_and(|found| sure.is_none_or(|sure| found < sure - 1e-6))
}

/// The least width under `least` of the `pieces` between two holes, and of the shortest lines
/// between their edges at two depths (`slanted`, the shortest first), that is all in the material
/// of one of `targets`. Holes in separate bodies, or with a gap between them already, share no
/// wall; two plates one over the other each have their own.
fn shared_wall(targets: &[&ModelBody], pieces: &[Between], slanted: &[(f64, [Vec3; 2])], least: f64) -> Result<Option<f64>> {
    let mut found: Option<f64> = None;
    for piece in pieces.iter().filter(|p| p.least([0.0, 1.0]) < least) {
        let [from, to] = piece.middles;
        for t in targets {
            for [a, b] in kernel::solid_along(&t.body, from, to)? {
                // The width at the ends of the part and in between, each looked at just inside it.
                let at = |part: f64| a + (b - a) * part;
                let mut widths = [(0.0, 1e-3), (0.25, 0.25), (0.5, 0.5), (0.75, 0.75), (1.0, 0.999)].map(|(w, line)| (piece.width(at(w)), at(line)));
                widths.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (width, line) in widths {
                    if width >= least || found.is_some_and(|f| f <= width) {
                        break;
                    }
                    if width <= 0.0 || joined(&t.body, piece.across(line))? {
                        found = Some(width);
                        break;
                    }
                }
            }
        }
    }
    for (width, line) in slanted {
        if found.is_some_and(|f| f <= *width) {
            break;
        }
        for t in targets {
            if joined(&t.body, *line)? {
                return Ok(Some(*width));
            }
        }
    }
    Ok(found)
}

/// Whether the whole line between the two points runs in the material of `body`.
fn joined(body: &kernel::Body, [from, to]: [Vec3; 2]) -> Result<bool> {
    // Its ends lie on the walls of the holes: a face there within the body's tolerance is no gap.
    Ok(matches!(kernel::solid_along(body, from, to)?.as_slice(), [[a, b]] if *a < 1e-3 && *b > 0.999))
}

/// A hole as it is measured.
struct Outline {
    /// Its outline ([`cad_geom::hole_wall`]), without the bridge layers of a printed counterbore.
    points: Vec<[f64; 2]>,
    /// The outline with the round room that holds its bridge layers.
    bridged: Option<Vec<[f64; 2]>>,
    /// Whether it comes out of the bodies it cuts.
    through: bool,
}

impl Outline {
    fn widest(&self) -> &[[f64; 2]] {
        self.bridged.as_deref().unwrap_or(&self.points)
    }
}

/// The [`Outline`] of hole `f` at `at`. Its depths are the ones the hole is cut to: to an object,
/// from the hole's own position (`shift` along the axis from the face it enters), or through all of
/// `targets`. Where its axis runs beside them the hole may still cut into their side: it then goes
/// as far as they reach. `None` where they end before it starts.
#[allow(clippy::too_many_arguments)]
fn hole_outline(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    f: &Feature,
    at: Vec3,
    dir: Vec3,
    to: Option<&crate::construct::ObjectAt>,
    shift: f64,
    targets: &[&ModelBody],
) -> Result<Option<Outline>> {
    let FeatureKind::Hole { diameter, depth, hole, far, .. } = &f.kind else { return Ok(None) };
    // The drill its thread comes to now, as the cut takes it.
    let diameter = &hole_diameter(doc, vals, f, diameter)?;
    let length = |e: &crate::Expr| val(vals, e, Kind::Length);
    let half_angle = |e: &crate::Expr| val(vals, e, Kind::Angle).map(|a| a / 2.0);
    let exit = match hole_axis_end(targets, &at, dir) {
        Some(exit) => exit,
        None if far.is_some() => {
            return Err(kernel::KernelError::Invalid("its axis meets no face for the far seat to be measured from".into()).into());
        }
        None => match targets.iter().map(|b| reach(&b.body.outline_bounds(), at, dir)).reduce(f64::max) {
            Some(far) if far > 0.0 => far,
            _ => return Ok(None),
        },
    };
    let depth = match hole_depth_to(st, &at, dir, to, depth)? {
        Some(e) => Some(length(&e)? - if to.is_none() { shift } else { 0.0 }),
        None => None,
    };
    // As the cut's own note of a blind hole deeper than its body (`hole_past_body_note`).
    let blind = depth.filter(|d| *d < exit - 1e-6 * (1.0 + exit));
    // A modelled thread's hole is bored to the thread's own size.
    let drill = length(diameter)? / 2.0;
    let radius = tapped_bore(doc, vals, f, diameter).unwrap_or(drill);
    // The recesses as they are cut: a screw head's grow by the hole's print allowance too.
    let (hole, far) = (&hole_recess(vals, f, hole)?, hole_far_seat(vals, f, far.as_ref())?);
    let mut bridged = None;
    let (near, tip) = match hole {
        HoleKind::Simple => (None, None),
        HoleKind::Drilled { tip_angle } => (None, Some(tip_angle)),
        HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle, bridge } => {
            let (radius, depth) = (length(cb_diameter)? / 2.0, length(cb_depth)? - shift);
            if let Some(layer) = bridge {
                bridged = Some(Recess::Bridged { radius, depth, layer: length(layer)?, half: drill + BRIDGE_CLEARANCE / 2.0 });
            }
            (Some(Recess::Bore { radius, depth }), tip_angle.as_ref())
        }
        HoleKind::Countersink { cs_diameter, cs_angle, tip_angle, head_clearance } => {
            let above = head_clearance.as_ref().map(length).transpose()?.unwrap_or(0.0);
            (Some(Recess::Cone { radius: length(cs_diameter)? / 2.0, half: half_angle(cs_angle)?, above }), tip_angle.as_ref())
        }
    };
    let far = match &far {
        Some(crate::HoleSeat::Counterbore { cb_diameter, cb_depth }) => {
            Some(Recess::Bore { radius: length(cb_diameter)? / 2.0, depth: length(cb_depth)? })
        }
        Some(crate::HoleSeat::Countersink { cs_diameter, cs_angle }) => {
            Some(Recess::Cone { radius: length(cs_diameter)? / 2.0, half: half_angle(cs_angle)?, above: 0.0 })
        }
        None => None,
    };
    // Clear of the faces it goes in and out through, so they are not taken for its walls.
    let clear = targets.iter().map(|b| b.body.tolerance()).fold(1e-5, f64::max) * 10.0;
    let mut end = blind.unwrap_or(exit - clear);
    let tip = if blind.is_some() { tip.map(half_angle).transpose()? } else { None };
    // The drill point stays where the drill's is, and the bore meets it at its own radius, as the
    // cut makes them.
    if let Some(half) = tip.filter(|half| *half > 1e-3 && *half < std::f64::consts::FRAC_PI_2) {
        end = drill_shoulder(end, drill, radius, half);
    }
    let hole = Drilled { radius, start: clear, end, near, far: far.filter(|_| blind.is_none()), tip };
    let points = hole.outline();
    let bridged = bridged.map(|near| Drilled { near: Some(near), ..hole }.outline());
    Ok((points.len() > 1).then_some(Outline { points, bridged, through: blind.is_none() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Holes past the ones looked at are said when every hole looked at is fine, too.
    #[test]
    fn holes_not_looked_at_are_said() {
        assert_eq!(Walls::default().words(2.0, HOLE_OPENING_SPOTS), None);
        let words = Walls::default().words(2.0, HOLE_OPENING_SPOTS + 1).unwrap();
        assert_eq!(words, "only the first 200 of 201 holes are checked for the wall round them");
        let thin = Walls { side: Some(1.0), thin: [3].into(), ..Walls::default() };
        assert!(thin.words(2.0, HOLE_OPENING_SPOTS + 1).unwrap().ends_with("(only the first 200 holes are checked)"));
    }
}

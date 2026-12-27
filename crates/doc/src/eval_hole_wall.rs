//! The least wall a hole was asked to leave (its `min_wall`, #12378): measured on the bodies it is
//! drilled into, before the cut, and said on the hole when there is less. A hole that asks for none
//! costs nothing here.

use super::*;
use cad_geom::hole_wall::{Drilled, Recess, between_holes, reach};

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
    let found = match measured(doc, vals, st, f, spots, dir, under, &targets) {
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

/// Measures the hole at each of `spots` against `targets`, and against the others.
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
    let mut drilled: Vec<(usize, Vec3, Vec<[f64; 2]>)> = Vec::new();
    for (i, spot) in spots.iter().enumerate().take(HOLE_OPENING_SPOTS) {
        let Some((outline, through)) = hole_outline(doc, vals, st, f, spot.at, dir, to_at.as_ref(), shifts.get(i).copied().unwrap_or(0.0), targets)?
        else {
            continue;
        };
        for b in targets {
            let wall = kernel::hole_wall(&b.body, spot.at, dir, &outline, through, least)?;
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
            let Some((wall, middle)) = between_holes(dir, (*a, outline_a), (*b, outline_b)).filter(|(w, _)| *w < least) else { continue };
            // Holes in separate bodies, or with a gap between them already, share no wall.
            let mut solid = false;
            for t in targets {
                solid |= t.body.classify_point(middle)? == kernel::PointClass::Inside;
            }
            if solid {
                walls.between = Some(walls.between.map_or(wall, |t| t.min(wall)));
                walls.thin.extend([*i, *j]);
            }
        }
    }
    Ok(walls)
}

/// The outline ([`cad_geom::hole_wall`]) of hole `f` at `at`, and whether it comes out of the
/// bodies it cuts. Its depths are the ones the hole is cut to: to an object, from the hole's own
/// position (`shift` along the axis from the face it enters), or through all of `targets`. Where
/// its axis runs beside them the hole may still cut into their side: it then goes as far as they
/// reach. `None` where they end before it starts.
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
) -> Result<Option<(Vec<[f64; 2]>, bool)>> {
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
    let radius = tapped_bore(doc, vals, f, diameter).map_or_else(|| length(diameter).map(|d| d / 2.0), Ok)?;
    // The recesses as they are cut: a screw head's grow by the hole's print allowance too.
    let (hole, far) = (&hole_recess(vals, f, hole)?, hole_far_seat(vals, f, far.as_ref())?);
    let (near, tip) = match hole {
        HoleKind::Simple => (None, None),
        HoleKind::Drilled { tip_angle } => (None, Some(tip_angle)),
        HoleKind::Counterbore { cb_diameter, cb_depth, tip_angle, bridge: _ } => {
            (Some(Recess::Bore { radius: length(cb_diameter)? / 2.0, depth: length(cb_depth)? - shift }), tip_angle.as_ref())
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
    let end = blind.unwrap_or(exit - clear);
    let tip = if blind.is_some() { tip.map(half_angle).transpose()? } else { None };
    let outline = Drilled { radius, start: clear, end, near, far: far.filter(|_| blind.is_none()), tip }.outline();
    Ok((outline.len() > 1).then_some((outline, blind.is_none())))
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

//! A requested joint value outside the joint's limits, said in words (#24243): `joint.drive` and
//! `motion.study` used to leave it to the limits to hold the value, or to the later playing of the
//! study, without telling the caller. (Tested with the commands, in `motion_limits_tests.rs`.)

use solidcraft_doc::joints::Joint;

/// A value asked for beyond one of its joint's limits.
pub(crate) struct Beyond {
    /// The name of the value (as `joint.list` gives it): "angle", "distance", ...
    pub(crate) name: &'static str,
    /// What was asked for, in degrees or mm.
    pub(crate) requested: f64,
    /// The limit it is beyond, in degrees or mm.
    pub(crate) limit: f64,
    /// Which limit: "min" or "max".
    pub(crate) end: &'static str,
    /// "°" or " mm", as it follows a number.
    pub(crate) unit: &'static str,
}

impl Beyond {
    /// "120°, above its max limit of 90°".
    pub(crate) fn phrase(&self) -> String {
        let way = if self.end == "max" { "above" } else { "below" };
        format!("{}{}, {way} its {} limit of {}{}", self.requested, self.unit, self.end, self.limit, self.unit)
    }
}

/// Rounded for reading, as the commands' replies give values.
fn shown(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// Whether `requested` (radians for an angle, mm for a length) is beyond value `index`'s limits
/// of `joint`, and how.
pub(crate) fn beyond(joint: &Joint, index: usize, requested: f64) -> Option<Beyond> {
    if !requested.is_finite() {
        return None;
    }
    let (lo, hi) = joint.limits.get(index).copied().flatten().map(|(a, b)| (a.min(b), a.max(b)))?;
    let tolerance = 1e-9 * requested.abs().max(1.0);
    let (end, limit) = if requested > hi + tolerance {
        ("max", hi)
    } else if requested < lo - tolerance {
        ("min", lo)
    } else {
        return None;
    };
    let angle = joint.kind.is_angle(index);
    let degrees = |v: f64| shown(if angle { v.to_degrees() } else { v });
    Some(Beyond {
        name: joint.kind.dofs().get(index).copied().unwrap_or("value"),
        requested: degrees(requested),
        limit: degrees(limit),
        end,
        unit: if angle { "°" } else { " mm" },
    })
}

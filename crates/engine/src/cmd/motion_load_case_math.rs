//! The summaries of `motion.load_case` on plain numbers: the worst instants and the envelope of a
//! series. The mechanics (the cut by Newton-Euler equilibrium, wrenches, the split over a bolt
//! group) are `solidcraft_dynamics::loads`.

use crate::schema::motion_load_case::{ComponentRange, Envelope, InterfacePeaks, Peak, WrenchSample};

fn size(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn peak(sample: &WrenchSample, score: f64) -> Peak {
    Peak { time: sample.time, score, force: sample.force, moment: sample.moment }
}

/// The instants of largest force, largest moment and largest combination of the two (each over
/// its own peak). The first of equal instants wins. `None` for no samples.
pub(super) fn peaks(series: &[WrenchSample]) -> Option<InterfacePeaks> {
    let first = series.first()?;
    let (mut max_force, mut max_moment) = (first, first);
    for s in series {
        if size(s.force) > size(max_force.force) {
            max_force = s;
        }
        if size(s.moment) > size(max_moment.moment) {
            max_moment = s;
        }
    }
    let (f_ref, m_ref) = (size(max_force.force), size(max_moment.moment));
    let score = |s: &WrenchSample| {
        let f = if f_ref > 0.0 { size(s.force) / f_ref } else { 0.0 };
        let m = if m_ref > 0.0 { size(s.moment) / m_ref } else { 0.0 };
        f + m
    };
    let mut combined = first;
    for s in series {
        if score(s) > score(combined) {
            combined = s;
        }
    }
    Some(InterfacePeaks {
        max_force: peak(max_force, size(max_force.force)),
        max_moment: peak(max_moment, size(max_moment.moment)),
        combined: peak(combined, score(combined)),
    })
}

/// The smallest and largest value of a series of `(time, value)`, the first of equal ones winning.
pub(super) fn range(values: impl Iterator<Item = (f64, f64)>) -> Option<ComponentRange> {
    let mut out: Option<ComponentRange> = None;
    for (t, v) in values {
        match out.as_mut() {
            None => out = Some(ComponentRange { min: v, max: v, time_of_min: t, time_of_max: t }),
            Some(r) => {
                if v < r.min {
                    r.min = v;
                    r.time_of_min = t;
                }
                if v > r.max {
                    r.max = v;
                    r.time_of_max = t;
                }
            }
        }
    }
    out
}

/// The min/max envelope of each of the six components. `None` for no samples.
pub(super) fn envelope(series: &[WrenchSample]) -> Option<Envelope> {
    let component = |pick: fn(&WrenchSample) -> f64| range(series.iter().map(|s| (s.time, pick(s))));
    Some(Envelope {
        fx: component(|s| s.force[0])?,
        fy: component(|s| s.force[1])?,
        fz: component(|s| s.force[2])?,
        mx: component(|s| s.moment[0])?,
        my: component(|s| s.moment[1])?,
        mz: component(|s| s.moment[2])?,
    })
}

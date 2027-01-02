//! One local straight extrusion per worker. Only the XY prism is transferable.
//! Its placement, cap and side roles and certificates use the real solved sketch.

use super::*;

pub(super) struct Input {
    region: Region2,
    end: f64,
    rigor: kernel::rigor::Rigor,
}

pub(super) fn candidate(doc: &Document, index: usize) -> bool {
    let Some(i) = index.checked_sub(1) else { return false };
    let Some([source, f]) = doc.features.get(i..=index) else { return false };
    let FeatureKind::Extrude { operation: Operation::NewBody, sketch, extent, thin: None, targets, target_features, .. } = &f.kind else {
        return false;
    };
    if source.id != sketch.0
        || source.component != f.component
        || f.suppressed
        || source.suppressed
        || !targets.is_empty()
        || !target_features.is_empty()
        || f.profile_frame.is_some()
        || extent.direction != crate::Direction::Positive
        || extent.distance2.is_some()
        || extent.start_offset.is_some()
        || extent.to.is_some()
        || extent.from.is_some()
        || extent.to_ref.is_some()
        || extent.from_ref.is_some()
        || extent.through_all
        || extent.to_next
        || extent.taper.is_some()
        || extent.profile_offset.is_some()
        || extent.to2.is_some()
        || extent.to2_ref.is_some()
        || extent.through_all2
        || extent.taper2.is_some()
        || !extent.picked_placements.is_empty()
    {
        return false;
    }
    let FeatureKind::Sketch { plane, sketch: sk } = &source.kind else { return false };
    let local = matches!(plane, PlaneRef::Custom { .. } | PlaneRef::Origin { .. })
        || matches!(plane, PlaneRef::Offset { base, .. } if matches!(base.as_ref(), PlaneRef::Origin { .. }));
    // Bound speculative solving even for independent sketches. No links or free-form
    // curves: the side grouping callback is then always false on the real path too.
    local
        && sk.points.len() <= 256
        && sk.curves.len() <= 128
        && sk.constraints.len() <= 16
        && sk.links.is_empty()
        && sk.wires.is_empty()
        && sk.wire_constraints.is_empty()
        && sk.equations.is_empty()
        && sk.patterns.is_empty()
        && sk.groups.is_empty()
        && sk.offsets.is_empty()
        && sk.freeform_offsets.is_empty()
        && sk.freeform_chain_offsets.is_empty()
        && sk.curves.iter().all(|c| matches!(c.kind, CurveKind::Line { .. } | CurveKind::Circle { .. } | CurveKind::Arc { .. }))
        && sk.constraints.iter().all(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Coincident { .. }))
}

pub(super) fn prepare(doc: &Document, vals: &BTreeMap<String, Value>, index: usize) -> Option<Input> {
    let [source, f] = doc.features.get(index.checked_sub(1)?..=index)? else { return None };
    let FeatureKind::Sketch { plane, sketch } = &source.kind else { return None };
    let FeatureKind::Extrude { profiles, extent, .. } = &f.kind else { return None };
    let end = val(vals, &extent.distance, Kind::Length).ok()?;
    if !end.is_finite() || end <= 0.0 {
        return None;
    }
    extrude_within_reach([0.0, end]).ok()?;
    let mut state = ModelState::default();
    let mut warning = None;
    eval_sketch(doc, vals, source, plane, sketch, &mut state, &mut warning, crate::project::LostNames::Fail).ok()?;
    if warning.is_some() || kernel::watch::cancelled() || crate::progress::cancelled() {
        return None;
    }
    let ss = constructor_profile_in_frame(doc, require_sketch(doc, &state, source.id, "sketch").ok()?, f).ok()?;
    let mut regions = solidcraft_sketch::merge_regions(&select_profiles(&ss, profiles).ok()?);
    if regions.len() != 1 {
        return None;
    }
    Some(Input { region: regions.pop()?, end, rigor: kernel::rigor::rigor() })
}

impl Input {
    pub(super) fn build(&self) -> kernel::Result<Option<Body>> {
        let mut bodies = kernel::extrude_whole_sides(&Plane::XY, std::slice::from_ref(&self.region), 0.0, self.end, &|_, _| false)?;
        Ok(if bodies.len() == 1 { bodies.pop() } else { None })
    }

    pub(super) fn matches(&self, region: &Region2, start: f64, end: f64) -> bool {
        start.to_bits() == 0.0f64.to_bits()
            && end.to_bits() == self.end.to_bits()
            && self.rigor == kernel::rigor::rigor()
            && same_segments(&self.region.outer.segs, &region.outer.segs)
            && self.region.holes.len() == region.holes.len()
            && self.region.holes.iter().zip(&region.holes).all(|(a, b)| same_segments(&a.segs, &b.segs))
            && kernel::api::asked::active().is_none()
            && crate::kernel_stamp::KernelKey::here().is_solidcore()
    }
}

// Segment order, hole order and signed zeros all matter, including arc angles.
fn same_segments(left: &[cad_values::Seg2], right: &[cad_values::Seg2]) -> bool {
    use cad_values::Seg2;
    let bits = |p: Vec2| [p.x.to_bits(), p.y.to_bits()];
    left.len() == right.len()
        && left.iter().zip(right).all(|(a, b)| match (a, b) {
            (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) => bits(*a) == bits(*c) && bits(*b) == bits(*d),
            (Seg2::Arc { center, radius, start, sweep }, Seg2::Arc { center: c, radius: r, start: s, sweep: w }) => {
                bits(*center) == bits(*c) && radius.to_bits() == r.to_bits() && start.to_bits() == s.to_bits() && sweep.to_bits() == w.to_bits()
            }
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrusion_input_checks_signed_zero_and_hole_order() {
        let circle = |radius| Loop2 { segs: vec![cad_values::Seg2::Arc { center: Vec2::ZERO, radius, start: 0.0, sweep: std::f64::consts::TAU }] };
        let region = Region2 { outer: circle(5.0), holes: vec![circle(1.0), circle(2.0)] };
        let input = Input { region: region.clone(), end: 3.0, rigor: kernel::rigor::rigor() };
        assert!(input.matches(&region, 0.0, 3.0));
        assert!(!input.matches(&region, -0.0, 3.0));
        assert!(!input.matches(&region, 0.0, 3.0f64.next_up()));
        let mut other = region.clone();
        other.holes.swap(0, 1);
        assert!(!input.matches(&other, 0.0, 3.0));
        let mut other = region;
        let cad_values::Seg2::Arc { start, .. } = &mut other.holes[1].segs[0] else { panic!("expected an arc") };
        *start = -0.0;
        assert!(!input.matches(&other, 0.0, 3.0));
    }
}

//! The content of a blend's record ([`super::record`]), for the key its proof is kept under
//! ([`crate::geom::certificates`]): every field, each double as its bits.
//!
//! Each kind destructures its whole struct, so a field added to a record does not compile until
//! it is written here. A list is written with its length and an enum with its variant, so two
//! records that differ anywhere write different content. [`super::record`] stays data only and
//! names no kernel type, so this lives beside it.
//!
//! Upstream: none (solidcore's own). Recursion: a support that is itself a blend is walked into,
//! as deep as the record nests (at most [`super::record::RECORD_MAX_DEPTH`] in a record that
//! validates or that the kernel wrote).

use super::record::{
    BlendDefinitionRecord, ChamferRecord, ChamferSizeRecord, ClassInputsRecord, ExactNetRecord,
    ExactRoundRecord, LeaderMapRecord, NurbsCurveRecord, NurbsSurfaceRecord, ParameterMapRecord,
    PlaneSupportRecord, ProceduralBlendRecord, RadiusRecord, RevolutionRecord, SupportRecord,
};
use crate::geom::content::{Content, Digest};

/// Writes numbers whose count is fixed by their type.
fn fixed(d: &mut Digest, xs: &[f64]) {
    for &x in xs {
        d.f64(x);
    }
}

/// Writes control points, their count first.
fn points(d: &mut Digest, points: &[[f64; 3]]) {
    d.usize(points.len());
    for p in points {
        fixed(d, p);
    }
}

/// Writes whether there are weights, then the weights.
fn weights(d: &mut Digest, weights: Option<&[f64]>) {
    d.bool(weights.is_some());
    if let Some(w) = weights {
        d.f64s(w);
    }
}

impl Content for NurbsCurveRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self {
            dim,
            points_3d,
            degree,
            knots,
            points: control,
            weights: w,
        } = self;
        d.u32(*dim);
        d.bool(*points_3d);
        d.u32(*degree);
        d.f64s(knots);
        points(d, control);
        weights(d, w.as_deref());
        Some(())
    }
}

impl Content for NurbsSurfaceRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self {
            u_degree,
            v_degree,
            u_count,
            v_count,
            u_knots,
            v_knots,
            points: control,
            weights: w,
        } = self;
        d.u32(*u_degree);
        d.u32(*v_degree);
        d.u32(*u_count);
        d.u32(*v_count);
        d.f64s(u_knots);
        d.f64s(v_knots);
        points(d, control);
        weights(d, w.as_deref());
        Some(())
    }
}

impl Content for RevolutionRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self {
            origin,
            x_axis,
            y_axis,
            radius,
            semi_angle_deg,
        } = self;
        fixed(d, origin);
        fixed(d, x_axis);
        fixed(d, y_axis);
        d.f64(*radius);
        d.f64(*semi_angle_deg);
        Some(())
    }
}

impl Content for PlaneSupportRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self {
            origin,
            x_axis,
            y_axis,
            uv_scale,
        } = self;
        fixed(d, origin);
        fixed(d, x_axis);
        fixed(d, y_axis);
        fixed(d, uv_scale);
        Some(())
    }
}

impl Content for SupportRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        match self {
            Self::Nurbs {
                kind,
                form,
                revolution,
                plane,
            } => {
                d.tag(1);
                d.tag(*kind as u64);
                form.content(d)?;
                revolution.content(d)?;
                plane.content(d)
            }
            Self::Blend(blend) => {
                d.tag(2);
                blend.content(d)
            }
        }
    }
}

impl Content for RadiusRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        match self {
            Self::Constant { offsets } => {
                d.tag(1);
                fixed(d, offsets);
            }
            Self::Law(law) => {
                d.tag(2);
                law.content(d)?;
            }
            Self::Edge => d.tag(3),
            Self::EqualSetback => d.tag(4),
        }
        Some(())
    }
}

impl Content for ChamferRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self { size, wedge, kind } = self;
        match size {
            ChamferSizeRecord::Distances(distances) => {
                d.tag(1);
                fixed(d, distances);
            }
            ChamferSizeRecord::DistanceAngle { distance, angle } => {
                d.tag(2);
                d.f64(*distance);
                d.f64(*angle);
            }
            ChamferSizeRecord::Chord(chord) => {
                d.tag(3);
                d.f64(*chord);
            }
        }
        d.f64(*wedge);
        d.tag(*kind as u64);
        Some(())
    }
}

impl Content for ParameterMapRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self { a, b, swapped } = self;
        fixed(d, a);
        fixed(d, b);
        d.bool(*swapped);
        Some(())
    }
}

impl Content for BlendDefinitionRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self {
            supports: [first, second],
            sides,
            radius,
            order,
            thumbweight,
            leader,
            seeds: [first_seed, second_seed],
            bound,
            map,
            chamfer,
        } = self;
        first.content(d)?;
        second.content(d)?;
        fixed(d, sides);
        radius.content(d)?;
        d.u32(*order);
        d.f64(*thumbweight);
        leader.content(d)?;
        first_seed.content(d)?;
        second_seed.content(d)?;
        d.f64(*bound);
        map.content(d)?;
        chamfer.content(d)
    }
}

impl Content for ProceduralBlendRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self { definition, net } = self;
        definition.content(d)?;
        net.content(d)
    }
}

impl Content for ClassInputsRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self {
            uv: [first, second],
            offsets,
            centre,
            tol,
            ball_on_collapsed,
            radii_can_change,
        } = self;
        fixed(d, first);
        fixed(d, second);
        fixed(d, offsets);
        fixed(d, centre);
        d.f64(*tol);
        d.bool(*ball_on_collapsed);
        d.bool(*radii_can_change);
        Some(())
    }
}

impl Content for LeaderMapRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self { a, b, along_v } = self;
        d.f64(*a);
        d.f64(*b);
        d.bool(*along_v);
        Some(())
    }
}

impl Content for ExactNetRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self { kind, form } = self;
        d.tag(*kind as u64);
        form.content(d)
    }
}

impl Content for ExactRoundRecord {
    fn content(&self, d: &mut Digest) -> Option<()> {
        let Self {
            class,
            supports: [first, second],
            radius,
            order,
            leader,
            inputs,
            chamfer,
            leader_map,
            net,
        } = self;
        d.tag(*class as u64);
        first.content(d)?;
        second.content(d)?;
        d.f64(*radius);
        d.u32(*order);
        leader.content(d)?;
        inputs.content(d)?;
        chamfer.content(d)?;
        leader_map.content(d)?;
        net.content(d)
    }
}

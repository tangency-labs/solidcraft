//! A sketch on a curved face: the face it is attached to, the chart its (u, v) live in, and
//! the sketch itself.

use serde::{Deserialize, Serialize};

use crate::config::ConfigFaceTarget;

/// The chart a surface sketch is stored in: the surface's STEP (u, v) origin and two
/// metric-orthonormal axes, with the tolerance the chart was built at. The face's trim stays in
/// the face's own (u, v); the chart is the canonical metric space the sketch solves in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceChart {
    /// The origin in the surface's (u, v).
    pub origin: [f64; 2],
    /// The chart u axis in the surface's (u, v).
    pub u_axis: [f64; 2],
    /// The chart v axis in the surface's (u, v).
    pub v_axis: [f64; 2],
    /// The tolerance the chart was built at, in millimetres.
    pub tolerance: f64,
}

impl SurfaceChart {
    /// Whether every number is finite and the tolerance is positive.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.origin.iter().chain(&self.u_axis).chain(&self.v_axis).all(|v| v.is_finite()) && self.tolerance.is_finite() && self.tolerance > 0.0
    }
}

/// A sketch attached to a curved face: the face certificate and the chart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceRef {
    /// The face the sketch follows.
    pub target: ConfigFaceTarget,
    /// The chart its (u, v) live in.
    pub chart: SurfaceChart,
}

// The surface reference is not walked yet: its target and chart hold no design expressions or
// sketch references for the walks to visit. The attachment pass replaces this.
impl crate::walk::Walk for SurfaceRef {}

impl SurfaceRef {
    /// Whether the target and the chart are valid.
    ///
    /// # Errors
    ///
    /// The target's own validation, or a chart that is not finite or has no positive tolerance.
    pub fn validate(&self) -> crate::Result<()> {
        self.target.validate()?;
        if !self.chart.is_valid() {
            return Err(crate::DocError::Invalid("invalid surface chart".into()));
        }
        Ok(())
    }
}

impl crate::Document {
    /// A new, empty sketch on face `face` of `body`, in the chart at `pick` (a point on that
    /// face, in millimetres): the saved reference a sketch on a curved face needs, created from
    /// the live body rather than stored by hand.
    ///
    /// # Errors
    ///
    /// The face's chart (a pick off the face, a singular point, a surface the evaluator does not
    /// take), the face's certificate, or the document's own feature rules.
    pub fn add_surface_sketch(&mut self, body: &crate::ModelBody, face: usize, pick: [f64; 3], name: Option<&str>) -> crate::Result<u64> {
        // The chart tolerance a sketch is drawn and solved at.
        const TOLERANCE: f64 = 1e-6;
        let record = body.body.record();
        // The pick is a click on the display mesh, not an exact point of the surface: it is
        // projected onto the face with a tolerance of the body's own size, and the chart is then
        // stored at the sketch tolerance, with its origin exactly on the surface.
        let locate = (body.body.size() * 5e-2).clamp(1e-3, 0.5);
        let found = crate::kernel::surface_chart::SurfaceChart::build(record, face, pick, locate)
            .map_err(|error| crate::DocError::Invalid(format!("no chart on that face: {error}")))?;
        let axes = *found.chart();
        let chart = crate::kernel::surface_chart::SurfaceChart::from_axes(record, face, axes.origin, axes.u_axis, axes.v_axis, TOLERANCE)
            .map_err(|error| crate::DocError::Invalid(format!("no chart on that face: {error}")))?;
        let origin = chart.point(0.0, 0.0).unwrap_or(pick);
        let target = self.strong_face_target(body, face, crate::kernel::api::Vec3::new(origin[0], origin[1], origin[2]))?;
        let surface =
            SurfaceRef { target, chart: SurfaceChart { origin: axes.origin, u_axis: axes.u_axis, v_axis: axes.v_axis, tolerance: TOLERANCE } };
        self.add_feature(crate::document::FeatureKind::SurfaceSketch { surface, sketch: solidcraft_sketch::Sketch::new() }, name)
    }
}

/// Where a saved surface reference points now, against an evaluated model.
pub enum SurfaceAttachment<'a> {
    /// The face is found and its chart rebuilt from the saved axes: the chart its sketch was
    /// drawn in.
    Healthy {
        /// The face, as an index in the attached body.
        face: usize,
        /// The chart, on the attached body's own record.
        chart: Box<crate::kernel::surface_chart::SurfaceChart<'a>>,
    },
    /// The face is gone, or no longer carries this chart: why, for the user.
    Lost {
        /// The words to show.
        message: String,
    },
}

impl crate::Document {
    /// Where `surface` points now against `state`: the chart its sketch solves in, or why the face
    /// it was drawn on is no longer there. A face split into pieces resolves to the first piece.
    #[must_use]
    pub fn surface_attachment<'a>(&self, surface: &SurfaceRef, state: &'a crate::ModelState) -> SurfaceAttachment<'a> {
        let lost = |message: String| SurfaceAttachment::Lost { message };
        let Some(body) = state.body(&surface.target.body) else {
            return lost(format!("attached body `{}` no longer exists", surface.target.body));
        };
        if !surface.chart.is_valid() {
            return lost("the sketch's chart is not a valid frame".into());
        }
        let (indices, _note) = match self.anchored_face_indices(state, body, &surface.target) {
            Ok(found) => found,
            Err(error) => return lost(error.to_string()),
        };
        let Some(&face) = indices.first() else {
            return lost("attached face no longer exists".into());
        };
        let chart = &surface.chart;
        match crate::kernel::surface_chart::SurfaceChart::from_axes(
            body.body.record(),
            face,
            chart.origin,
            chart.u_axis,
            chart.v_axis,
            chart.tolerance,
        ) {
            Ok(chart) => SurfaceAttachment::Healthy { face, chart: Box::new(chart) },
            Err(error) => lost(format!("the attached face no longer carries this chart: {error}")),
        }
    }
}

/// A sketch on a curved face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceSketch {
    /// The face and chart.
    pub surface: SurfaceRef,
    /// The sketch's points, curves and constraints.
    pub sketch: solidcraft_sketch::Sketch,
}

impl SurfaceSketch {
    /// Whether the reference is valid.
    ///
    /// # Errors
    ///
    /// The surface reference's validation.
    pub fn validate(&self) -> crate::Result<()> {
        self.surface.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart() -> SurfaceChart {
        SurfaceChart { origin: [0.3, 1.2], u_axis: [0.6, 0.8], v_axis: [-0.8, 0.6], tolerance: 1e-6 }
    }

    #[test]
    fn a_surface_chart_round_trips_and_validates() {
        let chart = chart();
        let text = serde_json::to_string(&chart).expect("json");
        let back: SurfaceChart = serde_json::from_str(&text).expect("back");
        assert_eq!(back, chart);
        assert!(chart.is_valid());
    }

    #[test]
    fn a_non_finite_chart_is_refused() {
        let mut chart = chart();
        chart.u_axis[0] = f64::NAN;
        assert!(!chart.is_valid());
    }

    /// A sphere's chart covers its whole skin and its inverse round-trips everywhere: a click
    /// anywhere on the ball is a chart point, not only along the meridian it was picked on. Its
    /// seam, in chart millimetres, is the circumference — not the surface parameter's period,
    /// which is what a caller must step by (`chart_period`).
    #[test]
    fn a_sphere_chart_round_trips_over_its_whole_skin() {
        use crate::document::{FeatureKind, Operation};
        use crate::kernel::api::Vec3;
        let mut doc = crate::Document::new("p");
        doc.add_feature(FeatureKind::Sphere { center: crate::point_expr(Vec3::ZERO), radius: "5".into(), operation: Operation::NewBody }, None)
            .expect("a sphere feature");
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = state.bodies.first().expect("a body");
        let record = body.body.record();
        let face = (0..record.faces.len())
            .find(|&f| matches!(crate::kernel::face_surface(&body.body, f), Some(crate::kernel::FaceSurface::Sphere { .. })))
            .expect("a sphere face");
        let built = crate::kernel::surface_chart::SurfaceChart::build(record, face, [5.0, 0.0, 0.0], 1e-6).expect("a chart");
        // The seam step the chart reports must be the chart distance that wraps: a point one
        // period along x is the same point on the skin (which parameter it follows, and how the
        // origin's axes lean, decides the number — not the circumference alone).
        let period = built.chart_period()[0].expect("the sphere wraps in x");
        let a = built.point(0.0, 1.0).expect("a point");
        let b = built.point(period, 1.0).expect("the same point, one seam along");
        let gap = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        assert!(gap < 1e-6, "a seam of {period} mm moves the point {gap} mm: {a:?} {b:?}");
        for i in 0..12 {
            for j in 0..4 {
                let (u, v) = (i as f64 * 2.5, j as f64 * 2.5);
                let p = built.point(u, v).expect("a point on the sphere");
                let Some([x, y]) = built.lower_point(p).ok() else { continue };
                // The inverse may hand back a preimage outside the surface's own (u, v) range
                // (the far side of the skin); the cursor refuses such a point rather than
                // guessing an image, so only the in-domain ones are held to a round trip here.
                if !built.in_domain(x, y) {
                    continue;
                }
                let back = built.point(x, y).expect("a lowered point");
                let err = ((back[0] - p[0]).powi(2) + (back[1] - p[1]).powi(2) + (back[2] - p[2]).powi(2)).sqrt();
                assert!(err < 1e-6, "{u} {v}: {p:?} -> {back:?}");
                assert_eq!(built.region(x, y), crate::kernel::surface_chart::Region::OnFace);
            }
        }
    }

    /// The saved chart is found again on the body: the same chart coordinates mean the same point
    /// and the same region, and a body that is gone is Lost rather than a stale chart.
    #[test]
    fn a_saved_chart_is_found_again_and_its_sketch_solves_in_it() {
        use crate::document::{FeatureKind, Operation};
        use crate::kernel::api::Vec3;

        let mut doc = crate::Document::new("p");
        doc.add_feature(
            FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "5".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .expect("a cylinder feature");
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let body = state.bodies.first().expect("a body");
        let record = body.body.record();
        let face = (0..record.faces.len())
            .find(|&f| matches!(crate::kernel::face_surface(&body.body, f), Some(crate::kernel::FaceSurface::Cylinder { .. })))
            .expect("a cylinder wall");
        // A point on the wall of a radius-5, height-10 cylinder standing at the origin.
        let pick = [5.0, 0.0, 5.0];
        let built = crate::kernel::surface_chart::SurfaceChart::build(record, face, pick, 1e-6).expect("a chart");
        let axes = *built.chart();
        let target = doc.strong_face_target(body, face, Vec3::new(pick[0], pick[1], pick[2])).expect("a face target");
        let saved = SurfaceRef { target, chart: SurfaceChart { origin: axes.origin, u_axis: axes.u_axis, v_axis: axes.v_axis, tolerance: 1e-6 } };
        let SurfaceAttachment::Healthy { face: found, chart } = doc.surface_attachment(&saved, &state) else { panic!("the saved chart was lost") };
        assert_eq!(found, face);
        for (x, y) in [(0.0, 0.0), (1.0, 0.5), (-2.0, 0.25)] {
            let a = chart.point(x, y).expect("a point");
            let b = built.point(x, y).expect("a point");
            assert!((a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12 && (a[2] - b[2]).abs() < 1e-12, "{a:?} vs {b:?}");
            assert_eq!(chart.region(x, y), built.region(x, y));
        }
        let mut stale = saved.clone();
        stale.target.body = "Body9".into();
        assert!(matches!(doc.surface_attachment(&stale, &state), SurfaceAttachment::Lost { .. }));

        // A sketch on that wall solves in the chart and lifts to millimetres on the cylinder.
        let mut sketch = solidcraft_sketch::Sketch::new();
        let a = sketch.add_point(crate::kernel::api::Vec2::new(0.0, 0.0), Some("a")).expect("a point");
        let b = sketch.add_point(crate::kernel::api::Vec2::new(3.0, 1.0), Some("b")).expect("a point");
        sketch.add_line_pts(a, b, Some("l")).expect("a line");
        doc.add_feature(FeatureKind::SurfaceSketch { surface: saved, sketch }, None).expect("a surface sketch feature");
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let state = model.state();
        let solved = state.surface_sketches.first().expect("a solved surface sketch");
        assert!(solved.report.solved(), "{:?}", solved.report.status);
        let line = solved.lines.first().expect("a lifted line");
        // A chart-straight segment is not a straight surface curve: the lift must be split along
        // the face, or the drawn line is a chord through the body (two points, both on the wall).
        assert!(line.len() > 2, "a chord, not a curve on the face: {line:?}");
        for point in line {
            let radius = (point[0] * point[0] + point[1] * point[1]).sqrt();
            assert!((radius - 5.0).abs() < 1e-6, "not on the wall: {point:?}");
        }
    }
}

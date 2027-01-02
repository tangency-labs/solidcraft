//! How finely the viewport tessellates curved faces and edges (Preferences ▸ Graphics ▸ Display
//! quality). A viewing preference, not design data: it only picks the tolerances of the display
//! plan ([`crate::ModelBody::display_plan`]) the viewport draws. The reference mesh the model
//! reads (picks, holes, measuring) and exports keep their own tolerances.

use cad_geom::det::DetMath;
use std::sync::atomic::{AtomicU8, Ordering};

/// A display quality level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DisplayQuality {
    Coarse,
    #[default]
    Normal,
    Fine,
    Ultra,
}

impl DisplayQuality {
    pub const ALL: [DisplayQuality; 4] = [DisplayQuality::Coarse, DisplayQuality::Normal, DisplayQuality::Fine, DisplayQuality::Ultra];

    /// The id kept in the settings file.
    pub fn id(self) -> &'static str {
        match self {
            DisplayQuality::Coarse => "coarse",
            DisplayQuality::Normal => "normal",
            DisplayQuality::Fine => "fine",
            DisplayQuality::Ultra => "ultra",
        }
    }

    pub fn parse(id: &str) -> Option<DisplayQuality> {
        Self::ALL.into_iter().find(|q| q.id() == id)
    }

    /// Position in [`DisplayQuality::ALL`] (indexes the per-level display caches).
    pub fn index(self) -> usize {
        self as usize
    }

    /// Chord tolerance as a fraction of the body's size: the largest gap allowed between a
    /// facet and its surface.
    pub fn chord_fraction(self) -> f64 {
        match self {
            DisplayQuality::Coarse => 3e-3,
            DisplayQuality::Normal => 1e-3,
            DisplayQuality::Fine => 3e-4,
            DisplayQuality::Ultra => 1e-4,
        }
    }

    /// Smallest chord tolerance (mm), so a tiny body does not mesh down to nothing.
    pub fn min_chord(self) -> f64 {
        match self {
            DisplayQuality::Coarse => 3e-3,
            DisplayQuality::Normal => 1e-3,
            DisplayQuality::Fine => 3e-4,
            DisplayQuality::Ultra => 1e-4,
        }
    }

    /// Most a facet of a curved face or edge may turn (radians), so a small radius on a large
    /// body still looks round.
    pub fn angle(self) -> f64 {
        let deg: f64 = match self {
            DisplayQuality::Coarse => 30.0,
            DisplayQuality::Normal => 20.0,
            DisplayQuality::Fine => 12.0,
            DisplayQuality::Ultra => 7.0,
        };
        deg.to_radians()
    }

    /// The chord tolerance (mm) for a body of this size.
    pub fn chord(self, size: f64) -> f64 {
        let size = if size.is_finite() && size > 0.0 { size } else { 0.0 };
        (size * self.chord_fraction()).max(self.min_chord())
    }
}

/// Most refinement steps view-dependent display refinement takes past the chosen level (#1320):
/// each halves the chord tolerance, so the finest is 1/16 of the chosen level's.
pub const MAX_REFINE: u8 = 4;

/// Screen-space error (physical pixels) above which a body is refined: a facet's sag shows.
pub const REFINE_PX: f64 = 1.0;
/// Error a refinement aims for (below [`REFINE_PX`], so a body just refined is not refined again
/// at the next small zoom step).
pub const TARGET_PX: f64 = 0.75;
/// Error below which a refined body steps back toward the chosen level. A refinement lands
/// between half [`TARGET_PX`] and [`TARGET_PX`], and a step back between this and twice this, so
/// zooming out or in by up to 2× from either never flips the level back.
pub const COARSEN_PX: f64 = 0.175;

impl DisplayQuality {
    /// Chord tolerance (mm) of a body of this size refined `k` steps past this level: halved
    /// per step.
    pub fn refined_chord(self, size: f64, k: u8) -> f64 {
        self.chord(size) / f64::from(1u32 << k.min(MAX_REFINE))
    }

    /// Facet angle (radians) `k` steps past this level: an arc's sag goes with the square of its
    /// angle, so the angle shrinks by √2 per step, keeping pace with the chord.
    pub fn refined_angle(self, k: u8) -> f64 {
        self.angle() / std::f64::consts::SQRT_2.det_powi(i32::from(k.min(MAX_REFINE)))
    }

    /// Both, for the display plan of a body of this size.
    pub fn refined_tolerance(self, size: f64, k: u8) -> solidcraft_kernel::MeshTolerance {
        solidcraft_kernel::MeshTolerance { chord: self.refined_chord(size, k), angle: Some(self.refined_angle(k)) }
    }
}

/// The refinement step a body should be drawn at (0: the chosen level), from `err_px`: the
/// screen-space error of the chosen level, its chord tolerance in physical pixels where the body
/// is nearest the eye (0 for a body off screen or too small to matter). `current` is the step
/// drawn now; steps halve the error. A body is refined once its error passes [`REFINE_PX`], to the
/// first step under [`TARGET_PX`], and steps back only once the error falls under [`COARSEN_PX`],
/// to the coarsest step that stays under twice that: the band between keeps an orbit or a small
/// zoom from flipping levels. Never past `max` (at most [`MAX_REFINE`]).
pub fn refinement_for(err_px: f64, current: u8, max: u8) -> u8 {
    let max = max.min(MAX_REFINE);
    let current = current.min(max);
    if !(err_px.is_finite() && err_px > 0.0) {
        return 0;
    }
    let err = |k: u8| err_px / f64::from(1u32 << k);
    if err(current) > REFINE_PX {
        (current..=max).find(|&k| err(k) <= TARGET_PX).unwrap_or(max)
    } else if err(current) < COARSEN_PX {
        (0..=current).find(|&k| err(k) <= 2.0 * COARSEN_PX).unwrap_or(current)
    } else {
        current
    }
}

/// Largest error (pixels) a rendered picture aims to draw a curve with: under a pixel, so a facet's
/// sag does not show, and finer than the viewport settles for ([`REFINE_PX`]).
pub const PICTURE_PX: f64 = 0.5;

/// Finest step of [`picture_step`].
pub const MAX_PICTURE_STEP: u8 = 2 * MAX_REFINE;

/// The level and refinement a body is meshed at in a rendered picture, `step` steps finer than its
/// reference mesh (step 0, [`DisplayQuality::Normal`]). The first steps are Normal's refinements,
/// the rest Ultra's, so the last is the finest the viewport ever draws, whatever display quality is
/// chosen there: a picture does not depend on that preference.
pub fn picture_step(step: u8) -> (DisplayQuality, u8) {
    let step = step.min(MAX_PICTURE_STEP);
    if step <= MAX_REFINE { (DisplayQuality::Normal, step) } else { (DisplayQuality::Ultra, step - MAX_REFINE) }
}

/// The first [`picture_step`] that draws a body of `size` within [`PICTURE_PX`] where a millimetre
/// takes `px_per_mm` pixels, or the finest one. 0 for a body out of the picture (`px_per_mm` 0).
pub fn picture_refinement(size: f64, px_per_mm: f64) -> u8 {
    if !(px_per_mm.is_finite() && px_per_mm > 0.0) {
        return 0;
    }
    let within = |step: &u8| {
        let (q, k) = picture_step(*step);
        q.refined_chord(size, k) * px_per_mm <= PICTURE_PX
    };
    (0..=MAX_PICTURE_STEP).find(within).unwrap_or(MAX_PICTURE_STEP)
}

/// Most times the triangles of its reference mesh a body of `size` has at `step` of
/// [`picture_step`]: on a surface curved both ways they grow as the chord tolerance shrinks, and
/// slower on one curved one way.
pub fn picture_growth(size: f64, step: u8) -> f64 {
    let (q, k) = picture_step(step);
    DisplayQuality::Normal.refined_chord(size, 0) / q.refined_chord(size, k)
}

static CURRENT: AtomicU8 = AtomicU8::new(1);

/// The level the viewport draws at (process-wide; set from the preferences).
pub fn current() -> DisplayQuality {
    DisplayQuality::ALL.get(CURRENT.load(Ordering::Relaxed) as usize).copied().unwrap_or_default()
}

/// Set the level the viewport draws at. Bodies keep a display plan per level, so switching back
/// is instant and nothing is re-evaluated.
pub fn set_current(q: DisplayQuality) {
    CURRENT.store(q.index() as u8, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::api::DisplayPlan as _;

    #[test]
    fn normal_is_the_application_tolerance_and_levels_get_finer() {
        let n = DisplayQuality::Normal;
        assert_eq!(n.chord(200.0), 0.2);
        assert_eq!(n.chord(0.5), 1e-3);
        assert!((n.angle() - solidcraft_kernel::DISPLAY_ANGLE).abs() < 1e-12);
        for w in DisplayQuality::ALL.windows(2) {
            assert!(w[1].chord(100.0) < w[0].chord(100.0) && w[1].angle() < w[0].angle());
        }
        for q in DisplayQuality::ALL {
            assert_eq!(DisplayQuality::parse(q.id()), Some(q));
            assert_eq!(DisplayQuality::ALL[q.index()], q);
        }
    }

    /// A long body's chord is a share of its length, so a picture close to it needs finer steps
    /// (#39249). Worked by hand for 600 mm: 0.6 mm chord, halved per step to 0.0375 mm, then Ultra's
    /// 0.06 mm halved to 0.03, 0.015, 0.0075 and 0.00375 mm.
    #[test]
    fn a_picture_takes_the_first_step_within_half_a_pixel() {
        assert_eq!(picture_refinement(600.0, 0.5), 0, "0.3 px as it is");
        assert_eq!(picture_refinement(600.0, 1.0), 1, "0.6 px, then 0.3 px");
        assert_eq!(picture_refinement(600.0, 15.0), 5, "0.56 px at step 4, 0.45 px at step 5");
        assert_eq!(picture_refinement(600.0, 1e6), MAX_PICTURE_STEP, "never past the finest");
        assert_eq!(picture_refinement(60.0, 1.0), 0, "a tenth of the length, a tenth of the chord");
        for none in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(picture_refinement(600.0, none), 0);
        }
        let tolerance = |step| {
            let (q, k) = picture_step(step);
            (q.refined_chord(600.0, k), q.refined_angle(k))
        };
        for step in 0..MAX_PICTURE_STEP {
            let (now, next) = (tolerance(step), tolerance(step + 1));
            assert!(next.0 < now.0 && next.1 < now.1, "step {step}: {now:?} then {next:?}");
        }
        assert_eq!(picture_step(MAX_PICTURE_STEP), (DisplayQuality::Ultra, MAX_REFINE), "the finest the viewport draws");
        // The step from Normal's finest to Ultra's first is a fifth of a chord, not half of one.
        for (step, times) in (0..=MAX_PICTURE_STEP).zip([1.0, 2.0, 4.0, 8.0, 16.0, 20.0, 40.0, 80.0, 160.0]) {
            assert!((picture_growth(600.0, step) - times).abs() < 1e-9 * times, "step {step}");
        }
    }

    /// Normal quality, and the reference mesh, plan at exactly the kernel's display tolerance: an
    /// imported part's check plans it there and keeps the plan, which both then take
    /// ([`solidcraft_kernel::Body::keeping_plans`]). A tolerance a bit off would plan it again.
    #[test]
    fn normal_and_the_reference_mesh_take_the_kernels_display_tolerance() {
        use cad_values::Vec3;
        for size in [0.2, 1.0, 37.5, 1200.0] {
            let n = DisplayQuality::Normal;
            let normal = solidcraft_kernel::MeshTolerance { chord: n.chord(size), angle: Some(n.angle()) };
            assert_eq!(normal.key(), solidcraft_kernel::display_tolerance(size).key(), "size {size}");
        }
        let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20.0, 50.0).unwrap();
        let mb = crate::ModelBody::new("Body1".into(), body.clone(), 1);
        let reference = solidcraft_kernel::MeshTolerance { chord: mb.display_tol(), angle: Some(solidcraft_kernel::DISPLAY_ANGLE) };
        assert_eq!(reference.key(), solidcraft_kernel::display_tolerance(body.size()).key());
    }

    /// Each level keeps its own plan: finer levels draw a round body with more triangles and
    /// closer to the surface, and the reference mesh the model reads never changes.
    #[test]
    fn each_level_has_its_own_plan_and_the_reference_mesh_stays() {
        use cad_values::Vec3;
        let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 20.0, 50.0).unwrap();
        let mb = crate::ModelBody::new("Body1".into(), body, 1);
        let reference = mb.mesh();
        let mut last = 0;
        for q in DisplayQuality::ALL {
            let mesh = mb.plan_mesh_at(q).unwrap();
            let r = |v: Vec3| (v.x * v.x + v.y * v.y).sqrt();
            // The worst chord's sag on the side wall, from its triangle centres.
            let sag = mesh
                .triangles
                .iter()
                .zip(&mesh.tri_face)
                // The side wall's own triangles: the flat caps have corners on the rim too.
                .filter(|(_, f)| {
                    matches!(solidcraft_kernel::face_surface(&mb.body, **f as usize), Some(solidcraft_kernel::FaceSurface::Cylinder { .. }))
                })
                .map(|(t, _)| t.map(|i| mesh.positions[i as usize]))
                .filter(|t| t.iter().all(|p| (r(*p) - 20.0).abs() < 1e-9))
                .map(|[a, b, c]| 20.0 - r((a + b + c) * (1.0 / 3.0)))
                .fold(0.0, f64::max);
            assert!(sag <= q.chord(mb.body.size()) * 1.01, "{q:?}: sag {sag}");
            assert!(mesh.triangles.len() > last, "{q:?}: {} triangles", mesh.triangles.len());
            last = mesh.triangles.len();
            assert!(std::sync::Arc::ptr_eq(&mesh, &mb.plan_mesh_at(q).unwrap()), "made once per level");
        }
        assert!(std::sync::Arc::ptr_eq(&reference, &mb.mesh()));
        assert_eq!(mb.display_plan_at(DisplayQuality::Normal).unwrap().vertex_count(), {
            let plan = mb
                .body
                .mesh_plan(&solidcraft_kernel::MeshTolerance {
                    chord: (mb.body.size() * 1e-3).max(1e-3),
                    angle: Some(solidcraft_kernel::DISPLAY_ANGLE),
                })
                .unwrap();
            plan.vertex_count()
        });
    }

    #[test]
    fn refinement_follows_the_screen_space_error_with_hysteresis() {
        // Off screen or tiny: the chosen level.
        assert_eq!(refinement_for(0.0, 3, MAX_REFINE), 0);
        assert_eq!(refinement_for(f64::NAN, 2, MAX_REFINE), 0);
        // Fine already: stays.
        assert_eq!(refinement_for(0.6, 0, MAX_REFINE), 0);
        assert_eq!(refinement_for(1.0, 0, MAX_REFINE), 0);
        // Past a pixel: the first step under the target (each halves the error).
        assert_eq!(refinement_for(1.2, 0, MAX_REFINE), 1);
        assert_eq!(refinement_for(5.0, 0, MAX_REFINE), 3);
        assert_eq!(refinement_for(5.0, 1, MAX_REFINE), 3);
        // Capped.
        assert_eq!(refinement_for(1e6, 0, MAX_REFINE), MAX_REFINE);
        assert_eq!(refinement_for(1e6, 0, 2), 2);
        assert_eq!(refinement_for(1e6, 9, 99), MAX_REFINE);
        // Zooming back out: kept until the error is well under a pixel, then the coarsest step
        // that stays under half a pixel.
        assert_eq!(refinement_for(5.0, 3, MAX_REFINE), 3);
        assert_eq!(refinement_for(2.5, 3, MAX_REFINE), 3, "0.31 px at step 3: in the band");
        assert_eq!(refinement_for(1.2, 3, MAX_REFINE), 2, "0.15 px at step 3: down to 0.3 px");
        assert_eq!(refinement_for(0.05, 3, MAX_REFINE), 0);
        // No flicker: any error, once settled, gives the same step again, and a zoom by up to
        // 2x either way from where a level was chosen keeps it.
        let mut e = 0.01;
        while e < 1e4 {
            for start in 0..=MAX_REFINE {
                let k = refinement_for(e, start, MAX_REFINE);
                assert_eq!(refinement_for(e, k, MAX_REFINE), k, "error {e}, from {start}");
                // Settled by zooming in (from the chosen level) or out (from the finest).
                if start == 0 || start == MAX_REFINE {
                    for f in [0.5, 0.7, 1.0, 1.4, 2.0] {
                        let back = refinement_for(e * f, k, MAX_REFINE);
                        let zoomed_in = f >= 1.0;
                        assert!(
                            back == k || (zoomed_in && back > k && start == 0) || (!zoomed_in && back < k && start == MAX_REFINE),
                            "error {e} x{f} from {start}: {k} -> {back}"
                        );
                    }
                }
            }
            e *= 1.13;
        }
    }

    #[test]
    fn refined_steps_halve_the_chord() {
        let q = DisplayQuality::Normal;
        assert_eq!(q.refined_chord(200.0, 0), q.chord(200.0));
        assert_eq!(q.refined_chord(200.0, 2), q.chord(200.0) / 4.0);
        assert_eq!(q.refined_chord(200.0, 99), q.chord(200.0) / 16.0);
        assert!((q.refined_angle(2) - q.angle() / 2.0).abs() < 1e-12);
    }
}

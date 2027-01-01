//! Bundles of wires: what runs in them and what covers them, how thick they come, and each wire
//! laid along the bundle. The geometry is `cad_geom::harness_bundle`.

use cad_geom::harness_bundle::{
    BundleRequest, Lay, SheathLayout, Spine, conductor_centerlines, conductor_places, laid_bundle_radius, sheath_spans, starting_reach,
};
pub use cad_geom::harness_bundle::{HarnessError, MAX_CONDUCTORS, SheathPart, SheathSpan};
use cad_geom::path::PathSpan;
use cad_values::Vec3;

use crate::wire_table::{InsulationType, WireGauge, jacket_od_mm, min_bend_radius_mm};

/// The gap left between wires (mm), both where they are laid and in what a bundle's size is.
pub const CONDUCTOR_GAP_MM: f64 = 0.08;
/// What a shield of its own adds to a wire's outer diameter (mm).
const SHIELD_OD_MM: f64 = 0.45;
/// How much further out than its sleeve a cuff reaches (mm).
const CUFF_MM: f64 = 0.25;

/// What goes round a bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoveringKind {
    /// Expandable braided PET sleeving.
    PetBraid,
    /// Corrugated loom.
    CorrugatedLoom,
    /// Heat-shrink tubing.
    Heatshrink,
    /// Wrapped harness tape.
    Tape,
    /// Extruded PVC or silicone sleeve.
    PvcSleeve,
    /// Anything else.
    Custom,
}

impl CoveringKind {
    /// The usual wall thickness (mm).
    const fn default_wall_mm(self) -> f64 {
        match self {
            Self::PetBraid => 0.6,
            Self::CorrugatedLoom => 1.5,
            Self::Heatshrink | Self::Custom => 0.5,
            Self::Tape => 0.25,
            Self::PvcSleeve => 0.8,
        }
    }
}

/// A covering and where it lies along its bundle.
#[derive(Clone, Debug, PartialEq)]
pub struct SheathSpec {
    /// What it is.
    pub kind: CoveringKind,
    /// Its wall thickness (mm), or `None` for the usual of its kind.
    pub wall_mm: Option<f64>,
    /// The lengths left bare at the bundle's start and end (mm).
    pub bare_ends_mm: [f64; 2],
    /// Stretches peeled open to show the wires, from and to along the bundle (mm).
    pub windows_mm: Vec<[f64; 2]>,
    /// The length of the cuffs holding its ends (mm); 0 for none.
    pub cuff_mm: f64,
}

impl SheathSpec {
    /// The thinnest wall a sheath is modelled with (mm).
    pub const MIN_WALL_MM: f64 = 0.01;

    /// The wall thickness (mm), in a bundle's size and in the sheath modelled.
    pub fn effective_wall_mm(&self) -> f64 {
        self.wall_mm.filter(|w| w.is_finite()).unwrap_or_else(|| self.kind.default_wall_mm()).max(Self::MIN_WALL_MM)
    }

    /// The inner and outer radius (mm) of a part of it round a core `core_od_mm` thick. The inner
    /// one stands a little off the core, so the two do not touch all along.
    pub fn radii_mm(&self, part: SheathPart, core_od_mm: f64) -> (f64, f64) {
        let (core, wall) = (0.5 * core_od_mm, self.effective_wall_mm());
        let inner = core + (0.25 * wall).min(0.05);
        match part {
            SheathPart::Sleeve => (inner, core + wall),
            SheathPart::Cuff => (inner, core + wall + CUFF_MM),
        }
    }

    /// Its sleeves and cuffs along `centreline`. A sleeve under a millimetre is left out.
    ///
    /// # Errors
    ///
    /// A centreline with a break or a corner, or lengths that cannot lie on one.
    pub fn spans(&self, centreline: &[PathSpan]) -> Result<Vec<SheathSpan>, HarnessError> {
        let layout = SheathLayout { bare_ends: self.bare_ends_mm, windows: &self.windows_mm, cuff: self.cuff_mm, least: 1.0 };
        sheath_spans(&Spine::new(centreline)?, &layout)
    }
}

/// One wire of a bundle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WireSpec {
    /// Its conductor.
    pub gauge: WireGauge,
    /// Its insulation.
    pub insulation: InsulationType,
    /// Its outer diameter (mm), or `None` for the usual of its gauge and insulation.
    pub od_mm: Option<f64>,
    /// Whether it has a shield of its own.
    pub shielded: bool,
}

impl WireSpec {
    /// Its outer diameter with its shield (mm).
    pub fn outer_od_mm(&self) -> f64 {
        let base = self.od_mm.unwrap_or_else(|| jacket_od_mm(self.gauge, self.insulation));
        if self.shielded { base + SHIELD_OD_MM } else { base }
    }
}

/// How a bundle's wires run along it. A pitch that is not given is the usual one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LayStyle {
    /// Side by side.
    #[default]
    Parallel,
    /// Turning as one, once in this length (mm).
    Twisted { pitch_mm: Option<f64> },
    /// Woven, each back in its place in this length (mm).
    Braided { pitch_mm: Option<f64> },
}

impl LayStyle {
    const PAIR_PITCH_MM: f64 = 26.0;
    const TWIST_PITCH_MM: f64 = 64.0;
    const BRAID_PITCH_MM: f64 = 54.0;

    /// The lay of `count` wires: one alone runs straight.
    fn resolve(self, count: usize) -> Lay {
        let usual = if count == 2 { Self::PAIR_PITCH_MM } else { Self::TWIST_PITCH_MM };
        match self {
            _ if count < 2 => Lay::Parallel,
            Self::Parallel => Lay::Parallel,
            Self::Twisted { pitch_mm } => Lay::Twisted { pitch: pitch_mm.unwrap_or(usual) },
            Self::Braided { pitch_mm } => Lay::Braided { pitch: pitch_mm.unwrap_or(Self::BRAID_PITCH_MM) },
        }
    }
}

/// The wires of a bundle and how they run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BundleSpec {
    /// The wires, in order.
    pub wires: Vec<WireSpec>,
    /// How they run.
    pub lay: LayStyle,
}

impl BundleSpec {
    fn radii_mm(&self) -> Vec<f64> {
        self.wires.iter().map(|w| 0.5 * w.outer_od_mm()).collect()
    }

    fn request<'a>(&self, radii: &'a [f64], start: &'a [Option<Vec3>]) -> BundleRequest<'a> {
        let bend_radius = self.wires.iter().map(|w| min_bend_radius_mm(w.outer_od_mm(), w.insulation)).fold(0.0, f64::max);
        BundleRequest { radii, gap: CONDUCTOR_GAP_MM, lay: self.lay.resolve(radii.len()), bend_radius, start }
    }

    /// The diameter of the circle about the centreline that holds the wires as
    /// [`BundleSpec::lay_along`] lays them (mm), with no covering.
    ///
    /// # Errors
    ///
    /// No wires, or more than [`MAX_CONDUCTORS`].
    pub fn core_od_mm(&self) -> Result<f64, HarnessError> {
        laid_bundle_radius(&self.radii_mm(), CONDUCTOR_GAP_MM, self.lay.resolve(self.wires.len())).map(|r| 2.0 * r)
    }

    /// The centreline of every wire along the bundle's own. `start` says where wires start,
    /// measured from the centreline's start ([`BundleSpec::places_at`] of the trunk a branch
    /// leaves), in the wires' order, or is empty.
    ///
    /// # Errors
    ///
    /// A centreline with a break or a corner, no wires or too many, or places that do not match
    /// them.
    pub fn lay_along(&self, centreline: &[PathSpan], start: &[Option<Vec3>]) -> Result<Vec<Vec<PathSpan>>, HarnessError> {
        Ok(conductor_centerlines(&Spine::new(centreline)?, &self.request(&self.radii_mm(), start))?.conductors)
    }

    /// Where the wires [`BundleSpec::lay_along`] lays are `at_mm` along the bundle.
    ///
    /// # Errors
    ///
    /// As [`BundleSpec::lay_along`].
    pub fn places_at(&self, centreline: &[PathSpan], start: &[Option<Vec3>], at_mm: f64) -> Result<Vec<Vec3>, HarnessError> {
        conductor_places(&Spine::new(centreline)?, &self.request(&self.radii_mm(), start), at_mm)
    }

    /// The diameter of the circle about the centreline that holds the wires between `from` and
    /// `to` along it (mm): [`BundleSpec::core_od_mm`], or more where wires of a branch are still
    /// on their way in from where they start.
    ///
    /// # Errors
    ///
    /// As [`BundleSpec::lay_along`].
    pub fn core_od_between_mm(&self, centreline: &[PathSpan], start: &[Option<Vec3>], [from, to]: [f64; 2]) -> Result<f64, HarnessError> {
        let reach = starting_reach(&Spine::new(centreline)?, &self.request(&self.radii_mm(), start), from, to)?;
        Ok(self.core_od_mm()?.max(2.0 * reach))
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_math::Vec3Geom as _;

    use super::*;

    fn wires(count: usize) -> Vec<WireSpec> {
        vec![WireSpec { od_mm: Some(2.0), ..WireSpec::default() }; count]
    }

    fn line(length: f64) -> Vec<PathSpan> {
        vec![PathSpan::Line { a: Vec3::ZERO, b: Vec3::new(length, 0.0, 0.0) }]
    }

    #[test]
    fn a_bundle_is_as_thick_as_its_wires_are_laid() {
        for (lay, want) in [(LayStyle::Parallel, 4.08), (LayStyle::Twisted { pitch_mm: None }, 4.08)] {
            let pair = BundleSpec { wires: wires(2), lay };
            assert!((pair.core_od_mm().unwrap() - want).abs() < 1e-6, "{lay:?}");
        }
        // A plait of three is wider than three packed side by side.
        let packed = BundleSpec { wires: wires(3), lay: LayStyle::Parallel }.core_od_mm().unwrap();
        let plait = BundleSpec { wires: wires(3), lay: LayStyle::Braided { pitch_mm: None } }.core_od_mm().unwrap();
        assert!(plait > packed + 1.0, "{plait} {packed}");
        assert!(BundleSpec::default().core_od_mm().is_err());
        assert!(BundleSpec { wires: wires(MAX_CONDUCTORS + 1), ..BundleSpec::default() }.core_od_mm().is_err());
        let shielded = WireSpec { shielded: true, ..WireSpec::default() };
        assert!((shielded.outer_od_mm() - 1.95).abs() < 1e-12);
    }

    #[test]
    fn a_twisted_pair_turns_by_the_usual_pitch() {
        let pair = BundleSpec { wires: wires(2), lay: LayStyle::Twisted { pitch_mm: None } };
        let laid = pair.lay_along(&line(260.0), &[]).unwrap();
        assert_eq!(laid.len(), 2);
        // Half way along, a whole number of half turns on, they are 2.08 mm apart as everywhere.
        for at in [0.0, 65.0, 130.0] {
            let places = pair.places_at(&line(260.0), &[], at).unwrap();
            assert!((places[0].distance(places[1]) - 2.08).abs() < 0.02, "{at}: {places:?}");
        }
        let alone = BundleSpec { wires: wires(1), lay: LayStyle::Braided { pitch_mm: Some(5.0) } };
        assert_eq!(alone.lay_along(&line(260.0), &[]).unwrap(), [line(260.0)]);
    }

    #[test]
    fn a_bundle_is_thicker_where_its_wires_come_in() {
        let alone = BundleSpec { wires: wires(1), lay: LayStyle::Parallel };
        let start = [Some(Vec3::new(0.0, 1.04, 0.0))];
        let between = |start: &[Option<Vec3>], from, to| alone.core_od_between_mm(&line(200.0), start, [from, to]).unwrap();
        assert!((between(&start, 0.0, 200.0) - 4.08).abs() < 1e-9);
        // Past where it has come in, and where no wire starts away from its place.
        assert_eq!(between(&start, 100.0, 200.0), 2.0);
        assert_eq!(between(&[], 0.0, 200.0), 2.0);
    }

    #[test]
    fn a_sheath_is_as_thick_as_it_adds() {
        let sheath =
            SheathSpec { kind: CoveringKind::CorrugatedLoom, wall_mm: None, bare_ends_mm: [10.0, 0.0], windows_mm: vec![[40.0, 60.0]], cuff_mm: 5.0 };
        assert_eq!(sheath.radii_mm(SheathPart::Sleeve, 4.0), (2.05, 3.5));
        assert_eq!(sheath.radii_mm(SheathPart::Cuff, 4.0), (2.05, 3.75));
        assert_eq!(SheathSpec { wall_mm: Some(0.0), ..sheath.clone() }.effective_wall_mm(), 0.01);
        let covers: Vec<(SheathPart, f64, f64)> = sheath.spans(&line(100.0)).unwrap().iter().map(|s| (s.part, s.from, s.to)).collect();
        use SheathPart::{Cuff, Sleeve};
        let want = [(Sleeve, 10.0, 40.0), (Cuff, 10.0, 15.0), (Cuff, 35.0, 40.0), (Sleeve, 60.0, 100.0), (Cuff, 60.0, 65.0), (Cuff, 95.0, 100.0)];
        assert_eq!(covers, want);
    }
}

//! Bundles of conductors: what they are and what covers them, how thick and heavy they come, and
//! each conductor laid from pin to pin. The geometry is `cad_geom::harness_bundle`.

use std::cmp::Ordering;

use cad_geom::harness_bundle::{
    BundleRequest, FanOut, HarnessError, Lay, SheathLayout, SheathSpan, Spine, conductor_centerlines, laid_bundle_radius, pack_circle_offsets,
    pin_offsets, pin_row, sheath_spans, sheathed_length,
};
use cad_geom::harness_route::BendCertificate;
use cad_geom::path::PathSpan;
use cad_values::{Vec2, Vec3};

use crate::netlist::{ConnectorMeta, round_up_mm};
use crate::wire_table::{InsulationType, WireGauge, copper_mass_g_per_m, jacket_od_mm, min_bend_radius_mm, strip_length_mm, wire_mass_g_per_m};

/// The gap left between conductors (mm), where they are laid out and in what a bundle's size is.
pub const CONDUCTOR_GAP_MM: f64 = 0.08;
/// The outer diameter of a bundle nothing says the size of (mm).
pub const DEFAULT_CORE_OD_MM: f64 = 4.0;
/// What a shield of its own adds to a wire's outer diameter (mm).
const SHIELD_OD_MM: f64 = 0.45;
/// What it adds to its mass (g/m).
const SHIELD_MASS_G_PER_M: f64 = 4.5;

// --- coverings -----------------------------------------------------------------------------------

/// What goes round a bundle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CoveringKind {
    /// Expandable braided PET sleeving (Techflex-style).
    #[default]
    PetBraid,
    /// Split or closed corrugated conduit loom.
    CorrugatedLoom,
    /// Polyolefin or dual-wall adhesive heat-shrink tubing.
    Heatshrink,
    /// Spiral-wrapped Kapton or fabric harness tape.
    Tape,
    /// Extruded PVC or silicone sleeve.
    PvcSleeve,
    /// Anything else.
    Custom,
}

impl CoveringKind {
    /// The usual wall thickness (mm).
    pub const fn default_wall_mm(self) -> f64 {
        match self {
            Self::PetBraid => 0.6,
            Self::CorrugatedLoom => 1.5,
            Self::Heatshrink | Self::Custom => 0.5,
            Self::Tape => 0.25,
            Self::PvcSleeve => 0.8,
        }
    }

    /// The mass of a metre for each mm of its outer diameter (g).
    pub const fn mass_g_per_m_per_mm_od(self) -> f64 {
        match self {
            Self::PetBraid => 1.4,
            Self::CorrugatedLoom => 2.8,
            Self::Heatshrink => 1.6,
            Self::Tape => 0.7,
            Self::PvcSleeve => 2.2,
            Self::Custom => 1.5,
        }
    }

    /// The least bend radius of a bundle covered by it, in bundle outer diameters.
    pub const fn min_bend_factor(self) -> f64 {
        match self {
            Self::PetBraid | Self::Tape => 2.5,
            Self::Custom => 4.0,
            Self::CorrugatedLoom | Self::PvcSleeve => 5.0,
            Self::Heatshrink => 6.0,
        }
    }

    /// Its name for people.
    pub const fn label(self) -> &'static str {
        match self {
            Self::PetBraid => "Expandable PET Braid",
            Self::CorrugatedLoom => "Corrugated Loom",
            Self::Heatshrink => "Heat-Shrink Tubing",
            Self::Tape => "Harness Tape",
            Self::PvcSleeve => "PVC Sleeve",
            Self::Custom => "Custom Covering",
        }
    }
}

/// The covering of a bundle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoveringSpec {
    /// What it is.
    pub kind: CoveringKind,
    /// Its wall thickness (mm), or `None` for the usual.
    pub wall_mm: Option<f64>,
    /// Its colour, as a code or in words.
    pub color: Option<String>,
    /// Its part number.
    pub mpn: Option<String>,
}

impl CoveringSpec {
    /// The wall thickness (mm); one that is negative or not finite counts as not given.
    pub fn effective_wall_mm(&self) -> f64 {
        self.wall_mm.filter(|w| w.is_finite() && *w >= 0.0).unwrap_or_else(|| self.kind.default_wall_mm())
    }
}

/// A covering and where it lies along its bundle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheathSpec {
    /// The covering.
    pub covering: CoveringSpec,
    /// The lengths left bare at the bundle's start and end (mm).
    pub bare_ends_mm: [f64; 2],
    /// Stretches peeled open to show the conductors, from and to along the bundle (mm).
    pub windows_mm: Vec<[f64; 2]>,
    /// The length of the cuffs holding its ends (mm); 0 for none.
    pub cuff_mm: f64,
}

impl SheathSpec {
    /// This sheath on the part from `from` to `to` of a bundle `length` long, measured from that
    /// part's start: its windows where they were, and bare only as far as each end of the whole
    /// bundle reaches into it.
    pub fn within(&self, from: f64, to: f64, length: f64) -> SheathSpec {
        let [head, tail] = self.bare_ends_mm;
        SheathSpec {
            bare_ends_mm: [(head - from).max(0.0), (tail - (length - to)).max(0.0)],
            windows_mm: self.windows_mm.iter().map(|[a, b]| [a - from, b - from]).collect(),
            ..self.clone()
        }
    }

    /// How much of a bundle `length` long it covers (mm), its bare ends and windows left out;
    /// `None` where it cannot lie on one.
    pub fn covered_mm(&self, length: f64) -> Option<f64> {
        sheathed_length(length, &self.layout()).ok()
    }

    /// Where it lies along its bundle. A sleeve under a millimetre is left out.
    pub fn layout(&self) -> SheathLayout<'_> {
        SheathLayout { bare_ends: self.bare_ends_mm, windows: &self.windows_mm, cuff: self.cuff_mm, least: 1.0 }
    }
}

// --- conductors ----------------------------------------------------------------------------------

/// One conductor of a bundle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConductorSpec {
    /// Its id, `cable:index`.
    pub wire_id: String,
    /// Conductor gauge.
    pub gauge: WireGauge,
    /// Insulation class.
    pub insulation: InsulationType,
    /// Its outer diameter (mm), or `None` for the usual of its gauge and insulation.
    pub od_override_mm: Option<f64>,
    /// Whether it has a shield of its own.
    pub shielded: bool,
    /// IEC 60757 colour code.
    pub color: String,
}

impl ConductorSpec {
    /// Its outer diameter with its shield (mm).
    pub fn od_mm(&self) -> f64 {
        let base = self.od_override_mm.filter(|d| d.is_finite() && *d > 0.0).unwrap_or_else(|| jacket_od_mm(self.gauge, self.insulation));
        if self.shielded { base + SHIELD_OD_MM } else { base }
    }

    /// The mass of a metre of it (g).
    pub fn mass_g_per_m(&self) -> f64 {
        wire_mass_g_per_m(self.gauge, self.insulation, self.od_override_mm) + if self.shielded { SHIELD_MASS_G_PER_M } else { 0.0 }
    }

    /// The least radius it is bent to (mm).
    pub fn min_bend_radius_mm(&self, dynamic: bool) -> f64 {
        min_bend_radius_mm(self.od_mm(), self.insulation, dynamic)
    }
}

/// How thick and heavy a bundle is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BundleSizing {
    /// How many conductors it has.
    pub wire_count: usize,
    /// The diameter of the circle round the packed conductors (mm).
    pub core_od_mm: f64,
    /// That with the covering (mm).
    pub bundle_od_mm: f64,
    /// The copper in a metre (g).
    pub copper_mass_g_per_m: f64,
    /// The mass of a metre, covering and all (g).
    pub total_mass_g_per_m: f64,
}

/// The size and mass of a bundle whose conductors run as `lay` ([`BundleLay::resolve`]): as thick
/// as [`lay_bundle`] lays it. One without conductors is `fallback_od_mm` thick, or
/// [`DEFAULT_CORE_OD_MM`] without that.
///
/// # Errors
///
/// More conductors than can be packed.
pub fn bundle_sizing(
    conductors: &[ConductorSpec],
    lay: Lay,
    covering: Option<&CoveringSpec>,
    fallback_od_mm: Option<f64>,
) -> Result<BundleSizing, HarnessError> {
    let core_od_mm = if conductors.is_empty() {
        fallback_od_mm.filter(|d| d.is_finite() && *d > 0.1).unwrap_or(DEFAULT_CORE_OD_MM)
    } else {
        2.0 * laid_bundle_radius(&radii(conductors), CONDUCTOR_GAP_MM, lay)?
    };
    let bundle_od_mm = core_od_mm + 2.0 * covering.map_or(0.0, CoveringSpec::effective_wall_mm);
    let covering_mass = covering.map_or(0.0, |c| c.kind.mass_g_per_m_per_mm_od() * bundle_od_mm);
    Ok(BundleSizing {
        wire_count: conductors.len(),
        core_od_mm,
        bundle_od_mm,
        copper_mass_g_per_m: conductors.iter().map(|c| copper_mass_g_per_m(c.gauge)).sum(),
        total_mass_g_per_m: conductors.iter().map(ConductorSpec::mass_g_per_m).sum::<f64>() + covering_mass,
    })
}

/// The least bend radius of a bundle's centreline (mm): `min_bend_factor` outer diameters, or
/// more where its covering or `floor_mm` needs it, and never so little that its inside folds.
pub fn required_bend_radius_mm(bundle_od_mm: f64, covering: Option<&CoveringSpec>, min_bend_factor: f64, floor_mm: Option<f64>) -> f64 {
    let factor = [min_bend_factor, covering.map_or(0.0, |c| c.kind.min_bend_factor()), 1.0].into_iter().fold(0.0, f64::max);
    let floor = floor_mm.filter(|f| f.is_finite()).unwrap_or(0.0);
    (factor * bundle_od_mm).max(floor).max(0.5 * bundle_od_mm + 0.5)
}

fn radii(conductors: &[ConductorSpec]) -> Vec<f64> {
    conductors.iter().map(|c| 0.5 * c.od_mm()).collect()
}

/// A conductor's place in a bundle's section.
#[derive(Clone, Debug, PartialEq)]
pub struct PackedConductor {
    /// Which it is.
    pub wire_id: String,
    /// Its middle from the bundle's.
    pub offset_mm: Vec2,
    /// Its outer diameter (mm).
    pub od_mm: f64,
}

/// A bundle's section.
#[derive(Clone, Debug, PartialEq)]
pub struct PackedBundle {
    /// Its conductors, in the order given.
    pub conductors: Vec<PackedConductor>,
    /// The diameter of the circle round them (mm).
    pub core_od_mm: f64,
    /// That with the covering (mm).
    pub bundle_od_mm: f64,
}

/// Packs conductors into a round section with `gap_mm` between them.
///
/// # Errors
///
/// No conductors, or more than can be packed.
pub fn pack_bundle(conductors: &[ConductorSpec], covering: Option<&CoveringSpec>, gap_mm: f64) -> Result<PackedBundle, HarnessError> {
    let packed = pack_circle_offsets(&radii(conductors), gap_mm)?;
    let core_od_mm = 2.0 * packed.enclosing_radius;
    Ok(PackedBundle {
        conductors: conductors
            .iter()
            .zip(packed.offsets)
            .map(|(c, offset_mm)| PackedConductor { wire_id: c.wire_id.clone(), offset_mm, od_mm: c.od_mm() })
            .collect(),
        core_od_mm,
        bundle_od_mm: core_od_mm + 2.0 * covering.map_or(0.0, CoveringSpec::effective_wall_mm),
    })
}

// --- lay -----------------------------------------------------------------------------------------

/// How a bundle's conductors run along it. A pitch that is not given is the usual one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BundleLay {
    /// What suits the conductors: see [`BundleLay::resolve`].
    #[default]
    Auto,
    /// Side by side.
    Parallel,
    /// Turning as one, once in this length (mm).
    Twisted { pitch_mm: Option<f64> },
    /// Woven, each back in its place in this length (mm).
    Braided { pitch_mm: Option<f64> },
}

impl BundleLay {
    const PAIR_PITCH_MM: f64 = 26.0;
    const TWIST_PITCH_MM: f64 = 64.0;
    const BRAID_PITCH_MM: f64 = 54.0;

    /// The lay to use for `count` conductors. Auto twists up to four whose cable ids or types
    /// (`hints`) say so or name a bus that is twisted, braids three or more whose hints say that,
    /// gives covered ones a long twist, and lays the rest parallel.
    pub fn resolve(self, count: usize, hints: &[&str], covered: bool) -> Lay {
        let pitch = |given: Option<f64>, usual: f64| given.filter(|p| p.is_finite() && *p > 0.0).unwrap_or(usual);
        let twisted = |given| Lay::Twisted { pitch: pitch(given, if count == 2 { Self::PAIR_PITCH_MM } else { Self::TWIST_PITCH_MM }) };
        let braided = |given| Lay::Braided { pitch: pitch(given, Self::BRAID_PITCH_MM) };
        match self {
            _ if count < 2 => Lay::Parallel,
            Self::Parallel => Lay::Parallel,
            Self::Twisted { pitch_mm } => twisted(pitch_mm),
            Self::Braided { pitch_mm } => braided(pitch_mm),
            Self::Auto => {
                let hints: Vec<String> = hints.iter().map(|h| h.to_ascii_lowercase()).collect();
                let says = |parts: &[&str], words: &[&str]| {
                    hints.iter().any(|h| {
                        parts.iter().any(|p| h.contains(p)) || h.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| words.contains(&word))
                    })
                };
                if count <= 4
                    && says(&["twist", "e-stop", "estop", "speaker", "differential"], &["can", "canfd", "spk", "mic", "uart", "rs485", "diff"])
                {
                    twisted(None)
                } else if count >= 3 && says(&["braid", "weave", "laced"], &[]) {
                    braided(None)
                } else if count >= 3 && covered {
                    twisted(None)
                } else {
                    Lay::Parallel
                }
            }
        }
    }
}

// --- pins ----------------------------------------------------------------------------------------

/// Where a connector's pins are, seen from its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PinLayout {
    /// All in one place, as in a lug.
    Point,
    /// In one row.
    Row { pitch_mm: f64 },
    /// In two rows, the first half of the pins in the first. `first_up` puts that row on the
    /// `exit × row` side, as Molex numbers its circuits; headers are the other way up.
    TwoRows { pitch_mm: f64, first_up: bool },
}

/// Connector families by what their type or part number contains, and the pins they have.
const PIN_LAYOUTS: &[(&str, PinLayout)] = &[
    ("wago", PinLayout::Row { pitch_mm: 5.5 }),
    ("kf301", PinLayout::Row { pitch_mm: 5.0 }),
    ("micro-fit", PinLayout::TwoRows { pitch_mm: 3.0, first_up: true }),
    ("microfit", PinLayout::TwoRows { pitch_mm: 3.0, first_up: true }),
    ("mini-fit", PinLayout::TwoRows { pitch_mm: 4.2, first_up: true }),
    ("minifit", PinLayout::TwoRows { pitch_mm: 4.2, first_up: true }),
    ("jst gh", PinLayout::Row { pitch_mm: 1.25 }),
    ("jst-gh", PinLayout::Row { pitch_mm: 1.25 }),
    ("ghr-", PinLayout::Row { pitch_mm: 1.25 }),
    ("jst ph", PinLayout::Row { pitch_mm: 2.0 }),
    ("jst-ph", PinLayout::Row { pitch_mm: 2.0 }),
    ("phr-", PinLayout::Row { pitch_mm: 2.0 }),
    ("jst eh", PinLayout::Row { pitch_mm: 2.5 }),
    ("jst-eh", PinLayout::Row { pitch_mm: 2.5 }),
    ("ehr-", PinLayout::Row { pitch_mm: 2.5 }),
    ("xt60", PinLayout::Row { pitch_mm: 7.2 }),
    ("xt90", PinLayout::Row { pitch_mm: 11.0 }),
    ("sb50", PinLayout::Row { pitch_mm: 17.5 }),
    ("spade", PinLayout::Row { pitch_mm: 10.4 }),
    ("bullet", PinLayout::Row { pitch_mm: 6.5 }),
    ("barrel", PinLayout::Row { pitch_mm: 1.8 }),
    ("flying lead", PinLayout::Row { pitch_mm: 1.8 }),
];
/// The pitch of a connector nothing is known of (mm).
const USUAL_PIN_PITCH_MM: f64 = 3.0;

impl PinLayout {
    /// The layout a connector's type and part number say, or a usual one for its pins.
    pub fn infer(meta: &ConnectorMeta) -> PinLayout {
        let text = format!("{} {}", meta.connector_type, meta.mpn).to_ascii_lowercase();
        if let Some((_, layout)) = PIN_LAYOUTS.iter().find(|(name, _)| text.contains(name)) {
            return *layout;
        }
        if meta.pincount <= 1 || meta.is_ring_lug() {
            PinLayout::Point
        } else if text.contains("header") || text.contains("2.54") {
            if meta.pincount >= 6 { PinLayout::TwoRows { pitch_mm: 2.54, first_up: false } } else { PinLayout::Row { pitch_mm: 2.54 } }
        } else if meta.pincount >= 6 {
            PinLayout::TwoRows { pitch_mm: USUAL_PIN_PITCH_MM, first_up: false }
        } else {
            PinLayout::Row { pitch_mm: USUAL_PIN_PITCH_MM }
        }
    }

    /// The place of a pin, counted from 1, among `pincount`: along the row and across the rows. A
    /// pin past the last is put there.
    pub fn cell(self, pincount: u32, pin: u32) -> Vec2 {
        let count = pincount.max(1);
        let index = pin.saturating_sub(1).min(count - 1);
        let along = |i: u32, of: u32, pitch: f64| (f64::from(i) - 0.5 * f64::from(of - 1)) * pitch;
        match self {
            PinLayout::Point => Vec2::ZERO,
            PinLayout::Row { pitch_mm } => Vec2::new(along(index, count, pitch_mm), 0.0),
            PinLayout::TwoRows { pitch_mm, .. } if count <= 2 => Vec2::new(along(index, count, pitch_mm), 0.0),
            PinLayout::TwoRows { pitch_mm, first_up } => {
                let columns = count.div_ceil(2);
                let up = (index < columns) == first_up;
                Vec2::new(along(index % columns, columns, pitch_mm), if up { 0.5 * pitch_mm } else { -0.5 * pitch_mm })
            }
        }
    }
}

/// The pins the conductors go to at one end of a bundle.
#[derive(Clone, Debug, PartialEq)]
pub struct PinFan {
    /// The direction conductors leave the connector by.
    pub exit: Vec3,
    /// The direction its rows run, or `None` for level.
    pub row: Option<Vec3>,
    /// The normal of the pad or board it is on, which a missing `row` follows.
    pub pad_normal: Option<Vec3>,
    /// Where its pins are.
    pub layout: PinLayout,
    /// How many it has.
    pub pincount: u32,
    /// The pin of each conductor, counted from 1, in the conductors' order.
    pub pins: Vec<u32>,
    /// The straight length at the pins (mm).
    pub stub_mm: f64,
    /// The length the fan closes in (mm), or `None` for the least that keeps the bend radius.
    pub length_mm: Option<f64>,
}

impl PinFan {
    fn fan_out(&self) -> Result<FanOut, HarnessError> {
        let row =
            self.row.or_else(|| pin_row(self.exit, self.pad_normal)).ok_or_else(|| HarnessError::new("pin offsets", "the exit has no direction"))?;
        let cells: Vec<Vec2> = self.pins.iter().map(|pin| self.layout.cell(self.pincount, *pin)).collect();
        Ok(FanOut { pins: pin_offsets(self.exit, row, &cells)?, stub: self.stub_mm, length: self.length_mm })
    }
}

/// What holds the conductors at one end of a bundle.
#[derive(Clone, Debug, PartialEq)]
pub enum BundleEnd {
    /// A connector's pins.
    Pins(PinFan),
    /// Each conductor's place from the centreline's end, in the conductors' order: where they run
    /// on into another bundle ([`cad_geom::harness_bundle::split_places`]).
    Places(Vec<Vec3>),
}

impl BundleEnd {
    fn fan_out(&self) -> Result<FanOut, HarnessError> {
        match self {
            BundleEnd::Pins(fan) => fan.fan_out(),
            BundleEnd::Places(places) => Ok(FanOut { pins: places.clone(), stub: 0.0, length: None }),
        }
    }
}

// --- laying --------------------------------------------------------------------------------------

/// A bundle to lay along its centreline.
#[derive(Clone, Copy, Debug)]
pub struct BundleSpec<'a> {
    /// The bundle's centreline.
    pub spine: &'a [PathSpan],
    /// Its conductors.
    pub conductors: &'a [ConductorSpec],
    /// How they run.
    pub lay: BundleLay,
    /// Cable ids and types [`BundleLay::Auto`] reads.
    pub hints: &'a [&'a str],
    /// What holds them at its start.
    pub start: Option<&'a BundleEnd>,
    /// What holds them at its end.
    pub end: Option<&'a BundleEnd>,
    /// What covers it.
    pub sheath: Option<&'a SheathSpec>,
    /// Whether it flexes in use.
    pub dynamic: bool,
}

/// One conductor of a laid bundle.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidWire {
    /// Which it is.
    pub wire_id: String,
    /// Its centreline.
    pub spans: Vec<PathSpan>,
    /// The length of that (mm).
    pub length_mm: f64,
    /// Its outer diameter (mm).
    pub od_mm: f64,
    /// The least bend radius it reaches.
    pub bend: BendCertificate,
    /// The least it should have (mm).
    pub required_bend_radius_mm: f64,
}

impl LaidWire {
    /// Whether it bends no tighter than it should.
    pub fn bends_ok(&self) -> bool {
        at_least(self.bend.certified_radius, self.required_bend_radius_mm)
    }
}

/// Whether a computed length is no less than its limit, but for rounding. Not finite is not.
pub(crate) fn at_least(value: f64, limit: f64) -> bool {
    matches!(value.partial_cmp(&(limit - 1e-6)), Some(Ordering::Greater | Ordering::Equal))
}

/// A bundle laid along its centreline.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidBundle {
    /// Its conductors, in the order given.
    pub wires: Vec<LaidWire>,
    /// The covering's sleeves and cuffs.
    pub sheath: Vec<SheathSpan>,
    /// The diameter of the circle about the centreline that holds the conductors between the
    /// fans (mm).
    pub core_od_mm: f64,
    /// That with the covering (mm).
    pub bundle_od_mm: f64,
    /// The length of a turn (mm); `None` where they run side by side.
    pub pitch_mm: Option<f64>,
    /// How far the fans reach after their straights, at the start and the end (mm).
    pub fan_mm: [f64; 2],
    /// The least gap between two conductors (mm), negative where they run into each other.
    pub min_gap_mm: f64,
}

/// Lays every conductor of a bundle from pin to pin along the bundle's centreline, and its
/// covering over them.
///
/// Pins may leave no room to keep the bend radii or the gap: see [`LaidWire::bends_ok`] and
/// [`LaidBundle::min_gap_mm`].
///
/// # Errors
///
/// A centreline with a break or a corner, no conductors or too many, pins that do not match them,
/// or lengths that are not usable.
pub fn lay_bundle(spec: &BundleSpec<'_>) -> Result<LaidBundle, HarnessError> {
    let spine = Spine::new(spec.spine)?;
    let required: Vec<f64> = spec.conductors.iter().map(|c| c.min_bend_radius_mm(spec.dynamic)).collect();
    let ends = [spec.start, spec.end].map(|end| end.map(BundleEnd::fan_out).transpose());
    let [start, end] = ends;
    let (start, end) = (start?, end?);
    let laid = conductor_centerlines(
        &spine,
        &BundleRequest {
            radii: &radii(spec.conductors),
            gap: CONDUCTOR_GAP_MM,
            lay: spec.lay.resolve(spec.conductors.len(), spec.hints, spec.sheath.is_some()),
            bend_radius: required.iter().copied().fold(0.0, f64::max),
            start: start.as_ref(),
            end: end.as_ref(),
        },
    )?;
    let core_od_mm = 2.0 * laid.enclosing_radius;
    let sheath = match spec.sheath {
        None => Vec::new(),
        Some(s) => sheath_spans(&spine, &s.layout())?,
    };
    Ok(LaidBundle {
        wires: spec
            .conductors
            .iter()
            .zip(laid.conductors)
            .zip(required)
            .map(|((c, laid), required_bend_radius_mm)| LaidWire {
                wire_id: c.wire_id.clone(),
                spans: laid.spans,
                length_mm: laid.length,
                od_mm: c.od_mm(),
                bend: laid.bend,
                required_bend_radius_mm,
            })
            .collect(),
        sheath,
        core_od_mm,
        bundle_od_mm: core_od_mm + 2.0 * spec.sheath.map_or(0.0, |s| s.covering.effective_wall_mm()),
        pitch_mm: laid.pitch,
        fan_mm: laid.fan_out,
        min_gap_mm: laid.min_gap,
    })
}

/// What to cut one conductor of a bundle to.
#[derive(Clone, Debug, PartialEq)]
pub struct ConductorCutRow {
    /// Which it is.
    pub wire_id: String,
    /// Conductor gauge.
    pub gauge: WireGauge,
    /// IEC 60757 colour code.
    pub color: String,
    /// Its length as laid (mm).
    pub laid_length_mm: f64,
    /// The length to cut, with slack and what goes inside the connectors, rounded up (mm).
    pub cut_length_mm: f64,
    /// The length to strip at each end (mm).
    pub strip_mm: f64,
}

/// The cut list of a laid bundle: each length with `slack_fraction` more, `inside_mm` for what
/// goes into the two connectors, and rounded up to a multiple of `round_mm`.
pub fn conductor_cut_rows(
    conductors: &[ConductorSpec],
    laid: &LaidBundle,
    slack_fraction: f64,
    inside_mm: [f64; 2],
    round_mm: f64,
) -> Vec<ConductorCutRow> {
    let inside: f64 = inside_mm.iter().map(|l| l.max(0.0)).sum();
    conductors
        .iter()
        .zip(&laid.wires)
        .map(|(c, wire)| ConductorCutRow {
            wire_id: c.wire_id.clone(),
            gauge: c.gauge,
            color: c.color.clone(),
            laid_length_mm: wire.length_mm,
            cut_length_mm: round_up_mm(wire.length_mm * (1.0 + slack_fraction.max(0.0)) + inside, round_mm),
            strip_mm: strip_length_mm(c.gauge),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(id: u32, od: f64) -> ConductorSpec {
        ConductorSpec { wire_id: format!("W:{id}"), od_override_mm: Some(od), color: "RD".into(), ..ConductorSpec::default() }
    }

    fn wires(count: u32, od: f64) -> Vec<ConductorSpec> {
        (1..=count).map(|i| wire(i, od)).collect()
    }

    #[test]
    fn a_bundle_is_as_thick_as_the_circle_round_its_wires() {
        let core = |n| bundle_sizing(&wires(n, 2.0), Lay::Parallel, None, None).unwrap().core_od_mm;
        // A wire and half the gap round it.
        let r = 1.0 + 0.5 * CONDUCTOR_GAP_MM;
        assert!((core(1) - 2.0).abs() < 1e-9);
        assert!((core(2) - 2.0 * (1.0 + r)).abs() < 1e-6);
        assert!((core(3) - 2.0 * (1.0 + r * 2.0 / 3.0_f64.sqrt())).abs() < 1e-3);
        assert!((core(4) - 2.0 * (1.0 + r * 2.0_f64.sqrt())).abs() < 1e-3);
        assert!((core(7) - 2.0 * (1.0 + 2.0 * r)).abs() < 0.05);
        // One thick wire and a thin one: side by side, not an average.
        let mixed = bundle_sizing(&[wire(1, 6.0), wire(2, 1.0)], Lay::Parallel, None, None).unwrap();
        assert!((mixed.core_od_mm - 7.0 - CONDUCTOR_GAP_MM).abs() < 1e-6);
    }

    #[test]
    fn a_bundle_is_as_thick_as_it_is_laid() {
        let spine = [PathSpan::Line { a: Vec3::ZERO, b: Vec3::X * 300.0 }];
        for lay in [BundleLay::Parallel, BundleLay::Twisted { pitch_mm: None }, BundleLay::Braided { pitch_mm: None }] {
            for count in 1..=6 {
                let conductors = wires(count, 2.0);
                let (hints, dynamic) = (&[] as &[&str], false);
                let laid =
                    lay_bundle(&BundleSpec { spine: &spine, conductors: &conductors, lay, hints, start: None, end: None, sheath: None, dynamic })
                        .unwrap();
                let sized = bundle_sizing(&conductors, lay.resolve(count as usize, hints, false), None, None).unwrap();
                assert_eq!(sized.bundle_od_mm, laid.bundle_od_mm, "{count} {lay:?}");
            }
        }
        // A braid of three goes round a ring, not in the least circle that holds them.
        let braid = bundle_sizing(&wires(3, 2.0), Lay::Braided { pitch: 54.0 }, None, None).unwrap();
        assert!((braid.core_od_mm - 6.804).abs() < 1e-3, "{}", braid.core_od_mm);
    }

    #[test]
    fn a_covering_adds_its_wall_on_both_sides() {
        let braid = CoveringSpec { wall_mm: Some(0.8), ..CoveringSpec::default() };
        let covered = bundle_sizing(&wires(2, 2.0), Lay::Parallel, Some(&braid), None).unwrap();
        assert!((covered.bundle_od_mm - 5.6 - CONDUCTOR_GAP_MM).abs() < 1e-6);
        let bare = bundle_sizing(&wires(2, 2.0), Lay::Parallel, None, None).unwrap();
        assert!((covered.total_mass_g_per_m - bare.total_mass_g_per_m - 1.4 * covered.bundle_od_mm).abs() < 1e-6);
        let odd = CoveringSpec { wall_mm: Some(f64::NAN), ..CoveringSpec::default() };
        assert_eq!(bundle_sizing(&[], Lay::Parallel, Some(&odd), None).unwrap().bundle_od_mm, DEFAULT_CORE_OD_MM + 1.2);
        assert_eq!(bundle_sizing(&[], Lay::Parallel, None, Some(7.0)).unwrap().core_od_mm, 7.0);
    }

    #[test]
    fn the_covering_and_the_floor_raise_the_bend_radius() {
        let shrink = CoveringSpec { kind: CoveringKind::Heatshrink, ..CoveringSpec::default() };
        assert_eq!(required_bend_radius_mm(5.0, None, 3.0, None), 15.0);
        assert_eq!(required_bend_radius_mm(5.0, Some(&shrink), 3.0, None), 30.0);
        assert_eq!(required_bend_radius_mm(5.0, Some(&shrink), 3.0, Some(40.0)), 40.0);
        assert_eq!(required_bend_radius_mm(0.4, None, 0.0, None), 0.7);
    }

    #[test]
    fn a_lay_follows_the_cables_names_by_whole_words() {
        let auto = |count, hint, covered| BundleLay::Auto.resolve(count, &[hint], covered);
        assert_eq!(auto(2, "W_CAN_1", false), Lay::Twisted { pitch: 26.0 });
        assert_eq!(auto(4, "Shielded Twisted-Pair", false), Lay::Twisted { pitch: 64.0 });
        assert_eq!(auto(2, "W_SCANNER", false), Lay::Parallel);
        assert_eq!(auto(3, "hand braided", false), Lay::Braided { pitch: 54.0 });
        assert_eq!(auto(5, "W_PWR", true), Lay::Twisted { pitch: 64.0 });
        assert_eq!(auto(1, "twisted", true), Lay::Parallel);
        assert_eq!(BundleLay::Braided { pitch_mm: Some(-1.0) }.resolve(3, &[], false), Lay::Braided { pitch: 54.0 });
    }

    #[test]
    fn pins_sit_where_their_family_puts_them() {
        let meta = |kind: &str, pincount| ConnectorMeta { connector_type: kind.into(), pincount, ..ConnectorMeta::default() };
        let molex = PinLayout::infer(&meta("Molex Mini-Fit Jr 8P", 8));
        assert_eq!(molex.cell(6, 1), Vec2::new(-4.2, 2.1));
        assert_eq!(molex.cell(6, 6), Vec2::new(4.2, -2.1));
        assert_eq!(PinLayout::infer(&meta("M8 Ring Lug", 1)), PinLayout::Point);
        assert_eq!(PinLayout::infer(&meta("JST PH 2P", 2)).cell(2, 2), Vec2::new(1.0, 0.0));
        assert_eq!(PinLayout::infer(&meta("some plug", 4)), PinLayout::Row { pitch_mm: 3.0 });
        assert_eq!(molex.cell(0, 9), Vec2::ZERO);
    }

    #[test]
    fn wires_run_from_pin_to_pin() {
        let spine = [PathSpan::Line { a: Vec3::ZERO, b: Vec3::X * 200.0 }];
        let conductors = wires(4, 1.5);
        let layout = PinLayout::TwoRows { pitch_mm: 3.0, first_up: true };
        let fan =
            |exit: Vec3| PinFan { exit, row: None, pad_normal: None, layout, pincount: 4, pins: vec![1, 2, 3, 4], stub_mm: 5.0, length_mm: None };
        let (start, end) = (BundleEnd::Pins(fan(Vec3::X)), BundleEnd::Pins(fan(Vec3::X * -1.0)));
        let sheath = SheathSpec { bare_ends_mm: [30.0, 30.0], windows_mm: vec![[90.0, 110.0]], cuff_mm: 8.0, ..SheathSpec::default() };
        let spec = BundleSpec {
            spine: &spine,
            conductors: &conductors,
            lay: BundleLay::Parallel,
            hints: &[],
            start: Some(&start),
            end: Some(&end),
            sheath: Some(&sheath),
            dynamic: false,
        };
        let laid = lay_bundle(&spec).unwrap();
        assert_eq!(laid.wires.len(), 4);
        assert_eq!(laid.sheath.len(), 6);
        for w in &laid.wires {
            assert!(w.bends_ok(), "{w:?}");
            assert!(w.length_mm >= 200.0 && w.length_mm < 203.0);
        }
        let rows = conductor_cut_rows(&conductors, &laid, 0.05, [10.0, 10.0], 5.0);
        assert!(rows.iter().all(|r| r.cut_length_mm == 230.0 || r.cut_length_mm == 235.0), "{rows:?}");
        let short = BundleEnd::Pins(PinFan { pins: vec![1], ..fan(Vec3::X) });
        assert!(lay_bundle(&BundleSpec { start: Some(&short), ..spec }).is_err());
        // Where the bundle runs on into another, each wire ends at its own place.
        let places = cad_geom::harness_bundle::split_places(Vec3::X, &[0.75; 4], CONDUCTOR_GAP_MM).unwrap();
        let split = BundleEnd::Places(places.clone());
        let laid = lay_bundle(&BundleSpec { end: Some(&split), ..spec }).unwrap();
        for (w, place) in laid.wires.iter().zip(places) {
            assert!(cad_geom::harness_drc::point_distance(w.spans.last().unwrap().end(), Vec3::X * 200.0 + place) < 1e-6);
        }
    }
}

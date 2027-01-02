//! Manual welding notes, independent of modelled beads, sheets and leaders (#7259).
//!
//! [`Weld`] stores manufacturing intent in millimetres. [`Convention`] is an explicit rendering
//! choice, never a reinterpretation of that intent. [`Weld::draw`] produces original paper
//! strokes and measured text in local x-right/y-up millimetres. Its origin is the reference-line
//! elbow, for a later leader; it does not draw an arrow or attach anything to a model.
//!
//! This is a bounded basic subset, not certification to the complete standards. See
//! `docs/weld-symbols.md` for clause references, supported combinations and layout limits.
//! ISO intermittent clear spacing is derived from stored centre pitch, never confused
//! with it; unsupported combinations return errors.
//!
//! The commands that take a symbol publish [`Weld`]'s own schema, so the doc comments on it and
//! on the types in it are what their callers read.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use cad_geom::Aabb2;
use cad_geom::rigid::Rigid2;
use cad_values::{Loop2, Region2, Seg2, Vec2};

use solidcraft_geom::paper::{Dashes, Item};

use crate::symbol_standard::{Layout, Staggered, Strip};

mod shelf;
pub use shelf::LEG_SIGN;
pub(crate) use shelf::reinforcement_off;

/// Engineering dimensions accepted by this record, in mm (not drawing scale).
pub const MIN_DIMENSION_MM: f64 = 1e-6;
pub const MAX_DIMENSION_MM: f64 = 100_000.0;
/// A single line of complementary information, in UTF-8 bytes.
pub const MAX_TAIL_BYTES: usize = 512;
/// What the tail says of a hole welded shut (AlexanderMech, 21 Dec, W135).
pub(crate) const HOLE_SHUT: &str = "hole welded shut";

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("welding symbol: {0}")]
pub struct Invalid(pub &'static str);
pub type Result<T> = std::result::Result<T, Invalid>;

fn require(ok: bool, message: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(Invalid(message)) }
}

/// Semantic side of the joint, independent of the line's page position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Arrow,
    Other,
}

/// The elementary shapes supported here. A groove welded from both sides (double V, double bevel)
/// is its single shape on each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "SymbolKind")]
pub enum Kind {
    Fillet,
    SquareButt,
    SingleVButt,
    SingleBevelButt,
    /// A single V with a broad root face (Y).
    VBroadRootButt,
    /// A single bevel with a broad root face.
    BevelBroadRootButt,
    SingleUButt,
    SingleJButt,
    /// A flare-V: the groove between two round faces (ISO 2553:2019 Table 1 No. 8).
    FlareVButt,
    /// A flare bevel: the groove between a flat face and a round one (ISO 2553:2019 Table 1 No. 9).
    FlareBevelButt,
    Edge,
    /// A plug or a slot weld.
    Plug,
    /// A fusion spot, made from this side.
    Spot,
    /// A resistance spot, between the sheets: drawn on the middle of the reference line.
    ResistanceSpot,
    /// A fusion seam, made from this side.
    Seam,
    /// A resistance seam, between the sheets: drawn on the middle of the reference line.
    ResistanceSeam,
    /// A stake weld, a beam weld through a flange into the web under it (ISO 2553:2019 3.23,
    /// Table 1 No. 22): a narrow triangle standing on its point.
    Stake,
    Stud,
    Surfacing,
    /// A backing run on the side away from a groove weld.
    BackingRun,
    /// A backing strip on the side away from a groove weld.
    BackingStrip,
    /// The root reinforcement on the side away from a groove weld made from one side, melted through: a filled
    /// half round, with its height where one is asked (ISO 2553:2019 4.5.5; AWS A2.4:2012 6.13).
    MeltThrough,
}

impl Kind {
    /// Its name in words.
    pub fn name(self) -> &'static str {
        match self {
            Self::Fillet => "fillet",
            Self::SquareButt => "square butt",
            Self::SingleVButt => "single-V butt",
            Self::SingleBevelButt => "single-bevel butt",
            Self::VBroadRootButt => "single-V butt with broad root face",
            Self::BevelBroadRootButt => "single-bevel butt with broad root face",
            Self::SingleUButt => "single-U butt",
            Self::SingleJButt => "single-J butt",
            Self::FlareVButt => "flare-V butt",
            Self::FlareBevelButt => "flare-bevel butt",
            Self::Edge => "edge",
            Self::Plug => "plug",
            Self::Spot => "spot",
            Self::ResistanceSpot => "resistance spot",
            Self::Seam => "seam",
            Self::ResistanceSeam => "resistance seam",
            Self::Stake => "stake",
            Self::Stud => "stud",
            Self::Surfacing => "surfacing",
            Self::BackingRun => "backing run",
            Self::BackingStrip => "backing strip",
            Self::MeltThrough => "melt-through",
        }
    }

    /// A groove weld between two edges: the kinds that take a penetration depth.
    pub fn is_butt(self) -> bool {
        matches!(
            self,
            Self::SquareButt
                | Self::SingleVButt
                | Self::SingleBevelButt
                | Self::VBroadRootButt
                | Self::BevelBroadRootButt
                | Self::SingleUButt
                | Self::SingleJButt
                | Self::FlareVButt
                | Self::FlareBevelButt
        )
    }

    /// A groove cut into the plates' edges, so with a depth of its own: not a square groove, nor
    /// a flare one, which lies between the parts' own round faces.
    fn is_prepared(self) -> bool {
        matches!(
            self,
            Self::SingleVButt | Self::SingleBevelButt | Self::VBroadRootButt | Self::BevelBroadRootButt | Self::SingleUButt | Self::SingleJButt
        )
    }

    /// The kinds that take one plain size (a diameter, a width, a thickness).
    pub(crate) fn takes_nominal(self) -> bool {
        matches!(
            self,
            Self::Edge
                | Self::Plug
                | Self::Spot
                | Self::ResistanceSpot
                | Self::Seam
                | Self::ResistanceSeam
                | Self::Stake
                | Self::Stud
                | Self::Surfacing
                | Self::MeltThrough
        )
    }

    /// Laid one by one in a row, not in lengths: n (e), e centre to centre (ISO 2553:2019 5.6, 5.8, 5.11).
    fn in_rows(self) -> bool {
        self.is_spot() || matches!(self, Self::Stud | Self::Plug)
    }

    /// Whether `convention` puts how many there are in brackets outside the sign, not beside it
    /// ([`crate::symbol_standard::Lengths::counted_outside`]).
    pub fn counted_outside(self, convention: Convention) -> bool {
        convention.standard().lengths.counted_outside.contains(&self)
    }

    /// A spot weld, made by resistance or by fusion.
    pub fn is_spot(self) -> bool {
        matches!(self, Self::Spot | Self::ResistanceSpot)
    }

    /// Drawn on the middle of the reference line, whichever side it is given on.
    pub fn is_centred(self) -> bool {
        matches!(self, Self::ResistanceSpot | Self::ResistanceSeam)
    }
}

/// A dimension's meaning is retained when changing the rendering convention.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "mm", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "SymbolSize")]
pub enum Size {
    /// A fillet's leg.
    Leg(#[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))] f64),
    /// A fillet's throat. Not drawn to AWS A2.4.
    Throat(#[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))] f64),
    /// A fillet's: ISO deep penetration needs both the total and nominal throat dimensions, the
    /// total the larger. Not drawn to AWS A2.4.
    DeepPenetrationThroat {
        #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
        total_mm: f64,
        #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
        nominal_mm: f64,
    },
    /// A groove weld's penetration depth.
    ButtPenetration(#[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))] f64),
    /// A fillet's two legs where they differ: the leg on the first member, then the other.
    UnequalLegs {
        #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
        first_mm: f64,
        #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
        second_mm: f64,
    },
    /// The one plain size of an edge, spot, seam, stake, stud or surfacing weld; a plug's depth of filling; the height of a
    /// root reinforcement.
    Nominal(#[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))] f64),
    /// A plug's hole where the parts meet: its diameter, or a `slot`'s width, and the depth of filling
    /// where it is not filled full.
    Hole {
        #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
        wide_mm: f64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        slot: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
        depth_mm: Option<f64>,
    },
}

impl Size {
    fn value(self) -> f64 {
        match self {
            Self::Leg(v) | Self::Throat(v) | Self::ButtPenetration(v) | Self::Nominal(v) => v,
            Self::DeepPenetrationThroat { total_mm, .. } => total_mm,
            Self::UnequalLegs { first_mm, .. } => first_mm,
            Self::Hole { wide_mm, .. } => wide_mm,
        }
    }

    /// A plug's depth of filling, where it is not filled full.
    pub(crate) fn filling(self) -> Option<f64> {
        match self {
            Self::Nominal(depth) => Some(depth),
            Self::Hole { depth_mm, .. } => depth_mm,
            _ => None,
        }
    }

    /// Each of its dimensions put through `f`.
    #[must_use]
    pub fn map(self, f: impl Fn(f64) -> f64) -> Self {
        match self {
            Self::Leg(v) => Self::Leg(f(v)),
            Self::Throat(v) => Self::Throat(f(v)),
            Self::DeepPenetrationThroat { total_mm, nominal_mm } => Self::DeepPenetrationThroat { total_mm: f(total_mm), nominal_mm: f(nominal_mm) },
            Self::ButtPenetration(v) => Self::ButtPenetration(f(v)),
            Self::UnequalLegs { first_mm, second_mm } => Self::UnequalLegs { first_mm: f(first_mm), second_mm: f(second_mm) },
            Self::Nominal(v) => Self::Nominal(f(v)),
            Self::Hole { wide_mm, slot, depth_mm } => Self::Hole { wide_mm: f(wide_mm), slot, depth_mm: depth_mm.map(f) },
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Leg(_) => "leg",
            Self::Throat(_) => "throat",
            Self::DeepPenetrationThroat { .. } => "deep penetration throat",
            Self::ButtPenetration(_) => "butt penetration",
            Self::UnequalLegs { .. } => "first leg",
            Self::Nominal(_) => "size",
            Self::Hole { slot: false, .. } => "hole diameter",
            Self::Hole { slot: true, .. } => "slot width",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Contour {
    /// Straight-face mark: ISO flush; AWS flat for fillets, flush for grooves.
    /// Does not choose a finishing operation.
    Flush,
    Convex,
    Concave,
    /// Toes blended smoothly over a convex face (ISO 2553:2019 Table 3 No. 4): ISO's own sign.
    /// AWS A2.4 has none (2012 Annex F, supplementary symbols table) and draws the convex mark.
    ToesBlended,
}

/// What lies in a groove's root before welding, as the symbol draws it ([`Weld::draw_with_root`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootSign {
    /// A spacer between the edges: an empty box on the middle of the reference line, the signs of the two sides
    /// standing on it (ISO 2553:2019 Table 3 No. 8, 4.7.3; AWS A2.4:2012 7.9, Figure 28 (B)).
    Spacer,
    /// A consumable insert: an empty square on the side of the line away from the groove's sign (ISO 2553:2019 Table 3
    /// No. 9; AWS A2.4:2012 7.10, Figure 29).
    Insert,
}

/// The spacer's box, wide and high, and the insert's square, as parts of the sign's height: measured beside the V of ISO
/// 2553:2019 Table 3 No. 8 and 9, which give no numbers.
const SPACER_BOX: [f64; 2] = [0.8, 0.6];
const INSERT_SQUARE: f64 = 0.6;

/// Centre-to-centre pitch, never the clear gap between elements. A weld laid in lengths needs a
/// `length_mm` at least 1e-6 mm shorter than the pitch; spots, studs and plugs in round holes in
/// series are a count and a pitch, with no length. Each side has its own, or none where it is
/// continuous (AWS A2.4:2012 Figure 10(B)). Not for a surfacing weld, a backing run, a backing strip
/// or a melt-through, nor together with `all_round` on a symbol drawn by hand.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Intermittent {
    /// Number of elements when specified, at least 2. An omitted ISO count covers the joint length.
    /// AWS A2.4 has no form for counted lengths, only for spots, studs and round plugs in series.
    /// This count never repeats geometry here.
    #[schemars(range(min = MIN_COUNT))]
    pub count: Option<u16>,
    #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
    pub pitch_mm: f64,
    /// Its elements lie opposite the spaces on the other side (ISO 2553:2019 3.11.2); read where both
    /// sides say so. Left out of the file when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub staggered: bool,
}

/// The weld on one side of the joint, its dimensions in mm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "SymbolSide")]
pub struct WeldSide {
    pub kind: Kind,
    pub size: Option<Size>,
    /// Nominal length, or length of each element when intermittent.
    #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
    pub length_mm: Option<f64>,
    pub intermittent: Option<Intermittent>,
    pub contour: Option<Contour>,
    /// A groove weld's root gap `b`, written inside its sign (ISO 2553:2019 6.2, Table 7; AWS
    /// A2.4:2012 7.3.1). Both sides of a double groove hold it; it is drawn on one of them only,
    /// as 6.2 asks. Left out of the file when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
    pub gap_mm: Option<f64>,
    /// A groove weld's included angle in degrees, written outside its sign (ISO 2553:2019 6.3,
    /// Table 8). Left out of the file when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = MIN_ANGLE_DEG), extend("exclusiveMaximum" = MAX_ANGLE_DEG))]
    pub angle_deg: Option<f64>,
    /// A fillet laid over a groove weld from this side, its leg or its throat: its sign stands past
    /// the groove's (ISO 2553:2019 Table 2 No. 4, AWS A2.4:2012 6.5 and Figure 7), its size to its
    /// left, and `contour` is then its face's. Left out of the file when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fillet: Option<Size>,
    /// How deep a groove is cut into the plates (depth of groove, or depth of bevel), beside the
    /// depth its weld reaches ([`Size::ButtPenetration`]), which may be more or less. Only AWS
    /// writes it, left of the weld size: `10(16)` (Althouse et al., Modern Welding, 12th ed., Figs.
    /// 3-21 and 3-30, which letter the two S(E); AWS A2.4:2012 letters them D(S), its Foreword).
    /// Given with the symbol, never worked out from a weld's settings. Left out of the file when
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = MIN_DIMENSION_MM, max = MAX_DIMENSION_MM))]
    pub groove_depth_mm: Option<f64>,
}

impl WeldSide {
    pub fn validate(&self) -> Result<()> {
        if let Some(fillet) = self.fillet {
            dimension(fillet.value())?;
            require(self.kind.is_butt(), "a fillet is laid over a groove weld")?;
            require(matches!(fillet, Size::Leg(_) | Size::Throat(_)), "a fillet over a groove is given by its leg or its throat")?;
        }
        if let Some(depth) = self.groove_depth_mm {
            dimension(depth)?;
            require(self.kind.is_prepared(), "a groove depth belongs to a V, bevel, U or J groove weld")?;
            require(matches!(self.size, Some(Size::ButtPenetration(_))), "a groove depth needs the groove weld's size beside it")?;
        }
        if let Some(gap) = self.gap_mm {
            dimension(gap)?;
            require(self.kind.is_butt(), "a root gap belongs to a groove weld")?;
        }
        if let Some(angle) = self.angle_deg {
            require(angle.is_finite() && (MIN_ANGLE_DEG..MAX_ANGLE_DEG).contains(&angle), "an included angle must be from 0.1 to under 360 degrees")?;
            require(self.kind.is_butt(), "an included angle belongs to a groove weld")?;
        }
        if let Some(size) = self.size {
            dimension(size.value())?;
            if let Size::DeepPenetrationThroat { total_mm, nominal_mm } = size {
                dimension(nominal_mm)?;
                require(total_mm > nominal_mm, "deep penetration throat must exceed nominal throat")?;
            }
            if let Size::UnequalLegs { second_mm, .. } = size {
                dimension(second_mm)?;
            }
            if let Size::Hole { depth_mm: Some(depth), .. } = size {
                dimension(depth)?;
            }
            require(
                match size {
                    Size::Leg(_) | Size::Throat(_) | Size::DeepPenetrationThroat { .. } | Size::UnequalLegs { .. } => self.kind == Kind::Fillet,
                    Size::ButtPenetration(_) => self.kind.is_butt(),
                    Size::Nominal(_) => self.kind.takes_nominal(),
                    Size::Hole { .. } => self.kind == Kind::Plug,
                },
                "size meaning does not match weld kind",
            )?;
        }
        if let Some(length) = self.length_mm {
            dimension(length)?;
        }
        if let Some(i) = self.intermittent {
            // n × l (e) for a weld laid in lengths: fillets and butt welds (ISO 2553:2019 5.3.2,
            // Table 6 No. 1.3), plug welds in elongated holes (5.7), seams (5.9) and edge welds.
            // Spots, studs and plugs in round holes in series are n (e), counted, with no length and
            // e centre to centre (5.8, 5.11, 5.6, Table 6 No. 5.1, 8.1, 3.3).
            require(
                !matches!(self.kind, Kind::Surfacing | Kind::BackingRun | Kind::BackingStrip | Kind::MeltThrough),
                "intermittent lengths are for welds laid along a joint",
            )?;
            require(i.count.is_none_or(|n| n >= MIN_COUNT), "intermittent count must be at least two")?;
            dimension(i.pitch_mm)?;
            // (a plug with a length is a slot: n × l (e))
            if self.kind.in_rows() && !(self.kind == Kind::Plug && self.length_mm.is_some()) {
                require(i.count.is_some() && self.length_mm.is_none(), "spots, studs and plugs in series are a count and a spacing, with no length")?;
            } else {
                let length = self.length_mm.ok_or(Invalid("pitch needs an element length"))?;
                require(i.pitch_mm >= length + MIN_DIMENSION_MM, "pitch must exceed element length by at least 1e-6 mm")?;
            }
        }
        Ok(())
    }
}

/// A welding symbol's content, independent of bead geometry.
/// No model, source path or sheet attachment is needed for an ordinary manual note.
/// With neither elementary symbol, a non-empty tail gives the details elsewhere.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "WeldSymbol")]
pub struct Weld {
    pub arrow_side: Option<WeldSide>,
    pub other_side: Option<WeldSide>,
    pub all_round: bool,
    pub field: bool,
    /// One plain line that is not blank, at most 512 bytes of UTF-8.
    #[schemars(length(min = 1, max = MAX_TAIL_BYTES))]
    pub tail: Option<String>,
}

/// The smallest included angle a symbol writes, in degrees: one that still shows at a tenth.
const MIN_ANGLE_DEG: f64 = 0.1;
/// An included angle is under this, in degrees.
const MAX_ANGLE_DEG: f64 = 360.0;
/// The fewest elements an intermittent weld counts.
const MIN_COUNT: u16 = 2;

fn dimension(value: f64) -> Result<()> {
    require(value.is_finite() && (MIN_DIMENSION_MM..=MAX_DIMENSION_MM).contains(&value), "dimension must be finite and between 1e-6 and 100000 mm")
}

/// The step a size worked out (not typed) is written to, mm: a tenth, or a thousandth of an inch in a
/// design in inches or feet (its length unit is `mm_per_unit` mm).
pub(crate) fn size_step(mm_per_unit: f64) -> f64 {
    let inches = mm_per_unit / 25.4;
    if inches > 0.5 && (inches - inches.round()).abs() < 1e-9 { 0.0254 } else { 0.1 }
}

/// `v` to the nearest `step`, never to nothing.
pub(crate) fn to_step(v: f64, step: f64) -> f64 {
    // (by the steps in one mm: a tenth is then the number typed, 1.4 and not 1.4000000000000001)
    (v / step).round().max(1.0) / (1.0 / step)
}

/// A length in mm read from the parts or the picks, not typed, as it is written: to a tenth of
/// [`size_step`], a hundredth of a mm or a ten-thousandth of an inch, as Size up to measures.
pub(crate) fn measured(v: f64, mm_per_unit: f64) -> f64 {
    to_step(v, size_step(mm_per_unit) / 10.0)
}

impl Weld {
    /// The note as `convention` writes it, its lengths in the design's unit of `mm_per_unit` mm: what
    /// [`Weld::draw`] is given to show. For drawing only: the note kept is in mm.
    ///
    /// AWS A2.4:2012 sizes a fillet by its leg, never its throat: the leg is the throat times the
    /// square root of two (Annex F5). It writes intermittent lengths as length-pitch, with no count
    /// (8.4.1, 8.4.2), but for the signs that have theirs outside them ([`Kind::counted_outside`]).
    #[must_use]
    pub fn shown(&self, convention: Convention, mm_per_unit: f64) -> Self {
        let mut note = self.clone();
        let standard = convention.standard();
        if standard.layout.writes_text() {
            // (it has no tail: what the tail says stays in the lists)
            note.tail = None;
        }
        let leg = |throat: f64| Some(Size::Leg(to_step(throat * std::f64::consts::SQRT_2, standard.size_step(mm_per_unit))));
        for side in [&mut note.arrow_side, &mut note.other_side].into_iter().flatten() {
            if standard.by_leg {
                side.fillet = match side.fillet {
                    Some(Size::Throat(throat)) => leg(throat),
                    fillet => fillet,
                };
                side.size = match side.size {
                    Some(Size::Throat(throat) | Size::DeepPenetrationThroat { nominal_mm: throat, .. }) => leg(throat),
                    size => size,
                };
            }
            side.intermittent = side.intermittent.filter(|_| standard.lengths.spots.is_some() || !side.kind.is_spot());
            // (a row with no length, of spots, is told from one by its count)
            if let Some(row) = side.intermittent.as_mut().filter(|_| !standard.lengths.count && side.length_mm.is_some()) {
                row.count = None;
            }
        }
        // (a plug's, a seam's and a stud's number stays: AWS writes it, outside the sign)
        for (side, own) in [(&mut note.arrow_side, &self.arrow_side), (&mut note.other_side, &self.other_side)] {
            if let (Some(side), Some(own)) = (side, own)
                && side.kind.counted_outside(convention)
            {
                side.intermittent = own.intermittent;
            }
        }
        for side in [&mut note.arrow_side, &mut note.other_side].into_iter().flatten() {
            side.size = side.size.filter(|_| !standard.rules.no_size.contains(&side.kind));
        }
        if mm_per_unit.is_finite() && mm_per_unit > 0.0 { note.map_lengths(|mm| mm / mm_per_unit) } else { note }
    }

    /// Each length of the note put through `f` (its angles are none).
    pub(crate) fn map_lengths(&self, f: impl Fn(f64) -> f64) -> Self {
        let mut note = self.clone();
        for side in [&mut note.arrow_side, &mut note.other_side].into_iter().flatten() {
            side.size = side.size.map(|size| size.map(&f));
            side.fillet = side.fillet.map(|size| size.map(&f));
            side.length_mm = side.length_mm.map(&f);
            side.gap_mm = side.gap_mm.map(&f);
            side.groove_depth_mm = side.groove_depth_mm.map(&f);
            side.intermittent = side.intermittent.map(|row| Intermittent { pitch_mm: f(row.pitch_mm), ..row });
        }
        note
    }

    /// A seam's symbol drawn as the stake weld it is (laid through a flange into a web), sized by
    /// `d`, its width at the faying surface (ISO 2553:2019 5.13, Table 6 No. 5.3), or with no
    /// size while it has none, written for a design whose length unit is `mm_per_unit` mm. Other
    /// kinds are kept.
    #[must_use]
    pub fn as_stake(mut self, d: Option<f64>, mm_per_unit: f64) -> Self {
        for side in [&mut self.arrow_side, &mut self.other_side].into_iter().flatten() {
            if matches!(side.kind, Kind::Seam | Kind::ResistanceSeam | Kind::Stake) {
                side.kind = Kind::Stake;
                side.size = d.map(|d| Size::Nominal(measured(d, mm_per_unit)));
            }
        }
        self
    }

    /// A plug's symbol with its hole, `(width, slot, a slot's length)` in mm as read where the parts meet
    /// ([`crate::weld_build::plug_hole`]): "d" and a round hole's diameter, "c" and a slot's width (ISO
    /// 2553:2019 5.6, 5.7), and the slot's length to the right of the sign (JIS Z 3021:2016 5.7; AWS A2.4:2012 10.3)
    /// where it is not one of a row, which has its lengths; written for a design whose length unit is `mm_per_unit`
    /// mm. Its depth of filling stays, as do other kinds; with none it is as it was.
    #[must_use]
    pub fn with_hole(mut self, hole: Option<(f64, bool, Option<f64>)>, mm_per_unit: f64) -> Self {
        let Some((wide, slot, long)) = hole else { return self };
        for side in [&mut self.arrow_side, &mut self.other_side].into_iter().flatten().filter(|side| side.kind == Kind::Plug) {
            side.size = Some(Size::Hole { wide_mm: measured(wide, mm_per_unit), slot, depth_mm: side.size.and_then(Size::filling) });
            if side.intermittent.is_none() {
                side.length_mm = side.length_mm.or(long.map(|long| measured(long, mm_per_unit)));
            }
        }
        self
    }

    /// A plug's symbol drawn as that of a hole welded shut, with no part under it. A plug joins a
    /// second part (ISO/TR 25901-1:2016 2.1.6.12), so this is the basic welding symbol, with no
    /// elementary symbol on the line (ISO 2553:2019 4.2), and the words after what the tail says.
    /// Other kinds are kept.
    #[must_use]
    pub fn as_hole_shut(mut self) -> Self {
        if ![&self.arrow_side, &self.other_side].into_iter().flatten().any(|side| side.kind == Kind::Plug) {
            return self;
        }
        (self.arrow_side, self.other_side) = (None, None);
        self.tail = Some(match self.tail {
            None => HOLE_SHUT.into(),
            Some(tail) if tail.len() + HOLE_SHUT.len() < MAX_TAIL_BYTES => format!("{tail}/{HOLE_SHUT}"),
            // (no room left: what was typed is kept)
            Some(tail) => tail,
        });
        self
    }

    /// Write a groove's root gap and included angles ([the arrow side's, the other side's]; the
    /// other side takes the arrow side's where it has none) on its groove signs: the gap as given, for a
    /// tenth of a millimetre is not the inches typed (W549), the angles to a tenth. A gap or angle that
    /// rounds to nothing is left off, as is every sign that is no groove's.
    pub fn mark_groove(&mut self, gap_mm: Option<f64>, angles_deg: [Option<f64>; 2]) {
        let tenth = |v: Option<f64>| v.map(|v| (v * 10.0).round() / 10.0).filter(|v| v.is_finite() && *v >= MIN_ANGLE_DEG);
        let (gap, [arrow, other]) = (tenth(gap_mm).and(gap_mm), angles_deg.map(tenth));
        for (side, angle) in [(&mut self.arrow_side, arrow), (&mut self.other_side, other.or(arrow))] {
            if let Some(side) = side.as_mut().filter(|s| s.kind.is_butt()) {
                (side.gap_mm, side.angle_deg) = (gap, angle);
            }
        }
    }

    /// The note as its reference lines, the first operation first (ISO 2553:2019 4.7.3, AWS
    /// A2.4:2012 6.7.1). One line, but for a groove weld with a back or backing weld opposite where the
    /// standard gives each a line ([`BackRun::Lines`](crate::symbol_standard::BackRun::Lines)): the back weld's
    /// (`back_run_after`) past the groove's, the backing weld's before it (A2.4:2012 7.7.1 to 7.7.3).
    #[must_use]
    pub fn operations(&self, convention: Convention, back_run_after: bool) -> Vec<Weld> {
        let run = |side: &Option<WeldSide>| side.as_ref().is_some_and(|s| s.kind == Kind::BackingRun);
        let groove = |side: &Option<WeldSide>| side.as_ref().is_some_and(|s| s.kind.is_butt());
        let arrow = Weld { other_side: None, ..self.clone() };
        let other = Weld { arrow_side: None, ..self.clone() };
        let (groove, run) = if convention.standard().rules.back_run != crate::symbol_standard::BackRun::Lines {
            return vec![self.clone()];
        } else if groove(&self.arrow_side) && run(&self.other_side) {
            (arrow, other)
        } else if run(&self.arrow_side) && groove(&self.other_side) {
            (other, arrow)
        } else {
            return vec![self.clone()];
        };
        // (what the tail says is the weld's: once, on the groove's line)
        let run = Weld { tail: None, ..run };
        if back_run_after { vec![groove, run] } else { vec![run, groove] }
    }

    /// The groove depths given with this symbol, [the arrow side's, the other side's], each with the
    /// groove it was given for: what a symbol built from a weld's settings has not
    /// ([`Self::keep_groove_depths`]).
    pub fn groove_depths(&self) -> [Option<(Kind, f64)>; 2] {
        [&self.arrow_side, &self.other_side].map(|side| side.as_ref().and_then(|s| s.groove_depth_mm.map(|depth| (s.kind, depth))))
    }

    /// Give this symbol, built again from its weld's edited settings, the groove depths of the one
    /// before ([`Self::groove_depths`]): on each side that is still the same groove with a weld size.
    pub fn keep_groove_depths(&mut self, given: [Option<(Kind, f64)>; 2]) {
        for (side, given) in [&mut self.arrow_side, &mut self.other_side].into_iter().zip(given) {
            if let (Some(side), Some((kind, depth))) = (side, given)
                && side.kind == kind
                && matches!(side.size, Some(Size::ButtPenetration(_)))
            {
                side.groove_depth_mm = Some(depth);
            }
        }
    }

    /// Check after deserializing and before accepting an edit. Encoded-input boundaries must
    /// additionally cap bytes/nesting before parsing. Text and geometry also call this check.
    pub fn validate(&self) -> Result<()> {
        self.valid(false)
    }

    /// [`Self::validate`]; with `round_in_lengths` ([`Layout::round_in_lengths`]) a weld laid in lengths may go
    /// all round.
    pub(crate) fn valid(&self, round_in_lengths: bool) -> Result<()> {
        require(self.arrow_side.is_some() || self.other_side.is_some() || self.tail.is_some(), "a note needs a weld kind or a tail")?;
        for side in [&self.arrow_side, &self.other_side].into_iter().flatten() {
            side.validate()?;
            require(
                round_in_lengths || !(self.all_round && side.intermittent.is_some()),
                "all-round and intermittent are not combined in this subset",
            )?;
        }
        if let Some(tail) = &self.tail {
            require(tail.len() <= MAX_TAIL_BYTES && !tail.trim().is_empty(), "tail must contain text and be at most 512 bytes")?;
            require(solidcraft_geom::plain_text::is_plain_line(tail), "tail must be a plain single line without controls or invisible formatting")?;
        }
        Ok(())
    }

    /// Whether both sides have lengths with a pitch, which can then be staggered.
    pub fn rows_on_both_sides(&self) -> bool {
        [&self.arrow_side, &self.other_side].into_iter().all(|side| side.as_ref().is_some_and(|side| side.intermittent.is_some()))
    }

    /// Whether the lengths on one side lie opposite the spaces on the other.
    pub(crate) fn is_staggered(&self) -> bool {
        let row = |side: &Option<WeldSide>| side.as_ref().and_then(|s| s.intermittent).is_some_and(|row| row.staggered);
        row(&self.arrow_side) && row(&self.other_side)
    }

    /// A lossless, human-readable semantic summary, not a standards callout or a parser format.
    /// Values are in mm and retain their full stored precision; tail text is quoted.
    pub fn text(&self) -> Result<String> {
        self.validate()?;
        // (lengths opposite each other on both sides are a chain)
        let sides = self.arrow_side.as_ref().zip(self.other_side.as_ref());
        let chain = sides.is_some_and(|(a, b)| a.intermittent == b.intermittent && a.length_mm == b.length_mm);
        let arrangement = if self.is_staggered() {
            "staggered"
        } else if chain {
            "chain"
        } else {
            "intermittent"
        };
        let mut parts = Vec::new();
        for (name, side) in [("arrow", &self.arrow_side), ("other", &self.other_side)] {
            if let Some(s) = side {
                let mut text = format!("{name}: {}", s.kind.name());
                if let Some(size) = s.size {
                    text.push_str(&format!(", {}={} mm", size.name(), size.value()));
                    if let Size::DeepPenetrationThroat { nominal_mm, .. } = size {
                        text.push_str(&format!(", nominal throat={nominal_mm} mm"));
                    }
                    if let Size::UnequalLegs { second_mm, .. } = size {
                        text.push_str(&format!(", second leg={second_mm} mm"));
                    }
                    if let Size::Hole { depth_mm: Some(depth), .. } = size {
                        text.push_str(&format!(", depth of filling={depth} mm"));
                    }
                }
                if let Some(depth) = s.groove_depth_mm {
                    text.push_str(&format!(", groove depth={depth} mm"));
                }
                if let Some(gap) = s.gap_mm {
                    text.push_str(&format!(", root gap={gap} mm"));
                }
                if let Some(angle) = s.angle_deg {
                    text.push_str(&format!(", included angle={angle} degrees"));
                }
                if let Some(fillet) = s.fillet {
                    text.push_str(&format!(", fillet over it, {}={} mm", fillet.name(), fillet.value()));
                }
                if let Some(length) = s.length_mm {
                    text.push_str(&format!(", length={length} mm"));
                }
                if let Some(i) = s.intermittent {
                    if let Some(n) = i.count {
                        text.push_str(&format!(", {arrangement} count={n}"));
                    }
                    text.push_str(&format!(", {arrangement} pitch={} mm", i.pitch_mm));
                }
                if let Some(c) = s.contour {
                    text.push_str(match c {
                        Contour::Flush => ", flat/flush face",
                        Contour::Convex => ", convex",
                        Contour::Concave => ", concave",
                        Contour::ToesBlended => ", toes blended smoothly",
                    });
                }
                parts.push(text);
            }
        }
        if self.all_round {
            parts.push("all round".into());
        }
        if self.field {
            parts.push("field".into());
        }
        if let Some(tail) = &self.tail {
            parts.push(format!("tail={tail:?}"));
        }
        Ok(parts.join("; "))
    }
}

/// Page position of the identification (dashed) line in ISO system A.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentificationLine {
    Above,
    Below,
}

/// How far ISO system A's dashed identification line runs from the continuous line, in
/// lettering heights: close beside it.
pub(crate) const IDENTIFICATION_GAP: f64 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Convention {
    #[serde(rename = "iso2553_2019_a")]
    Iso2553_2019A { identification: IdentificationLine },
    #[serde(rename = "iso2553_2019_b")]
    Iso2553_2019B,
    #[serde(rename = "aws_a2_4_2020")]
    AwsA2_4_2020,
    #[serde(rename = "jis_z_3021_2016")]
    JisZ3021_2016,
    /// With what its symbol says of the weld that the note does not hold ([`Convention::of_weld`]): what
    /// becomes of a backing strip, and that it runs round three sides of a part.
    #[serde(rename = "gb_t_324_2008")]
    GbT324_2008 { backing: Option<Strip>, three_sides: bool },
    /// With whether the weld runs round three sides of a part, as [`Self::GbT324_2008`].
    #[serde(rename = "gost_2_312_72")]
    Gost2_312_72 { three_sides: bool },
}

/// Lettering height and line width on paper, never multiplied by a model/view scale.
/// AWS geometry uses the SI reference profile scaled with this height; ISO layout choices and
/// the distinction between mandatory rules and informative guidance are in docs/weld-symbols.md.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub height_mm: f64,
    pub width_mm: f64,
}

impl Default for Style {
    fn default() -> Self {
        Self { height_mm: 3.5, width_mm: 0.35 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    Size(Side),
    /// The size of a fillet laid over the side's groove.
    Fillet(Side),
    Length(Side),
    /// A groove's root gap, inside its sign.
    Gap(Side),
    /// A groove's included angle, outside its sign.
    Angle(Side),
    /// A finishing method's letter, past the contour sign: there only where the standard has such letters,
    /// and empty until [`Drawing::finish`].
    Finishing(Side),
    /// The letters of a backing strip, inside its sign.
    Backing(Side),
    Tail,
}

/// Left-aligned baseline in local paper mm. Draw with the very same font/height used by the
/// measurement callback; no font glyphs or guessed character widths are supplied here.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub role: TextRole,
    pub text: String,
    pub baseline: Vec2,
    pub height_mm: f64,
    pub width_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub convention: Convention,
    pub items: Vec<Item>,
    pub text: Vec<Text>,
    /// From the elbow (0,0) to the tail junction, along +x: the first line's, of several.
    pub reference_length_mm: f64,
}

impl Drawing {
    /// The box round its lines and its lettering, each run of it from a quarter of its height under
    /// the baseline, for the letters that hang.
    fn ink(&self) -> Aabb2 {
        use cad_geom::prelude::*;
        let mut ink = Aabb2::EMPTY;
        for item in &self.items {
            let path = match item {
                Item::Stroke { path, .. } => path,
                Item::Fill { region } => &region.outer.segs,
                Item::Text(_) | Item::Picture(_) => continue,
            };
            for seg in path {
                ink = ink.union(&seg.bounds());
            }
        }
        for t in &self.text {
            ink.extend([t.baseline - Vec2::new(0.0, 0.25 * t.height_mm), t.baseline + Vec2::new(t.width_mm, t.height_mm)]);
        }
        ink
    }

    /// Its field flag on the other side of its staff, as it may point either way (AWS A2.4:2012 6.8): a
    /// pennant is the same turned half round.
    fn turn_flag(&mut self) {
        use cad_geom::prelude::*;
        for item in &mut self.items {
            if let Item::Fill { region } = item {
                let flag = region.outer.segs.iter().fold(Aabb2::EMPTY, |flag, seg| flag.union(&seg.bounds()));
                *region = Rigid2::along_unit(Vec2::new(-1.0, 0.0), Vec2::new(0.0, (flag.min + flag.max).y)).region(region);
            }
        }
    }

    /// It, moved by `by`.
    fn moved(mut self, by: Vec2) -> Self {
        let shift = Rigid2::shifted(by);
        for item in &mut self.items {
            match item {
                Item::Stroke { path, .. } => *path = path.iter().map(|seg| shift.seg(seg)).collect(),
                Item::Fill { region } => *region = shift.region(region),
                Item::Text(_) | Item::Picture(_) => {}
            }
        }
        for t in &mut self.text {
            t.baseline = shift.point(t.baseline);
        }
        self
    }
}

/// Several reference lines up one arrow line ([`Weld::operations`]), the first operation on the
/// line nearest the arrowhead (ISO 2553:2019 4.7.3, Figure 5; AWS A2.4:2012 6.7.1), its elbow at
/// (0,0), each with its own circle and flag (A2.4:2012 6.7.3). `away` is the way the arrow line
/// comes from the arrowhead to that elbow: it runs on so to the last line, but no flatter than the
/// 135 degrees it is generally drawn at (ISO 2553:2019 3.3). `style`, `items`, `format_number` and
/// `measure` as [`Weld::draw_tail_lines`]'s, which draws each line; one operation is drawn as that has it.
pub fn draw_operations(
    operations: &[Weld],
    convention: Convention,
    style: Style,
    items: &[String],
    away: Vec2,
    format_number: impl Fn(f64) -> Result<(String, f64)>,
    mut measure: impl FnMut(&str, f64) -> f64,
) -> Result<Drawing> {
    let [first, rest @ ..] = operations else { return Err(Invalid("a symbol needs a reference line")) };
    if rest.is_empty() {
        return first.draw_tail_lines(convention, style, items, format_number, measure);
    }
    // the flags on the side of their staffs the arrow line does not run on
    let flag_left = if away.y >= 0.0 { away.x >= 0.0 } else { away.x <= 0.0 };
    let mut drawings = Vec::with_capacity(operations.len());
    for weld in operations {
        let mut drawing = weld.draw_tail_lines(convention, style, items, &format_number, &mut measure)?;
        if flag_left {
            drawing.turn_flag();
        }
        drawings.push(drawing);
    }
    let inks: Vec<Aabb2> = drawings.iter().map(Drawing::ink).collect();
    // (a lettering height between the lines' ink: a layout choice, neither standard gives one)
    let places = cad_geom::aabb2::stacked(&inks, away, style.height_mm);
    let reference_length_mm = drawings.first().map_or(0.0, |d| d.reference_length_mm);
    let mut all = Drawing { convention, items: Vec::new(), text: Vec::new(), reference_length_mm };
    for (line, place) in drawings.into_iter().zip(&places) {
        let line = line.moved(*place);
        all.items.extend(line.items);
        all.text.extend(line.text);
    }
    if let Some(last) = places.last() {
        // (the arrow line's width, which the standard may have thinner than the signs')
        let thin = convention.standard().rules.drawn.line_width * style.width_mm;
        stroke(&mut all.items, vec![Seg2::Line { a: Vec2::ZERO, b: *last }], false, thin);
    }
    Ok(all)
}

impl Drawing {
    /// Puts the letter for `finishing`, a weld's `WeldSettings::finishing`, past each contour sign; none, or
    /// one the standard has no letter for: takes away the places kept for it. Last, before it is painted.
    ///
    /// # Errors
    /// [`Invalid`] for a letter whose width `measure` ([`Weld::draw`]'s) gives as none or no number.
    pub fn finish(&mut self, finishing: Option<&str>, mut measure: impl FnMut(&str, f64) -> f64) -> Result<()> {
        let letters = self.convention.standard().rules.finishing;
        let Some((_, letter)) = letters.iter().find(|(method, _)| Some(*method) == finishing) else {
            self.text.retain(|t| !matches!(t.role, TextRole::Finishing(_)));
            return Ok(());
        };
        for t in self.text.iter_mut().filter(|t| matches!(t.role, TextRole::Finishing(_))) {
            let width = measure(letter, t.height_mm);
            require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
            // centred where it stands; capitals are some 0.7 of the height
            t.baseline = Vec2::new(t.baseline.x - width / 2.0, t.baseline.y - 0.35 * t.height_mm);
            (t.text, t.width_mm) = ((*letter).to_owned(), width);
        }
        Ok(())
    }
}

/// Where a finishing method's letter is centred, [`Drawing::finish`] still to come: 0.7 of its height past a
/// contour sign that takes `room` outside the weld's face at `face`, the way that looks (`outward`).
fn finishing_place(side: Side, face: Vec2, outward: Vec2, room: f64, height_mm: f64) -> Text {
    // (a fillet's face looks out along (1, 1) or (1, -1), any other straight away from the line)
    let unit = if outward.x == 0.0 { 1.0 } else { std::f64::consts::FRAC_1_SQRT_2 };
    let baseline = face + outward * (unit * (room + 0.7 * height_mm));
    Text { role: TextRole::Finishing(side), text: String::new(), baseline, height_mm, width_mm: 0.0 }
}

impl Weld {
    /// Original local symbol geometry and measured dimension/tail labels. `measure(text, h)`
    /// supplies the actual font's ink/advance width in paper mm. Invalid metrics fail the whole
    /// operation. `format_number` supplies each positive dimension as drawing-profile text
    /// and its rounded value in mm. Its text and rounded value must describe the same number.
    /// The callback controls precision and decimal marker; values rounded to zero are rejected.
    pub fn draw(
        &self,
        convention: Convention,
        style: Style,
        format_number: impl Fn(f64) -> Result<(String, f64)>,
        measure: impl FnMut(&str, f64) -> f64,
    ) -> Result<Drawing> {
        self.draw_tail_lines(convention, style, &[], format_number, measure)
    }

    /// [`Self::draw`] with the tail's `items` ([`crate::weld::WeldSettings::tail_items`]) below one
    /// another, a line each, their middle on the reference line; with none, the tail on its one line.
    /// ISO 2553:2019 Figure 6 a) draws it so, the `/` between two items (4.8) at the end of the upper
    /// one's line; AWS A2.4:2012 (Figures 28 and 30) writes no `/` there.
    pub fn draw_tail_lines(
        &self,
        convention: Convention,
        style: Style,
        items: &[String],
        format_number: impl Fn(f64) -> Result<(String, f64)>,
        measure: impl FnMut(&str, f64) -> f64,
    ) -> Result<Drawing> {
        self.draw_with_root(None, convention, style, items, format_number, measure)
    }

    /// [`Self::draw_tail_lines`] with the sign of what lies in the groove's root
    /// ([`crate::weld::WeldSettings::root_sign`]). A symbol with no groove's sign has none, nor has an insert where a sign
    /// stands on the side it goes on.
    pub fn draw_with_root(
        &self,
        root: Option<RootSign>,
        convention: Convention,
        style: Style,
        items: &[String],
        format_number: impl Fn(f64) -> Result<(String, f64)>,
        mut measure: impl FnMut(&str, f64) -> f64,
    ) -> Result<Drawing> {
        self.valid(convention.standard().layout.round_in_lengths())?;
        let Style { height_mm: h, width_mm: d } = style;
        require(h.is_finite() && (1.0..=20.0).contains(&h), "paper height must be 1 to 20 mm")?;
        require(d.is_finite() && d >= 0.01 && d <= h / 4.0, "line width must be 0.01 mm to one quarter of height")?;
        let standard = convention.standard();
        let g = h * standard.sign_scale;
        let round_radius = if self.all_round { standard.circle * g } else { 0.0 };
        let own = &standard.rules.drawn;
        let lines_from = if own.lines_to_centre { 0.0 } else { round_radius };
        let mut drawing = match standard.layout {
            Layout::Text { .. } => return self.on_the_shelf(convention, style, &format_number, &mut measure),
            Layout::Signs => self.signs_on_line(convention, style, lines_from, root, &format_number, &mut measure)?,
        };
        let end = drawing.reference_length_mm;
        if self.all_round {
            stroke(
                &mut drawing.items,
                vec![Seg2::Arc { center: Vec2::ZERO, radius: round_radius, start: 0.0, sweep: std::f64::consts::TAU }],
                true,
                d,
            );
        }
        if self.field {
            // (clear of the three-sided sign, where that stands over the line)
            let lift = if self.three_sided(convention) == Some(Side::Arrow) { 0.5 * g } else { 0.0 };
            (own.flag)(&mut drawing.items, round_radius, lift, g, d);
        }
        if let Some(tail) = &self.tail {
            stroke(&mut drawing.items, vec![line(end + g, -g, end, 0.0), line(end, 0.0, end + g, g)], false, d);
            let between = standard.tail_between;
            let texts: Vec<String> = match items.split_last() {
                Some((last, above)) => above.iter().map(|item| format!("{item}{between}")).chain([last.clone()]).collect(),
                None => vec![tail.clone()],
            };
            let step = TAIL_STEP * h;
            let mut up = step * (texts.len() - 1) as f64 / 2.0;
            for text in texts {
                let width = measure(&text, h);
                require(width.is_finite() && width > 0.0 && width <= 1000.0, "tail metric must be finite, positive and at most 1000 mm")?;
                let baseline = Vec2::new(end + 1.5 * g, up - h / 2.0);
                drawing.text.push(Text { role: TextRole::Tail, text, baseline, height_mm: h, width_mm: width });
                up -= step;
            }
        }
        Ok(drawing)
    }

    /// The side of the line the sign of a weld on three sides of a part stands on, where `convention` has it: not
    /// on a weld that goes all round.
    fn three_sided(&self, convention: Convention) -> Option<Side> {
        let there = convention.on_three_sides() && !self.all_round;
        there.then(|| if self.arrow_side.is_some() || self.other_side.is_none() { Side::Arrow } else { Side::Other })
    }

    /// How wide the arrow side's sign is.
    fn arrow_sign_width(&self, convention: Convention, g: f64) -> Result<f64> {
        let standard = convention.standard();
        self.arrow_side.as_ref().map_or(Ok(0.0), |side| Ok((standard.sign_size)((standard.sign)(side.kind)?, g)?.0))
    }

    /// [`Layout::Signs`]: the reference line, from the all-around circle's edge or middle (`round_radius`) on, the
    /// dashed one beside it where there is one, and each side's sign with its lettering.
    fn signs_on_line(
        &self,
        convention: Convention,
        style: Style,
        round_radius: f64,
        root: Option<RootSign>,
        format_number: impl Fn(f64) -> Result<(String, f64)>,
        mut measure: impl FnMut(&str, f64) -> f64,
    ) -> Result<Drawing> {
        let grooves = [&self.arrow_side, &self.other_side].into_iter().flatten().filter(|side| side.kind.is_butt()).count();
        let one_sided = self.arrow_side.is_none() || self.other_side.is_none();
        let mut root = root.filter(|sign| grooves > 0 && (*sign == RootSign::Spacer || one_sided));
        // (GB/T 324 T3, p. 4, has no sign for a spacer or an insert: the tail names it)
        root = root.filter(|_| !matches!(convention, Convention::GbT324_2008 { .. }));
        let spacer = root == Some(RootSign::Spacer);
        let Style { height_mm: h, width_mm: d } = style;
        let standard = convention.standard();
        let g = h * standard.sign_scale;
        // (ISO writes no groove depth, so one never tells two sides apart there)
        let written = |side: &Option<WeldSide>| side.clone().map(|s| WeldSide { groove_depth_mm: None, ..s });
        let symmetric = self.arrow_side.is_some() && written(&self.arrow_side) == written(&self.other_side);
        // a weld between the sheets sits on the middle of the line: it names no side
        let sided = [&self.arrow_side, &self.other_side].into_iter().flatten().any(|s| !s.kind.is_centred());
        // how far the dashed line runs from the other one, where it is drawn
        let dashed = standard.dashed.filter(|_| !symmetric && sided).unwrap_or(0.0) * h;
        let dual = dashed > 0.0;
        let mut labels = Vec::new();
        for (side, spec) in [(Side::Arrow, &self.arrow_side), (Side::Other, &self.other_side)] {
            if let Some(s) = spec {
                let (size, length) = callout(s, convention, &format_number)?;
                // (a plug's depth of filling goes inside its sign, below)
                let size = if s.kind == Kind::Plug && matches!(s.size, Some(Size::Nominal(_))) { String::new() } else { size };
                let over = match s.fillet {
                    Some(size) => {
                        let fillet = WeldSide {
                            kind: Kind::Fillet,
                            size: Some(size),
                            groove_depth_mm: None,
                            length_mm: None,
                            intermittent: None,
                            ..s.clone()
                        };
                        callout(&fillet, convention, &format_number)?.0
                    }
                    None => String::new(),
                };
                for (role, text) in [(TextRole::Size(side), size), (TextRole::Fillet(side), over), (TextRole::Length(side), length)] {
                    if !text.is_empty() {
                        let width = measure(&text, h);
                        require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
                        labels.push(Text { role, text, baseline: Vec2::ZERO, height_mm: h, width_mm: width });
                    }
                }
            }
        }
        // staggered lengths: in ISO a "Z" across the line between n × l and (e) (2553:2019 5.3.2.3,
        // Table 3 No. 13, Table 6 No. 2.6); in AWS no sign of its own but the two sides' signs offset
        // (A2.4:2012 8.4.4, 13.7.4, Figure 33 (C))
        let staggered = self.is_staggered();
        let mut spaces: Vec<Text> = Vec::new();
        let (with_zed, offset) = match standard.staggered {
            Staggered::Zed => (staggered, 0.0),
            Staggered::Offset(by) => (false, if staggered { by * g } else { 0.0 }),
            Staggered::PartOfSign(by) => (false, if staggered { by * self.arrow_sign_width(convention, g)? } else { 0.0 }),
        };
        if with_zed {
            for label in labels.iter_mut().filter(|t| matches!(t.role, TextRole::Length(_))) {
                let Some(at) = label.text.rfind('(') else { continue };
                let space = label.text.split_off(at);
                label.text.truncate(label.text.trim_end().len());
                let mut wide = |text: &str| {
                    let width = measure(text, h);
                    require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
                    Ok::<f64, Invalid>(width)
                };
                label.width_mm = wide(&label.text)?;
                spaces.push(Text { role: label.role, width_mm: wide(&space)?, text: space, baseline: Vec2::ZERO, height_mm: h });
            }
        }
        let left = labels.iter().filter(|t| matches!(t.role, TextRole::Size(_) | TextRole::Fillet(_))).map(|t| t.width_mm).fold(0.0, f64::max);
        let right = labels.iter().filter(|t| matches!(t.role, TextRole::Length(_))).map(|t| t.width_mm).fold(0.0, f64::max);
        let mut symbol_width = g;
        for s in [&self.arrow_side, &self.other_side].into_iter().flatten() {
            symbol_width = symbol_width.max((standard.sign_size)((standard.sign)(s.kind)?, g)?.0);
        }
        let x = 3.0 * h + left;
        let along = |side: Side| if side == Side::Other { x + offset } else { x };
        // the middle of the "Z", past the longer n × l
        let zed = x + symbol_width + h + right + ZED_ROOM * h;
        let right = if spaces.is_empty() { right } else { right + 2.0 * ZED_ROOM * h + spaces.iter().map(|t| t.width_mm).fold(0.0, f64::max) };
        let end = x + offset + symbol_width + right + 3.0 * h;
        let mut drawing = Drawing { convention, items: Vec::new(), text: Vec::new(), reference_length_mm: end };
        let own = &standard.rules.drawn;
        let thin = own.line_width * d;
        stroke(&mut drawing.items, vec![line(round_radius, 0.0, end, 0.0)], false, thin);
        let dashed_y = if convention.identification() == Some(IdentificationLine::Above) { dashed } else { -dashed };
        if dual {
            // Match the shared dashed-line proportions, in line widths (provisional).
            let [dash, gap] = own.dashes.map(|widths| widths * d);
            // Equal end dashes: centre the carrier within a dash-symmetric pattern span.
            let phase = (dash - (end - round_radius)).rem_euclid(dash + gap) / 2.0;
            drawing.items.push(Item::Stroke {
                path: vec![line(round_radius, dashed_y, end, dashed_y)],
                closed: false,
                width_mm: thin,
                pattern: Some(Dashes { lengths_mm: vec![dash, gap], phase_mm: phase }),
                layer: None,
            });
        }
        let position = |side| -> (f64, f64) {
            if dual {
                let sign = dashed_y.signum();
                if side == Side::Arrow { (0.0, -sign) } else { (dashed_y, sign) }
            } else if (side == Side::Arrow) == standard.arrow_side_above {
                (0.0, 1.0)
            } else {
                (0.0, -1.0)
            }
        };
        for label in &mut labels {
            let (side, left_label) = match label.role {
                TextRole::Size(s) | TextRole::Fillet(s) => (s, true),
                TextRole::Length(s) => (s, false),
                // (placed with their sign below)
                TextRole::Gap(_) | TextRole::Angle(_) | TextRole::Tail => continue,
                TextRole::Finishing(_) | TextRole::Backing(_) => continue,
            };
            let (y, sign) = position(side);
            // (beside its own sign, past the groove's)
            let y = match (label.role, if side == Side::Arrow { &self.arrow_side } else { &self.other_side }) {
                (TextRole::Fillet(_), Some(groove)) => y + sign * fillet_over(standard, groove.kind, g)?.0,
                _ => y,
            };
            let x = along(side);
            label.baseline =
                Vec2::new(if left_label { x - h - label.width_mm } else { x + symbol_width + h }, y + if sign > 0.0 { 0.25 * h } else { -1.25 * h });
        }
        for space in &mut spaces {
            let y = labels.iter().find(|t| t.role == space.role).map_or(0.0, |t| t.baseline.y);
            space.baseline = Vec2::new(zed + ZED_ROOM * h, y);
        }
        if !spaces.is_empty() {
            let [high, lean, bar] = own.zed.map(|part| part * g);
            // (past the lettering by the dashed line too, where there is one)
            let high = high + dashed;
            let (top, foot) = (zed + lean, zed - lean);
            let path = vec![line(top - bar, high, top, high), line(top, high, foot, -high), line(foot, -high, foot + bar, -high)];
            stroke(&mut drawing.items, path, false, d);
        }
        drawing.text = labels;
        drawing.text.extend(spaces);
        if let (Some(side), Some(part)) = (self.three_sided(convention), own.three_sides) {
            let (y, sign) = position(side);
            let [from, wide, high] = part.map(|part| part * g);
            let (end, far) = (from + wide, y + sign * high);
            stroke(&mut drawing.items, vec![line(end, y, from, y), line(from, y, from, far), line(from, far, end, far)], false, d);
        }
        // (a sign with an upright side stands by that side)
        let upright = |s: &WeldSide| {
            use Kind::{BevelBroadRootButt, Fillet, FlareBevelButt, SingleBevelButt, SingleJButt};
            matches!(s.kind, Fillet | SingleBevelButt | BevelBroadRootButt | SingleJButt | FlareBevelButt)
        };
        let widest = match (&self.arrow_side, &self.other_side) {
            (Some(a), Some(b)) if own.middles_in_line && !upright(a) && !upright(b) => {
                let wide = |s: &WeldSide| Ok::<f64, Invalid>((standard.sign_size)((standard.sign)(s.kind)?, g)?.0);
                Some(wide(a)?.max(wide(b)?))
            }
            _ => None,
        };
        for (side, spec) in [(Side::Arrow, &self.arrow_side), (Side::Other, &self.other_side)] {
            if let Some(s) = spec {
                let (y, sign) = position(side);
                let x = along(side);
                let kind = (standard.sign)(s.kind)?;
                let (w, height) = (standard.sign_size)(kind, g)?;
                let y = if s.kind.is_centred() { y - sign * height / 2.0 } else { y };
                // (on the continuous line, the one the box lies on: it stands on the box)
                let y = if spacer && !(dual && side == Side::Other) { y + sign * SPACER_BOX[1] / 2.0 * g } else { y };
                if let Some(mark) = root.take_if(|_| s.kind.is_butt()) {
                    let middle = x + w / 2.0;
                    let [half, foot, top] = match mark {
                        RootSign::Spacer => {
                            let [half, up] = SPACER_BOX.map(|part| part / 2.0 * g);
                            // the reference line stops at the box, which is empty
                            let mut rest = None;
                            if let Some(Item::Stroke { path, width_mm, .. }) = drawing.items.first_mut() {
                                *path = vec![line(round_radius, 0.0, middle - half, 0.0)];
                                rest = Some(*width_mm);
                            }
                            if let Some(width) = rest {
                                stroke(&mut drawing.items, vec![line(middle + half, 0.0, end, 0.0)], false, width);
                            }
                            [half, -up, up]
                        }
                        RootSign::Insert => {
                            let (foot, away) = position(if side == Side::Arrow { Side::Other } else { Side::Arrow });
                            [INSERT_SQUARE / 2.0 * g, foot, foot + away * INSERT_SQUARE * g]
                        }
                    };
                    let (left, right) = (middle - half, middle + half);
                    let outline =
                        vec![line(left, foot, left, top), line(left, top, right, top), line(right, top, right, foot), line(right, foot, left, foot)];
                    stroke(&mut drawing.items, outline, true, d);
                }
                let signs = if kind != Kind::Edge || standard.edge_closed { own.signs } else { open_edge };
                let x = widest.map_or(x, |widest| x + (widest - w) / 2.0);
                signs(&mut drawing.items, kind, x, y, w, sign * height, d);
                // the fillet over it, clear of the groove's sign; an upright of that runs on through the
                // space into the fillet's (ISO 2553:2019 Table 2 No. 4, AWS A2.4:2012 Figure 7)
                let (mut foot, mut out) = (y, height);
                // (the face with the contour sign: its sign, and where that stands)
                let mut faced = (kind, [x, y, w, sign * height]);
                if s.fillet.is_some() {
                    let (off, over, (wide, high)) = fillet_over(standard, s.kind, g)?;
                    (foot, out) = (y + sign * off, off + high);
                    if has_upright(kind) {
                        stroke(&mut drawing.items, vec![line(x, y + sign * height, x, foot)], false, d);
                    }
                    (own.signs)(&mut drawing.items, over, x, foot, wide, sign * high, d);
                    faced = (over, [x, foot, wide, sign * high]);
                }
                if own.lettered_backing && kind == Kind::BackingStrip {
                    let letters = convention.backing().ok_or(Invalid("a backing strip has no sign without M or MR in this standard"))?.letters();
                    let high = BACKING_HIGH * h;
                    let width = measure(letters, high);
                    require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
                    let baseline = Vec2::new(x + (w - width) / 2.0, y + sign * height / 2.0 - 0.35 * high);
                    drawing.text.push(Text { role: TextRole::Backing(side), text: letters.to_owned(), baseline, height_mm: high, width_mm: width });
                }
                if let Some(contour) = s.contour {
                    // The fillet's sloping face runs along (1, -sign) and faces (1, sign); the
                    // kernel takes each as its own direction.
                    let (face, tangent, outward) = if s.kind == Kind::Fillet || s.fillet.is_some() {
                        (Vec2::new(x + g / 2.0, foot + sign * g / 2.0), Vec2::new(1.0, -sign), Vec2::new(1.0, sign))
                    } else {
                        (Vec2::new(x + w / 2.0, y + sign * height), Vec2::new(1.0, 0.0), Vec2::new(0.0, sign))
                    };
                    // (clear of the angle, where the standard has the mark past it)
                    let past_angle = standard.rules.contour_past_angle && s.angle_deg.is_some();
                    let face = if past_angle { face + outward * (ANGLE_HIGH * h) } else { face };
                    if !standard.rules.finishing.is_empty() {
                        let room = if contour == Contour::ToesBlended && standard.toes_sign { TOES_ROOM } else { CONTOUR_ROOM };
                        drawing.text.push(finishing_place(side, face, outward, room * g, h));
                    }
                    let out_of_range = |_| Invalid("contour mark geometry is out of range");
                    if let Some(marks) = &own.contours {
                        (marks.draw)(&mut drawing.items, contour, faced.0, faced.1, g, d);
                    } else if contour == Contour::ToesBlended && standard.toes_sign {
                        // the cups as one stroke, the stem as another (a stroke is one polyline)
                        let [left, right, stem] = crate::symbol_mark::toes_blended_mark(face, tangent, outward, g).map_err(out_of_range)?;
                        stroke(&mut drawing.items, vec![left, right], false, d);
                        stroke(&mut drawing.items, vec![stem], false, d);
                    } else {
                        let path = crate::symbol_mark::weld_contour_mark(face, tangent, outward, g, mark_contour(contour)).map_err(out_of_range)?;
                        stroke(&mut drawing.items, vec![path], false, d);
                    }
                }
                // the gap inside the sign, on one side of the line only (ISO 2553:2019 6.2); the
                // included angle outside it, past the contour mark, on every side (6.3)
                let gap = s.gap_mm.filter(|_| side == Side::Arrow || self.arrow_side.as_ref().is_none_or(|a| a.gap_mm.is_none()));
                let room = match s.contour {
                    Some(Contour::ToesBlended) if standard.toes_sign => TOES_ROOM,
                    Some(_) => CONTOUR_ROOM,
                    None => 0.0,
                };
                let room = own.contours.as_ref().zip(s.contour).map_or(room, |(marks, contour)| (marks.room)(contour));
                let beyond = out + g * room;
                let beyond = if standard.rules.contour_past_angle { out } else { beyond };
                // a plug's depth of filling stands inside its sign (ISO 2553:2019 5.6, 5.7)
                let (inside, role, high_at) = if s.kind == Kind::Plug {
                    (s.size.and_then(Size::filling).filter(|_| !standard.rules.no_filling), TextRole::Size(side), 0.5 * height)
                } else {
                    (gap.filter(|_| !own.gap_outside), TextRole::Gap(side), GAP_AT * height)
                };
                if own.gap_outside {
                    // the angle, then the gap with its letter, side by side over the sign's middle
                    let mut beside = Vec::new();
                    for (role, value, letter, unit) in [(TextRole::Angle(side), s.angle_deg, "", "°"), (TextRole::Gap(side), gap, "b", "")] {
                        let Some(value) = value else { continue };
                        let text = format!("{letter}{}{unit}", format_number(value)?.0);
                        let width = measure(&text, h);
                        require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
                        beside.push(Text { role, text, baseline: Vec2::ZERO, height_mm: h, width_mm: width });
                    }
                    let between = 0.5 * h;
                    let wide = beside.iter().map(|t| t.width_mm + between).sum::<f64>() - between;
                    let mut from = x + (w - wide) / 2.0;
                    for mut text in beside {
                        text.baseline = Vec2::new(from, y + sign * (beyond + 0.7 * h) - 0.35 * h);
                        from += text.width_mm + between;
                        drawing.text.push(text);
                    }
                }
                for (value, role, high, x_at, y_at, unit) in [
                    (inside, role, GAP_HIGH * h, x + w * opening(s.kind), high_at, ""),
                    (
                        s.angle_deg.filter(|_| !own.gap_outside),
                        TextRole::Angle(side),
                        ANGLE_HIGH * h,
                        x + w / 2.0,
                        beyond + (0.5 * ANGLE_HIGH + 0.2) * h,
                        "°",
                    ),
                ] {
                    let Some(value) = value else { continue };
                    let text = format!("{}{unit}", format_number(value)?.0);
                    let width = measure(&text, high);
                    require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
                    // centred at `x_at`, `y_at` out from the line; capitals are some 0.7 of the height
                    let baseline = Vec2::new(x_at - width / 2.0, y + sign * y_at - 0.35 * high);
                    drawing.text.push(Text { role, text, baseline, height_mm: high, width_mm: width });
                }
                // (none of these signs has an angle: the number stands where it would)
                if let Some(n) = s.intermittent.and_then(|row| row.count).filter(|_| s.kind.counted_outside(convention)) {
                    let text = format!("({n})");
                    let width = measure(&text, h);
                    require(width.is_finite() && width > 0.0 && width <= 1000.0, "text metric must be finite, positive and at most 1000 mm")?;
                    let baseline = Vec2::new(x + (w - width) / 2.0, y + sign * (beyond + 0.7 * h) - 0.35 * h);
                    drawing.text.push(Text { role: TextRole::Length(side), text, baseline, height_mm: h, width_mm: width });
                }
            }
        }
        Ok(drawing)
    }
}

fn callout(side: &WeldSide, convention: Convention, format_number: &impl Fn(f64) -> Result<(String, f64)>) -> Result<(String, String)> {
    let number = |value| {
        let (text, rounded) = format_number(value)?;
        require(rounded.is_finite() && rounded > 0.0, "formatted dimension must remain finite and positive")?;
        require(
            !text.is_empty()
                && text.len() <= 128
                && text.chars().any(|c| c.is_ascii_digit())
                && text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ' ' | '\u{202f}' | '\'')),
            "formatted dimension must be bounded numeric text",
        )?;
        Ok::<_, Invalid>((text, rounded))
    };
    const NO_FORM: Invalid = Invalid("this size meaning has no form in this standard; no automatic conversion");
    let standard = convention.standard();
    let (sizes, lengths) = (&standard.sizes, &standard.lengths);
    let size = match side.size {
        None => String::new(),
        Some(Size::Leg(v)) => format!("{}{}", sizes.leg, number(v)?.0),
        Some(Size::Throat(v)) => format!("{}{}", sizes.throat.ok_or(NO_FORM)?, number(v)?.0),
        Some(Size::DeepPenetrationThroat { total_mm, nominal_mm }) => {
            let [before, between] = sizes.deep.ok_or(NO_FORM)?;
            let (total, rounded_total) = number(total_mm)?;
            let (nominal, rounded_nominal) = number(nominal_mm)?;
            require(rounded_total > rounded_nominal, "formatted total throat must exceed the formatted nominal throat")?;
            format!("{before}{total}{between}{nominal}")
        }
        Some(Size::ButtPenetration(v)) => {
            let [open, close] = sizes.depth;
            // AWS A2.4 writes a groove weld's size in parentheses, the groove's depth left of it
            let depth = if convention == Convention::AwsA2_4_2020 {
                side.groove_depth_mm.map(number).transpose()?.map_or_else(String::new, |(text, _)| text)
            } else {
                String::new()
            };
            format!("{depth}{open}{}{close}", number(v)?.0)
        }
        Some(Size::Nominal(v)) => number(v)?.0,
        Some(Size::UnequalLegs { first_mm, second_mm }) if standard.rules.equal_legs_only => {
            require((first_mm - second_mm).abs() < MIN_DIMENSION_MM, "a fillet with two different legs has no form in this standard")?;
            format!("{}{}", sizes.leg, number(first_mm)?.0)
        }
        Some(Size::Hole { wide_mm, slot, .. }) => {
            let [round, wide] = sizes.hole;
            format!("{}{}", if slot { wide } else { round }, number(wide_mm)?.0)
        }
        Some(Size::UnequalLegs { first_mm, second_mm }) => {
            let turned = standard.rules.smaller_leg_first && second_mm < first_mm;
            let (first_mm, second_mm) = if turned { (second_mm, first_mm) } else { (first_mm, second_mm) };
            let (first, second) = (number(first_mm)?.0, number(second_mm)?.0);
            // (two written alike are one leg)
            if first == second {
                format!("{}{first}", sizes.leg)
            } else {
                let [before, between] = sizes.unequal_legs;
                format!("{before}{first}{between}{second}")
            }
        }
    };
    let length = match (side.length_mm, side.intermittent) {
        // spots, studs and round plugs in a row
        (None, Some(Intermittent { count: Some(n), pitch_mm, .. })) if side.kind.in_rows() => {
            let write = lengths.spots.ok_or(Invalid("spots, studs and plugs in series have no form in this standard; use one symbol for each"))?;
            write(&n.to_string(), &number(pitch_mm)?.0)
        }
        (None, _) => String::new(),
        (Some(l), None) => number(l)?.0,
        (Some(l), Some(Intermittent { count, pitch_mm, .. })) => {
            // (how many there are is no part of it where it stands outside the sign)
            let count = count.filter(|_| !side.kind.counted_outside(convention));
            require(count.is_none() || lengths.count, "counted lengths have no form in this standard; use the semantic text")?;
            require(count.is_some() || !standard.rules.needs_count, "lengths have no form without their count in this standard")?;
            let (length, rounded_length) = number(l)?;
            let (space, rounded_space) = number(if lengths.centres { pitch_mm } else { pitch_mm - l })?;
            require(!lengths.centres || rounded_space > rounded_length, "formatted pitch must exceed the formatted element length")?;
            (lengths.write)(count.map(|n| n.to_string()).as_deref(), &length, &space)
        }
    };
    Ok((size, length))
}

pub(crate) fn line(x1: f64, y1: f64, x2: f64, y2: f64) -> Seg2 {
    Seg2::Line { a: Vec2::new(x1, y1), b: Vec2::new(x2, y2) }
}

pub(crate) fn stroke(items: &mut Vec<Item>, path: Vec<Seg2>, closed: bool, width_mm: f64) {
    items.push(Item::Stroke { path, closed, width_mm, pattern: None, layer: None });
}

/// The field weld's flag of ISO 2553 and AWS A2.4: a pennant, its pole from `from` over the elbow.
pub(crate) fn pennant(items: &mut Vec<Item>, from: f64, _lift: f64, g: f64, d: f64) {
    stroke(items, vec![line(0.0, from, 0.0, 1.2 * g)], false, d);
    items.push(Item::Fill {
        region: Region2 {
            outer: Loop2 { segs: vec![line(0.0, 1.2 * g, 0.0, 0.6 * g), line(0.0, 0.6 * g, g, 0.9 * g), line(g, 0.9 * g, 0.0, 1.2 * g)] },
            holes: Vec::new(),
        },
    });
}

fn mark_contour(contour: Contour) -> crate::symbol_mark::WeldContour {
    use crate::symbol_mark::WeldContour;
    match contour {
        Contour::Flush => WeldContour::Flush,
        Contour::Convex => WeldContour::Convex,
        Contour::Concave => WeldContour::Concave,
        // (where the standard has no toes sign: the convex face's mark)
        Contour::ToesBlended => WeldContour::Convex,
    }
}

/// ISO's "Z" of staggered lengths: how far it reaches either side of the line, how far its slope
/// leans to either side of its middle and how long its two bars are, as parts of a fillet's sign, as
/// ISO 2553:2019 Table 6 No. 2.6 draws it (measured there; the standard gives no numbers).
pub(crate) const ZED_HIGH: f64 = 1.7;
pub(crate) const ZED_LEAN: f64 = 0.45;
pub(crate) const ZED_BAR: f64 = 1.05;
/// The room between its middle and the lettering on either side, in lettering heights: as drawn there.
const ZED_ROOM: f64 = 0.6;

/// From one line of the tail to the next, in lettering heights: as ISO 2553:2019 Figure 6 a) draws
/// them, 1.8 times its capitals, which are some 0.7 of the height.
const TAIL_STEP: f64 = 1.25;

/// The lettering of a groove's root gap and of its angle, as parts of the symbol's own: smaller,
/// so the gap stands inside the sign.
const GAP_HIGH: f64 = 0.6;
const ANGLE_HIGH: f64 = 0.7;
/// The letters inside a backing strip's sign, as a part of the lettering: as GB/T 12212-2012 T3 No. 5 and 6 draw
/// them.
const BACKING_HIGH: f64 = 0.6;
/// How far out from the line the gap stands, as a part of the sign's height: where a V is open.
const GAP_AT: f64 = 0.8;
/// What a contour mark takes outside the sign, as a part of the symbol's height: half off the
/// face, and an arc's rise of 0.2 ([`crate::symbol_mark::weld_contour_mark`]).
const CONTOUR_ROOM: f64 = 0.7;
/// What the toes-blended sign takes outside the sign: its cups 0.2 off the face and 0.25 deep,
/// its stem 0.7 past their centres ([`crate::symbol_mark::toes_blended_mark`]).
const TOES_ROOM: f64 = 1.2;

/// The space between a groove's sign and the fillet's over it, as a part of the fillet's: neither
/// standard gives a number, both draw 0.6 (measured in ISO 2553:2019 Table 2 No. 4 and AWS
/// A2.4:2012 Figure 7 (C)).
const FILLET_OFF: f64 = 0.6;

/// The fillet's sign over a groove of `kind`: how far out from the line it begins, the sign the standard
/// draws it with, and its width and height.
fn fillet_over(standard: &crate::symbol_standard::Standard, kind: Kind, g: f64) -> Result<(f64, Kind, (f64, f64))> {
    let groove = (standard.sign_size)((standard.sign)(kind)?, g)?.1;
    let fillet = (standard.sign)(Kind::Fillet)?;
    let size = (standard.sign_size)(fillet, g)?;
    Ok((groove + FILLET_OFF * size.1, fillet, size))
}

/// Whether a groove's sign has its square edge upright at its left end, where a fillet's stands.
fn has_upright(kind: Kind) -> bool {
    matches!(kind, Kind::SquareButt | Kind::SingleBevelButt | Kind::BevelBroadRootButt | Kind::SingleJButt | Kind::FlareBevelButt)
}

/// Where across a groove's sign, as a part of its width, the gap has the most room: the middle of
/// a sign open both ways, nearer the upright of one that leans one way.
fn opening(kind: Kind) -> f64 {
    match kind {
        Kind::SingleBevelButt | Kind::BevelBroadRootButt | Kind::FlareBevelButt => 0.35,
        _ => 0.5,
    }
}

/// [`elementary`] where the standard has an edge weld's sign open on top
/// ([`crate::symbol_standard::Standard::edge_closed`]): its three lines alone.
pub(crate) fn open_edge(items: &mut Vec<Item>, kind: Kind, x: f64, y: f64, w: f64, h: f64, d: f64) {
    if kind != Kind::Edge {
        return elementary(items, kind, x, y, w, h, d);
    }
    for at in [x, x + w / 2.0, x + w] {
        stroke(items, vec![line(at, y, at, y + h)], false, d);
    }
}

pub(crate) fn elementary(items: &mut Vec<Item>, kind: Kind, x: f64, y: f64, w: f64, h: f64, d: f64) {
    match kind {
        // The base belongs to the symbol, including over a gap in ISO A's dashed line.
        Kind::Fillet => stroke(items, vec![line(x, y, x, y + h), line(x, y + h, x + w, y), line(x + w, y, x, y)], true, d),
        Kind::SquareButt => {
            stroke(items, vec![line(x, y, x, y + h)], false, d);
            stroke(items, vec![line(x + w, y, x + w, y + h)], false, d);
        }
        Kind::SingleVButt => {
            stroke(items, vec![line(x, y + h, x + w / 2.0, y), line(x + w / 2.0, y, x + w, y + h)], false, d);
        }
        // the square edge upright, the bevelled edge leaning away from its foot
        Kind::SingleBevelButt => stroke(items, vec![line(x, y + h, x, y), line(x, y, x + w, y + h)], false, d),
        // the root face is the stem; the V opens from its top
        Kind::VBroadRootButt => {
            let (middle, root) = (x + w / 2.0, y + 0.35 * h);
            stroke(items, vec![line(middle, y, middle, root)], false, d);
            stroke(items, vec![line(x, y + h, middle, root), line(middle, root, x + w, y + h)], false, d);
        }
        Kind::BevelBroadRootButt => {
            stroke(items, vec![line(x, y, x, y + h)], false, d);
            stroke(items, vec![line(x, y + 0.35 * h, x + w, y + h)], false, d);
        }
        // a stem, the round bottom of the U on it, its two walls up from the bottom
        Kind::SingleUButt => {
            let sign = h.signum();
            let (middle, radius) = (x + w / 2.0, w / 2.0);
            let stem = h * (3.0 / 11.0);
            let centre = y + stem + sign * radius;
            stroke(items, vec![line(middle, y, middle, y + stem)], false, d);
            stroke(
                items,
                vec![
                    line(x, y + h, x, centre),
                    Seg2::Arc { center: Vec2::new(middle, centre), radius, start: std::f64::consts::PI, sweep: sign * std::f64::consts::PI },
                    line(x + w, centre, x + w, y + h),
                ],
                false,
                d,
            );
        }
        // the square edge upright; the J's quarter round leaves it above the root face
        Kind::SingleJButt => {
            let sign = h.signum();
            let radius = w;
            let stem = h * (3.0 / 11.0);
            let centre = y + stem + sign * radius;
            stroke(items, vec![line(x, y, x, y + h)], false, d);
            stroke(
                items,
                vec![
                    Seg2::Arc {
                        center: Vec2::new(x, centre),
                        radius,
                        start: -sign * std::f64::consts::FRAC_PI_2,
                        sweep: sign * std::f64::consts::FRAC_PI_2,
                    },
                    line(x + w, centre, x + w, y + h),
                ],
                false,
                d,
            );
        }
        // the round faces curve away from the root: each a quarter round standing on the line,
        // its centre on the line at the symbol's outer edge
        Kind::FlareVButt | Kind::FlareBevelButt => {
            let (sign, radius) = (h.signum(), h.abs());
            let quarter = -sign * std::f64::consts::FRAC_PI_2;
            if kind == Kind::FlareVButt {
                stroke(
                    items,
                    vec![Seg2::Arc { center: Vec2::new(x, y), radius, start: sign * std::f64::consts::FRAC_PI_2, sweep: quarter }],
                    false,
                    d,
                );
            } else {
                stroke(items, vec![line(x, y, x, y + h)], false, d);
            }
            stroke(items, vec![Seg2::Arc { center: Vec2::new(x + w, y), radius, start: std::f64::consts::PI, sweep: quarter }], false, d);
        }
        // the two parts' edges side by side, closed on top (ISO 2553:2019 Table 1 No. 19; AWS A2.4:2012
        // Figure 46)
        Kind::Edge => {
            let middle = x + w / 2.0;
            stroke(items, vec![line(x, y, x, y + h), line(x, y + h, x + w, y + h), line(x + w, y + h, x + w, y)], false, d);
            stroke(items, vec![line(middle, y, middle, y + h)], false, d);
        }
        // the hole's outline standing on the line
        Kind::Plug => stroke(items, vec![line(x, y, x, y + h), line(x, y + h, x + w, y + h), line(x + w, y + h, x + w, y)], false, d),
        Kind::BackingStrip => {
            stroke(items, vec![line(x, y, x, y + h), line(x, y + h, x + w, y + h), line(x + w, y + h, x + w, y), line(x + w, y, x, y)], true, d);
        }
        Kind::Spot | Kind::ResistanceSpot | Kind::Seam | Kind::ResistanceSeam | Kind::Stud => {
            let (radius, center) = (w / 2.0, Vec2::new(x + w / 2.0, y + h / 2.0));
            stroke(items, vec![Seg2::Arc { center, radius, start: 0.0, sweep: std::f64::consts::TAU }], true, d);
            if matches!(kind, Kind::Seam | Kind::ResistanceSeam) {
                // the seam's two lines run through the circle, along the reference line
                for off in [-0.2 * w, 0.2 * w] {
                    stroke(items, vec![line(x - 0.25 * w, center.y + off, x + 1.25 * w, center.y + off)], false, d);
                }
            }
            if kind == Kind::Stud {
                let reach = radius * std::f64::consts::FRAC_1_SQRT_2;
                stroke(items, vec![line(center.x - reach, center.y - reach, center.x + reach, center.y + reach)], false, d);
                stroke(items, vec![line(center.x - reach, center.y + reach, center.x + reach, center.y - reach)], false, d);
            }
        }
        // its point on the line, its base away from it
        Kind::Stake => stroke(items, vec![line(x, y + h, x + w / 2.0, y), line(x + w / 2.0, y, x + w, y + h), line(x + w, y + h, x, y + h)], true, d),
        // two beads side by side on the surface
        Kind::Surfacing => {
            let (sign, radius) = (h.signum(), w / 4.0);
            for center in [x + radius, x + 3.0 * radius] {
                stroke(items, vec![Seg2::Arc { center: Vec2::new(center, y), radius, start: 0.0, sweep: sign * std::f64::consts::PI }], false, d);
            }
        }
        Kind::BackingRun => {
            let (sign, radius) = (h.signum(), w / 2.0);
            stroke(items, vec![Seg2::Arc { center: Vec2::new(x + radius, y), radius, start: 0.0, sweep: sign * std::f64::consts::PI }], false, d);
        }
        // a half round filled, its flat on the line, drawn counter-clockwise (ISO 2553:2019 Figure 3; AWS A2.4:2012 Figure 11)
        Kind::MeltThrough => {
            let (radius, up) = (w / 2.0, h > 0.0);
            let start = if up { 0.0 } else { std::f64::consts::PI };
            let round = Seg2::Arc { center: Vec2::new(x + radius, y), radius, start, sweep: std::f64::consts::PI };
            let flat = if up { line(x, y, x + w, y) } else { line(x + w, y, x, y) };
            items.push(Item::Fill { region: Region2 { outer: Loop2 { segs: vec![round, flat] }, holes: Vec::new() } });
        }
    }
}

#[cfg(test)]
#[path = "symbol_drawing_tests.rs"]
mod tests;

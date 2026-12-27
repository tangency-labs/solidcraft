//! Screw threads of the kernel's catalogue as data: the items (series) and the groups they stand
//! in with the facts of each series (its family of series, its sides, its unit, its profile,
//! whether it has sizes off its lists, the standard of its chamfered tip), a thread's view (its
//! designation and nominal, dimensions, form, classes and how well founded it is, and what its
//! designation says besides the size), the limits of size of one class, the tap drills and the
//! one drill a tapped hole takes, the basic groove of one side, the rule a hole is fitted by, and
//! why the kernel refused. Plain data: every number, name and rule is the kernel's
//! (`solidcore::threads`), which works them out from the rules of the standards. A custom thread,
//! `Custom <d>x<P>x<angle>` or `Custom <symbol><d>x<P>` (the item `Custom`, its profile a
//! [`CustomProfile`]), is a thread
//! like any other: a standard's profile at a diameter and pitch no standard lists.

use serde::{Deserialize, Serialize};

/// A group of the catalogue (the kernel's catalogue `Group`), in the catalogue's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadGroup {
    /// `1. Metric and unified fastener threads`.
    Fastener,
    /// `2. Pipe and sealing threads`.
    Pipe,
    /// `3. Power transmission and motion threads`.
    Power,
    /// `4. Speciality and legacy threads`.
    Speciality,
    /// `5. Custom threads`: the group of the item `Custom` alone, last.
    Custom,
}

/// An item of the catalogue: a series of threads, such as UNC or ISO metric coarse (the kernel's
/// catalogue `Item`), in the catalogue's order. Its name and its group are the kernel's
/// ([`CatalogueItem`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadItem {
    /// `ISO metric coarse (M)`.
    IsoMetricCoarse,
    /// `ISO metric fine (M)`.
    IsoMetricFine,
    /// `MJ`.
    Mj,
    /// `UNC`.
    Unc,
    /// `UNF`.
    Unf,
    /// `UNEF`.
    Unef,
    /// `UN constant pitch`.
    UnConstantPitch,
    /// `UNS special sizes`.
    Uns,
    /// `UNJ`.
    Unj,
    /// `NPT`.
    Npt,
    /// `NPTF`.
    Nptf,
    /// `NPSM`.
    Npsm,
    /// `NPSL`.
    Npsl,
    /// `NPSH`.
    Npsh,
    /// `BSPP (G)`.
    BsppG,
    /// `BSPT (R, Rp, Rc)`: the catalogue lists the R thread of each size.
    BsptR,
    /// `Pg`.
    Pg,
    /// `Acme`.
    Acme,
    /// `Stub Acme`.
    StubAcme,
    /// `Trapezoidal (Tr)`.
    Trapezoidal,
    /// `Square`.
    Square,
    /// `Buttress, metric (DIN 513)`.
    ButtressMetric,
    /// `Buttress, inch (ANSI B1.9)`.
    ButtressInch,
    /// `Whitworth BSW`.
    WhitworthBsw,
    /// `Whitworth BSF`.
    WhitworthBsf,
    /// `BA`.
    Ba,
    /// `Knuckle (Rd, DIN 405)`.
    Knuckle,
    /// `STI, inch`.
    StiInch,
    /// `STI, metric`.
    StiMetric,
    /// `Camera filter (ISO 1948)`: ISO 1948 / JIS B 7111 screw-in photographic filter threads.
    CameraFilter,
    /// `Custom`: a thread off the standards' lists, `Custom <d>x<P>x<angle>` for a V or
    /// `Custom <symbol><d>x<P>`, in millimetres
    /// (`Custom 10x1.5x60`, `Custom Tr20x2.5`): a standard's profile at the diameter and pitch
    /// the designation gives. It lists no sizes; it is last, in its own group.
    Custom,
}

/// An item of the catalogue with its name and its group, as the kernel names them, and the facts of
/// its series the kernel gives.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CatalogueItem {
    /// The item.
    pub item: ThreadItem,
    /// The catalogue's name for it (`UNC`, `ISO metric coarse (M)`).
    pub name: String,
    /// The group it stands in.
    pub group: ThreadGroup,
    /// The catalogue's name for the group (`1. Metric and unified fastener threads`).
    pub group_name: String,
    /// The family of series it stands in: ISO metric for ISO metric coarse and fine, Unified for UNC,
    /// UNF, UNEF, UN (constant pitch) and UNS; `None` for every other series. A thread of one series
    /// takes a designation of another series of its family (series UNC takes `1/4-28 UNF`), and of
    /// no other.
    pub family: Option<ThreadFamily>,
    /// On which sides the series has threads: ISO 7-1's series has its R threads outside and its Rc
    /// and Rp threads inside, so both; the STI inch threads, tapped holes, the inside alone.
    pub sides: ThreadSides,
    /// The unit of its standard, that of its sizes ([`CatalogueThread::unit`]).
    pub unit: ThreadUnit,
    /// The kind of profile of its sizes ([`ThreadForm::profile`]).
    pub profile: ThreadProfile,
    /// Whether the kernel reads sizes of the series off its lists by its family's rule (ISO metric
    /// `M8.5x1`, `1/4-21 UNS`, `Tr 25x5`).
    pub off_list_sizes: bool,
    /// The standard that gives its chamfered tip's depth: ISO 4753 for ISO metric coarse and fine;
    /// `None` for every other series.
    pub tip: Option<TipStandard>,
}

/// A family of series whose threads take each other's designations (the kernel's catalogue
/// `SeriesFamily`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadFamily {
    /// The ISO metric threads of ISO 261: ISO metric coarse and fine.
    IsoMetric,
    /// The unified inch threads of ASME B1.1: UNC, UNF, UNEF, UN (constant pitch) and UNS.
    Unified,
}

/// On which sides a series has threads (the kernel's catalogue `Sides`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ThreadSides {
    /// Whether the series has external threads (screws).
    pub external: bool,
    /// Whether the series has internal threads (nuts, tapped holes).
    pub internal: bool,
}

/// The standard that gives a series' chamfered tip its depth (the kernel's catalogue `Tip`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipStandard {
    /// ISO 4753's chamfered end, down to the root diameter d3 of ISO 724 that the thread's basic
    /// dimensions give ([`ThreadDimensions::root_external`]).
    Iso4753,
}

/// How a hole is fitted with a size of a series (the kernel's catalogue `FitRule`). A shaft takes
/// the size whose basic major diameter is nearest its diameter, whatever the rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitRule {
    /// The size whose basic major diameter the hole is drawn at, else the one whose tap drill is
    /// nearest the hole.
    Nominal,
    /// The size whose tap drill is nearest the hole alone, as designs saved before the nominal rule
    /// were fitted.
    DrillOnly,
}

/// The profile of a custom thread (the item `Custom`), as its designation names it after `Custom`
/// (the kernel's `custom::Profile`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomProfile {
    /// A symmetric V of ISO 68-1's basic construction at this included angle, degrees, from 20 to
    /// 90 (`V60`; at 60 degrees the ISO metric profile).
    V(f64),
    /// ISO 2904's 30 degree trapezoidal profile (`Tr`).
    Trapezoidal,
    /// The general purpose Acme profile of 29 degrees (`Acme`).
    Acme,
    /// DIN 513's buttress profile, flanks of 3 and 30 degrees (`S`).
    MetricButtress,
    /// The inch buttress profile, flanks of 7 and 45 degrees (`Butt`).
    InchButtress,
    /// The square profile (`Square`).
    Square,
}

/// The unit of a standard's numbers, or of a drill table's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadUnit {
    /// Inches.
    Inch,
    /// Millimetres.
    Millimetre,
}

/// Which of two mating threads: the screw (external) or the nut (internal).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadSide {
    /// The external thread (a screw, a bolt).
    External,
    /// The internal thread (a nut, a tapped hole).
    Internal,
}

/// The kind of profile a thread has, for drawing it (the kernel's catalogue `Profile`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadProfile {
    /// A symmetric V with flat (truncated) crests and roots: ISO metric, unified, STI, the American
    /// pipe and hose threads; MJ and UNJ with a rounded root ([`ThreadDimensions::root_radius`]).
    V,
    /// A symmetric V rounded at crest and root: Whitworth BSW and BSF, the pipe threads G and R, BA
    /// and Pg.
    RoundedV,
    /// A trapezoid, flat at crest and root: Acme, Stub Acme and the metric trapezoidal thread Tr.
    Trapezoidal,
    /// Two unequal flanks: the inch and the metric buttress threads.
    Buttress,
    /// Arcs at crest and root joined by short flanks: the knuckle thread Rd.
    Round,
    /// The square thread.
    Square,
}

/// What a CAD program needs to draw a thread's profile (the kernel's catalogue `Form`): its kind,
/// its flank angles and, for a taper thread, its taper. Angles in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadForm {
    /// The kind of profile.
    pub profile: ThreadProfile,
    /// The angles of the two flanks, each from the normal to the axis: for a buttress thread the
    /// pressure flank first, for a symmetric thread half the included angle each. `None` where the
    /// kernel states no angle (the square thread).
    pub flanks: Option<[f64; 2]>,
    /// The included angle between the flanks, as the kernel gives it: the sum of the two flank
    /// angles.
    pub included_angle: Option<f64>,
    /// The taper on the diameter (1/16 for R, NPT and NPTF); `None` for a parallel thread.
    pub taper: Option<f64>,
}

/// The basic dimensions of a thread in one unit (the kernel's catalogue `Dimensions`). A dimension
/// the thread's family does not give is `None`; which ones each family gives, and what they are
/// where a standard has no basic size, the kernel says.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadDimensions {
    /// The unit of every length here.
    pub unit: ThreadUnit,
    /// The major diameter (for a pipe thread the one the kernel names: for NPT and NPTF the
    /// pipe's outside diameter).
    pub major: f64,
    /// The pitch.
    pub pitch: f64,
    /// Threads per inch, where the standard counts them.
    pub tpi: Option<f64>,
    /// The pitch diameter.
    pub pitch_diameter: Option<f64>,
    /// The minor diameter of the internal thread.
    pub minor_internal: Option<f64>,
    /// The root (minor) diameter of the external thread.
    pub root_external: Option<f64>,
    /// The major diameter of the internal thread, where it differs from the external one.
    pub major_internal: Option<f64>,
    /// The height (depth) of the thread.
    pub thread_height: Option<f64>,
    /// The crest clearance (trapezoidal).
    pub crest_clearance: Option<f64>,
    /// The smallest and the largest radius of the external thread's root (MJ, UNJ).
    pub root_radius: Option<[f64; 2]>,
    /// The radius at crest and root of a rounded profile (Pg).
    pub crest_root_radius: Option<f64>,
    /// E0, the pitch diameter at the small end of the external taper thread (NPT, NPTF).
    pub pitch_diameter_at_small_end: Option<f64>,
    /// L2, the length of effective thread (NPT, NPTF).
    pub effective_thread_length: Option<f64>,
}

/// A tolerance class of a catalogue thread: its name as the limits files write it (`2A`, `6g`,
/// `2G`, `close (class 3)`; `external` or `internal` for a pipe thread with one tolerance a side,
/// `nipple` or `coupling` for a hose thread), and its side. The name and the side together name
/// one class of a thread.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ThreadClass {
    /// The class's name, without the side.
    pub name: String,
    /// The side the class is for.
    pub side: ThreadSide,
}

/// How a rule of the threads database stands (the kernel's `Basis`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleBasis {
    /// Stated in a free source: the words are in a local file.
    StatedInAFreeSource,
    /// Stated in a free source, details inferred: the formula is stated, its rounding or constants
    /// were found from the numbers.
    StatedDetailsInferred,
    /// Inferred from the numbers: a rule that reproduces the table but is written in no free page.
    InferredFromTheNumbers,
    /// No rule, a true input: a committee's choice or a measured value, held as a list.
    NoRuleATrueInput,
}

/// Where the sizes and the dimensions of a family stand, for a family that rests on publishers'
/// values (the knuckle, Pg and square families; the kernel's `Standing` of a family).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FamilyStanding {
    /// How the list of sizes stands.
    pub sizes: RuleBasis,
    /// How the dimensions stand; `None` where the family gives no dimensions beyond the diameter
    /// and the pitch.
    pub dimensions: Option<RuleBasis>,
    /// The sources the values rest on, in a few words.
    pub sources: String,
}

/// How well founded a catalogue thread is: the catalogue's grade (the kernel's catalogue
/// `Standing`), or for a custom thread that it is the user's.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadStanding {
    /// Confirmed by the standard, handbook or specification that defines it (grade A): exactly the
    /// threads that list classes ([`CatalogueThread::classes`]).
    Standard,
    /// Resting on publishers' tables (grades B and C).
    Publishers {
        /// The family's own account, where it gives one (knuckle, Pg, square).
        account: Option<FamilyStanding>,
    },
    /// A custom thread (the item `Custom`): the user's diameter and pitch on a standard's
    /// construction of its profile. No standard lists it, and it has no classes.
    UserDefined,
}

impl<'de> Deserialize<'de> for ThreadStanding {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let reader = crate::tagged::TaggedReader::deserialize_from(deserializer)?;
        Self::deserialize_tagged(reader).map_err(serde::de::Error::custom)
    }
}

impl ThreadStanding {
    #[inline(never)]
    fn deserialize_tagged(
        mut r: crate::tagged::TaggedReader,
    ) -> Result<Self, crate::tagged::TaggedError> {
        let tag = r.take_tag("type")?;
        match tag.as_str() {
            "standard" => Ok(Self::Standard),
            "publishers" => Ok(Self::Publishers {
                account: r.def("account")?,
            }),
            "user_defined" => Ok(Self::UserDefined),
            other => Err(crate::tagged::TaggedReader::unknown_variant(
                other,
                &["standard", "publishers", "user_defined"],
            )),
        }
    }
}

/// A thread as data, the same view whatever its family: its designation, item and group, the unit
/// of its standard, its basic dimensions in that unit and in millimetres, its form, its tolerance
/// classes and how well founded it is, and what the designation it was read from says besides the
/// size (its starts, its hand, a class). A thread of the catalogue's lists, or a size off them that
/// the kernel works out by its family's rule (`M7x0.9`, `1/4-21 UNS`), or an internal pipe thread
/// Rc or Rp, or a custom thread (`Custom 10x1.5x60`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CatalogueThread {
    /// The family's designation, one spelling for every thread of the family (`1/4-20 UNC`,
    /// `Custom 10x1.5x60`); finding it again gives this thread. It names the size alone: no lead,
    /// hand or class.
    pub designation: String,
    /// Whether the catalogue lists the thread: false for a size off the catalogue's lists that the
    /// kernel works out by its family's rule (`M7x0.9`, `1/4-21 UNS`, `Tr 25x5`), for an inch
    /// buttress size off the handbook's preferred series, for the internal pipe threads Rc and Rp
    /// of the item `BSPT (R, Rp, Rc)`, and for every custom thread.
    pub listed: bool,
    /// The number of starts the designation gives by its lead: 2 for `M16xPh3P1.5` (lead 3,
    /// pitch 1.5) and `Tr 40x14(P7)` (lead 14, pitch 7); 1 for a designation that gives no lead.
    pub starts: u32,
    /// Whether the designation ends in `LH`, a left-hand thread (`M8x1-LH`, `Tr 40x7LH`).
    pub left_hand: bool,
    /// The tolerance class the designation writes after the size, as the thread's classes name it
    /// (`2A` of `1/4-20 UNC-2A`, `6g` of `M8x1-6g`, `2G` of `1/2-10 ACME-2G`, `A` of `G 1/2 A`);
    /// `None` where it writes none. A name only: [`CatalogueThread::classes`] says on which side
    /// the thread has it.
    pub class: Option<String>,
    /// The item it stands in.
    pub item: ThreadItem,
    /// The group of its item.
    pub group: ThreadGroup,
    /// The unit of its standard.
    pub unit: ThreadUnit,
    /// Its basic dimensions in the unit of its standard.
    pub dimensions: ThreadDimensions,
    /// The same dimensions in millimetres: an inch length times 25.4, unrounded.
    pub dimensions_mm: ThreadDimensions,
    /// Its form.
    pub form: ThreadForm,
    /// The tolerance classes the kernel gives limits for, each with its side, in the family's
    /// order; empty where the family has none. The taper pipe threads (R, NPT, NPTF) list their
    /// classes but have no limits of size: they are toleranced by gauging.
    pub classes: Vec<ThreadClass>,
    /// How well founded it is.
    pub standing: ThreadStanding,
    /// The size's nominal as its standard writes it, without its pitch, threads per inch or the
    /// symbol of its series: `M6` of `M6` and `M6x0.75`, `1/4` of `1/4-20 UNC`, `#10` of
    /// `#10-24 UNC`, `G 1/2`, `Tr 40` of `Tr 40x7`.
    pub nominal: String,
    /// A custom thread's profile, a V's angle as the designation was read; `None` for every other
    /// thread.
    pub custom: Option<CustomProfile>,
}

/// Limits of size: the largest and smallest major, pitch and minor diameter (the kernel's
/// `Limits`). A limit the standard does not give for a side is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SizeLimits {
    /// The largest major diameter.
    pub major_max: Option<f64>,
    /// The smallest major diameter.
    pub major_min: Option<f64>,
    /// The largest pitch diameter.
    pub pitch_max: Option<f64>,
    /// The smallest pitch diameter.
    pub pitch_min: Option<f64>,
    /// The largest minor diameter.
    pub minor_max: Option<f64>,
    /// The smallest minor diameter.
    pub minor_min: Option<f64>,
}

/// What a tolerance named by a provenance stands on (the kernel's `RestsOn`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestsOn {
    /// The pitch diameter tolerance.
    PitchDiameterTolerance,
}

/// Where the limits of a class come from (the kernel's `Provenance`: the limits files' columns
/// `limits_from` and `tolerances_from`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LimitsProvenance {
    /// The thread and class stand in the handbook's printed tables (unified).
    HandbookTable,
    /// Worked out by the construction the handbook's tables follow (unified).
    HandbookConstruction,
    /// Printed in the specification's tables (UNJ).
    SpecificationTable,
    /// Worked out by the specification's construction (UNJ).
    SpecificationConstruction,
    /// The tolerance is printed in the handbook's table (inch buttress).
    Table,
    /// The tolerance is worked out by the handbook's formula (inch buttress).
    Formula,
    /// The deviation and both tolerances stand on the standard's own pages (metric, trapezoidal).
    Standard,
    /// The named tolerance is printed alike by two publishers (metric).
    TwoPublishers {
        /// The tolerance.
        rests_on: RestsOn,
    },
    /// The named tolerance stands on one reference page only (metric, trapezoidal).
    ReferencePage {
        /// The tolerance.
        rests_on: RestsOn,
    },
}

impl<'de> Deserialize<'de> for LimitsProvenance {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let reader = crate::tagged::TaggedReader::deserialize_from(deserializer)?;
        Self::deserialize_tagged(reader).map_err(serde::de::Error::custom)
    }
}

impl LimitsProvenance {
    #[inline(never)]
    fn deserialize_tagged(
        mut r: crate::tagged::TaggedReader,
    ) -> Result<Self, crate::tagged::TaggedError> {
        let tag = r.take_tag("type")?;
        match tag.as_str() {
            "handbook_table" => Ok(Self::HandbookTable),
            "handbook_construction" => Ok(Self::HandbookConstruction),
            "specification_table" => Ok(Self::SpecificationTable),
            "specification_construction" => Ok(Self::SpecificationConstruction),
            "table" => Ok(Self::Table),
            "formula" => Ok(Self::Formula),
            "standard" => Ok(Self::Standard),
            "two_publishers" => Ok(Self::TwoPublishers {
                rests_on: r.req("rests_on")?,
            }),
            "reference_page" => Ok(Self::ReferencePage {
                rests_on: r.req("rests_on")?,
            }),
            other => Err(crate::tagged::TaggedReader::unknown_variant(
                other,
                &[
                    "handbook_table",
                    "handbook_construction",
                    "specification_table",
                    "specification_construction",
                    "table",
                    "formula",
                    "standard",
                    "two_publishers",
                    "reference_page",
                ],
            )),
        }
    }
}

/// The limits of size of a catalogue thread in one class (the kernel's catalogue `ClassLimits`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassLimits {
    /// The class.
    pub class: ThreadClass,
    /// The side.
    pub side: ThreadSide,
    /// The unit of `limits`, the standard's.
    pub unit: ThreadUnit,
    /// The limits in the unit of the standard. Which limits a side has is the thread's family's to
    /// say; the others are `None`.
    pub limits: SizeLimits,
    /// The limits in millimetres as the limits files write them: an inch limit times 25.4 rounded
    /// to four places, a millimetre limit as it is.
    pub limits_mm: SizeLimits,
    /// Where the limits come from, for the families that say (unified, UNJ, metric, inch buttress,
    /// Whitworth, hose, STI, trapezoidal).
    pub provenance: Option<LimitsProvenance>,
}

/// A table of tap drills (the kernel's `tap_drills::Series`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrillTable {
    /// ISO 2306 table 1: ISO metric coarse threads, 1 to 56 mm.
    MetricCoarse,
    /// ISO 2306 table 2: ISO metric fine threads, 2.5 x 0.35 to 52 x 4.
    MetricFine,
    /// ISO 2306 table 3: UNC, No. 1 to 2 in.
    Unc,
    /// ISO 2306 table 4: UNF, No. 0 to 1 1/2 in.
    Unf,
    /// ISO 2306 table 5: G (ISO 228-1), 1/8 to 2.
    G,
    /// ISO 2306 table 6: Rp (ISO 7-1), 1/8 to 2.
    Rp,
    /// The federal handbook H28 (1969), appendix A3, tables A3.1 and A3.2: unified threads, several
    /// inch drills each.
    Handbook,
}

/// Where a tap drill comes from (the kernel's catalogue `TapDrillFrom`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TapDrillFrom {
    /// A table of tap drills.
    Table {
        /// The table.
        table: DrillTable,
    },
    /// The Pg family's rule: d1 rounded half up to 0.1 mm.
    PgRule,
    /// The internal thread's basic minor diameter, to 0.001 mm: the one drill of a custom thread,
    /// which no standard gives a drill.
    BasicMinor,
}

impl<'de> Deserialize<'de> for TapDrillFrom {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let reader = crate::tagged::TaggedReader::deserialize_from(deserializer)?;
        Self::deserialize_tagged(reader).map_err(serde::de::Error::custom)
    }
}

impl TapDrillFrom {
    #[inline(never)]
    fn deserialize_tagged(
        mut r: crate::tagged::TaggedReader,
    ) -> Result<Self, crate::tagged::TaggedError> {
        let tag = r.take_tag("type")?;
        match tag.as_str() {
            "table" => Ok(Self::Table {
                table: r.req("table")?,
            }),
            "pg_rule" => Ok(Self::PgRule),
            "basic_minor" => Ok(Self::BasicMinor),
            other => Err(crate::tagged::TaggedReader::unknown_variant(
                other,
                &["table", "pg_rule", "basic_minor"],
            )),
        }
    }
}

/// The class a drill is given for (the kernel's `tap_drills::Class`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DrillClass {
    /// ISO 2306: one drill for every tolerance class of the thread.
    #[serde(rename = "iso_2306")]
    Iso,
    /// The handbook's table A3.1, classes 1B and 2B.
    #[serde(rename = "1b_and_2b")]
    B1And2B,
    /// The handbook's table A3.2, class 3B.
    #[serde(rename = "3b")]
    B3,
}

/// Which readings of the handbook's tables have a drill's line (the kernel's
/// `tap_drills::Editions`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrillEditions {
    /// Both: the 1969 handbook and the 1991 federal standard.
    Both,
    /// Only the 1969 handbook's reading.
    Only1969,
    /// Only the 1991 federal standard's reading.
    Only1991,
}

/// What a cell of the handbook's tap drill tables printed otherwise than the rule is (the kernel's
/// `tap_drills::Quantity`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrillQuantity {
    /// The percentage of thread the drill leaves.
    PercentOfThread,
    /// The probable mean oversize.
    ProbableOversize,
    /// The percentage of thread at the probable hole.
    PercentAtProbableHole,
}

/// A cell of a drill's line kept as printed, with the rule's value beside it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeptDrillCell {
    /// What the cell is.
    pub quantity: DrillQuantity,
    /// The printed value (a percentage, or an oversize in inches).
    pub printed: f64,
    /// The value the rule gives.
    pub rule: f64,
}

/// A drill as its table gives it (the kernel's `tap_drills::Drill`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableDrill {
    /// The class it is given for.
    pub class: DrillClass,
    /// The drill's diameter in the table's unit, as printed (ISO 2306 to 0.01 mm, the handbook to
    /// 0.0001 in).
    pub diameter: f64,
    /// The unit of the table.
    pub unit: ThreadUnit,
    /// The diameter in millimetres (for the handbook, the inch diameter times 25.4 rounded to four
    /// places).
    pub diameter_mm: f64,
    /// The drill's name as a fraction of an inch (`17/64`, `1-25/32`, `2`) when it is a whole
    /// number of 64ths; `None` for a number, letter or decimal drill and for the ISO drills.
    pub fraction: Option<String>,
    /// The percentage of thread the drill leaves, a whole number (100 per cent is 1.299038 pitches
    /// on the diameter). The handbook prints it; for ISO 2306 it is the database's arithmetic, and
    /// `None` for the pipe threads.
    pub percent_of_thread: Option<i64>,
    /// The probable mean oversize of the hole, inches (the handbook, for its smaller threads).
    pub probable_oversize: Option<f64>,
    /// The probable hole: the drill plus the oversize, inches.
    pub probable_hole: Option<f64>,
    /// The probable hole in millimetres, rounded to four places.
    pub probable_hole_mm: Option<f64>,
    /// The percentage of thread at the probable hole.
    pub percent_at_probable_hole: Option<i64>,
    /// ISO 2306 marks the drill as not shown in ISO/R 235.
    pub not_in_iso_r_235: bool,
    /// The readings of the handbook's tables that have the line (`None` for ISO 2306).
    pub editions: Option<DrillEditions>,
    /// The cells of the line kept as printed, each with the value the rule gives.
    pub kept_as_printed: Vec<KeptDrillCell>,
}

/// A tap drill of a catalogue thread (the kernel's catalogue `TapDrill`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TapDrill {
    /// Where it comes from.
    pub from: TapDrillFrom,
    /// The drill's diameter in millimetres.
    pub diameter_mm: f64,
    /// The drill as its table gives it; `None` for the Pg rule and a custom thread's basic minor
    /// diameter.
    pub drill: Option<TableDrill>,
}

/// The one drill a tapped hole of a thread takes (the kernel's catalogue `DefaultDrill`), with the
/// table it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DefaultDrill {
    /// The drill's diameter in millimetres.
    pub diameter_mm: f64,
    /// The unit of the table the drill comes from: inches for the federal handbook's drills,
    /// millimetres for ISO 2306's, and millimetres for a drill from no table (the Pg rule, ISO
    /// 2306's rule for a size its tables do not list, an internal minor diameter).
    pub unit: ThreadUnit,
    /// The table it comes from; `None` for a drill from no table.
    pub from_table: Option<DrillTable>,
}

/// The basic groove of a thread on one side (the kernel's catalogue `Groove`): the space between
/// its teeth in an axial half-plane, radii from the axis, as the standard's basic profile of that
/// side's member draws it with straight flanks and flat crests and roots (rounds are not modelled,
/// so every groove is a polygon a screw sweep carries exactly). Millimetres; angles in radians. A
/// modelled thread in a tolerance class is cut with a groove of the same kind at the middle of the
/// class's limits of size, with the same flanks (the kernel's `Thread::modelled_groove`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadGroove {
    /// The angle of the groove's wall towards -z from the radial direction. With the thread's steep
    /// flank towards +z: an external groove's -z wall is a buttress thread's pressure flank, an
    /// internal groove's +z wall is (swap the two for the steep flank towards -z).
    pub flank_lo: f64,
    /// The angle of the groove's wall towards +z from the radial direction.
    pub flank_hi: f64,
    /// The radius of the teeth's crest: the major radius (external), the minor (internal).
    pub crest_r: f64,
    /// The axial width of a tooth at its crest.
    pub crest_flat: f64,
    /// The radius of the groove's root: the external thread's minor radius, the internal
    /// thread's major.
    pub root_r: f64,
    /// The basic depth of engagement: half the external crest diameter less the internal one (for a
    /// modelled thread in a class, this side's crest at the middle of the class, its mate's basic).
    pub basic_depth: f64,
    /// An internal thread's groove (a nut's, a tapped hole's): its teeth's crests towards the axis.
    pub internal: bool,
    /// A taper thread's taper on the diameter (1/16 for R, Rc, NPT and NPTF); `None` for a parallel
    /// thread. A taper thread's radii are those at its gauge plane (ISO 7-1's gauge plane, the
    /// American threads' hand-tight plane), the diameters growing towards the large end.
    pub taper: Option<f64>,
    /// A taper thread's gauge length: from the small end of the external thread to the gauge plane
    /// (ISO 7-1's basic gauge length, the hand-tight engagement L1 of NPT and NPTF). The internal
    /// thread has its gauge plane at its face.
    pub gauge_length: Option<f64>,
    /// A taper thread's external thread length from its small end: ISO 7-1's useful thread for the
    /// basic gauge length, the effective thread length L2 of NPT and NPTF.
    pub thread_length: Option<f64>,
    /// The thread's pitch: the axial length of one tooth and one groove, so that the groove is
    /// whole on its own.
    pub pitch: f64,
}

/// Why no thread, limits or drill was given, as data: the kernel's `ThreadFailure` variant for
/// variant, another refusal of the kernel's, a class the thread does not offer, or what a
/// designation writes that its standard does not (the kernel's catalogue `Misread`). A client
/// words a refusal for its users.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadRefusal {
    /// A number is NaN or infinite.
    NotFinite {
        /// What the number is, in the kernel's words (`diameter`, `threads per inch`).
        what: String,
    },
    /// A number lies outside the range the construction is made for: above `above` and at most
    /// `up_to`.
    OutOfRange {
        /// What the number is, in the kernel's words.
        what: String,
        /// The number given.
        value: f64,
        /// The smallest value allowed (exclusive).
        above: f64,
        /// The largest value allowed (inclusive).
        up_to: f64,
    },
    /// The numbers are each in range but do not make a thread together.
    Invalid {
        /// What is wrong, in the kernel's few words.
        why: String,
    },
    /// No thread, size or class of that name or those numbers.
    NotFound {
        /// What was looked for, in the kernel's words.
        what: String,
    },
    /// The exact arithmetic would leave its range (only for absurdly large inputs).
    Arithmetic {
        /// The quantity being worked out, in the kernel's words.
        what: String,
    },
    /// The thread has no class of this name and side; the classes it has are in its view
    /// ([`CatalogueThread::classes`]). The kernel is not asked for limits.
    ClassNotOffered {
        /// The class asked for.
        class: ThreadClass,
    },
    /// An ISO metric size followed by an end shaped as a tolerance class (a grade and a letter,
    /// once or twice: `M8-5g`, `M8-6d`) that is no class of ISO 965-1.
    NotAClass {
        /// The end as written.
        class: String,
    },
    /// An ISO metric class written the same for both diameters (`M8-6g6g`), which ISO 965-1
    /// writes once (`6g`).
    RepeatedClass {
        /// The class as written.
        class: String,
    },
    /// A unified callout whose symbol (`UNC`, `UNF` or `UNEF`) names another series than its size
    /// and pitch stand in: `1/4-20 UNF` names UNF, and its size and pitch are `1/4-20 UNC`.
    SymbolMismatch {
        /// The series the symbol names.
        named: ThreadItem,
        /// The thread its size and pitch name, by its designation.
        found: String,
    },
    /// A refusal of the kernel that is not a thread failure: the routine that refused.
    Kernel {
        /// The kernel routine that refused, by its path.
        operation: String,
    },
}

impl<'de> Deserialize<'de> for ThreadRefusal {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let reader = crate::tagged::TaggedReader::deserialize_from(deserializer)?;
        Self::deserialize_tagged(reader).map_err(serde::de::Error::custom)
    }
}

impl ThreadRefusal {
    #[inline(never)]
    fn deserialize_tagged(
        mut r: crate::tagged::TaggedReader,
    ) -> Result<Self, crate::tagged::TaggedError> {
        let tag = r.take_tag("type")?;
        match tag.as_str() {
            "not_finite" => Ok(Self::NotFinite {
                what: r.req("what")?,
            }),
            "out_of_range" => Ok(Self::OutOfRange {
                what: r.req("what")?,
                value: r.req("value")?,
                above: r.req("above")?,
                up_to: r.req("up_to")?,
            }),
            "invalid" => Ok(Self::Invalid { why: r.req("why")? }),
            "not_found" => Ok(Self::NotFound {
                what: r.req("what")?,
            }),
            "arithmetic" => Ok(Self::Arithmetic {
                what: r.req("what")?,
            }),
            "class_not_offered" => Ok(Self::ClassNotOffered {
                class: r.req("class")?,
            }),
            "not_a_class" => Ok(Self::NotAClass {
                class: r.req("class")?,
            }),
            "repeated_class" => Ok(Self::RepeatedClass {
                class: r.req("class")?,
            }),
            "symbol_mismatch" => Ok(Self::SymbolMismatch {
                named: r.req("named")?,
                found: r.req("found")?,
            }),
            "kernel" => Ok(Self::Kernel {
                operation: r.req("operation")?,
            }),
            other => Err(crate::tagged::TaggedReader::unknown_variant(
                other,
                &[
                    "not_finite",
                    "out_of_range",
                    "invalid",
                    "not_found",
                    "arithmetic",
                    "class_not_offered",
                    "not_a_class",
                    "repeated_class",
                    "symbol_mismatch",
                    "kernel",
                ],
            )),
        }
    }
}

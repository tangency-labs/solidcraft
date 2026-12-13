//! The screw threads' record data and the kernel's (`solidcore::threads`), field for field: an
//! item, a side, a class, a fit rule, a custom profile and a groove go to the kernel, and an item
//! with the facts of its series, a thread with what its designation says, its limits in a class,
//! its tap drills and its default drill, its basic groove and a refusal come back.

use solidcore::threads::catalogue as kc;
use solidcore::threads::custom as kcustom;
use solidcore::threads::tap_drills as kd;
use solidcore::threads::types as kt;
use solidcore::threads::ThreadFailure;
use solidcore::SolidError;
use solidcore_record::threads::{
    CatalogueItem, CatalogueThread, ClassLimits, CustomProfile, DefaultDrill, DrillClass,
    DrillEditions, DrillQuantity, DrillTable, FamilyStanding, FitRule, KeptDrillCell,
    LimitsProvenance, RestsOn, RuleBasis, SizeLimits, TableDrill, TapDrill, TapDrillFrom,
    ThreadClass, ThreadDimensions, ThreadFamily, ThreadForm, ThreadGroove, ThreadGroup, ThreadItem,
    ThreadProfile, ThreadRefusal, ThreadSide, ThreadSides, ThreadStanding, ThreadUnit, TipStandard,
};

/// A record item as the kernel's.
#[must_use]
pub fn item(i: ThreadItem) -> kc::Item {
    match i {
        ThreadItem::IsoMetricCoarse => kc::Item::IsoMetricCoarse,
        ThreadItem::IsoMetricFine => kc::Item::IsoMetricFine,
        ThreadItem::Mj => kc::Item::Mj,
        ThreadItem::Unc => kc::Item::Unc,
        ThreadItem::Unf => kc::Item::Unf,
        ThreadItem::Unef => kc::Item::Unef,
        ThreadItem::UnConstantPitch => kc::Item::UnConstantPitch,
        ThreadItem::Uns => kc::Item::Uns,
        ThreadItem::Unj => kc::Item::Unj,
        ThreadItem::Npt => kc::Item::Npt,
        ThreadItem::Nptf => kc::Item::Nptf,
        ThreadItem::Npsm => kc::Item::Npsm,
        ThreadItem::Npsl => kc::Item::Npsl,
        ThreadItem::Npsh => kc::Item::Npsh,
        ThreadItem::BsppG => kc::Item::BsppG,
        ThreadItem::BsptR => kc::Item::BsptR,
        ThreadItem::Pg => kc::Item::Pg,
        ThreadItem::Acme => kc::Item::Acme,
        ThreadItem::StubAcme => kc::Item::StubAcme,
        ThreadItem::Trapezoidal => kc::Item::Trapezoidal,
        ThreadItem::Square => kc::Item::Square,
        ThreadItem::ButtressMetric => kc::Item::ButtressMetric,
        ThreadItem::ButtressInch => kc::Item::ButtressInch,
        ThreadItem::WhitworthBsw => kc::Item::WhitworthBsw,
        ThreadItem::WhitworthBsf => kc::Item::WhitworthBsf,
        ThreadItem::Ba => kc::Item::Ba,
        ThreadItem::Knuckle => kc::Item::Knuckle,
        ThreadItem::StiInch => kc::Item::StiInch,
        ThreadItem::StiMetric => kc::Item::StiMetric,
        ThreadItem::CameraFilter => kc::Item::CameraFilter,
        ThreadItem::Custom => kc::Item::Custom,
    }
}

/// A kernel item as the record's.
#[must_use]
pub fn record_item(i: kc::Item) -> ThreadItem {
    match i {
        kc::Item::IsoMetricCoarse => ThreadItem::IsoMetricCoarse,
        kc::Item::IsoMetricFine => ThreadItem::IsoMetricFine,
        kc::Item::Mj => ThreadItem::Mj,
        kc::Item::Unc => ThreadItem::Unc,
        kc::Item::Unf => ThreadItem::Unf,
        kc::Item::Unef => ThreadItem::Unef,
        kc::Item::UnConstantPitch => ThreadItem::UnConstantPitch,
        kc::Item::Uns => ThreadItem::Uns,
        kc::Item::Unj => ThreadItem::Unj,
        kc::Item::Npt => ThreadItem::Npt,
        kc::Item::Nptf => ThreadItem::Nptf,
        kc::Item::Npsm => ThreadItem::Npsm,
        kc::Item::Npsl => ThreadItem::Npsl,
        kc::Item::Npsh => ThreadItem::Npsh,
        kc::Item::BsppG => ThreadItem::BsppG,
        kc::Item::BsptR => ThreadItem::BsptR,
        kc::Item::Pg => ThreadItem::Pg,
        kc::Item::Acme => ThreadItem::Acme,
        kc::Item::StubAcme => ThreadItem::StubAcme,
        kc::Item::Trapezoidal => ThreadItem::Trapezoidal,
        kc::Item::Square => ThreadItem::Square,
        kc::Item::ButtressMetric => ThreadItem::ButtressMetric,
        kc::Item::ButtressInch => ThreadItem::ButtressInch,
        kc::Item::WhitworthBsw => ThreadItem::WhitworthBsw,
        kc::Item::WhitworthBsf => ThreadItem::WhitworthBsf,
        kc::Item::Ba => ThreadItem::Ba,
        kc::Item::Knuckle => ThreadItem::Knuckle,
        kc::Item::StiInch => ThreadItem::StiInch,
        kc::Item::StiMetric => ThreadItem::StiMetric,
        kc::Item::CameraFilter => ThreadItem::CameraFilter,
        kc::Item::Custom => ThreadItem::Custom,
    }
}

/// A kernel group as the record's.
#[must_use]
pub fn record_group(g: kc::Group) -> ThreadGroup {
    match g {
        kc::Group::Fastener => ThreadGroup::Fastener,
        kc::Group::Pipe => ThreadGroup::Pipe,
        kc::Group::Power => ThreadGroup::Power,
        kc::Group::Speciality => ThreadGroup::Speciality,
        kc::Group::Custom => ThreadGroup::Custom,
    }
}

/// A kernel item with the catalogue's names for it and for its group, and the facts of its series
/// the kernel gives (its family of series, its sides, its unit, its kind of profile, whether it
/// has sizes off its lists, the standard of its chamfered tip), as the record's.
#[must_use]
pub fn record_catalogue_item(i: kc::Item) -> CatalogueItem {
    CatalogueItem {
        item: record_item(i),
        name: i.name().to_string(),
        group: record_group(i.group()),
        group_name: i.group().name().to_string(),
        family: i.series_family().map(record_family),
        sides: record_sides(i.sides()),
        unit: record_unit(i.unit()),
        profile: record_profile(i.form().profile),
        off_list_sizes: i.off_list_sizes(),
        tip: i.tip().map(record_tip),
    }
}

/// A kernel family of series as the record's.
#[must_use]
pub fn record_family(f: kc::SeriesFamily) -> ThreadFamily {
    match f {
        kc::SeriesFamily::IsoMetric => ThreadFamily::IsoMetric,
        kc::SeriesFamily::Unified => ThreadFamily::Unified,
    }
}

/// The sides a kernel item makes threads on, as the record's.
#[must_use]
pub fn record_sides(s: kc::Sides) -> ThreadSides {
    ThreadSides {
        external: s.external,
        internal: s.internal,
    }
}

/// A kernel standard of a chamfered tip as the record's.
#[must_use]
pub fn record_tip(t: kc::Tip) -> TipStandard {
    match t {
        kc::Tip::Iso4753 => TipStandard::Iso4753,
    }
}

/// A record fit rule as the kernel's.
#[must_use]
pub fn fit_rule(r: FitRule) -> kc::FitRule {
    match r {
        FitRule::Nominal => kc::FitRule::Nominal,
        FitRule::DrillOnly => kc::FitRule::DrillOnly,
    }
}

/// A kernel custom profile as the record's, a V's angle in degrees as the kernel holds it.
#[must_use]
pub fn record_custom_profile(p: kcustom::Profile) -> CustomProfile {
    match p {
        kcustom::Profile::V(millionths) => CustomProfile::V(kcustom::degrees(millionths)),
        kcustom::Profile::Trapezoidal => CustomProfile::Trapezoidal,
        kcustom::Profile::Acme => CustomProfile::Acme,
        kcustom::Profile::MetricButtress => CustomProfile::MetricButtress,
        kcustom::Profile::InchButtress => CustomProfile::InchButtress,
        kcustom::Profile::Square => CustomProfile::Square,
    }
}

/// A record custom profile as the kernel's: a V's angle held to six decimals as its designation
/// writes it, or the kernel's refusal of an angle that is no number or lies outside 20 to 90
/// degrees ([`kcustom::Profile::v`]).
///
/// # Errors
///
/// The kernel's refusal of a V's angle.
pub fn custom_profile(p: CustomProfile) -> solidcore::Result<kcustom::Profile> {
    match p {
        CustomProfile::V(angle) => kcustom::Profile::v(angle),
        CustomProfile::Trapezoidal => Ok(kcustom::Profile::Trapezoidal),
        CustomProfile::Acme => Ok(kcustom::Profile::Acme),
        CustomProfile::MetricButtress => Ok(kcustom::Profile::MetricButtress),
        CustomProfile::InchButtress => Ok(kcustom::Profile::InchButtress),
        CustomProfile::Square => Ok(kcustom::Profile::Square),
    }
}

/// A kernel unit of a standard as the record's.
#[must_use]
pub fn record_unit(u: kc::Unit) -> ThreadUnit {
    match u {
        kc::Unit::Inch => ThreadUnit::Inch,
        kc::Unit::Millimetre => ThreadUnit::Millimetre,
    }
}

/// A record side as the kernel's.
#[must_use]
pub fn side(s: ThreadSide) -> kt::Side {
    match s {
        ThreadSide::External => kt::Side::External,
        ThreadSide::Internal => kt::Side::Internal,
    }
}

/// A kernel side as the record's.
#[must_use]
pub fn record_side(s: kt::Side) -> ThreadSide {
    match s {
        kt::Side::External => ThreadSide::External,
        kt::Side::Internal => ThreadSide::Internal,
    }
}

/// A kernel kind of profile as the record's.
#[must_use]
pub fn record_profile(p: kc::Profile) -> ThreadProfile {
    match p {
        kc::Profile::V => ThreadProfile::V,
        kc::Profile::RoundedV => ThreadProfile::RoundedV,
        kc::Profile::Trapezoidal => ThreadProfile::Trapezoidal,
        kc::Profile::Buttress => ThreadProfile::Buttress,
        kc::Profile::Round => ThreadProfile::Round,
        kc::Profile::Square => ThreadProfile::Square,
    }
}

/// A kernel form as the record's, with the included angle as the kernel gives it.
#[must_use]
pub fn record_form(f: &kc::Form) -> ThreadForm {
    ThreadForm {
        profile: record_profile(f.profile),
        flanks: f.flanks.map(|(first, second)| [first, second]),
        included_angle: f.included_angle(),
        taper: f.taper,
    }
}

/// Kernel basic dimensions as the record's.
#[must_use]
pub fn record_dimensions(d: &kc::Dimensions) -> ThreadDimensions {
    ThreadDimensions {
        unit: record_unit(d.unit),
        major: d.major,
        pitch: d.pitch,
        tpi: d.tpi,
        pitch_diameter: d.pitch_diameter,
        minor_internal: d.minor_internal,
        root_external: d.root_external,
        major_internal: d.major_internal,
        thread_height: d.thread_height,
        crest_clearance: d.crest_clearance,
        root_radius: d.root_radius.map(|(least, most)| [least, most]),
        crest_root_radius: d.crest_root_radius,
        pitch_diameter_at_small_end: d.pitch_diameter_at_small_end,
        effective_thread_length: d.effective_thread_length,
    }
}

/// A kernel class of a catalogue thread as the record's: its name and its side.
#[must_use]
pub fn record_class(c: kc::Class) -> ThreadClass {
    ThreadClass {
        name: c.name(),
        side: record_side(c.side()),
    }
}

/// The class of the kernel's catalogue thread `t` that the record class `c` names: the one of its
/// classes with the same name and side, or for an ISO metric thread any ISO 965-1 class of that
/// name and side (`5H6H`, a pitch diameter class then a crest diameter class), whose limits the
/// kernel works out as it does the listed classes'. `None` where the thread takes no such class.
#[must_use]
pub fn class(t: kc::Thread, c: &ThreadClass) -> Option<kc::Class> {
    let wanted = side(c.side);
    let named = |k: &kc::Class| k.side() == wanted && k.name() == c.name;
    t.classes().into_iter().find(named).or_else(|| {
        let iso_metric = matches!(
            t.item(),
            kc::Item::IsoMetricCoarse | kc::Item::IsoMetricFine | kc::Item::CameraFilter
        );
        iso_metric
            .then(|| solidcore::threads::metric::Class::from_name(&c.name))
            .flatten()
            .map(kc::Class::Metric)
            .filter(named)
    })
}

/// A kernel basis of a rule as the record's.
#[must_use]
pub fn record_basis(b: kt::Basis) -> RuleBasis {
    match b {
        kt::Basis::StatedInAFreeSource => RuleBasis::StatedInAFreeSource,
        kt::Basis::StatedDetailsInferred => RuleBasis::StatedDetailsInferred,
        kt::Basis::InferredFromTheNumbers => RuleBasis::InferredFromTheNumbers,
        kt::Basis::NoRuleATrueInput => RuleBasis::NoRuleATrueInput,
    }
}

/// Where a kernel family's sizes and dimensions stand, as the record's.
#[must_use]
pub fn record_family_standing(s: kt::Standing) -> FamilyStanding {
    FamilyStanding {
        sizes: record_basis(s.sizes),
        dimensions: s.dimensions.map(record_basis),
        sources: s.sources.to_string(),
    }
}

/// How well founded a kernel catalogue thread is, as the record's.
#[must_use]
pub fn record_standing(s: kc::Standing) -> ThreadStanding {
    match s {
        kc::Standing::Standard => ThreadStanding::Standard,
        kc::Standing::Publishers(account) => ThreadStanding::Publishers {
            account: account.map(record_family_standing),
        },
        kc::Standing::UserDefined => ThreadStanding::UserDefined,
    }
}

/// A kernel catalogue thread as the record's, with its basic dimensions as the kernel gave them:
/// `dimensions` in the unit of its standard, `dimensions_mm` in millimetres; as a designation
/// that names its size alone gives it (one start, right hand, no class).
#[must_use]
pub fn record_thread(
    t: kc::Thread,
    dimensions: &kc::Dimensions,
    dimensions_mm: &kc::Dimensions,
) -> CatalogueThread {
    let reading = kc::Reading {
        thread: t,
        starts: 1,
        left_hand: false,
        class: None,
    };
    record_reading(&reading, dimensions, dimensions_mm)
}

/// A designation as the kernel read it, as the record's thread: the thread with its basic
/// dimensions as the kernel gave them (`dimensions` in the unit of its standard, `dimensions_mm`
/// in millimetres), its nominal and, for a custom thread, its profile, and the starts, hand and
/// class the designation gave.
#[must_use]
pub fn record_reading(
    r: &kc::Reading,
    dimensions: &kc::Dimensions,
    dimensions_mm: &kc::Dimensions,
) -> CatalogueThread {
    let t = r.thread;
    CatalogueThread {
        designation: t.designation(),
        listed: t.is_listed(),
        starts: u32::from(r.starts),
        left_hand: r.left_hand,
        class: r.class.clone(),
        item: record_item(t.item()),
        group: record_group(t.group()),
        unit: record_unit(t.unit()),
        dimensions: record_dimensions(dimensions),
        dimensions_mm: record_dimensions(dimensions_mm),
        form: record_form(&t.form()),
        classes: t.classes().into_iter().map(record_class).collect(),
        standing: record_standing(t.standing()),
        nominal: t.nominal(),
        custom: kcustom::Thread::try_from(t)
            .ok()
            .map(|c| record_custom_profile(c.profile())),
    }
}

/// Kernel limits of size as the record's.
#[must_use]
pub fn record_limits(l: &kt::Limits) -> SizeLimits {
    SizeLimits {
        major_max: l.major_max,
        major_min: l.major_min,
        pitch_max: l.pitch_max,
        pitch_min: l.pitch_min,
        minor_max: l.minor_max,
        minor_min: l.minor_min,
    }
}

/// What a kernel provenance's tolerance stands on, as the record's.
#[must_use]
pub fn record_rests_on(r: kt::RestsOn) -> RestsOn {
    match r {
        kt::RestsOn::PitchDiameterTolerance => RestsOn::PitchDiameterTolerance,
    }
}

/// Where kernel limits come from, as the record's.
#[must_use]
pub fn record_provenance(p: kt::Provenance) -> LimitsProvenance {
    match p {
        kt::Provenance::HandbookTable => LimitsProvenance::HandbookTable,
        kt::Provenance::HandbookConstruction => LimitsProvenance::HandbookConstruction,
        kt::Provenance::SpecificationTable => LimitsProvenance::SpecificationTable,
        kt::Provenance::SpecificationConstruction => LimitsProvenance::SpecificationConstruction,
        kt::Provenance::Table => LimitsProvenance::Table,
        kt::Provenance::Formula => LimitsProvenance::Formula,
        kt::Provenance::Standard => LimitsProvenance::Standard,
        kt::Provenance::TwoPublishers(r) => LimitsProvenance::TwoPublishers {
            rests_on: record_rests_on(r),
        },
        kt::Provenance::ReferencePage(r) => LimitsProvenance::ReferencePage {
            rests_on: record_rests_on(r),
        },
    }
}

/// The kernel's limits of a catalogue thread in one class as the record's.
#[must_use]
pub fn record_class_limits(l: &kc::ClassLimits) -> ClassLimits {
    ClassLimits {
        class: record_class(l.class),
        side: record_side(l.side),
        unit: record_unit(l.unit),
        limits: record_limits(&l.limits),
        limits_mm: record_limits(&l.limits_mm),
        provenance: l.provenance.map(record_provenance),
    }
}

/// A kernel table of tap drills as the record's.
#[must_use]
pub fn record_drill_table(s: kd::Series) -> DrillTable {
    match s {
        kd::Series::MetricCoarse => DrillTable::MetricCoarse,
        kd::Series::MetricFine => DrillTable::MetricFine,
        kd::Series::Unc => DrillTable::Unc,
        kd::Series::Unf => DrillTable::Unf,
        kd::Series::G => DrillTable::G,
        kd::Series::Rp => DrillTable::Rp,
        kd::Series::Handbook => DrillTable::Handbook,
    }
}

/// Where a kernel tap drill comes from, as the record's.
#[must_use]
pub fn record_tap_drill_from(f: kc::TapDrillFrom) -> TapDrillFrom {
    match f {
        kc::TapDrillFrom::Table(series) => TapDrillFrom::Table {
            table: record_drill_table(series),
        },
        kc::TapDrillFrom::PgRule => TapDrillFrom::PgRule,
        kc::TapDrillFrom::BasicMinor => TapDrillFrom::BasicMinor,
    }
}

/// The kernel's class of a drill as the record's.
#[must_use]
pub fn record_drill_class(c: kd::Class) -> DrillClass {
    match c {
        kd::Class::Iso => DrillClass::Iso,
        kd::Class::B1And2B => DrillClass::B1And2B,
        kd::Class::B3 => DrillClass::B3,
    }
}

/// The unit of a kernel drill table as the record's.
#[must_use]
pub fn record_drill_unit(u: kd::Unit) -> ThreadUnit {
    match u {
        kd::Unit::Millimetre => ThreadUnit::Millimetre,
        kd::Unit::Inch => ThreadUnit::Inch,
    }
}

/// The kernel's readings of the handbook's tables as the record's.
#[must_use]
pub fn record_editions(e: kd::Editions) -> DrillEditions {
    match e {
        kd::Editions::Both => DrillEditions::Both,
        kd::Editions::Only1969 => DrillEditions::Only1969,
        kd::Editions::Only1991 => DrillEditions::Only1991,
    }
}

/// What a kernel cell kept as printed is, as the record's.
#[must_use]
pub fn record_drill_quantity(q: kd::Quantity) -> DrillQuantity {
    match q {
        kd::Quantity::PercentOfThread => DrillQuantity::PercentOfThread,
        kd::Quantity::ProbableOversize => DrillQuantity::ProbableOversize,
        kd::Quantity::PercentAtProbableHole => DrillQuantity::PercentAtProbableHole,
    }
}

/// A kernel cell kept as printed as the record's.
#[must_use]
pub fn record_kept_cell(c: &kd::KeptCell) -> KeptDrillCell {
    KeptDrillCell {
        quantity: record_drill_quantity(c.quantity),
        printed: c.printed,
        rule: c.rule,
    }
}

/// A kernel drill as its table gives it, as the record's.
#[must_use]
pub fn record_drill(d: &kd::Drill) -> TableDrill {
    TableDrill {
        class: record_drill_class(d.class),
        diameter: d.diameter,
        unit: record_drill_unit(d.unit),
        diameter_mm: d.diameter_mm,
        fraction: d.fraction.clone(),
        percent_of_thread: d.percent_of_thread,
        probable_oversize: d.probable_oversize,
        probable_hole: d.probable_hole,
        probable_hole_mm: d.probable_hole_mm,
        percent_at_probable_hole: d.percent_at_probable_hole,
        not_in_iso_r_235: d.not_in_iso_r_235,
        editions: d.editions.map(record_editions),
        kept_as_printed: d.kept_as_printed.iter().map(record_kept_cell).collect(),
    }
}

/// A kernel tap drill of a catalogue thread as the record's.
#[must_use]
pub fn record_tap_drill(d: &kc::TapDrill) -> TapDrill {
    TapDrill {
        from: record_tap_drill_from(d.from),
        diameter_mm: d.diameter_mm,
        drill: d.drill.as_ref().map(record_drill),
    }
}

/// The kernel's one drill of a tapped hole as the record's: its diameter, the unit of the table it
/// comes from (millimetres for a drill from no table) and that table.
#[must_use]
pub fn record_default_drill(d: &kc::DefaultDrill) -> DefaultDrill {
    let table = d.drill.as_ref().and_then(|t| match t.from {
        kc::TapDrillFrom::Table(series) => Some(series),
        kc::TapDrillFrom::PgRule | kc::TapDrillFrom::BasicMinor => None,
    });
    DefaultDrill {
        diameter_mm: d.diameter_mm,
        unit: table.map_or(ThreadUnit::Millimetre, |s| record_drill_unit(s.unit())),
        from_table: table.map(record_drill_table),
    }
}

/// A kernel groove of one side of a thread as the record's, field for field.
#[must_use]
pub fn record_groove(g: &kc::Groove) -> ThreadGroove {
    ThreadGroove {
        flank_lo: g.flank_lo,
        flank_hi: g.flank_hi,
        crest_r: g.crest_r,
        crest_flat: g.crest_flat,
        root_r: g.root_r,
        basic_depth: g.basic_depth,
        internal: g.internal,
        taper: g.taper,
        gauge_length: g.gauge_length,
        thread_length: g.thread_length,
        pitch: g.pitch,
    }
}

/// A record groove as the kernel's, field for field.
#[must_use]
pub fn groove(g: &ThreadGroove) -> kc::Groove {
    kc::Groove {
        flank_lo: g.flank_lo,
        flank_hi: g.flank_hi,
        crest_r: g.crest_r,
        crest_flat: g.crest_flat,
        root_r: g.root_r,
        basic_depth: g.basic_depth,
        internal: g.internal,
        taper: g.taper,
        gauge_length: g.gauge_length,
        thread_length: g.thread_length,
        pitch: g.pitch,
    }
}

/// The kernel's refusal of a designation read as written, as the record's: the kernel's refusal of
/// the text ([`record_refusal`]), or what the text writes that its standard does not (a class that
/// is none, a class written twice, a unified symbol of another series than the size's).
#[must_use]
pub fn record_misread(m: &kc::Misread) -> ThreadRefusal {
    match m {
        kc::Misread::Refused(e) => record_refusal(e),
        kc::Misread::NotAClass(class) => ThreadRefusal::NotAClass {
            class: class.clone(),
        },
        kc::Misread::RepeatedClass(class) => ThreadRefusal::RepeatedClass {
            class: class.clone(),
        },
        kc::Misread::SymbolMismatch { named, found } => ThreadRefusal::SymbolMismatch {
            named: record_item(*named),
            found: found.designation(),
        },
    }
}

/// A refusal of the kernel's thread functions as the record's: the thread failure as data, or for
/// another error of the kernel's, the routine that refused.
#[must_use]
pub fn record_refusal(e: &SolidError) -> ThreadRefusal {
    e.thread_failure().map_or_else(
        || ThreadRefusal::Kernel {
            operation: e.operation().to_string(),
        },
        record_failure,
    )
}

/// A kernel thread failure as the record's.
#[must_use]
pub fn record_failure(f: &ThreadFailure) -> ThreadRefusal {
    match *f {
        ThreadFailure::NotFinite { what } => ThreadRefusal::NotFinite {
            what: what.to_string(),
        },
        ThreadFailure::OutOfRange {
            what,
            value,
            above,
            up_to,
        } => ThreadRefusal::OutOfRange {
            what: what.to_string(),
            value,
            above,
            up_to,
        },
        ThreadFailure::Invalid { why } => ThreadRefusal::Invalid {
            why: why.to_string(),
        },
        ThreadFailure::NotFound { what } => ThreadRefusal::NotFound {
            what: what.to_string(),
        },
        ThreadFailure::Arithmetic { what } => ThreadRefusal::Arithmetic {
            what: what.to_string(),
        },
    }
}

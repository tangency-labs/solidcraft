//! The units of a representation context (ISO 10303-41 measures and units, ISO 10303-43
//! representation contexts): `GLOBAL_UNIT_ASSIGNED_CONTEXT`'s length and plane angle units and
//! `GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT`'s distance uncertainty, read from a parsed
//! [`Exchange`]. Missing or malformed units read as millimetres and radians; nothing here fails.
//!
//! A unit is a factor: millimetres per file length unit, radians per file plane angle unit. An
//! SI unit is its prefix times its base (`METRE` = 1000 mm, `RADIAN` = 1 rad); a
//! `CONVERSION_BASED_UNIT` is the value of its measure times the factor of the measure's own unit
//! (an inch is `LENGTH_MEASURE(25.4)` of millimetres, a degree `PLANE_ANGLE_MEASURE(0.01745…)`
//! of radians). Only multiplications: the factor of a degree is the number the file writes, not
//! a π computed here (the record computes no geometric quantity, docs/layers.md §4).
//!
//! Origin: SolidCraft's `crates/step/src/units.rs` and the `Units` type of
//! `crates/step/src/read.rs` at `a5b71ca2` (MIT OR Apache-2.0), carried over with their
//! behaviour unchanged.
//!
//! Deviations from SolidCraft: [`Units`] lives here (it was in `read.rs`, which is not carried
//! over yet). The nesting bound of a `CONVERSION_BASED_UNIT` chain is the named
//! `MAX_CONVERSION_DEPTH` (was the literal 4). Table sources require a verified definition
//! at each link, without changing how a representation context handles missing units.

use std::collections::BTreeSet;

use super::p21::{Entity, Exchange, Param};

/// Most `CONVERSION_BASED_UNIT` links followed from one unit (a unit defined from a unit defined
/// from …); a deeper chain, or a cycle, reads as no unit.
const MAX_CONVERSION_DEPTH: usize = 4;

/// The units of a representation context.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Units {
    /// Millimetres per file length unit.
    pub len: f64,
    /// Radians per file plane angle unit.
    pub ang: f64,
}

impl Default for Units {
    /// Millimetres and radians.
    fn default() -> Self {
        Units { len: 1.0, ang: 1.0 }
    }
}

/// What a representation context says about its numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Context {
    /// The length and plane angle units (millimetres and radians where the context names none
    /// that can be read).
    pub units: Units,
    /// The context's distance uncertainty in millimetres (the last `UNCERTAINTY_MEASURE_WITH_UNIT`
    /// it lists), if any.
    pub uncertainty: Option<f64>,
}

/// The factor of an SI prefix (`$` or an unknown prefix: 1).
fn si_prefix(p: Option<&Param>) -> f64 {
    match p.and_then(Param::as_enum) {
        Some("EXA") => 1e18,
        Some("PETA") => 1e15,
        Some("TERA") => 1e12,
        Some("GIGA") => 1e9,
        Some("MEGA") => 1e6,
        Some("KILO") => 1e3,
        Some("HECTO") => 1e2,
        Some("DECA") => 1e1,
        Some("DECI") => 1e-1,
        Some("CENTI") => 1e-2,
        Some("MILLI") => 1e-3,
        Some("MICRO") => 1e-6,
        Some("NANO") => 1e-9,
        Some("PICO") => 1e-12,
        Some("FEMTO") => 1e-15,
        Some("ATTO") => 1e-18,
        _ => 1.0,
    }
}

/// What a unit measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
    /// A `LENGTH_UNIT`.
    Length,
    /// A `PLANE_ANGLE_UNIT`.
    Angle,
    /// Any other unit (solid angle, mass, …).
    Other,
}

/// A unit's kind and size: millimetres for lengths, radians for plane angles (1 for anything
/// else, or a unit that cannot be read). `None` when `#id` is not an entity, or is a
/// `CONVERSION_BASED_UNIT` whose measure cannot be read or is not finite and positive.
pub fn unit_factor(ex: &Exchange, id: u64) -> Option<(UnitKind, f64)> {
    factor(ex, id, 0, None)
}

/// The value and unit of the conversion factor `m` of a `CONVERSION_BASED_UNIT`: the parameters of
/// its measure record (the record named `...MEASURE_WITH_UNIT` that holds both), whichever record a
/// complex factor lists first. ISO 10303-21 lists a complex instance's records in alphabetical
/// order, so an inch can be written with an empty `LENGTH_MEASURE_WITH_UNIT()` before the
/// `MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#mm)` that holds its size (#33773). A factor with no
/// such record gives its first record's parameters, and so does every factor of a file read with
/// [`Exchange::first_record_factors`].
fn measure_params<'a>(ex: &Exchange, m: &'a Entity) -> &'a [Param] {
    m.records
        .iter()
        .find(|r| {
            !ex.first_record_factors && r.name.ends_with("MEASURE_WITH_UNIT") && r.params.len() >= 2
        })
        .map_or_else(|| m.params(), |r| &r.params[..])
}

/// Source evidence cannot use the context's fallback for an unknown unit. Check each
/// definition and factor in the same bounded traversal used for context units.
pub(super) fn source_unit_factor(
    ex: &Exchange,
    id: u64,
    duplicates: &BTreeSet<u64>,
) -> Option<(UnitKind, f64)> {
    factor(ex, id, 0, Some(duplicates))
}

/// The typed quantity must also agree with any declared measure subtype.
pub(super) fn measure_kind(e: &Entity, quantity: &str) -> Option<UnitKind> {
    match quantity {
        "LENGTH_MEASURE" | "POSITIVE_LENGTH_MEASURE" | "NON_NEGATIVE_LENGTH_MEASURE"
            if !e.has("PLANE_ANGLE_MEASURE_WITH_UNIT") =>
        {
            Some(UnitKind::Length)
        }
        "PLANE_ANGLE_MEASURE" | "POSITIVE_PLANE_ANGLE_MEASURE"
            if !e.has("LENGTH_MEASURE_WITH_UNIT") =>
        {
            Some(UnitKind::Angle)
        }
        _ => None,
    }
}

fn source_measure(m: &Entity, kind: UnitKind) -> Option<&[Param]> {
    // In a complex instance the subtype can be empty and precede the value and unit.
    let p = if m.is_complex() {
        let mut measures = m.records.iter().filter(|r| r.name == "MEASURE_WITH_UNIT");
        let record = measures.next()?;
        if measures.next().is_some() {
            return None;
        }
        record.params.as_slice()
    } else {
        match m.name() {
            "MEASURE_REPRESENTATION_ITEM" => m.params().get(1..)?,
            "MEASURE_WITH_UNIT" | "LENGTH_MEASURE_WITH_UNIT" | "PLANE_ANGLE_MEASURE_WITH_UNIT" => {
                m.params()
            }
            _ => return None,
        }
    };
    let [Param::Typed(quantity, v), Param::Ref(_)] = p else {
        return None;
    };
    (measure_kind(m, quantity) == Some(kind)
        && matches!(v.as_slice(), [Param::Real(_) | Param::Int(_)]))
    .then_some(p)
}

fn factor(
    ex: &Exchange,
    id: u64,
    depth: usize,
    source: Option<&BTreeSet<u64>>,
) -> Option<(UnitKind, f64)> {
    if depth > MAX_CONVERSION_DEPTH || source.is_some_and(|ids| ids.contains(&id)) {
        return None;
    }
    let e = ex.get(id)?;
    let kind = if e.has("LENGTH_UNIT") {
        UnitKind::Length
    } else if e.has("PLANE_ANGLE_UNIT") {
        UnitKind::Angle
    } else {
        UnitKind::Other
    };
    if source.is_some() {
        let unique = |a: &str, b: &str| {
            e.records
                .iter()
                .filter(|r| r.name == a || r.name == b)
                .take(2)
                .count()
                == 1
        };
        if !unique("LENGTH_UNIT", "PLANE_ANGLE_UNIT") || !unique("SI_UNIT", "CONVERSION_BASED_UNIT")
        {
            return None;
        }
    }
    if let Some(si) = e.record("SI_UNIT") {
        let (base_kind, base) = match si.get(1).and_then(Param::as_enum) {
            Some("METRE") => (UnitKind::Length, 1000.0),
            Some("RADIAN") => (UnitKind::Angle, 1.0),
            _ if source.is_some() => return None,
            _ => return Some((kind, 1.0)),
        };
        let prefix = si_prefix(si.first());
        if source.is_some()
            && (kind != base_kind
                || si.len() != 2
                || (prefix == 1.0 && !matches!(si.first(), Some(Param::Null))))
        {
            return None;
        }
        return Some((kind, prefix * base));
    }
    if let Some(cb) = e.record("CONVERSION_BASED_UNIT") {
        let mid = cb.get(1)?.as_ref_id()?;
        let m = ex.get(mid)?;
        let mp = if let Some(duplicates) = source {
            if duplicates.contains(&mid)
                || !matches!(cb, [Param::Str(name), _] if !name.trim().is_empty())
            {
                return None;
            }
            source_measure(m, kind)?
        } else {
            measure_params(ex, m)
        };
        let v = mp.first()?.as_f64()?;
        let (base_kind, f) = factor(ex, mp.get(1)?.as_ref_id()?, depth + 1, source)?;
        if source.is_some() && base_kind != kind {
            return None;
        }
        let x = v * f;
        return (x.is_finite() && x > 0.0).then_some((kind, x));
    }
    Some((kind, 1.0))
}

/// The units and uncertainty of the representation context `#id` (the defaults when `#id` is
/// not an entity or lists no readable unit).
///
/// Each unit `GLOBAL_UNIT_ASSIGNED_CONTEXT` lists that reads as a finite, positive length or
/// plane angle factor sets that unit; a later one wins. Each `UNCERTAINTY_MEASURE_WITH_UNIT` that
/// `GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT` lists sets the uncertainty to its value times the factor
/// of its unit (the context's length unit when that cannot be read), or clears it when the
/// product is not finite and positive. Resolved non-length units are skipped; the last applicable uncertainty wins.
pub fn context(ex: &Exchange, id: u64) -> Context {
    let mut c = Context::default();
    let Some(e) = ex.get(id) else { return c };
    if let Some(units) = e
        .record("GLOBAL_UNIT_ASSIGNED_CONTEXT")
        .and_then(<[Param]>::first)
        .and_then(Param::as_list)
    {
        for uid in units.iter().filter_map(Param::as_ref_id) {
            match unit_factor(ex, uid) {
                Some((UnitKind::Length, f)) if f.is_finite() && f > 0.0 => c.units.len = f,
                Some((UnitKind::Angle, f)) if f.is_finite() && f > 0.0 => c.units.ang = f,
                _ => {}
            }
        }
    }
    if let Some(unc) = e
        .record("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT")
        .and_then(<[Param]>::first)
        .and_then(Param::as_list)
    {
        for uid in unc.iter().filter_map(Param::as_ref_id) {
            if let Some(m) = ex.get(uid)
                && let Some(v) = m.params().first().and_then(Param::as_f64)
            {
                let f = match m
                    .params()
                    .get(1)
                    .and_then(Param::as_ref_id)
                    .and_then(|x| unit_factor(ex, x))
                {
                    Some((UnitKind::Length, factor)) => factor,
                    // Other dimensions cannot describe a distance tolerance.
                    Some(_) => continue,
                    None => c.units.len,
                };
                c.uncertainty = Some(v * f).filter(|t| t.is_finite() && *t > 0.0);
            }
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::step::p21;
    use std::f64::consts::PI;
    use std::fmt::Write as _;

    /// Millimetres, radians and steradians as SolidCraft's writer and its topology tests
    /// (`crates/step/src/topology_tests.rs`, `file`) write them.
    const MM: &str = "#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\
         #2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\
         #3=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());";

    fn parse(data: &str) -> Exchange {
        let t = format!(
            "ISO-10303-21;\nHEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n"
        );
        match p21::parse(&t) {
            Ok(ex) => ex,
            Err(e) => panic!("{e}\n{t}"),
        }
    }

    /// A context `#100` with the units `units` and the uncertainties `unc` (entity ids).
    fn ctx(data: &str, units: &str, unc: &str) -> Context {
        let c = format!(
            "#100=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({unc}))\
             GLOBAL_UNIT_ASSIGNED_CONTEXT(({units}))REPRESENTATION_CONTEXT('',''));"
        );
        context(&parse(&format!("{data}{c}")), 100)
    }

    #[test]
    fn solidcraft_file_context() {
        // SolidCraft's topology test file: mm, rad, sr and an uncertainty of 1e-7 mm.
        let c = ctx(
            &format!(
                "{MM}#4=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#1,'distance_accuracy_value','');"
            ),
            "#1,#2,#3",
            "#4",
        );
        assert_eq!(c.units, Units { len: 1.0, ang: 1.0 });
        // 1e-7 times MILLI (1e-3) times METRE (1000 mm).
        assert_eq!(c.uncertainty, Some(1e-7 * (1e-3 * 1000.0)));
    }

    #[test]
    fn si_prefixes() {
        for (prefix, mm) in [
            (".MILLI.", 1e-3 * 1000.0),
            ("$", 1000.0),
            (".MICRO.", 1e-6 * 1000.0),
            (".CENTI.", 1e-2 * 1000.0),
            (".KILO.", 1e3 * 1000.0),
        ] {
            let c = ctx(
                &format!("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT({prefix},.METRE.));"),
                "#1",
                "",
            );
            assert_eq!(c.units.len, mm, "{prefix}");
            assert_eq!(c.units.ang, 1.0, "{prefix}");
            assert_eq!(c.uncertainty, None, "{prefix}");
        }
        // The products the table defines: a millimetre is exactly 1, a metre 1000.
        assert_eq!(1e-3 * 1000.0, 1.0);
        let ex = parse("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MICRO.,.METRE.));");
        assert_eq!(unit_factor(&ex, 1), Some((UnitKind::Length, 1e-6 * 1000.0)));
        // A milliradian.
        let ex = parse("#1=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT(.MILLI.,.RADIAN.));");
        assert_eq!(unit_factor(&ex, 1), Some((UnitKind::Angle, 1e-3)));
    }

    #[test]
    fn inches_and_degrees() {
        // An inch as 25.4 mm, a degree as π/180 rad (written as the shortest decimal of
        // PI / 180, so it reads as exactly that double).
        let data = format!(
            "{MM}#10=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\
             #11=(CONVERSION_BASED_UNIT('INCH',#10)LENGTH_UNIT()NAMED_UNIT(#12));\
             #12=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\
             #13=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.017453292519943295),#2);\
             #14=(CONVERSION_BASED_UNIT('DEGREE',#13)NAMED_UNIT(#15)PLANE_ANGLE_UNIT());\
             #15=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);"
        );
        let c = ctx(&data, "#11,#14,#3", "");
        assert_eq!(
            c.units,
            Units {
                len: 25.4,
                ang: PI / 180.0
            }
        );
        // The table reader accepts the same units even when the value is on a different
        // record from the subtype. A repeated factor id is not reliable source evidence.
        let complex = data.replace(
            "LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1)",
            "(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1))",
        );
        for ex in [parse(&data), parse(&complex)] {
            let unique = BTreeSet::new();
            assert_eq!(
                source_unit_factor(&ex, 11, &unique),
                Some((UnitKind::Length, c.units.len))
            );
            assert_eq!(
                source_unit_factor(&ex, 14, &unique),
                Some((UnitKind::Angle, c.units.ang))
            );
            assert_eq!(source_unit_factor(&ex, 11, &BTreeSet::from([10])), None);
        }
        // An inch defined from metres: 0.0254 times 1000 mm.
        let c = ctx(
            "#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));\
             #10=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.0254),#1);\
             #11=(CONVERSION_BASED_UNIT('INCH',#10)LENGTH_UNIT()NAMED_UNIT(*));",
            "#11",
            "",
        );
        assert_eq!(c.units.len, 0.0254 * 1000.0);
        // A foot defined from the inch: a chain of two conversions, 12 times 25.4 mm.
        let c = ctx(
            &format!(
                "{data}#20=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(12.),#11);\
                 #21=(CONVERSION_BASED_UNIT('FOOT',#20)LENGTH_UNIT()NAMED_UNIT(*));"
            ),
            "#21",
            "",
        );
        assert_eq!(c.units.len, 12.0 * 25.4);
    }

    #[test]
    fn missing_or_broken_units_read_as_mm_and_rad() {
        let mm_rad = Units { len: 1.0, ang: 1.0 };
        // No such context, or a context without units.
        assert_eq!(context(&parse(MM), 100), Context::default());
        assert_eq!(context(&parse(MM), 1), Context::default());
        assert_eq!(Context::default().units, mm_rad);
        for (data, units) in [
            // Dangling references.
            ("", "#7,#8"),
            // An SI unit with an unknown base: factor 1.
            (
                "#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.FURLONG.));",
                "#1",
            ),
            // A conversion whose measure is missing, unreadable, zero, negative or infinite.
            (
                "#1=(CONVERSION_BASED_UNIT('INCH',#9)LENGTH_UNIT()NAMED_UNIT(*));",
                "#1",
            ),
            (
                "#2=(NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)LENGTH_UNIT());\
                 #3=LENGTH_MEASURE_WITH_UNIT($,#2);\
                 #1=(CONVERSION_BASED_UNIT('INCH',#3)LENGTH_UNIT()NAMED_UNIT(*));",
                "#1",
            ),
            (
                "#2=(NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)LENGTH_UNIT());\
                 #3=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.),#2);\
                 #1=(CONVERSION_BASED_UNIT('INCH',#3)LENGTH_UNIT()NAMED_UNIT(*));",
                "#1",
            ),
            (
                "#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\
                 #3=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(-1.),#2);\
                 #1=(CONVERSION_BASED_UNIT('DEGREE',#3)PLANE_ANGLE_UNIT()NAMED_UNIT(*));",
                "#1",
            ),
            (
                "#2=(NAMED_UNIT(*)SI_UNIT(.EXA.,.METRE.)LENGTH_UNIT());\
                 #3=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E300),#2);\
                 #1=(CONVERSION_BASED_UNIT('BIG',#3)LENGTH_UNIT()NAMED_UNIT(*));",
                "#1",
            ),
            // A conversion that refers to itself: the depth bound ends it.
            (
                "#3=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.),#1);\
                 #1=(CONVERSION_BASED_UNIT('LOOP',#3)LENGTH_UNIT()NAMED_UNIT(*));",
                "#1",
            ),
            // Units that are neither lengths nor plane angles.
            (MM, "#3"),
            // An empty list.
            (MM, ""),
        ] {
            let c = ctx(data, units, "");
            assert_eq!(c.units, mm_rad, "{data} / {units}");
        }
        // A unit list that is not a list.
        let ex = parse(&format!(
            "{MM}#100=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT(#1)REPRESENTATION_CONTEXT('',''));"
        ));
        assert_eq!(context(&ex, 100), Context::default());
        // A broken length unit leaves the readable angle unit in place.
        let c = ctx(
            "#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT(.MILLI.,.RADIAN.));\
             #1=(CONVERSION_BASED_UNIT('INCH',#9)LENGTH_UNIT()NAMED_UNIT(*));",
            "#1,#2",
            "",
        );
        assert_eq!(
            c.units,
            Units {
                len: 1.0,
                ang: 1e-3
            }
        );
    }

    #[test]
    fn conversion_depth_is_bounded() {
        // #1 is millimetres; #2..=#7 each 2 of the one before, so #(1+k) is 2^k mm and
        // MAX_CONVERSION_DEPTH links are followed from the unit asked for.
        let mut data = String::from("#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));");
        for k in 2..=7 {
            write!(
                data,
                "#{m}=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.),#{p});\
                 #{k}=(CONVERSION_BASED_UNIT('U',#{m})LENGTH_UNIT()NAMED_UNIT(*));",
                m = 100 + k,
                p = k - 1
            )
            .unwrap();
        }
        let ex = parse(&data);
        assert_eq!(unit_factor(&ex, 5), Some((UnitKind::Length, 16.0)));
        assert_eq!(unit_factor(&ex, 6), None);
    }

    #[test]
    fn uncertainty_polls_inside_one_set_and_discards_partial_findings() {
        use crate::step::uncertainty::{check, check_with};

        // The first two names collide before the first full batch. All the
        // others differ, so the findings limit cannot end the scan early.
        let mut data = String::new();
        let mut ids = Vec::new();
        for id in 2..=1025 {
            ids.push(format!("#{id}"));
            let name = id.max(3);
            write!(
                data,
                "#{id}=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.),#1026,'n{name}','');"
            )
            .unwrap();
        }
        let mut ex = parse(&format!(
            "#1=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT('','',({}));{data}\
             #1026=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));",
            ids.join(",")
        ));
        ex.schemas = vec![crate::step::protocol::Ap242Edition::Second.schema()];
        let notes = check(&ex);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].detail.contains("#2 and #3"));

        // Entry, two full batches (1026 entities + 1024 members), exit.
        // A stop at any one of them must suppress even a completed finding.
        for stop in 1..=5 {
            let mut polls = 0;
            let result = check_with(&ex, || {
                polls += 1;
                if polls == stop { Err("stop") } else { Ok(()) }
            });
            if stop <= 4 {
                assert_eq!(result, Err("stop"));
                assert_eq!(polls, stop);
            } else {
                assert_eq!(result.unwrap(), notes);
                assert_eq!(polls, 4);
            }
        }
    }

    /// WR1 counts equal names in one SET, regardless of magnitude or unit.
    /// The two instances have different dimensions and share no attributes
    /// except the decoded name in the negative case.
    #[test]
    fn uncertainty_names_belong_to_one_context_in_each_ap242_edition() {
        use crate::step::uncertainty::check;

        for (edition, arc) in [(1, 1), (2, 3), (3, 4), (4, 7)] {
            for (context, a, b) in [(100, 4, 5), (72, 81, 23)] {
                let read = |second: &str, together: bool| {
                    let measures = format!(
                        "#{a}=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#1,'size','linear');\
                         #{b}=UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.1),#2,'{second}','angular');"
                    );
                    let contexts = if together {
                        format!(
                            "#{context}=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT('a','', (#{a},#{b}));"
                        )
                    } else {
                        format!(
                            "#{context}=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT('a','',(#{a}));\
                                 #200=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT('b','',(#{b}));"
                        )
                    };
                    let data = if context == 100 {
                        format!("{MM}{measures}{contexts}")
                    } else {
                        format!("{contexts}{measures}{MM}")
                    };
                    let text = format!(
                        "ISO-10303-21;HEADER;FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 {arc} 1 4 }}'));\
                         ENDSEC;DATA;{data}ENDSEC;END-ISO-10303-21;"
                    );
                    check(&p21::parse(&text).unwrap())
                };
                assert!(read("angle", true).is_empty());
                assert!(read("Size", true).is_empty());
                assert!(read("size", false).is_empty());
                let expected = format!(
                    "AP242 edition {edition} consistent_uncertainty WR1 failed: context #{context} gives measures #{a} and #{b} the same uncertainty name"
                );
                for bad in ["size", r"si\X2\007A\X0\e"] {
                    let notes = read(bad, true);
                    assert_eq!(notes.len(), 1);
                    assert_eq!(notes[0].context, Some(context));
                    assert_eq!(notes[0].detail, expected);
                }
            }
        }
    }

    #[test]
    fn uncertainty_names_are_indeterminate_when_a_duplicate_id_can_hide_a_context() {
        use crate::step::uncertainty::check;

        let context = "#100=GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT('a','',(#4,#5));";
        let other = "#100=REPRESENTATION_CONTEXT('a','');";
        let read = |records: &str| {
            let text = format!(
                "ISO-10303-21;HEADER;FILE_SCHEMA(('{}'));ENDSEC;DATA;{MM}\
                 #4=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#1,'d','');\
                 #5=UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.1),#2,'d','');\
                 {records}ENDSEC;END-ISO-10303-21;",
                crate::step::protocol::Ap242Edition::Fourth.schema()
            );
            check(&p21::parse(&text).unwrap())
        };
        assert!(read(other).is_empty());
        assert!(read(context)[0].detail.contains("failed: context #100"));
        let hidden = read(&format!("{other}{context}"));
        assert_eq!(hidden, read(&format!("{context}{other}")));
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].context, None);
        assert!(
            hidden[0]
                .detail
                .contains("indeterminate: duplicate entity id #100")
        );
    }

    #[test]
    fn uncertainty_names_need_resolved_records_and_a_known_edition() {
        use crate::step::uncertainty::check;
        let mut ex = parse(&format!(
            "{MM}#4=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#1,'d','');\
             #5=(MEASURE_WITH_UNIT(LENGTH_MEASURE(2.E-5),#1)UNCERTAINTY_MEASURE_WITH_UNIT('d',''));\
             #7=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(3.E-5),#1,$,'d');\
             #8=(GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#4,#5,#7,#9,#4))REPRESENTATION_CONTEXT('',''));"
        ));
        assert!(check(&ex)[0].detail.contains("not checked"));
        ex.schemas = vec![crate::step::protocol::Ap242Edition::Fourth.schema()];
        let notes = check(&ex);
        assert_eq!(notes.len(), 4, "{notes:?}");
        assert!(
            notes[0]
                .detail
                .contains("failed: context #8 gives measures #4 and #5")
        );
        for (note, id) in notes.iter().skip(1).zip(["#7", "#9", "#4"]) {
            assert!(
                note.detail.contains("indeterminate") && note.detail.contains(id),
                "{note:?}"
            );
        }
        ex.schemas
            .push(crate::step::protocol::Ap242Edition::First.schema());
        assert!(check(&ex)[0].detail.contains("not checked"));
    }

    #[test]
    fn uncertainty_in_file_units() {
        let inch = format!(
            "{MM}#10=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\
             #11=(CONVERSION_BASED_UNIT('INCH',#10)LENGTH_UNIT()NAMED_UNIT(*));"
        );
        // 1e-4 inch is 1e-4 * 25.4 mm.
        let c = ctx(
            &format!("{inch}#20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#11,'d','');"),
            "#11,#2",
            "#20",
        );
        assert_eq!(c.units.len, 25.4);
        assert_eq!(c.uncertainty, Some(1e-4 * 25.4));
        // A measure in metres in an inch context: its own unit, 1e-6 * 1000 mm.
        let c = ctx(
            &format!(
                "{inch}#12=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));\
                 #20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#12,'d','');"
            ),
            "#11",
            "#20",
        );
        assert_eq!(c.uncertainty, Some(1e-6 * 1000.0));
        // A measure whose unit cannot be read is in the context's length unit.
        let c = ctx(
            &format!("{inch}#20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),$,'d','');"),
            "#11",
            "#20",
        );
        assert_eq!(c.uncertainty, Some(1e-4 * 25.4));
        // The last one listed wins.
        let c = ctx(
            &format!(
                "{MM}#20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#1,'d','');\
                 #21=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.E-04),#1,'d','');"
            ),
            "#1",
            "#20,#21",
        );
        assert_eq!(c.uncertainty, Some(2e-4 * (1e-3 * 1000.0)));
    }

    #[test]
    fn uncertainty_of_another_dimension_does_not_set_distance_tolerance() {
        let data = format!(
            "{MM}#20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#1,'distance','');\
             #21=UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.1),#2,'angle','');\
             #22=UNCERTAINTY_MEASURE_WITH_UNIT(SOLID_ANGLE_MEASURE(0.2),#3,'solid angle','');"
        );
        assert_eq!(
            ctx(&data, "#1,#2,#3", "#20,#21,#22").uncertainty,
            Some(1e-4)
        );
        assert_eq!(ctx(&data, "#1,#2,#3", "#21,#22").uncertainty, None);
        assert_eq!(ctx(&data, "#1,#2,#3", "#21,#20").uncertainty, Some(1e-4));
    }

    #[test]
    fn uncertainty_zero_negative_or_infinite_is_none() {
        for v in ["0.", "-1.E-04", "1.E300"] {
            // In exametres (1e21 mm): 0, negative, and 1e300 * 1e21 mm, which is infinite.
            let c = ctx(
                &format!(
                    "{MM}#12=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.EXA.,.METRE.));\
                     #20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({v}),#12,'d','');"
                ),
                "#1",
                "#20",
            );
            assert_eq!(c.uncertainty, None, "{v}");
        }
        // A bad one after a good one clears it (the last one wins).
        let c = ctx(
            &format!(
                "{MM}#20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#1,'d','');\
                 #21=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.),#1,'d','');"
            ),
            "#1",
            "#20,#21",
        );
        assert_eq!(c.uncertainty, None);
        // One without a readable value, or a dangling reference, is skipped.
        let c = ctx(
            &format!(
                "{MM}#20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#1,'d','');\
                 #21=UNCERTAINTY_MEASURE_WITH_UNIT($,#1,'d','');"
            ),
            "#1",
            "#20,#21,#99",
        );
        assert_eq!(c.uncertainty, Some(1e-4 * (1e-3 * 1000.0)));
    }

    #[test]
    fn complex_inch_factor_is_read_from_its_measure_record() {
        let c = ctx(
            &format!(
                "{MM}#6=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1));\
                 #7=(CONVERSION_BASED_UNIT('INCH',#6)LENGTH_UNIT()NAMED_UNIT(#8));\
                 #8=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);"
            ),
            "#7",
            "",
        );
        assert_eq!(c.units.len, 25.4);
    }
}

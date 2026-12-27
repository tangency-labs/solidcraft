//! The units of a representation context (ISO 10303-41 measures and units, ISO 10303-43
//! representation contexts): GLOBAL_UNIT_ASSIGNED_CONTEXT's length and plane angle units and
//! GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT's distance uncertainty. Missing or malformed units read
//! as millimetres and radians; nothing here fails.

use crate::p21::{Entity, Exchange, Param};
use crate::read::Units;
use std::collections::HashSet;

/// What a representation context says about its numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Context {
    pub units: Units,
    /// The context's distance uncertainty in millimetres (the last applicable
    /// UNCERTAINTY_MEASURE_WITH_UNIT it lists), if any.
    pub uncertainty: Option<f64>,
}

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

/// Whether `p` names an SI prefix STEP defines (the table [`si_prefix`] reads).
fn is_si_prefix(p: &Param) -> bool {
    matches!(
        p.as_enum(),
        Some(
            "EXA"
                | "PETA"
                | "TERA"
                | "GIGA"
                | "MEGA"
                | "KILO"
                | "HECTO"
                | "DECA"
                | "DECI"
                | "CENTI"
                | "MILLI"
                | "MICRO"
                | "NANO"
                | "PICO"
                | "FEMTO"
                | "ATTO"
        )
    )
}

/// What a unit measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
    Length,
    Angle,
    Other,
}

/// A unit's kind and size: millimetres for lengths, radians for plane angles (1 for anything
/// else, or a unit that cannot be read).
pub fn unit_factor(ex: &Exchange, id: u64) -> Option<(UnitKind, f64)> {
    factor(ex, id, 0, false)
}

/// The millimetres in length unit `#id`, when its size can be read: an `SI_UNIT` of the metre with
/// its prefix, or a `CONVERSION_BASED_UNIT` of such a length. `None` for a unit that is not a
/// length, or one whose size is not stated (a `CONTEXT_DEPENDENT_UNIT`, an `SI_UNIT` that is not
/// the metre, such as a `LENGTH_UNIT` naming the radian, a conversion to either), which
/// [`unit_factor`] takes as 1 mm so that geometry still reads. A quantity that is not geometry,
/// such as a density, must not guess its size.
pub fn length_mm(ex: &Exchange, id: u64) -> Option<f64> {
    match factor(ex, id, 0, true)? {
        (UnitKind::Length, mm) => Some(mm),
        _ => None,
    }
}

/// The value and unit of the conversion factor `m` of a `CONVERSION_BASED_UNIT`: the parameters of
/// its measure record (the record named `...MEASURE_WITH_UNIT` that holds both), whichever record a
/// complex factor lists first. ISO 10303-21 lists a complex instance's records in alphabetical
/// order, so an inch can be written with an empty `LENGTH_MEASURE_WITH_UNIT()` before the
/// `MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#mm)` that holds its size (#33773). A factor with no
/// such record gives its first record's parameters, and so does every factor where `first`.
fn measure_params(m: &Entity, first: bool) -> &[Param] {
    m.records.iter().find(|r| !first && r.name.ends_with("MEASURE_WITH_UNIT") && r.params.len() >= 2).map_or_else(|| m.params(), |r| &r.params[..])
}

/// Whether `e` is a unit written as a simple instance (`SI_UNIT(*,.CENTI.,.METRE.)`,
/// `CONVERSION_BASED_UNIT(#dims,'INCH',#factor)`): it holds every attribute itself, the dimensions
/// of its supertype `NAMED_UNIT` first, and says what it measures by its base alone. Never where
/// the file is read as before #42451, when such a unit had no size.
fn is_short(ex: &Exchange, e: &Entity) -> bool {
    !ex.short_units_unread && !e.is_complex() && matches!(e.name(), "SI_UNIT" | "CONVERSION_BASED_UNIT") && e.params().len() == 3
}

/// The own attributes of the unit record `name` of `e` (an `SI_UNIT`'s prefix and base, a
/// `CONVERSION_BASED_UNIT`'s name and factor), without the dimensions a simple instance lists first.
fn unit_params<'a>(ex: &Exchange, e: &'a Entity, name: &str) -> Option<&'a [Param]> {
    e.record(name).map(|p| p.get(1..).filter(|_| is_short(ex, e)).unwrap_or(p))
}

/// Whether unit `#id` measures `kind`: by the record that says so, or by its base.
fn measures(ex: &Exchange, id: u64, kind: UnitKind) -> bool {
    let record = if kind == UnitKind::Length { "LENGTH_UNIT" } else { "PLANE_ANGLE_UNIT" };
    ex.get(id).is_some_and(|e| e.has(record) || is_short(ex, e) && unit_factor(ex, id).is_some_and(|(of, _)| of == kind))
}

/// [`unit_factor`]; `strict`: `None`, rather than 1, for a unit whose size is not stated, for an
/// `SI_UNIT` whose base is not its kind's (the metre for a length, the radian for an angle), and
/// for a conversion to a unit of another kind.
fn factor(ex: &Exchange, id: u64, depth: usize, strict: bool) -> Option<(UnitKind, f64)> {
    if depth > 4 {
        return None;
    }
    let e = ex.get(id)?;
    let short = is_short(ex, e);
    let kind = if e.has("LENGTH_UNIT") {
        UnitKind::Length
    } else if e.has("PLANE_ANGLE_UNIT") {
        UnitKind::Angle
    } else {
        UnitKind::Other
    };
    if let Some(si) = unit_params(ex, e, "SI_UNIT") {
        let (of, base) = match si.get(1).and_then(Param::as_enum) {
            Some("METRE") => (UnitKind::Length, 1000.0),
            Some("RADIAN") => (UnitKind::Angle, 1.0),
            _ => return (!strict).then_some((kind, 1.0)),
        };
        let kind = if short { of } else { kind };
        // A length unit naming the radian (or an angle unit naming the metre) has no size a
        // quantity can trust; geometry still reads the base's size, as it always has.
        if strict && of != kind {
            return None;
        }
        return Some((kind, si_prefix(si.first()) * base));
    }
    if let Some(cb) = unit_params(ex, e, "CONVERSION_BASED_UNIT") {
        // The factor's value and unit are its measure record's, for geometry and for a density
        // alike, whichever record a complex factor lists first. Only the geometry of a file read
        // as before #33773 takes the first record.
        let mp = measure_params(ex.get(cb.get(1)?.as_ref_id()?)?, ex.first_record_factors && !strict);
        let v = mp.first()?.as_f64()?;
        let (of, f) = factor(ex, mp.get(1)?.as_ref_id()?, depth + 1, strict)?;
        let kind = if short { of } else { kind };
        if strict && of != kind {
            return None;
        }
        let x = v * f;
        return (x.is_finite() && x > 0.0).then_some((kind, x));
    }
    (!strict).then_some((kind, 1.0))
}

/// The grams in mass unit `#id` (ISO 10303-41 `mass_unit`): an `SI_UNIT` of the gram with its
/// prefix (a kilogram is 1000), or a `CONVERSION_BASED_UNIT` of a mass unit (a pound given as
/// 0.45359237 kg). The conversion factor's value and unit are read from its measure record (the
/// record named `...MEASURE_WITH_UNIT` that holds them), whichever record a complex factor lists
/// first. `None` for a unit that is not a mass, or one whose size cannot be read.
pub fn grams(ex: &Exchange, id: u64) -> Option<f64> {
    grams_at(ex, id, 0)
}

fn grams_at(ex: &Exchange, id: u64, depth: usize) -> Option<f64> {
    // A unit written as a simple instance is a mass by its base alone.
    let e = ex.get(id).filter(|e| (e.has("MASS_UNIT") || is_short(ex, e)) && depth <= 4)?;
    if let Some(si) = unit_params(ex, e, "SI_UNIT") {
        return (si.get(1).and_then(Param::as_enum) == Some("GRAM")).then(|| si_prefix(si.first()));
    }
    let cb = unit_params(ex, e, "CONVERSION_BASED_UNIT")?;
    let factor = ex.get(cb.get(1)?.as_ref_id()?)?;
    let mp = &factor.records.iter().find(|r| r.name.ends_with("MEASURE_WITH_UNIT") && r.params.len() >= 2)?.params;
    let g = mp.first()?.as_f64()? * grams_at(ex, mp.get(1)?.as_ref_id()?, depth + 1)?;
    (g.is_finite() && g > 0.0).then_some(g)
}

/// The units and uncertainty of the representation context `id`.
pub fn context(ex: &Exchange, id: u64) -> Context {
    let mut c = Context::default();
    let Some(e) = ex.get(id) else { return c };
    if let Some(units) = e.record("GLOBAL_UNIT_ASSIGNED_CONTEXT").and_then(|r| r.first()).and_then(Param::as_list) {
        for uid in units.iter().filter_map(Param::as_ref_id) {
            match unit_factor(ex, uid) {
                Some((UnitKind::Length, f)) if f.is_finite() && f > 0.0 => c.units.len = f,
                Some((UnitKind::Angle, f)) if f.is_finite() && f > 0.0 => c.units.ang = f,
                _ => {}
            }
        }
    }
    if let Some(unc) = e.record("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT").and_then(|r| r.first()).and_then(Param::as_list) {
        for uid in unc.iter().filter_map(Param::as_ref_id) {
            if let Some(m) = ex.get(uid)
                && let Some(v) = m.params().first().and_then(Param::as_f64)
            {
                let f = match m.params().get(1).and_then(Param::as_ref_id).and_then(|x| unit_factor(ex, x)) {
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

/// What the file leaves unsaid or unreadable about the length unit of the representation context
/// `id`, in words that say what geometry is read as: `None` when the context names a length unit
/// whose size is stated (an `SI_UNIT` of the metre with a prefix STEP defines, or a conversion
/// based unit of such a length). [`context`] reads every other case as it always has (a missing
/// or unreadable unit as millimetres, an unknown prefix as none); this only says so.
pub fn length_unit_note(ex: &Exchange, id: u64) -> Option<String> {
    let c = context(ex, id);
    let Some(e) = ex.get(id) else {
        return Some(format!("it is missing, so lengths are read as {} mm per unit", c.units.len));
    };
    let units: Vec<u64> = e
        .record("GLOBAL_UNIT_ASSIGNED_CONTEXT")
        .and_then(|r| r.first())
        .and_then(Param::as_list)
        .map(|l| l.iter().filter_map(Param::as_ref_id).collect())
        .unwrap_or_default();
    // The unit geometry takes: the last length unit the context lists.
    let Some(unit) = units.iter().rev().copied().find(|u| measures(ex, *u, UnitKind::Length)) else {
        return Some(format!("it names no length unit, so lengths are read as {} mm per unit", c.units.len));
    };
    if let Some(prefix) = ex.get(unit).and_then(|e| unit_params(ex, e, "SI_UNIT")).and_then(|si| si.first()).filter(|p| !matches!(p, Param::Null))
        && !is_si_prefix(prefix)
    {
        let shown = prefix.as_enum().map_or_else(|| "that is not a name".to_string(), |n| format!(".{n}."));
        return Some(format!(
            "length unit #{unit} has the SI prefix {shown}, which STEP does not define, so it is read as no prefix ({} mm per unit)",
            c.units.len
        ));
    }
    length_mm(ex, unit)
        .is_none()
        .then(|| format!("length unit #{unit} has no size this reader can read, so lengths are read as {} mm per unit", c.units.len))
}

/// Whether plane angle unit `#id` states its size: an `SI_UNIT` of the radian with no prefix or one
/// STEP defines, or a conversion based unit, readable by [`unit_factor`], of such a unit.
fn angle_stated(ex: &Exchange, id: u64, depth: usize) -> bool {
    let Some(e) = ex.get(id).filter(|_| depth <= 4) else {
        return false;
    };
    if let Some(si) = unit_params(ex, e, "SI_UNIT") {
        return si.get(1).and_then(Param::as_enum) == Some("RADIAN") && si.first().is_none_or(|p| matches!(p, Param::Null) || is_si_prefix(p));
    }
    let base = unit_params(ex, e, "CONVERSION_BASED_UNIT")
        .and_then(|cb| cb.get(1))
        .and_then(Param::as_ref_id)
        .and_then(|m| ex.get(m))
        .and_then(|m| measure_params(m, ex.first_record_factors).get(1))
        .and_then(Param::as_ref_id);
    unit_factor(ex, id).is_some() && base.is_some_and(|b| angle_stated(ex, b, depth + 1))
}

/// As [`length_unit_note`], for the plane angle unit of the representation context `id`: `None`
/// when the context names one whose size is stated, and for a context that is missing (which
/// [`length_unit_note`] says). Only worth saying where an angle is read ([`reads_angle`]).
pub fn angle_unit_note(ex: &Exchange, id: u64) -> Option<String> {
    let e = ex.get(id)?;
    let ang = context(ex, id).units.ang;
    let read_as = if ang.to_bits() == 1f64.to_bits() { "radians".to_string() } else { format!("{ang} radians per unit") };
    // The last plane angle unit the context lists.
    let unit = e
        .record("GLOBAL_UNIT_ASSIGNED_CONTEXT")
        .and_then(|r| r.first())
        .and_then(Param::as_list)
        .and_then(|l| l.iter().rev().filter_map(Param::as_ref_id).find(|u| measures(ex, *u, UnitKind::Angle)));
    match unit {
        None => Some(format!("it names no plane angle unit, so angles are read as {read_as}")),
        Some(u) if !angle_stated(ex, u, 0) => {
            Some(format!("plane angle unit #{u} has no size this reader can read, so angles are read as {read_as}"))
        }
        Some(_) => None,
    }
}

/// The curve an edge on geometry `id` is read on, as the topology reader takes it: the 3D curve
/// of a surface curve (never its pcurves), the basis of a trimmed curve (the edge's vertices
/// bound it, not its trims) and the parent of a curve replica.
fn edge_basis(ex: &Exchange, mut id: u64) -> Option<u64> {
    for _ in 0..32 {
        let e = ex.get(id)?;
        let wraps =
            matches!(e.name(), "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" | "TRIMMED_CURVE" | "CURVE_REPLICA");
        if e.is_complex() || !wraps {
            return Some(id);
        }
        id = e.params().get(1)?.as_ref_id()?;
    }
    None
}

/// Whether reading the representation items `items` reads a number as an angle: a cone's semi
/// angle, or the parameters that trim a circle or an ellipse where the curve is not an edge's (a
/// swept profile). An edge is followed to its 3D curve only, and a PCURVE not at all, as neither
/// its trims nor its pcurves are used. Nor are the bounds of a RECTANGULAR_TRIMMED_SURFACE, which
/// is read by its basis. A mapped item is not followed: its representation has its own context.
/// `seen` holds the entities already looked at, and is not looked at again.
pub fn reads_angle(ex: &Exchange, items: &[u64], seen: &mut HashSet<u64>) -> bool {
    fn refs(p: &Param, out: &mut Vec<u64>, depth: usize) {
        match p {
            Param::Ref(r) => out.push(*r),
            Param::List(v) | Param::Typed(_, v) if depth < 4 => v.iter().for_each(|x| refs(x, out, depth + 1)),
            _ => {}
        }
    }
    let named = |p: Option<&Param>, names: &[&str]| p.and_then(Param::as_ref_id).and_then(|id| ex.get(id)).is_some_and(|e| names.contains(&e.name()));
    // A swept profile's range is read where both trims give a parameter, whichever of
    // parameters and points the curve prefers.
    let parameter = |p: Option<&Param>| p.and_then(Param::as_list).is_some_and(|trim| trim.iter().any(|t| !matches!(t, Param::Ref(_))));
    let mut queue = items.to_vec();
    while let Some(id) = queue.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(e) = ex.get(id) else { continue };
        let p = e.params();
        let angle = match e.name() {
            "MAPPED_ITEM" | "PCURVE" => continue,
            "EDGE_CURVE" => {
                queue.extend(p.get(3).and_then(Param::as_ref_id).and_then(|c| edge_basis(ex, c)));
                continue;
            }
            "CONICAL_SURFACE" => true,
            "TRIMMED_CURVE" => named(p.get(1), &["CIRCLE", "ELLIPSE"]) && parameter(p.get(2)) && parameter(p.get(3)),
            _ => false,
        };
        if angle {
            return true;
        }
        for p in e.records.iter().flat_map(|r| &r.params) {
            refs(p, &mut queue, 0);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_context(uncertainties: &str) -> Context {
        let data = format!(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
             #1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
             #2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
             #3=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
             #20=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#1,'distance','');
             #21=UNCERTAINTY_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.1),#2,'angle','');
             #22=UNCERTAINTY_MEASURE_WITH_UNIT(SOLID_ANGLE_MEASURE(0.2),#3,'solid angle','');
             #23=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.E-04),$,'distance','');
             #100=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({uncertainties}))
             GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('',''));
             ENDSEC;END-ISO-10303-21;"
        );
        context(&crate::p21::parse(&data).unwrap(), 100)
    }

    /// A length unit whose `SI_UNIT` names the radian (or an angle unit naming the metre) has no
    /// size [`length_mm`] can read; geometry ([`unit_factor`]) still takes it as 1 mm.
    #[test]
    fn a_unit_whose_si_base_is_not_its_kind_has_no_strict_size() {
        let ex = crate::p21::parse(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
             #1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.RADIAN.));
             #2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT(.MILLI.,.METRE.));
             #3=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.),#1);
             #4=(CONVERSION_BASED_UNIT('two',#3)LENGTH_UNIT()NAMED_UNIT(*));
             #5=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));
             ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        assert_eq!(length_mm(&ex, 1), None);
        assert_eq!(length_mm(&ex, 4), None);
        assert_eq!(factor(&ex, 2, 0, true), None);
        assert_eq!(length_mm(&ex, 5), Some(10.0));
        assert_eq!(unit_factor(&ex, 1), Some((UnitKind::Length, 1.0)));
        assert_eq!(unit_factor(&ex, 4), Some((UnitKind::Length, 2.0)));
    }

    /// An inch whose conversion factor is a complex instance listing an empty
    /// `LENGTH_MEASURE_WITH_UNIT()` before the `MEASURE_WITH_UNIT` that holds 25.4 of a millimetre
    /// (#25169, #33773). ISO 10303-21 lists a complex instance's records in alphabetical order, so
    /// this is how a writer that follows it writes such an inch. Geometry and a density both read
    /// the factor from its measure record: 25.4 x (milli x 1000 mm) = 25.4 mm, the inch's exact
    /// size. Geometry once read the empty first record and kept 1 mm per unit, so such a file came
    /// in 25.4 times too small.
    #[test]
    fn a_complex_inch_factor_is_read_for_geometry_and_for_a_density() {
        let ex = crate::p21::parse(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
             #5=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
             #6=(LENGTH_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#5));
             #7=(CONVERSION_BASED_UNIT('INCH',#6)LENGTH_UNIT()NAMED_UNIT(#8));
             #8=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);
             #9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#7))
             REPRESENTATION_CONTEXT('',''));
             ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        assert_eq!(length_mm(&ex, 7), Some(25.4));
        assert_eq!(factor(&ex, 7, 0, true), Some((UnitKind::Length, 25.4)));
        assert_eq!(unit_factor(&ex, 7), Some((UnitKind::Length, 25.4)));
        assert_eq!(context(&ex, 9).units.len, 25.4);
        assert_eq!(length_unit_note(&ex, 9), None);
    }

    #[test]
    fn only_applicable_uncertainties_set_distance_tolerance() {
        assert_eq!(read_context("#20,#21,#22").uncertainty, Some(1e-4));
        assert_eq!(read_context("#21,#22").uncertainty, None);
        assert_eq!(read_context("#21,#20").uncertainty, Some(1e-4));
        assert_eq!(read_context("#20,#23,#22").uncertainty, Some(2e-4));
    }

    /// A context and its unit written with Part 21 short names (#36579) read as the long ones: a
    /// file in metres is read in metres, with no note that it names no length unit.
    #[test]
    fn a_length_unit_written_with_short_names_is_read() {
        let ex = crate::p21::parse(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('CONFIG_CONTROL_DESIGN'));ENDSEC;DATA;
             #1=(LNGUNT()NMDUNT(*)SUNT($,.METRE.));
             #9=(GMRPCN(3)GUAC((#1))RPRCNT('',''));
             ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        assert_eq!(context(&ex, 9).units.len, 1000.0);
        assert_eq!(length_unit_note(&ex, 9), None);
    }

    /// A context says when its angle unit is missing or cannot be sized; radians and degrees say
    /// nothing.
    #[test]
    fn an_angle_unit_the_file_leaves_unreadable_is_noted() {
        let note = |unit: &str| {
            let ex = crate::p21::parse(&format!(
                "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
                 #1={unit};
                 #2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
                 #3=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#2);
                 #4=(PLANE_ANGLE_MEASURE_WITH_UNIT()MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#2));
                 #9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#1))REPRESENTATION_CONTEXT('',''));
                 ENDSEC;END-ISO-10303-21;"
            ))
            .unwrap();
            angle_unit_note(&ex, 9)
        };
        assert_eq!(note("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))"), None);
        assert_eq!(note("(CONVERSION_BASED_UNIT('DEGREE',#3)NAMED_UNIT(*)PLANE_ANGLE_UNIT())"), None);
        // A degree whose factor lists an empty record before the one that holds its size is
        // sized from that record, as geometry reads it (#33773).
        assert_eq!(note("(CONVERSION_BASED_UNIT('DEGREE',#4)NAMED_UNIT(*)PLANE_ANGLE_UNIT())"), None);
        let none = note("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))").unwrap();
        assert!(none.contains("names no plane angle unit") && none.ends_with("read as radians"), "{none}");
        let unsized_unit = note("(CONTEXT_DEPENDENT_UNIT('DEGREE')NAMED_UNIT(*)PLANE_ANGLE_UNIT())").unwrap();
        assert!(unsized_unit.contains("plane angle unit #1") && unsized_unit.ends_with("read as radians"), "{unsized_unit}");
    }

    /// Angles are read for a cone and for a circle that is not an edge's and is trimmed by two
    /// parameters, preferred or not; not for a plane, a circle with a trim that is a point only,
    /// the bounds of a trimmed cylinder, or a mapped item's representation.
    #[test]
    fn only_angle_entities_read_an_angle() {
        let ex = crate::p21::parse(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
             #1=CONICAL_SURFACE('',$,1.,0.5);
             #2=ADVANCED_FACE('',(),#1,.T.);
             #3=PLANE('',$);
             #4=CIRCLE('',$,1.);
             #5=TRIMMED_CURVE('',#4,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);
             #6=TRIMMED_CURVE('',#4,(#8,PARAMETER_VALUE(0.)),(#8,PARAMETER_VALUE(1.)),.T.,.CARTESIAN.);
             #7=MAPPED_ITEM('',#2,#3);
             #8=CARTESIAN_POINT('',(1.,0.,0.));
             #9=TRIMMED_CURVE('',#4,(#8),(PARAMETER_VALUE(1.)),.T.,.CARTESIAN.);
             #10=CYLINDRICAL_SURFACE('',$,1.);
             #11=RECTANGULAR_TRIMMED_SURFACE('',#10,0.,1.,0.,1.,.T.,.T.);
             #12=RECTANGULAR_TRIMMED_SURFACE('',#1,0.,1.,0.,1.,.T.,.T.);
             ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        let reads = |item: u64| reads_angle(&ex, &[item], &mut HashSet::new());
        assert!(reads(2));
        assert!(reads(5));
        assert!(!reads(3));
        assert!(reads(6));
        assert!(!reads(7));
        assert!(!reads(9));
        assert!(!reads(11));
        assert!(reads(12));
    }

    /// An edge is read on its 3D curve: neither the trims around it nor its pcurves, listed by
    /// the surface curve or by a SEAM_EDGE, read an angle.
    #[test]
    fn an_edge_reads_no_angle_from_its_trims_or_pcurves() {
        let ex = crate::p21::parse(
            "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
             #1=CIRCLE('',$,1.);
             #2=TRIMMED_CURVE('',#1,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(1.)),.T.,.PARAMETER.);
             #3=DEFINITIONAL_REPRESENTATION('',(#2),$);
             #4=PCURVE('',$,#3);
             #5=SURFACE_CURVE('',#2,(#4),.CURVE_3D.);
             #6=EDGE_CURVE('',$,$,#5,.T.);
             #7=SEAM_EDGE('',*,*,#6,.T.,#4);
             #8=SEAM_CURVE('',#2,(#4,#4),.CURVE_3D.);
             #9=EDGE_CURVE('',$,$,#8,.T.);
             #10=INTERSECTION_CURVE('',#2,(#4,#4),.CURVE_3D.);
             #11=EDGE_CURVE('',$,$,#10,.T.);
             ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        let reads = |item: u64| reads_angle(&ex, &[item], &mut HashSet::new());
        assert!(reads(2));
        for item in [6, 7, 9, 11] {
            assert!(!reads(item), "#{item}");
        }
    }

    /// A context whose length unit is missing or cannot be sized says what its lengths are read
    /// as; one that names a readable unit says nothing.
    #[test]
    fn a_length_unit_the_file_leaves_unreadable_is_noted() {
        let note = |unit: &str| {
            let ex = crate::p21::parse(&format!(
                "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;
                 #1={unit};
                 #9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#1))REPRESENTATION_CONTEXT('',''));
                 ENDSEC;END-ISO-10303-21;"
            ))
            .unwrap();
            length_unit_note(&ex, 9)
        };
        assert_eq!(note("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))"), None);
        assert_eq!(note("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.))"), None);
        let prefix = note("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.WIBBLE.,.METRE.))").unwrap();
        assert!(prefix.contains(".WIBBLE.") && prefix.contains("1000 mm per unit"), "{prefix}");
        let radian = note("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.RADIAN.))").unwrap();
        assert!(radian.contains("length unit #1") && radian.contains("1 mm per unit"), "{radian}");
        let none = note("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))").unwrap();
        assert!(none.contains("names no length unit") && none.contains("1 mm per unit"), "{none}");
    }

    /// #42451: an inch over a centimetre or a metre reads as 25.4 mm however each of the two is
    /// written: as a complex instance, which names what it measures, or as a simple one, which
    /// lists its dimensions first. So do a centimetre, a metre and a degree on their own. Read as
    /// before, a simple instance has no size of its own.
    #[test]
    fn a_unit_written_as_a_simple_instance_has_its_size() {
        let read = |units: &str, old: bool| {
            let data = format!(
                "ISO-10303-21;HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;DATA;{units}
                 #3=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);
                 #5=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.5),#1,'distance','');
                 #9=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5))GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#4))REPRESENTATION_CONTEXT('',''));
                 #4=SI_UNIT(*,$,.STERADIAN.);
                 ENDSEC;END-ISO-10303-21;"
            );
            Exchange { short_units_unread: old, ..crate::p21::parse(&data).unwrap() }
        };
        let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() <= 1e-12 * want, "{what}: {got}, not {want}");
        const RADIAN: &str = "#2=SI_UNIT(*,$,.RADIAN.);";
        let short = |prefix: &str| format!("SI_UNIT(*,{prefix},.METRE.)");
        let long = |prefix: &str| format!("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT({prefix},.METRE.))");
        let inches = ["CONVERSION_BASED_UNIT(#3,'INCH',#6)", "(CONVERSION_BASED_UNIT('INCH',#6)LENGTH_UNIT()NAMED_UNIT(#3))"];
        // What one unit of each file is read as before: 1 mm for a unit with no size.
        for (prefix, per_inch, bases) in [(".MILLI.", 25.4, [1.0, 1.0]), (".CENTI.", 2.54, [10.0, 1.0]), ("$", 0.0254, [1000.0, 1.0])] {
            for (base, was) in [long(prefix), short(prefix)].iter().zip(bases) {
                let ex = read(&format!("#1={base};{RADIAN}"), false);
                near(context(&ex, 9).units.len, bases[0], base);
                near(context(&ex, 9).uncertainty.unwrap(), 0.5 * bases[0], base);
                assert_eq!((length_unit_note(&ex, 9), angle_unit_note(&ex, 9)), (None, None), "{base}");
                near(context(&read(&format!("#1={base};{RADIAN}"), true), 9).units.len, was, base);
                for inch in inches {
                    let units = format!("#1={inch};#6=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({per_inch}),#7);#7={base};{RADIAN}");
                    let ex = read(&units, false);
                    near(context(&ex, 9).units.len, 25.4, &units);
                    near(length_mm(&ex, 1).unwrap(), 25.4, &units);
                    near(context(&ex, 9).uncertainty.unwrap(), 12.7, &units);
                    assert_eq!(length_unit_note(&ex, 9), None, "{units}");
                    let old = context(&read(&units, true), 9);
                    near(old.units.len, if inch == inches[1] { per_inch * was } else { 1.0 }, &units);
                }
            }
        }
        let degree = "#1=SI_UNIT(*,.MILLI.,.METRE.);#2=CONVERSION_BASED_UNIT(#3,'DEGREE',#6);#6=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#7);#7=SI_UNIT(*,$,.RADIAN.);";
        let ex = read(degree, false);
        near(context(&ex, 9).units.ang, 0.0174532925, "a degree");
        assert_eq!(angle_unit_note(&ex, 9), None);
        assert_eq!(context(&read(degree, true), 9).units.ang, 1.0);
        // A kilogram and a pound over it, for a density.
        let masses = "#1=SI_UNIT(*,.KILO.,.GRAM.);#2=CONVERSION_BASED_UNIT(#3,'POUND',#6);#6=MASS_MEASURE_WITH_UNIT(MASS_MEASURE(0.45359237),#1);#7=SI_UNIT(*,$,.METRE.);";
        let ex = read(masses, false);
        near(grams(&ex, 1).unwrap(), 1000.0, "a kilogram");
        near(grams(&ex, 2).unwrap(), 453.59237, "a pound");
        assert_eq!(grams(&ex, 7), None);
        assert_eq!(grams(&read(masses, true), 1), None);
        // One that names no length is none, and one with a prefix STEP lacks is still said.
        assert_eq!(length_mm(&read("#1=SI_UNIT(*,.CENTI.,.GRAM.);", false), 1), None);
        let odd = length_unit_note(&read(&format!("#1=SI_UNIT(*,.ZENTI.,.METRE.);{RADIAN}"), false), 9).unwrap();
        assert!(odd.contains(".ZENTI."), "{odd}");
    }
}

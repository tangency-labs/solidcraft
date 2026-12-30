//! `inspect.shaft_and_bushing` (#36659): what loads do to a round shaft on two supports
//! ([`shaft`]), to a plain bushing ([`bushing`]) and to rolling bearings ([`bearing`]). It changes
//! nothing.
//!
//! Every value is typed in, measured on a cylindrical face or taken from another result of the
//! same reply, and the reply says which. The formulas are solidcore's
//! ([`cad_geom::machine_elements`]). A result whose values are not all there is named as not
//! calculated, and one without an allowable value as not checked: neither is ever filled in with a
//! guess. What the formulas leave out is in [`scope`].

mod bearing;
mod bushing;
mod scope;
mod shaft;

use cad_geom::machine_elements::{round_sizes, share_of_cylinder};
use serde_json::Value;
use sha2::{Digest, Sha256};
use solidcraft_doc::expr::Kind;

use self::scope::Scope;
use super::CommandSpec;
use crate::params::bad;
use crate::schema::shaft_and_bushing::{
    CylinderPick, FaceKey, InputUsed, LeftOpen, LimitCheck, LimitStatus, MeasuredFace, ShaftAndBushingCheck, ShaftAndBushingParams, SizeParam,
    StressQuantity, Typed, ValueSource,
};
use crate::schema::{LengthExpr, TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.shaft_and_bushing";
const CONTRACT: TypedContract<ShaftAndBushingParams> = TypedContract::new();

/// Two places closer than this are one (mm).
const SAME_PLACE_MM: f64 = 1e-6;
/// The longest length taken (mm).
const MAX_LENGTH_MM: f64 = 1e9;
/// How far over the allowable value a result may be by rounding alone.
const ROUNDING: f64 = 1e-12;
/// A measured face that covers less of its cylinder than this is pointed out.
const WHOLE: f64 = 1.0 - 1e-6;
/// The longest `previous` read, in bytes.
const MAX_BASIS: usize = 200;

const MPA: &str = StressQuantity::UNIT;

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new(CMD, "Check Shaft and Bushing", crate::checked!("inspect.shaft_and_bushing", run))
        .icon("measure")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<ShaftAndBushingCheck>)
        .params(
            "shaft?: {diameter?, bore? (default: solid), or sections?: [{length, diameter, bore?}] end to end, sections_from? (default 0); \
             supports?: [where, where] (along the shaft, from any zero), load?: {at, force?, moment?, axial?} or a list of them (between the supports or beyond one, all in one plane; \
             force negative: the other way; axial positive towards greater places), axial_support?: first|second (holds the axial forces), torque? (0 when there is none), \
             elastic_modulus? (for the deflection), allowable_stress?, allowable_deflection?, allowable_tilt?, hypothesis?: distortion_energy (von Mises, default)|maximum_shear (Tresca)}; \
             bushing?: {force?, diameter?, length?, speed? (0: standstill), revolutions?, allowable_pressure?, allowable_speed?, \
             clearance?: {bore?, shaft?, bushing_expansion?, shaft_expansion?, bushing_rise?, shaft_rise? (how much warmer than where the diameters hold), required?}, \
             film?: {viscosity?, required?} (only for a bushing no longer than half its diameter)}; \
             bearings?: [{kind?: ball|roller, support?: first|second (takes its loads from the shaft), radial?, axial?, x?, y? (the catalogue's factors), or equivalent_load?; \
             rating? (the supplier's dynamic load rating), speed?, reliability_factor?, condition_factor?, required_hours?}]; previous?: basis of an earlier reply. \
             At least one of shaft, bushing and bearings. \
             diameter, bore, length: a length (a number in the design's unit or an expression) or {body, face: index or name} of a cylindrical face, measured exactly; supports, at: a length; \
             force: N or \"5 kN\"; torque, moment: N·m or \"500 N mm\"; stresses, pressures, modulus: MPa or \"210 GPa\"; speed: rpm or \"25 rev/s\"; allowable_speed: m/s; \
             allowable_tilt: mrad or \"0.1 deg\"; expansion: 1/K or \"12 ppm/K\"; rise: K; viscosity: mPa·s \
             → status: over_allowable|under_required|not_checked|within_allowable (the worst of checks), \
             inputs: [{input, value, unit, source: typed|measured|calculated, given?, measured_on?: {body, face, name?, internal}, calculated_from?}], \
             shaft?: {reactions: [{at_mm, force_n, axial_n?, tilt_mrad?}], max_bending_moment_nm, max_bending_at_mm, second_moment_mm4, bending_stress_mpa, axial_stress_mpa?, \
             torsion_stress_mpa, equivalent_stress_mpa, critical_at_mm?, max_deflection_mm, max_deflection_at_mm, deflections: [{at_mm, deflection_mm}], max_tilt_mrad, hypothesis}, \
             bushing?: {projected_area_mm2, pressure_mpa, sliding_speed_m_s, running_hours, clearance_mm, running_clearance_mm, off_centre, least_film_mm}, \
             bearings?: [{equivalent_load_n, basic_life_mrev, basic_life_h, adjusted_life_mrev, adjusted_life_h}], \
             checks: [{result, status, value?, allowable?, required?, why?}], not_calculated: [{what, why}], \
             assumptions: [text], not_checked: [{what, why}] (notches, fatigue, lubrication, life …), basis, outdated?: bool (with previous). \
             What is left out is named, never assumed (reads only: nothing changes)",
        )];

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ShaftAndBushingParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.shaft.is_none() && params.bushing.is_none() && params.bearings.is_none() {
        return Err(bad(CMD, "give at least one of `shaft`, `bushing` and `bearings`"));
    }
    if params.previous.as_ref().is_some_and(|b| b.len() > MAX_BASIS) {
        return Err(bad(CMD, "`previous` must be the `basis` of an earlier reply"));
    }
    let mut sheet = Sheet {
        s,
        inputs: Vec::new(),
        choices: Vec::new(),
        checks: Vec::new(),
        not_calculated: Vec::new(),
        warnings: Vec::new(),
        unheld: false,
        scope: Scope::default(),
    };
    let shaft = params.shaft.as_ref().map(|shaft| sheet.shaft(shaft)).transpose()?;
    let bushing = params.bushing.as_ref().map(|bushing| sheet.bushing(bushing)).transpose()?;
    let bearings = params.bearings.as_ref().map(|bearings| sheet.bearings(bearings, shaft.as_ref())).transpose()?;
    let basis = basis(&sheet.inputs, &sheet.choices);
    let reply = ShaftAndBushingCheck {
        status: sheet.checks.iter().map(|c| c.status).min().unwrap_or(LimitStatus::NotChecked),
        assumptions: sheet.scope.assumptions(),
        not_checked: sheet.scope.open_questions(),
        outdated: params.previous.map(|earlier| earlier.trim() != basis),
        basis,
        shaft,
        bushing,
        bearings,
        inputs: sheet.inputs,
        checks: sheet.checks,
        not_calculated: sheet.not_calculated,
        warnings: sheet.warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// The least a plain number may be.
#[derive(Clone, Copy)]
enum Least {
    Zero,
    MoreThanZero,
}

/// Which way a result is compared with the value given for it.
#[derive(Clone, Copy)]
enum Limit {
    /// It may be no more.
    Allowable(f64),
    /// It has to be no less.
    Required(f64),
}

/// What a measured cylindrical face gives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// The diameter of an outside face.
    Outside,
    /// The diameter of a hole.
    Hole,
    /// The diameter of either.
    Diameter,
    /// How far it reaches along its axis.
    Length,
    /// How far an outside face does.
    OutsideLength,
}

/// The calculation as it is filled in.
struct Sheet<'a> {
    s: &'a Session,
    inputs: Vec<InputUsed>,
    /// What was chosen beside the values, such as the hypothesis.
    choices: Vec<String>,
    checks: Vec<LimitCheck>,
    not_calculated: Vec<LeftOpen>,
    warnings: Vec<String>,
    /// Something pushes the shaft along its axis, and which support holds it isn't said.
    unheld: bool,
    scope: Scope,
}

impl Sheet<'_> {
    /// A value with a unit as it was typed.
    fn typed(&mut self, input: &str, unit: &str, typed: &Typed) -> f64 {
        let value = typed.value + 0.0;
        self.inputs.push(InputUsed {
            input: input.into(),
            value,
            unit: unit.into(),
            source: ValueSource::Typed,
            given: typed.given.clone(),
            measured_on: None,
            calculated_from: None,
        });
        value
    }

    /// A plain number: from 0 up to `most`, without 0 where it makes no sense.
    fn number(&mut self, input: &str, unit: &str, given: Option<f64>, least: Least, most: f64) -> Result<Option<f64>> {
        let Some(value) = given else { return Ok(None) };
        let (enough, from) = match least {
            Least::Zero => (value >= 0.0, "from 0"),
            Least::MoreThanZero => (value > 0.0, "more than 0 and"),
        };
        if !enough || value > most {
            return Err(bad(CMD, format!("`{input}` must be {from} up to {most:e}")));
        }
        Ok(Some(self.typed(input, unit, &Typed { value, given: None })))
    }

    /// A value of this reply that another one is worked out from.
    fn taken(&mut self, input: &str, unit: &str, value: f64, from: String) -> f64 {
        self.inputs.push(InputUsed {
            input: input.into(),
            value,
            unit: unit.into(),
            source: ValueSource::Calculated,
            given: None,
            measured_on: None,
            calculated_from: Some(from),
        });
        value
    }

    /// An allowable value: more than 0.
    fn allowable(&mut self, input: &str, unit: &str, typed: Option<&Typed>) -> Result<Option<f64>> {
        let Some(typed) = typed else { return Ok(None) };
        if typed.value > 0.0 { Ok(Some(self.typed(input, unit, typed))) } else { Err(bad(CMD, format!("`{input}` must be more than 0"))) }
    }

    /// An allowable or required length: more than 0, mm.
    fn limit_length(&mut self, input: &str, given: Option<&LengthExpr>) -> Result<Option<f64>> {
        let Some(given) = given else { return Ok(None) };
        let value = self.length(input, given)?;
        if value > 0.0 { Ok(Some(value)) } else { Err(bad(CMD, format!("`{input}` must be more than 0 mm; it is {value} mm"))) }
    }

    /// A length typed as a number or an expression, mm.
    fn length(&mut self, input: &str, given: &LengthExpr) -> Result<f64> {
        let text = given.0.as_str();
        super::features::typed(text).map_err(|e| bad(CMD, format!("`{input}`: {e}")))?;
        let value =
            self.s.doc.eval(&self.s.doc.with_design_unit(text, Kind::Length), Kind::Length).map_err(|e| bad(CMD, format!("`{input}`: {e}")))?;
        if !value.is_finite() || value.abs() > MAX_LENGTH_MM {
            return Err(bad(CMD, format!("`{input}` must be a length no longer than {MAX_LENGTH_MM:e} mm")));
        }
        // A plain number needs no text beside its value.
        let given = text.parse::<f64>().is_err().then(|| text.to_string());
        Ok(self.typed(input, "mm", &Typed { value, given }))
    }

    /// A size, typed or measured: more than 0, but for a bore of 0.
    fn size(&mut self, input: &str, given: Option<&SizeParam>, reading: Reading) -> Result<Option<f64>> {
        let value = match given {
            None => return Ok(None),
            Some(SizeParam::Typed(length)) => self.length(input, length)?,
            Some(SizeParam::Measured(pick)) => self.measure(input, pick, reading)?,
        };
        let solid = reading == Reading::Hole && value == 0.0;
        if value > 0.0 || solid { Ok(Some(value)) } else { Err(bad(CMD, format!("`{input}` must be more than 0 mm; it is {value} mm"))) }
    }

    /// The diameter or length of a cylindrical face as the design has it now, mm.
    fn measure(&mut self, input: &str, pick: &CylinderPick, reading: Reading) -> Result<f64> {
        let wrong = |why: String| bad(CMD, format!("`{input}`: {why}"));
        let state = self.s.world_state()?;
        let body = state.body(&pick.body).ok_or_else(|| wrong(super::no_body(&pick.body, state.bodies.iter().map(|b| b.name.as_str()))))?;
        let shape = &body.body;
        if shape.is_mesh() {
            return Err(wrong(format!("`{}` is a mesh, which has no cylinder to measure exactly", body.name)));
        }
        let names = solidcraft_doc::naming::face_names(body);
        let face = match &pick.face {
            FaceKey::Index(face) if *face < shape.face_count() => *face,
            FaceKey::Index(face) => return Err(wrong(format!("`{}` has {} faces; there is no face {face}", body.name, shape.face_count()))),
            FaceKey::Name(name) => {
                let mut found = names.iter().enumerate().filter(|(_, n)| *n == name && !name.is_empty()).map(|(i, _)| i);
                match (found.next(), found.next()) {
                    (Some(face), None) => face,
                    (Some(_), Some(_)) => return Err(wrong(format!("`{}` has several faces named `{name}`; give the index", body.name))),
                    (None, _) => return Err(wrong(format!("`{}` has no face named `{name}` (any more); `model.faces` lists them", body.name))),
                }
            }
        };
        let on = format!("face {face} of `{}`", body.name);
        let tolerance = (shape.size() * 1e-9).max(1e-9);
        let extent = solidcraft_kernel::query::Query::of(shape).cylinder_axial_extent(face, tolerance).filter(|e| e.within_tolerance);
        let (Some(cylinder), Some(extent)) = (solidcraft_kernel::exact_cylinder_face(shape, face), extent) else {
            return Err(wrong(format!("{on} is no cylinder that can be measured exactly")));
        };
        match reading {
            Reading::Outside | Reading::OutsideLength if cylinder.internal => {
                return Err(wrong(format!("{on} is the wall of a hole; pick an outside face of the shaft")));
            }
            Reading::Hole if !cylinder.internal => return Err(wrong(format!("{on} is an outside face; pick the wall of the bore"))),
            _ => {}
        }
        let [diameter, length] = round_sizes(cylinder.radius, extent.range).ok_or_else(too_large)?;
        let share = super::measure_exact::face_area(shape, face).and_then(|area| share_of_cylinder(area, diameter, length));
        if let Some(share) = share.filter(|share| *share < WHOLE) {
            let warning = format!(
                "{on} covers {:.1} % of the whole cylinder of its diameter and length (it is split, cut into or ends at a slant); the whole one is counted",
                share * 100.0
            );
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        let value = if matches!(reading, Reading::Length | Reading::OutsideLength) { length } else { diameter };
        self.inputs.push(InputUsed {
            input: input.into(),
            value,
            unit: "mm".into(),
            source: ValueSource::Measured,
            given: None,
            measured_on: Some(MeasuredFace {
                body: body.name.clone(),
                face,
                name: names.get(face).filter(|n| !n.is_empty()).cloned(),
                internal: cylinder.internal,
            }),
            calculated_from: None,
        });
        Ok(value)
    }

    /// Names a result that is not there, with what it needs and doesn't have.
    fn left_out(&mut self, what: &str, needs: &[(bool, &str)]) {
        let missing: Vec<&str> = needs.iter().filter(|(missing, _)| *missing).map(|(_, name)| *name).collect();
        self.not_calculated.push(LeftOpen { what: what.into(), why: format!("not given: {}", missing.join(", ")) });
    }

    /// Names a result that is not there for another reason than a missing value.
    fn no_result(&mut self, what: &str, why: impl Into<String>) {
        self.not_calculated.push(LeftOpen { what: what.into(), why: why.into() });
    }

    /// Compares a result with the value given for it, when both are there. `name` is that of the
    /// value in the call.
    fn compare(&mut self, result: &str, value: Option<f64>, limit: Option<Limit>, name: &str) {
        let (status, why) = match (value, limit) {
            (Some(value), Some(Limit::Allowable(most))) if value > most * (1.0 + ROUNDING) => (LimitStatus::OverAllowable, None),
            (Some(value), Some(Limit::Required(least))) if value < least * (1.0 - ROUNDING) => (LimitStatus::UnderRequired, None),
            (Some(_), Some(_)) => (LimitStatus::WithinAllowable, None),
            (Some(_), None) => (LimitStatus::NotChecked, Some(format!("`{name}` is not given"))),
            (None, _) => (LimitStatus::NotChecked, Some("the value is not calculated (see `not_calculated`)".to_string())),
        };
        let (allowable, required) = match limit {
            Some(Limit::Allowable(most)) => (Some(most), None),
            Some(Limit::Required(least)) => (None, Some(least)),
            None => (None, None),
        };
        self.checks.push(LimitCheck { result: result.into(), status, value, allowable, required, why });
    }

    /// As [`Self::compare`], for a result that isn't asked for in every call: nothing is said
    /// when there is neither a value nor a limit.
    fn compare_if_asked(&mut self, result: &str, value: Option<f64>, limit: Option<Limit>, name: &str) {
        if value.is_some() || limit.is_some() {
            self.compare(result, value, limit, name);
        }
    }
}

fn too_large() -> EngineError {
    bad(CMD, "the values are too large or too small to work with")
}

/// Stands for the values a result is worked out from: another one as soon as one of them, or one of
/// the `choices` beside them, is another. A typed value counts to its last digit: far from zero a support moves
/// by the span in few of them. A measured one counts to ten, so that the rounding of a rebuilt
/// model doesn't.
fn basis(inputs: &[InputUsed], choices: &[String]) -> String {
    let mut h = Sha256::new();
    h.update(format!("{CMD} 2 {}\n", choices.join(" ")));
    for x in inputs {
        let value = match x.source {
            ValueSource::Typed => x.value,
            ValueSource::Measured | ValueSource::Calculated => format!("{:.9e}", x.value).parse().unwrap_or(x.value),
        };
        h.update(format!("{} {value:e} {}\n", x.input, x.unit));
    }
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

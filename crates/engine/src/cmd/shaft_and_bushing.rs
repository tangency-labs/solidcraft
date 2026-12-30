//! `inspect.shaft_and_bushing` (#36659): the reactions, the greatest bending moment and the
//! stresses of a round shaft on two supports, and the pressure and sliding speed of a plain
//! bushing. It changes nothing.
//!
//! Every value is typed in or measured on a cylindrical face, and the reply says which. The
//! formulas are solidcore's ([`cad_geom::machine_elements`]). A result whose values are not all
//! there is named as not calculated, and one without an allowable value as not checked: neither
//! is ever filled in with a guess.

use cad_geom::machine_elements::{
    RoundSection, StressHypothesis, equivalent_stress, load_on_two_supports, projected_area, projected_pressure, round_sizes, running_hours,
    share_of_cylinder, sliding_speed,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use solidcraft_doc::expr::Kind;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::shaft_and_bushing::{
    BushingParams, BushingResult, CylinderPick, FaceKey, ForceQuantity, Hypothesis, InputUsed, LeftOpen, LimitCheck, LimitStatus, MeasuredFace,
    MomentQuantity, Reaction, ShaftAndBushingCheck, ShaftAndBushingParams, ShaftParams, ShaftResult, SizeParam, SlidingQuantity, StressQuantity,
    TurningQuantity, Typed, ValueSource,
};
use crate::schema::{LengthExpr, TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.shaft_and_bushing";
const CONTRACT: TypedContract<ShaftAndBushingParams> = TypedContract::new();

/// Two supports closer than this are at one place (mm).
const SAME_PLACE_MM: f64 = 1e-6;
/// The longest length taken (mm).
const MAX_LENGTH_MM: f64 = 1e9;
/// The most revolutions taken.
const MAX_REVOLUTIONS: f64 = 1e15;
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
            "shaft?: {diameter?, bore? (default: solid), supports?: [where, where] (along the shaft, from any zero), load?: {at, force} (between the supports or beyond one, \
             force negative: the other way), torque? (0 when there is none), allowable_stress?, hypothesis?: distortion_energy (von Mises, default)|maximum_shear (Tresca)}; \
             bushing?: {force?, diameter?, length?, speed? (0: standstill), revolutions?, allowable_pressure?, allowable_speed?}; previous?: basis of an earlier reply. At least one of shaft and bushing. \
             diameter, bore, length: a length (a number in the design's unit or an expression) or {body, face: index or name} of a cylindrical face, measured exactly; supports, at: a length; \
             force: N or \"5 kN\"; torque: N·m or \"500 N mm\"; stresses and pressures: MPa or \"10 ksi\"; speed: rpm or \"25 rev/s\"; allowable_speed: m/s \
             → status: over_allowable|not_checked|within_allowable (the worst of checks), inputs: [{input, value, unit, source: typed|measured, given?, measured_on?: {body, face, name?, internal}}], \
             shaft?: {reactions: [{at_mm, force_n}], max_bending_moment_nm, max_bending_at_mm, second_moment_mm4, bending_stress_mpa, torsion_stress_mpa, equivalent_stress_mpa, hypothesis}, \
             bushing?: {projected_area_mm2, pressure_mpa, sliding_speed_m_s, running_hours}, checks: [{result, status, value?, allowable?, why?}], not_calculated: [{what, why}], \
             assumptions: [text], not_checked: [{what, why}] (notches, fatigue, deflection, lubrication, life …), basis, outdated?: bool (with previous). \
             What is left out is named, never assumed (reads only: nothing changes)",
        )];

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ShaftAndBushingParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.shaft.is_none() && params.bushing.is_none() {
        return Err(bad(CMD, "give `shaft`, `bushing` or both"));
    }
    if params.previous.as_ref().is_some_and(|b| b.len() > MAX_BASIS) {
        return Err(bad(CMD, "`previous` must be the `basis` of an earlier reply"));
    }
    let mut sheet = Sheet { s, inputs: Vec::new(), checks: Vec::new(), not_calculated: Vec::new(), warnings: Vec::new() };
    let shaft = params.shaft.as_ref().map(|shaft| sheet.shaft(shaft)).transpose()?;
    let bushing = params.bushing.as_ref().map(|bushing| sheet.bushing(bushing)).transpose()?;
    let basis = basis(&sheet.inputs, shaft.as_ref().map(|s| s.hypothesis));
    let reply = ShaftAndBushingCheck {
        status: sheet.checks.iter().map(|c| c.status).min().unwrap_or(LimitStatus::NotChecked),
        assumptions: assumptions(shaft.is_some(), bushing.is_some()),
        not_checked: open_questions(shaft.is_some(), bushing.is_some()),
        outdated: params.previous.map(|earlier| earlier.trim() != basis),
        basis,
        shaft,
        bushing,
        inputs: sheet.inputs,
        checks: sheet.checks,
        not_calculated: sheet.not_calculated,
        warnings: sheet.warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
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
}

/// The calculation as it is filled in.
struct Sheet<'a> {
    s: &'a Session,
    inputs: Vec<InputUsed>,
    checks: Vec<LimitCheck>,
    not_calculated: Vec<LeftOpen>,
    warnings: Vec<String>,
}

impl Sheet<'_> {
    fn shaft(&mut self, given: &ShaftParams) -> Result<ShaftResult> {
        let diameter = self.size("shaft.diameter", given.diameter.as_ref(), Reading::Outside)?;
        let bore = self.size("shaft.bore", given.bore.as_ref(), Reading::Hole)?;
        let section = match (diameter, bore) {
            (Some(outer), bore) => {
                let inner = bore.unwrap_or(0.0);
                let section = RoundSection::new(outer, inner);
                Some(section.ok_or_else(|| bad(CMD, format!("`shaft.bore`: {inner} mm is not smaller than the diameter of {outer} mm")))?)
            }
            (None, _) => None,
        };
        let supports = match &given.supports {
            None => None,
            Some([a, b]) => {
                let places = [self.length("shaft.supports[0]", a)?, self.length("shaft.supports[1]", b)?];
                if (places[0] - places[1]).abs() <= SAME_PLACE_MM {
                    return Err(bad(CMD, format!("`shaft.supports`: both are at {} mm; the shaft needs two that lie apart", places[0])));
                }
                Some(places)
            }
        };
        let load = match &given.load {
            None => None,
            Some(load) => Some((self.length("shaft.load.at", &load.at)?, self.typed("shaft.load.force", ForceQuantity::UNIT, &load.force.0))),
        };
        let torque = given.torque.as_ref().map(|t| self.typed("shaft.torque", MomentQuantity::UNIT, &t.0));
        let allowable = self.allowable("shaft.allowable_stress", MPA, given.allowable_stress.as_ref().map(|a| &a.0))?;
        let hypothesis = given.hypothesis.unwrap_or_default();
        let mut out = ShaftResult { hypothesis, ..ShaftResult::default() };

        // The greatest bending moment, N·mm.
        let moment = match (supports, load) {
            (Some(supports), Some((at, force))) => {
                let bent = load_on_two_supports(supports, at, force).ok_or_else(too_large)?;
                let [first, second] = supports;
                let [on_first, on_second] = bent.reactions;
                out.reactions = Some(vec![Reaction { at_mm: first, force_n: on_first }, Reaction { at_mm: second, force_n: on_second }]);
                out.max_bending_at_mm = bent.at;
                Some(bent.moment)
            }
            _ => {
                let no_supports = (supports.is_none(), "`supports`");
                let no_load = (load.is_none(), "`load` (0 N when nothing pushes across the shaft)");
                self.left_out("shaft.reactions", &[no_supports, no_load]);
                // Nothing bends a shaft that nothing pushes, wherever it is held.
                let unloaded = load.is_some_and(|(_, force)| force == 0.0);
                if !unloaded {
                    self.left_out("shaft.max_bending_moment_nm", &[no_supports, no_load]);
                }
                unloaded.then_some(0.0)
            }
        };
        out.max_bending_moment_nm = moment.map(|m| m / 1000.0);
        out.second_moment_mm4 = section.map(|s| s.second_moment());
        let without_size = (section.is_none(), "`diameter`");
        out.bending_stress_mpa = match (section, moment) {
            (Some(section), Some(moment)) => Some(section.bending_stress(moment).ok_or_else(too_large)?),
            _ => {
                self.left_out("shaft.bending_stress_mpa", &[without_size, (moment.is_none(), "the bending moment")]);
                None
            }
        };
        out.torsion_stress_mpa = match (section, torque) {
            (Some(section), Some(torque)) => Some(section.torsion_stress(torque * 1000.0).ok_or_else(too_large)?),
            _ => {
                self.left_out("shaft.torsion_stress_mpa", &[without_size, (torque.is_none(), "`torque` (0 when the shaft carries none)")]);
                None
            }
        };
        out.equivalent_stress_mpa = match (out.bending_stress_mpa, out.torsion_stress_mpa) {
            (Some(bending), Some(torsion)) => {
                let by = match hypothesis {
                    Hypothesis::DistortionEnergy => StressHypothesis::DistortionEnergy,
                    Hypothesis::MaximumShear => StressHypothesis::MaximumShear,
                };
                Some(equivalent_stress(bending, torsion, by).ok_or_else(too_large)?)
            }
            (bending, torsion) => {
                self.left_out("shaft.equivalent_stress_mpa", &[(bending.is_none(), "the bending stress"), (torsion.is_none(), "the torsion stress")]);
                None
            }
        };
        self.compare("shaft.equivalent_stress_mpa", out.equivalent_stress_mpa, allowable, "`shaft.allowable_stress`");
        Ok(out)
    }

    fn bushing(&mut self, given: &BushingParams) -> Result<BushingResult> {
        let force = given.force.as_ref().map(|f| self.typed("bushing.force", ForceQuantity::UNIT, &f.0));
        let diameter = self.size("bushing.diameter", given.diameter.as_ref(), Reading::Diameter)?;
        let length = self.size("bushing.length", given.length.as_ref(), Reading::Length)?;
        let speed = given.speed.as_ref().map(|n| self.typed("bushing.speed", TurningQuantity::UNIT, &n.0));
        let revolutions = match given.revolutions {
            Some(n) if !(0.0..=MAX_REVOLUTIONS).contains(&n) => {
                return Err(bad(CMD, format!("`bushing.revolutions` must be between 0 and {MAX_REVOLUTIONS:e}")));
            }
            Some(n) => Some(self.typed("bushing.revolutions", "", &Typed { value: n, given: None })),
            None => None,
        };
        let allowable_pressure = self.allowable("bushing.allowable_pressure", MPA, given.allowable_pressure.as_ref().map(|a| &a.0))?;
        let allowable_speed = self.allowable("bushing.allowable_speed", SlidingQuantity::UNIT, given.allowable_speed.as_ref().map(|a| &a.0))?;
        let mut out = BushingResult::default();

        let no_diameter = (diameter.is_none(), "`diameter`");
        match (diameter, length) {
            (Some(diameter), Some(length)) => {
                out.projected_area_mm2 = Some(projected_area(diameter, length).ok_or_else(too_large)?);
                out.pressure_mpa = force.map(|force| projected_pressure(force, diameter, length).ok_or_else(too_large)).transpose()?;
            }
            _ => self.left_out("bushing.projected_area_mm2", &[no_diameter, (length.is_none(), "`length`")]),
        }
        if out.pressure_mpa.is_none() {
            self.left_out("bushing.pressure_mpa", &[(force.is_none(), "`force`"), no_diameter, (length.is_none(), "`length`")]);
        }
        match (diameter, speed) {
            (Some(diameter), Some(speed)) => out.sliding_speed_m_s = Some(sliding_speed(diameter, speed).ok_or_else(too_large)?),
            _ => self.left_out("bushing.sliding_speed_m_s", &[no_diameter, (speed.is_none(), "`speed`")]),
        }
        match (revolutions, speed) {
            (Some(revolutions), Some(speed)) => {
                out.running_hours = running_hours(revolutions, speed);
                if out.running_hours.is_none() {
                    let why = if speed == 0.0 {
                        "the speed is 0: at a standstill no number of hours gives any revolutions"
                    } else {
                        "the speed is so low that the hours are no finite number"
                    };
                    self.not_calculated.push(LeftOpen { what: "bushing.running_hours".into(), why: why.into() });
                }
            }
            _ => self.left_out("bushing.running_hours", &[(speed.is_none(), "`speed`"), (revolutions.is_none(), "`revolutions`")]),
        }
        self.compare("bushing.pressure_mpa", out.pressure_mpa, allowable_pressure, "`bushing.allowable_pressure`");
        self.compare("bushing.sliding_speed_m_s", out.sliding_speed_m_s, allowable_speed, "`bushing.allowable_speed`");
        Ok(out)
    }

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
        });
        value
    }

    /// An allowable value: more than 0.
    fn allowable(&mut self, input: &str, unit: &str, typed: Option<&Typed>) -> Result<Option<f64>> {
        let Some(typed) = typed else { return Ok(None) };
        if typed.value > 0.0 { Ok(Some(self.typed(input, unit, typed))) } else { Err(bad(CMD, format!("`{input}` must be more than 0"))) }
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
            Reading::Outside if cylinder.internal => return Err(wrong(format!("{on} is the wall of a hole; pick an outside face of the shaft"))),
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
        let value = if reading == Reading::Length { length } else { diameter };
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
        });
        Ok(value)
    }

    /// Names a result that is not there, with what it needs and doesn't have.
    fn left_out(&mut self, what: &str, needs: &[(bool, &str)]) {
        let missing: Vec<&str> = needs.iter().filter(|(missing, _)| *missing).map(|(_, name)| *name).collect();
        self.not_calculated.push(LeftOpen { what: what.into(), why: format!("not given: {}", missing.join(", ")) });
    }

    /// Compares a result with its allowable value, when both are there.
    fn compare(&mut self, result: &str, value: Option<f64>, allowable: Option<f64>, limit: &str) {
        let (status, why) = match (value, allowable) {
            (Some(value), Some(allowable)) if value <= allowable * (1.0 + ROUNDING) => (LimitStatus::WithinAllowable, None),
            (Some(_), Some(_)) => (LimitStatus::OverAllowable, None),
            (Some(_), None) => (LimitStatus::NotChecked, Some(format!("{limit} is not given"))),
            (None, _) => (LimitStatus::NotChecked, Some("the value is not calculated (see `not_calculated`)".to_string())),
        };
        self.checks.push(LimitCheck { result: result.into(), status, value, allowable, why });
    }
}

fn too_large() -> EngineError {
    bad(CMD, "the values are too large or too small to work with")
}

/// Stands for the values a result is worked out from: another one as soon as one of them, or the
/// hypothesis, is another. A typed value counts to its last digit: far from zero a support moves
/// by the span in few of them. A measured one counts to ten, so that the rounding of a rebuilt
/// model doesn't.
fn basis(inputs: &[InputUsed], hypothesis: Option<Hypothesis>) -> String {
    let mut h = Sha256::new();
    h.update(format!("{CMD} 1 {hypothesis:?}\n"));
    for x in inputs {
        let value = match x.source {
            ValueSource::Typed => x.value,
            ValueSource::Measured => format!("{:.9e}", x.value).parse().unwrap_or(x.value),
        };
        h.update(format!("{} {value:e} {}\n", x.input, x.unit));
    }
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn assumptions(shaft: bool, bushing: bool) -> Vec<String> {
    let of_shaft = [
        "The shaft is straight and elastic and has the same round section all along.",
        "Each support holds at one point and lets the shaft tilt; the load acts at one point, square to the axis. Weight is not counted.",
        "The torque counts where the bending moment is greatest, wherever it goes in and out.",
        "All loads are steady.",
    ];
    let of_bushing = ["The load spreads evenly over the bushing's diameter times its length."];
    let pick = |on: bool, lines: &[&str]| if on { lines.iter().map(ToString::to_string).collect() } else { Vec::new() };
    [pick(shaft, &of_shaft), pick(bushing, &of_bushing)].concat()
}

/// What the check says nothing about, with either part.
fn open_questions(shaft: bool, bushing: bool) -> Vec<LeftOpen> {
    let always = [
        ("notch_effect", "shoulders, grooves, keyways, cross holes and press fits raise the stress; the plain section is counted"),
        ("fatigue", "a turning shaft bends to and fro with every turn; only the steady stress is worked out"),
        ("deflection", "how far the shaft bends and tilts in its bearings is not worked out"),
        ("lubrication", "whether a film carries the load, and the friction and heat without one, are not looked at"),
        ("life", "neither wear nor the life of a bearing is worked out; running hours only convert a number of revolutions"),
    ];
    let of_shaft = [
        ("transverse_shear", "the shear stress of the load across the shaft is left out; it matters on a short, thick one"),
        ("critical_speed", "whether the shaft swings at its speed is not looked at"),
    ];
    let of_bushing = [
        ("edge_pressure", "a bent or tilted shaft presses harder on the bushing's ends than the mean pressure"),
        ("pressure_times_speed", "pressure and sliding speed are each compared alone, not their product"),
    ];
    let named = |rows: &[(&str, &str)]| rows.iter().map(|(what, why)| LeftOpen { what: (*what).into(), why: (*why).into() }).collect::<Vec<_>>();
    let mut out = named(&always);
    if shaft {
        out.extend(named(&of_shaft));
    }
    if bushing {
        out.extend(named(&of_bushing));
    }
    out
}

//! The plain bushing: pressure, sliding speed, running hours, warm clearance and oil film.

use cad_geom::machine_elements::{
    NoFilm, SHORT_LENGTH, SHORT_OFF_CENTRE, ShortBushing, WarmPart, projected_area, projected_pressure, running_hours, sliding_speed, warm_clearance,
};

use super::{CMD, Least, Limit, MPA, Reading, Sheet, too_large};
use crate::Result;
use crate::params::bad;
use crate::schema::shaft_and_bushing::{
    BushingParams, BushingResult, ClearanceParams, ExpansionQuantity, FilmParams, ForceQuantity, SlidingQuantity, TurningQuantity, ViscosityQuantity,
    WarmingQuantity,
};

/// The most revolutions taken.
const MAX_REVOLUTIONS: f64 = 1e15;
/// No solid grows by more than this for a kelvin (1/K).
const MAX_EXPANSION: f64 = 1e-2;

/// What the call says about the load on the bushing and its size.
#[derive(Clone, Copy)]
struct Given {
    force: Option<f64>,
    diameter: Option<f64>,
    length: Option<f64>,
    speed: Option<f64>,
}

impl Sheet<'_> {
    pub(super) fn bushing(&mut self, params: &BushingParams) -> Result<BushingResult> {
        let given = Given {
            force: params.force.as_ref().map(|f| self.typed("bushing.force", ForceQuantity::UNIT, &f.0)),
            diameter: self.size("bushing.diameter", params.diameter.as_ref(), Reading::Diameter)?,
            length: self.size("bushing.length", params.length.as_ref(), Reading::Length)?,
            speed: params.speed.as_ref().map(|n| self.typed("bushing.speed", TurningQuantity::UNIT, &n.0)),
        };
        let Given { force, diameter, length, speed } = given;
        let revolutions = self.number("bushing.revolutions", "", params.revolutions, Least::Zero, MAX_REVOLUTIONS)?;
        let mut out = BushingResult::default();

        let (no_diameter, no_length) = ((diameter.is_none(), "`diameter`"), (length.is_none(), "`length`"));
        match (diameter, length) {
            (Some(diameter), Some(length)) => {
                out.projected_area_mm2 = Some(projected_area(diameter, length).ok_or_else(too_large)?);
                out.pressure_mpa = force.map(|force| projected_pressure(force, diameter, length).ok_or_else(too_large)).transpose()?;
            }
            _ => self.left_out("bushing.projected_area_mm2", &[no_diameter, no_length]),
        }
        if out.pressure_mpa.is_none() {
            self.left_out("bushing.pressure_mpa", &[(force.is_none(), "`force`"), no_diameter, no_length]);
        }
        match (diameter, speed) {
            (Some(diameter), Some(speed)) => out.sliding_speed_m_s = Some(sliding_speed(diameter, speed).ok_or_else(too_large)?),
            _ => self.left_out("bushing.sliding_speed_m_s", &[no_diameter, (speed.is_none(), "`speed`")]),
        }
        match (revolutions, speed) {
            (Some(revolutions), Some(speed)) => out.running_hours = self.hours("bushing.running_hours", revolutions, speed),
            _ => self.left_out("bushing.running_hours", &[(speed.is_none(), "`speed`"), (revolutions.is_none(), "`revolutions`")]),
        }
        let pressure = self.allowable("bushing.allowable_pressure", MPA, params.allowable_pressure.as_ref().map(|a| &a.0))?;
        self.compare("bushing.pressure_mpa", out.pressure_mpa, pressure.map(Limit::Allowable), "bushing.allowable_pressure");
        let slides = self.allowable("bushing.allowable_speed", SlidingQuantity::UNIT, params.allowable_speed.as_ref().map(|a| &a.0))?;
        self.compare("bushing.sliding_speed_m_s", out.sliding_speed_m_s, slides.map(Limit::Allowable), "bushing.allowable_speed");

        if let Some(clearance) = &params.clearance {
            self.clearance(clearance, &mut out)?;
            self.scope.clearance = true;
        }
        if let Some(film) = &params.film {
            self.film(film, given, &mut out)?;
            self.scope.film = out.least_film_mm.is_some();
        }
        self.scope.bushing = true;
        Ok(out)
    }

    /// How many hours a number of revolutions takes; named as not calculated when none do.
    pub(super) fn hours(&mut self, what: &str, revolutions: f64, speed: f64) -> Option<f64> {
        let hours = running_hours(revolutions, speed);
        if hours.is_none() {
            let why = if speed == 0.0 {
                "the speed is 0: at a standstill no number of hours gives any revolutions"
            } else {
                "the speed is so low that the hours are no finite number"
            };
            self.no_result(what, why);
        }
        hours
    }

    /// The clearance as given and when both parts are warm.
    fn clearance(&mut self, params: &ClearanceParams, out: &mut BushingResult) -> Result<()> {
        let bore = self.size("bushing.clearance.bore", params.bore.as_ref(), Reading::Hole)?;
        if bore == Some(0.0) {
            return Err(bad(CMD, "`bushing.clearance.bore` must be more than 0 mm"));
        }
        let shaft = self.size("bushing.clearance.shaft", params.shaft.as_ref(), Reading::Outside)?;
        let mut grows = |input: &str, given: &Option<ExpansionQuantity>| {
            let Some(given) = given else { return Ok(None) };
            if given.0.value.abs() > MAX_EXPANSION {
                let why = "is how much of itself a length grows by for each kelvin, such as 1.2e-5 or \"12 ppm/K\"";
                return Err(bad(CMD, format!("`{input}` {why}")));
            }
            Ok(Some(self.typed(input, ExpansionQuantity::UNIT, &given.0)))
        };
        let bushing_grows = grows("bushing.clearance.bushing_expansion", &params.bushing_expansion)?;
        let shaft_grows = grows("bushing.clearance.shaft_expansion", &params.shaft_expansion)?;
        let mut warms = |input: &str, given: &Option<WarmingQuantity>| given.as_ref().map(|w| self.typed(input, WarmingQuantity::UNIT, &w.0));
        let bushing_rise = warms("bushing.clearance.bushing_rise", &params.bushing_rise);
        let shaft_rise = warms("bushing.clearance.shaft_rise", &params.shaft_rise);

        let sizes = [(bore.is_none(), "`clearance.bore`"), (shaft.is_none(), "`clearance.shaft`")];
        let (Some(bore), Some(shaft)) = (bore, shaft) else {
            self.left_out("bushing.clearance_mm", &sizes);
            self.left_out("bushing.running_clearance_mm", &sizes);
            return self.compare_clearance(params, out);
        };
        let part = |diameter, expansion, rise| WarmPart { diameter, expansion, rise };
        out.clearance_mm = Some(warm_clearance(part(bore, 0.0, 0.0), part(shaft, 0.0, 0.0)).ok_or_else(too_large)?);
        // A part that gets no warmer keeps its size, whatever it is made of.
        let grown = |expansion: Option<f64>, rise: Option<f64>| if rise == Some(0.0) { Some((0.0, 0.0)) } else { expansion.zip(rise) };
        match (grown(bushing_grows, bushing_rise), grown(shaft_grows, shaft_rise)) {
            (Some((of_bushing, bushing)), Some((of_shaft, by))) => {
                let warm = warm_clearance(part(bore, of_bushing, bushing), part(shaft, of_shaft, by));
                let warm = warm.ok_or_else(|| bad(CMD, "`bushing.clearance`: so much colder, a part would shrink to nothing"))?;
                out.running_clearance_mm = Some(warm);
                if warm <= 0.0 {
                    self.warnings.push(format!("no clearance is left when warm ({warm:.4} mm): the shaft binds in the bushing"));
                }
            }
            _ => {
                let unknown = |x: Option<f64>, rise: Option<f64>| x.is_none() && rise != Some(0.0);
                self.left_out(
                    "bushing.running_clearance_mm",
                    &[
                        (unknown(bushing_grows, bushing_rise), "`clearance.bushing_expansion`"),
                        (bushing_rise.is_none(), "`clearance.bushing_rise` (0 when it gets no warmer)"),
                        (unknown(shaft_grows, shaft_rise), "`clearance.shaft_expansion`"),
                        (shaft_rise.is_none(), "`clearance.shaft_rise` (0 when it gets no warmer)"),
                    ],
                );
            }
        }
        self.compare_clearance(params, out)
    }

    fn compare_clearance(&mut self, params: &ClearanceParams, out: &BushingResult) -> Result<()> {
        let least = self.limit_length("bushing.clearance.required", params.required.as_ref())?;
        self.compare_if_asked("bushing.running_clearance_mm", out.running_clearance_mm, least.map(Limit::Required), "bushing.clearance.required");
        Ok(())
    }

    /// The oil film, where the solution for short bushings holds.
    fn film(&mut self, params: &FilmParams, given: Given, out: &mut BushingResult) -> Result<()> {
        let viscosity = self.allowable("bushing.film.viscosity", ViscosityQuantity::UNIT, params.viscosity.as_ref().map(|v| &v.0))?;
        match (given.force, given.diameter, given.length, given.speed, out.running_clearance_mm, viscosity) {
            (Some(force), Some(diameter), Some(length), Some(rpm), Some(clearance), Some(viscosity)) => {
                match (ShortBushing { diameter, length, clearance, viscosity, rpm }).film(force) {
                    Ok(film) => {
                        out.off_centre = Some(film.off_centre);
                        out.least_film_mm = Some(film.at_least);
                    }
                    Err(none) => {
                        let why = match none {
                            _ if rpm == 0.0 => "the speed is 0: at a standstill no film carries the shaft".to_string(),
                            _ if clearance <= 0.0 => "no clearance is left when warm".to_string(),
                            NoFilm::TooLong => format!(
                                "the solution used holds only for a bushing no longer than {SHORT_LENGTH} of its diameter; this one is {length} mm long on {diameter} mm"
                            ),
                            NoFilm::TooFarOff => format!(
                                "under this load the shaft would run more than {SHORT_OFF_CENTRE} of the way to the wall, where the solution used no longer holds and the film is thin"
                            ),
                            NoFilm::Nothing => "the values are too large or too small to work with".to_string(),
                        };
                        self.no_result("bushing.least_film_mm", why);
                    }
                }
            }
            _ => self.left_out(
                "bushing.least_film_mm",
                &[
                    (given.force.is_none(), "`force`"),
                    (given.diameter.is_none(), "`diameter`"),
                    (given.length.is_none(), "`length`"),
                    (given.speed.is_none(), "`speed`"),
                    (out.running_clearance_mm.is_none(), "the running clearance (`clearance`)"),
                    (viscosity.is_none(), "`film.viscosity`"),
                ],
            ),
        }
        let least = self.limit_length("bushing.film.required", params.required.as_ref())?;
        self.compare_if_asked("bushing.least_film_mm", out.least_film_mm, least.map(Limit::Required), "bushing.film.required");
        Ok(())
    }
}

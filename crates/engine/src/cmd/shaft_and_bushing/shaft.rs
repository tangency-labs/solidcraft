//! The shaft: its sections, what its supports carry, its stresses and how far it bends.

use cad_geom::machine_elements::{CarriedShaft, RoundSection, ShaftLoad, ShaftPiece, StressHypothesis};

use super::{CMD, Limit, MPA, Reading, SAME_PLACE_MM, Sheet, too_large};
use crate::Result;
use crate::params::bad;
use crate::schema::LengthExpr;
use crate::schema::shaft_and_bushing::{
    ForceQuantity, Hypothesis, LoadDeflection, MAX_LOADS, MomentQuantity, Reaction, ShaftLoadParams, ShaftLoads, ShaftParams, ShaftResult,
    SupportPick, TiltQuantity,
};

/// The most sections of one shaft.
const MAX_SECTIONS: usize = 100;

/// What the call says about the shaft, read once.
struct Given {
    supports: Option<[f64; 2]>,
    loads: Option<Vec<ShaftLoad>>,
    /// Whether a load names a force along the shaft.
    pushed: bool,
    pieces: Vec<ShaftPiece>,
    /// The section of a shaft that has only one.
    section: Option<RoundSection>,
    /// The torque, N·mm.
    torque: Option<f64>,
    /// How the shaft carries its loads.
    carried: Option<CarriedShaft>,
}

impl Given {
    fn no_supports(&self) -> (bool, &'static str) {
        (self.supports.is_none(), "`supports`")
    }

    fn no_load(&self) -> (bool, &'static str) {
        (self.loads.is_none(), "`load` (0 N when nothing pushes across the shaft)")
    }

    fn no_size(&self) -> (bool, &'static str) {
        (self.pieces.is_empty(), "`diameter`")
    }
}

impl Sheet<'_> {
    pub(super) fn shaft(&mut self, params: &ShaftParams) -> Result<ShaftResult> {
        let given = self.read_shaft(params)?;
        let hypothesis = params.hypothesis.unwrap_or_default();
        self.choices.push(format!("{hypothesis:?}"));
        let mut out = ShaftResult { hypothesis, second_moment_mm4: given.section.map(|s| s.second_moment()), ..ShaftResult::default() };
        self.supports(&given, &mut out);
        self.stresses(&given, &mut out)?;
        let bent = self.deflection(params, &given, &mut out)?;

        let stress = self.allowable("shaft.allowable_stress", MPA, params.allowable_stress.as_ref().map(|a| &a.0))?;
        self.compare("shaft.equivalent_stress_mpa", out.equivalent_stress_mpa, stress.map(Limit::Allowable), "shaft.allowable_stress");
        let most = self.limit_length("shaft.allowable_deflection", params.allowable_deflection.as_ref())?;
        self.compare_if_asked(
            "shaft.max_deflection_mm",
            out.max_deflection_mm.map(f64::abs),
            most.map(Limit::Allowable),
            "shaft.allowable_deflection",
        );
        let tilt = self.allowable("shaft.allowable_tilt", TiltQuantity::UNIT, params.allowable_tilt.as_ref().map(|a| &a.0))?;
        self.compare_if_asked("shaft.max_tilt_mrad", out.max_tilt_mrad, tilt.map(Limit::Allowable), "shaft.allowable_tilt");

        self.scope.shaft = true;
        self.scope.stepped = params.sections.is_some();
        self.scope.deflected = bent;
        self.scope.pushed_together = given.carried.as_ref().and_then(CarriedShaft::pushed_together) == Some(true);
        Ok(out)
    }

    fn read_shaft(&mut self, params: &ShaftParams) -> Result<Given> {
        let (section, pieces) = match &params.sections {
            Some(_) => (None, self.sections(params)?),
            None => {
                let section = self.one_section(params)?;
                let endless = |section| ShaftPiece { from: f64::NEG_INFINITY, to: f64::INFINITY, section };
                (section, section.map(endless).into_iter().collect())
            }
        };
        let reach = params.sections.as_ref().and_then(|_| Some((pieces.first()?.from, pieces.last()?.to)));
        let supports = match &params.supports {
            None => None,
            Some([a, b]) => {
                let places = [self.place("shaft.supports[0]", a, reach)?, self.place("shaft.supports[1]", b, reach)?];
                if (places[0] - places[1]).abs() <= SAME_PLACE_MM {
                    return Err(bad(CMD, format!("`shaft.supports`: both are at {} mm; the shaft needs two that lie apart", places[0])));
                }
                Some(places)
            }
        };
        let (loads, pushed) = match &params.load {
            None => (None, false),
            Some(ShaftLoads::One(load)) => (Some(vec![self.load("shaft.load", load, reach)?]), load.axial.is_some()),
            Some(ShaftLoads::Many(loads)) => {
                if loads.is_empty() || loads.len() > MAX_LOADS {
                    return Err(bad(CMD, format!("`shaft.load` must have 1 to {MAX_LOADS} loads")));
                }
                let read = loads.iter().enumerate().map(|(i, load)| self.load(&format!("shaft.load[{i}]"), load, reach));
                (Some(read.collect::<Result<_>>()?), loads.iter().any(|l| l.axial.is_some()))
            }
        };
        let torque = params.torque.as_ref().map(|t| self.typed("shaft.torque", MomentQuantity::UNIT, &t.0) * 1000.0);
        let held = params.axial_support.map(|pick| match pick {
            SupportPick::First => 0,
            SupportPick::Second => 1,
        });
        if let Some(pick) = params.axial_support {
            self.choices.push(format!("held {pick:?}"));
        }
        // Nothing bends a shaft that nothing pushes, wherever it is held.
        let still = |l: &ShaftLoad| l.force == 0.0 && l.moment == 0.0 && l.axial == 0.0;
        let anywhere = || {
            let first = loads.as_ref().filter(|loads| loads.iter().all(still))?.first()?.at;
            Some(reach.map_or([first, first + 1.0], |(from, to)| [from, to]))
        };
        let carried = match (supports.or_else(anywhere), &loads) {
            (Some(supports), Some(loads)) => Some(CarriedShaft::new(supports, loads, held, &pieces).ok_or_else(too_large)?),
            _ => None,
        };
        Ok(Given { supports, loads, pushed, pieces, section, torque, carried })
    }

    /// The section of a shaft that is the same all along.
    fn one_section(&mut self, params: &ShaftParams) -> Result<Option<RoundSection>> {
        if params.sections_from.is_some() {
            return Err(bad(CMD, "`shaft.sections_from` goes with `shaft.sections`"));
        }
        let diameter = self.size("shaft.diameter", params.diameter.as_ref(), Reading::Outside)?;
        let bore = self.size("shaft.bore", params.bore.as_ref(), Reading::Hole)?;
        diameter.map(|outer| section("shaft.bore", outer, bore)).transpose()
    }

    /// The sections of a stepped shaft, end to end.
    fn sections(&mut self, params: &ShaftParams) -> Result<Vec<ShaftPiece>> {
        if params.diameter.is_some() || params.bore.is_some() {
            return Err(bad(CMD, "give `shaft.diameter` and `shaft.bore`, or `shaft.sections` with one of each per section"));
        }
        let sections = params.sections.as_deref().unwrap_or_default();
        if sections.is_empty() || sections.len() > MAX_SECTIONS {
            return Err(bad(CMD, format!("`shaft.sections` must have 1 to {MAX_SECTIONS} sections")));
        }
        let mut from = match &params.sections_from {
            Some(place) => self.length("shaft.sections_from", place)?,
            None => 0.0,
        };
        let mut pieces = Vec::with_capacity(sections.len());
        for (i, given) in sections.iter().enumerate() {
            let name = |part: &str| format!("shaft.sections[{i}].{part}");
            let missing = || bad(CMD, format!("`shaft.sections[{i}]` needs a length and a diameter"));
            let length = self.size(&name("length"), Some(&given.length), Reading::OutsideLength)?.ok_or_else(missing)?;
            let outer = self.size(&name("diameter"), Some(&given.diameter), Reading::Outside)?.ok_or_else(missing)?;
            let bore = self.size(&name("bore"), given.bore.as_ref(), Reading::Hole)?;
            let to = from + length;
            pieces.push(ShaftPiece { from, to, section: section(&name("bore"), outer, bore)? });
            from = to;
        }
        Ok(pieces)
    }

    /// A place along the shaft, on the shaft when its sections say how far it goes.
    fn place(&mut self, input: &str, given: &LengthExpr, reach: Option<(f64, f64)>) -> Result<f64> {
        let at = self.length(input, given)?;
        let Some((from, to)) = reach else { return Ok(at) };
        if at < from - SAME_PLACE_MM || at > to + SAME_PLACE_MM {
            return Err(bad(CMD, format!("`{input}`: {at} mm is beyond the sections, which go from {from} to {to} mm")));
        }
        Ok(at.clamp(from, to))
    }

    fn load(&mut self, input: &str, given: &ShaftLoadParams, reach: Option<(f64, f64)>) -> Result<ShaftLoad> {
        if given.force.is_none() && given.moment.is_none() && given.axial.is_none() {
            return Err(bad(CMD, format!("`{input}` needs a `force`, a `moment` or an `axial` force")));
        }
        let at = self.place(&format!("{input}.at"), &given.at, reach)?;
        let force = given.force.as_ref().map(|f| self.typed(&format!("{input}.force"), ForceQuantity::UNIT, &f.0));
        let moment = given.moment.as_ref().map(|m| self.typed(&format!("{input}.moment"), MomentQuantity::UNIT, &m.0));
        let axial = given.axial.as_ref().map(|f| self.typed(&format!("{input}.axial"), ForceQuantity::UNIT, &f.0));
        Ok(ShaftLoad { at, force: force.unwrap_or(0.0), moment: moment.unwrap_or(0.0) * 1000.0, axial: axial.unwrap_or(0.0) })
    }

    /// What the supports carry and where the shaft bends most.
    fn supports(&mut self, given: &Given, out: &mut ShaftResult) {
        match (given.supports, &given.carried) {
            (Some(places), Some(carried)) => {
                let holds = carried.holds.filter(|_| given.pushed);
                let reaction = |i: usize| {
                    Some(Reaction {
                        at_mm: *places.get(i)?,
                        force_n: *carried.reactions.get(i)?,
                        axial_n: holds.and_then(|h| h.get(i).copied()),
                        tilt_mrad: None,
                    })
                };
                out.reactions = Some((0..2).filter_map(reaction).collect());
            }
            _ => self.left_out("shaft.reactions", &[given.no_supports(), given.no_load()]),
        }
        match &given.carried {
            Some(carried) => {
                let (moment, at) = carried.greatest_moment();
                out.max_bending_moment_nm = Some(moment / 1000.0);
                out.max_bending_at_mm = at;
            }
            None => self.left_out("shaft.max_bending_moment_nm", &[given.no_supports(), given.no_load()]),
        }
    }

    fn stresses(&mut self, given: &Given, out: &mut ShaftResult) -> Result<()> {
        let sized = given.carried.as_ref().filter(|_| !given.pieces.is_empty());
        out.bending_stress_mpa = match sized {
            Some(carried) => Some(carried.bending_stress().ok_or_else(too_large)?),
            None => {
                self.left_out("shaft.bending_stress_mpa", &[given.no_size(), (given.carried.is_none(), "the bending moment")]);
                None
            }
        };
        // Which support holds the shaft along its axis has to be said where one has to.
        let unheld = given.carried.as_ref().is_some_and(|c| c.holds.is_none());
        self.unheld = unheld;
        if unheld {
            let why = "the `axial` forces don't add up to 0, and which support holds the shaft along its axis is not given: `axial_support`";
            self.no_result("shaft.axial_stress_mpa", why);
        } else if given.pushed {
            out.axial_stress_mpa = match sized {
                Some(carried) => Some(carried.axial_stress().ok_or_else(too_large)?),
                None => {
                    self.left_out("shaft.axial_stress_mpa", &[given.no_size(), given.no_supports()]);
                    None
                }
            };
        }
        out.torsion_stress_mpa = match given.torque {
            Some(torque) if !given.pieces.is_empty() => {
                let most = given.pieces.iter().map(|p| p.section.torsion_stress(torque)).try_fold(0.0, |most: f64, t| Some(most.max(t?)));
                Some(most.ok_or_else(too_large)?)
            }
            _ => {
                let no_torque = (given.torque.is_none(), "`torque` (0 when the shaft carries none)");
                self.left_out("shaft.torsion_stress_mpa", &[given.no_size(), no_torque]);
                None
            }
        };
        match (sized, given.torque) {
            (Some(carried), Some(torque)) if !unheld => {
                let by = match out.hypothesis {
                    Hypothesis::DistortionEnergy => StressHypothesis::DistortionEnergy,
                    Hypothesis::MaximumShear => StressHypothesis::MaximumShear,
                };
                let (stress, at) = carried.equivalent_stress(torque, by).ok_or_else(too_large)?;
                out.equivalent_stress_mpa = Some(stress);
                out.critical_at_mm = at;
            }
            _ => self.left_out(
                "shaft.equivalent_stress_mpa",
                &[
                    (out.bending_stress_mpa.is_none(), "the bending stress"),
                    (unheld, "the axial stress"),
                    (out.torsion_stress_mpa.is_none(), "the torsion stress"),
                ],
            ),
        }
        Ok(())
    }

    /// How far the shaft bends out and leans in its supports; whether that could be worked out.
    fn deflection(&mut self, params: &ShaftParams, given: &Given, out: &mut ShaftResult) -> Result<bool> {
        let modulus = self.allowable("shaft.elastic_modulus", MPA, params.elastic_modulus.as_ref().map(|e| &e.0))?;
        let sized = given.carried.as_ref().filter(|_| given.supports.is_some() && !given.pieces.is_empty());
        let (Some(carried), Some(modulus)) = (sized, modulus) else {
            let no_modulus = (modulus.is_none(), "`elastic_modulus`");
            self.left_out("shaft.max_deflection_mm", &[given.no_size(), given.no_supports(), given.no_load(), no_modulus]);
            return Ok(false);
        };
        let bent = carried.bent(modulus).ok_or_else(too_large)?;
        out.max_deflection_mm = Some(bent.deflection);
        out.max_deflection_at_mm = bent.at;
        let loads = given.loads.iter().flatten();
        out.deflections = Some(loads.filter_map(|l| Some(LoadDeflection { at_mm: l.at, deflection_mm: bent.deflection_at(l.at)? })).collect());
        let tilts = bent.slopes.map(|slope| slope * 1000.0);
        out.max_tilt_mrad = Some(tilts.iter().fold(0.0, |most, tilt| tilt.abs().max(most)));
        for (reaction, tilt) in out.reactions.iter_mut().flatten().zip(tilts) {
            reaction.tilt_mrad = Some(tilt);
        }
        Ok(true)
    }
}

/// The section of `outer` diameter with the bore named `input`.
fn section(input: &str, outer: f64, bore: Option<f64>) -> Result<RoundSection> {
    let inner = bore.unwrap_or(0.0);
    RoundSection::new(outer, inner).ok_or_else(|| bad(CMD, format!("`{input}`: {inner} mm is not smaller than the diameter of {outer} mm")))
}

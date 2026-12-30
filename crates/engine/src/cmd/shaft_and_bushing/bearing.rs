//! Ball and roller bearings: the equivalent load and the rating life, basic and adjusted.

use cad_geom::machine_elements::{RollingElement, basic_rating_life, equivalent_load};

use super::{CMD, Least, Limit, Sheet, too_large};
use crate::Result;
use crate::params::bad;
use crate::schema::shaft_and_bushing::{BearingKind, BearingParams, BearingResult, ForceQuantity, ShaftResult, SupportPick, TurningQuantity};

/// The most bearings in one call.
const MAX_BEARINGS: usize = 16;
/// The largest factor taken.
const MAX_FACTOR: f64 = 1e3;
/// The most hours a bearing may have to last.
const MAX_HOURS: f64 = 1e9;
/// A load above this share of the rating is pointed out.
const HEAVY: f64 = 0.5;
/// Revolutions in a million.
const MILLION: f64 = 1e6;

impl Sheet<'_> {
    pub(super) fn bearings(&mut self, bearings: &[BearingParams], shaft: Option<&ShaftResult>) -> Result<Vec<BearingResult>> {
        if bearings.is_empty() || bearings.len() > MAX_BEARINGS {
            return Err(bad(CMD, format!("`bearings` must have 1 to {MAX_BEARINGS} bearings")));
        }
        self.scope.bearings = true;
        bearings.iter().enumerate().map(|(i, given)| self.bearing(&format!("bearings[{i}]"), given, shaft)).collect()
    }

    fn bearing(&mut self, bearing: &str, given: &BearingParams, shaft: Option<&ShaftResult>) -> Result<BearingResult> {
        let name = |part: &str| format!("{bearing}.{part}");
        let mut out = BearingResult { equivalent_load_n: self.equivalent_load(bearing, given, shaft)?, ..BearingResult::default() };
        let rating = self.allowable(&name("rating"), ForceQuantity::UNIT, given.rating.as_ref().map(|r| &r.0))?;
        let speed = given.speed.as_ref().map(|n| self.typed(&name("speed"), TurningQuantity::UNIT, &n.0));
        let reliability = self.number(&name("reliability_factor"), "", given.reliability_factor, Least::MoreThanZero, 1.0)?;
        let condition = self.number(&name("condition_factor"), "", given.condition_factor, Least::MoreThanZero, MAX_FACTOR)?;
        let element = given.kind.map(|kind| match kind {
            BearingKind::Ball => RollingElement::Ball,
            BearingKind::Roller => RollingElement::Roller,
        });
        self.choices.push(format!("{bearing} {:?} {:?}", given.kind, given.support));

        match (out.equivalent_load_n, rating, element) {
            (Some(0.0), Some(_), Some(_)) => {
                self.no_result(&name("basic_life_mrev"), "nothing loads the bearing: the rating gives a life under a load only")
            }
            (Some(load), Some(rating), Some(element)) => {
                out.basic_life_mrev = Some(basic_rating_life(rating, load, element).ok_or_else(too_large)?);
                if load > HEAVY * rating {
                    let why = "the equivalent load is more than half the rating; the life formula isn't meant for so heavy a load, ask the supplier";
                    self.warnings.push(format!("`{bearing}`: {why}"));
                }
            }
            (load, ..) => self.left_out(
                &name("basic_life_mrev"),
                &[
                    (load.is_none(), "the equivalent load"),
                    (rating.is_none(), "`rating`, the supplier's dynamic load rating"),
                    (element.is_none(), "`kind` (ball or roller)"),
                ],
            ),
        }
        out.basic_life_h = self.life_hours(&name("basic_life_h"), out.basic_life_mrev, "the basic life", speed);
        match (out.basic_life_mrev, reliability, condition) {
            (Some(life), Some(reliability), Some(condition)) => out.adjusted_life_mrev = Some(life * reliability * condition),
            (life, ..) => self.left_out(
                &name("adjusted_life_mrev"),
                &[
                    (life.is_none(), "the basic life"),
                    (reliability.is_none(), "`reliability_factor`"),
                    (condition.is_none(), "`condition_factor` (1 to leave the conditions out)"),
                ],
            ),
        }
        out.adjusted_life_h = self.life_hours(&name("adjusted_life_h"), out.adjusted_life_mrev, "the adjusted life", speed);

        let needed = self.number(&name("required_hours"), "h", given.required_hours, Least::MoreThanZero, MAX_HOURS)?;
        // The adjusted life is the one to hold a bearing to as soon as its factors are given.
        let adjusted = reliability.is_some() || condition.is_some();
        let (result, hours) = if adjusted { ("adjusted_life_h", out.adjusted_life_h) } else { ("basic_life_h", out.basic_life_h) };
        self.compare(&name(result), hours, needed.map(Limit::Required), &name("required_hours"));
        Ok(out)
    }

    /// The hours a life takes, named as not calculated when there are none.
    fn life_hours(&mut self, what: &str, life: Option<f64>, name: &str, speed: Option<f64>) -> Option<f64> {
        if let (Some(life), Some(speed)) = (life, speed) {
            return self.hours(what, life * MILLION, speed);
        }
        self.left_out(what, &[(life.is_none(), name), (speed.is_none(), "`speed`")]);
        None
    }

    /// The one load that wears the bearing as much as its loads do together.
    fn equivalent_load(&mut self, bearing: &str, given: &BearingParams, shaft: Option<&ShaftResult>) -> Result<Option<f64>> {
        let name = |part: &str| format!("{bearing}.{part}");
        let parts = given.support.is_some() || given.radial.is_some() || given.axial.is_some() || given.x.is_some() || given.y.is_some();
        if let Some(load) = &given.equivalent_load {
            if parts {
                return Err(bad(CMD, format!("`{bearing}`: give `equivalent_load`, or the loads and factors it is worked out from")));
            }
            return Ok(Some(self.typed(&name("equivalent_load"), ForceQuantity::UNIT, &load.0).abs()));
        }
        // What the shaft puts on the support, for the loads the call doesn't name.
        let at = given.support.map(|pick| match pick {
            SupportPick::First => 0,
            SupportPick::Second => 1,
        });
        let reaction = at.and_then(|i: usize| shaft?.reactions.as_ref()?.get(i).map(|r| (i, r)));
        let radial = reaction.map(|(i, r)| (r.force_n, format!("shaft.reactions[{i}].force_n")));
        let radial = self.bearing_load(&name("radial"), given.radial.as_ref(), radial);
        let axial = reaction.filter(|_| !self.unheld).map(|(i, r)| match r.axial_n {
            Some(axial) => (axial, format!("shaft.reactions[{i}].axial_n")),
            // None of the loads on the shaft pushes along it.
            None => (0.0, "shaft.load".to_string()),
        });
        let axial = self.bearing_load(&name("axial"), given.axial.as_ref(), axial);
        let x = self.number(&name("x"), "", given.x, Least::Zero, MAX_FACTOR)?;
        let y = self.number(&name("y"), "", given.y, Least::Zero, MAX_FACTOR)?;
        // Without a push along the shaft a bearing carries its radial load as it is.
        let plain = (axial == Some(0.0) && x.is_none() && y.is_none()).then_some((1.0, 0.0));
        let (Some(radial), Some(axial), Some((x, y))) = (radial, axial, x.zip(y).or(plain)) else {
            let from_shaft = given.support.is_some();
            let (no_radial, no_axial) = if from_shaft {
                ("the shaft's reaction at `support` (or `radial`)", "what the shaft's `support` holds along its axis (or `axial`)")
            } else {
                ("`radial`", "`axial` (0 when nothing pushes along the shaft)")
            };
            self.left_out(
                &name("equivalent_load_n"),
                &[
                    (radial.is_none(), no_radial),
                    (axial.is_none(), no_axial),
                    (x.is_none() && plain.is_none(), "`x`, the catalogue's radial factor"),
                    (y.is_none() && plain.is_none(), "`y`, the catalogue's axial factor"),
                ],
            );
            return Ok(None);
        };
        Ok(Some(equivalent_load(radial, axial, x, y).ok_or_else(too_large)?))
    }

    /// A load on a bearing: as the call names it, or as the shaft puts it on its support.
    fn bearing_load(&mut self, input: &str, typed: Option<&ForceQuantity>, of_shaft: Option<(f64, String)>) -> Option<f64> {
        match (typed, of_shaft) {
            (Some(typed), _) => Some(self.typed(input, ForceQuantity::UNIT, &typed.0)),
            (None, Some((value, from))) => Some(self.taken(input, ForceQuantity::UNIT, value, from)),
            (None, None) => None,
        }
    }
}

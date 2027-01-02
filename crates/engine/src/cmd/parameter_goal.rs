//! Find the value of a parameter that gives a wanted mass, volume or kept measurement: the design is
//! rebuilt in a copy for each value tried, as [`super::parameter_sweep`] does it, and each result
//! says where to try next. The design itself is not changed.

use serde_json::{Value, json};

use super::CommandSpec;
use super::measurements::plain;
use super::parameter_sweep::{Look, compare, look};
use crate::params::bad;
use crate::schema::parameter_goal::{Goal, GoalTry, GoalUnit, ParameterGoal, ParameterGoalParams};
use crate::schema::parameter_sweep::SweepChanges;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.parameter_goal";
const CONTRACT: TypedContract<ParameterGoalParams> = TypedContract::new();

/// How many values are tried at most.
const MAX_TRIES: usize = 40;
/// The values are multiples of this without a step, so that they can be read and typed.
const FINEST: f64 = 1e-6;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Find Parameter Value", crate::checked!("inspect.parameter_goal", goal))
    .icon("params")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<ParameterGoal>)
    .params(
        "parameter: name; from, to: the smallest and the largest value it may have, numbers in its own unit (parameters.list); goal: mass (g) | volume (mm³) | measurement \
         (a kept one: mm, mm², mm³ or degrees); item?: the body to weigh or measure (default all), or the measurement's name; target: number; step?: try only multiples of it \
         (1 for a count) → {parameter, reached, value?, expression? (it with its unit), result?, unit: g|mm|mm2|mm3|deg, tries: [{value, ms, result? | error?}]}. \
         Rebuilds a copy of the design at up to 40 values and gives the one whose result is nearest to target; the design itself is not changed (set it with parameters.change and that expression). \
         reached is false when no value between from and to gives the target. A value at which a feature fails, or a joint or sketch that holds now no longer does, has an error in place of a \
         result and does not count",
    )];

fn goal(s: &mut Session, p: &Value) -> Result<Value> {
    let input: ParameterGoalParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let name = input.parameter.as_str();
    let row = s.doc.param_completion_rows_with(None).into_iter().find(|row| row.name == name && row.text.is_none());
    let row = row.ok_or_else(|| bad(CMD, format!("no number parameter `{name}` (parameters.list)")))?;
    if row.read_only {
        return Err(bad(CMD, format!("`{name}` is a driven dimension: it can't be set")));
    }
    // With its unit: a plain number would be in the design's for a feature's size.
    let written = |value: f64| if row.unit.is_empty() { value.to_string() } else { format!("{value} {}", row.unit) };
    let step = input.step.unwrap_or(FINEST);
    let given = [input.from, input.to, input.target, step];
    if given.iter().any(|x| !(x.is_finite() && x.abs() <= 1e12)) || input.from.abs().max(input.to.abs()) > 1e9 {
        return Err(bad(CMD, "`from`, `to`, `target` and `step` must be numbers"));
    }
    if step < FINEST {
        return Err(bad(CMD, "`step` must be 0.000001 or more"));
    }
    // 17.1 / 0.000001 is 17100000.000000004, and that is a whole number of steps.
    let steps = |value: f64| {
        let (exact, whole) = (value / step, (value / step).round());
        if (exact - whole).abs() <= whole.abs() * 1e-14 { whole } else { exact }
    };
    let ends = [steps(input.from).ceil() as i64, steps(input.to).floor() as i64];
    if ends[0] >= ends[1] {
        return Err(bad(CMD, "`from` must be smaller than `to`, with two multiples of `step` between them"));
    }
    let unit = unit_of(s, &input)?;
    let base = look(s);
    let open = read(&mut s.scratch(), &input).map_or(u64::MAX, |(_, open)| open);
    let mut tries: Vec<GoalTry> = Vec::new();
    let tolerance = (input.target.abs() * 1e-5).max(1e-6);
    let search = Search { ends, tolerance, nearest: if input.step.is_some() { f64::INFINITY } else { 100.0 * tolerance } };
    let found = search.run(|k| {
        if solidcraft_doc::progress::cancelled() {
            return Err(EngineError::Cancelled(CMD.into()));
        }
        // 13 steps of 0.1 are 1.3, not 1.3000000000000003: 15 digits leave that out.
        let value = k as f64 * step;
        let value = format!("{value:.14e}").parse().unwrap_or(value);
        let expression = written(value);
        solidcraft_doc::progress::item(Some((&expression, tries.len(), MAX_TRIES)));
        let start = web_time::Instant::now();
        let result = result_at(s, &base, open, &input, &expression);
        let ms = (start.elapsed().as_secs_f64() * 1e4).round() / 10.0;
        let off = result.as_ref().ok().map(|result| result - input.target);
        let (result, error) = result.map_or_else(|why| (None, Some(why)), |result| (Some(result), None));
        tries.push(GoalTry { value, ms, result, error });
        Ok(off)
    });
    solidcraft_doc::progress::item(None);
    let found = found?;
    let best = found.best.and_then(|at| tries.get(at));
    let reply = ParameterGoal {
        parameter: name.to_string(),
        reached: found.reached,
        value: best.map(|best| best.value),
        expression: best.map(|best| written(best.value)),
        result: best.and_then(|best| best.result),
        unit,
        tries,
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// The unit of the goal's result. What is measured must be in the design, so that a wrong name is said
/// now and not once for every value.
fn unit_of(s: &mut Session, input: &ParameterGoalParams) -> Result<GoalUnit> {
    let item = input.item.as_deref();
    if input.goal != Goal::Measurement {
        if item.is_some() {
            s.scratch().execute("inspect.measure", &json!({"bodies": [item], "names_only": true}))?;
        }
        return Ok(if input.goal == Goal::Mass { GoalUnit::Gram } else { GoalUnit::CubicMillimetre });
    }
    let item = item.ok_or_else(|| bad(CMD, "`item` must name the kept measurement (measurement.list)"))?;
    let named: Vec<_> = s.doc.measurements.iter().filter(|kept| kept.name == item).collect();
    match named.as_slice() {
        [] => Err(bad(CMD, format!("no kept measurement `{item}` (measurement.list)"))),
        [kept] => Ok(match kept.value.as_str() {
            "angle" => GoalUnit::Degree,
            "area" => GoalUnit::SquareMillimetre,
            "volume" => GoalUnit::CubicMillimetre,
            _ => GoalUnit::Millimetre,
        }),
        _ => Err(bad(CMD, format!("{} kept measurements are called `{item}`: give this one a name of its own", named.len()))),
    }
}

/// What the goal reads with the parameter at `expression`, or why this value doesn't count. `open` is
/// how many bodies enclose nothing in the design as it is.
fn result_at(s: &Session, base: &Look, open: u64, input: &ParameterGoalParams, expression: &str) -> std::result::Result<f64, String> {
    let mut trial = s.scratch();
    trial.execute("parameters.change", &json!({"name": input.parameter, "expression": expression})).map_err(|e| plain(&e))?;
    // One that fails already counts too: it may be why a value is looked for.
    let failed = trial.model.results.iter().find_map(|r| Some(format!("{}: {}", r.name, r.error.as_ref()?)));
    if let Some(why) = failed.or_else(|| lost(&compare(base, &look(&trial)))) {
        return Err(why);
    }
    match read(&mut trial, input)? {
        (_, now) if now > open => Err("a body is no longer closed".into()),
        (result, _) => Ok(result),
    }
}

/// The first joint or sketch that no longer holds, in words.
fn lost(changes: &SweepChanges) -> Option<String> {
    let turned = |name: &str| format!("{name}: turned over");
    let joint = changes.joints_lost.first().map(|x| format!("{}: {}", x.name, x.why));
    joint
        .or_else(|| changes.joints_flipped.first().map(|x| turned(&x.name)))
        .or_else(|| changes.sketches_flipped.first().map(|x| turned(&x.name)))
        .or_else(|| changes.sketches_failed.first().map(|x| format!("{}: its constraints can't be solved", x.name)))
}

/// What the goal reads in the design as it is, and how many bodies were left out as they enclose nothing.
fn read(s: &mut Session, input: &ParameterGoalParams) -> std::result::Result<(f64, u64), String> {
    if input.goal == Goal::Measurement {
        let list = s.execute("measurement.list", &json!({})).map_err(|e| plain(&e))?;
        let kept = list["measurements"].as_array().and_then(|rows| rows.iter().find(|row| row["name"].as_str() == input.item.as_deref()));
        let kept = kept.unwrap_or(&Value::Null);
        let result = ["mm", "deg", "mm2", "mm3"].iter().find_map(|unit| kept[unit].as_f64());
        return result.map(|result| (result, 0)).ok_or_else(|| kept["why"].as_str().unwrap_or("it can't be measured").to_string());
    }
    let bodies = input.item.as_ref().map_or_else(|| json!({}), |body| json!({"bodies": [body]}));
    let measured = s.execute("inspect.measure", &bodies).map_err(|e| plain(&e))?;
    let left_out = &measured["unmeasured_bodies"][0];
    if let Some(body) = left_out["body"].as_str() {
        return Err(format!("{body}: {}", left_out["reason"].as_str().unwrap_or("it can't be measured")));
    }
    let total = &measured["total"];
    let volume = total["volume_mm3"].as_f64().filter(|volume| *volume > 0.0).ok_or("there is no closed body to weigh or measure")?;
    // A body left out of the mass (`body.mass`) weighs nothing, and that is a result.
    let result = if input.goal == Goal::Mass { total["mass_g"].as_f64().unwrap_or_default() } else { volume };
    Ok((result, total["open_bodies_skipped"].as_u64().unwrap_or_default()))
}

/// A value tried, as a whole number of steps, with how far above the target its result is: none when it
/// has no result.
type Try = (i64, Option<f64>);

/// A search over whole numbers between `ends`: the values are these times a step.
struct Search {
    ends: [i64; 2],
    /// How far from the target a result may be.
    tolerance: f64,
    /// How far it may be where the target lies between two neighbouring values: any distance when
    /// a step was asked for, else little, as the results jump over the target when it is more.
    nearest: f64,
}

/// Where a search ended: the place of the best try among all, and whether it will do.
struct Found {
    best: Option<usize>,
    reached: bool,
}

impl Search {
    /// Tries values until one will do, no more are left between two on both sides of the target, or
    /// the limit is met. `off` tells how far above the target a value's result is, none for a value
    /// that has no result.
    fn run(&self, mut off: impl FnMut(i64) -> Result<Option<f64>>) -> Result<Found> {
        let mut tried: Vec<Try> = Vec::new();
        // Of the two values on both sides of the target, the one that stayed when the other moved, and
        // how much its distance counts: an end that stays makes the search creep.
        let mut stayed: (Option<i64>, f64) = (None, 1.0);
        let mut next = Some(self.ends[0]);
        while let Some(k) = next.filter(|_| tried.len() < MAX_TRIES) {
            let result = off(k)?;
            tried.push((k, result));
            if result.is_some_and(|off| off.abs() <= self.tolerance) {
                break;
            }
            next = if tried.len() == 1 { Some(self.ends[1]) } else { self.next(&tried, &mut stayed) };
        }
        let best = best(&tried);
        let neighbours = between(&tried).is_some_and(|(a, b)| b.0 - a.0 == 1);
        let limit = if neighbours { self.nearest } else { self.tolerance };
        Ok(Found { best, reached: best.and_then(|at| tried[at].1).is_some_and(|off| off.abs() <= limit) })
    }

    /// The value to try after `tried`, none when the search is over.
    fn next(&self, tried: &[Try], stayed: &mut (Option<i64>, f64)) -> Option<i64> {
        let Some((a, b)) = between(tried) else { return self.other_side(tried) };
        if b.0 - a.0 <= 1 {
            return None;
        }
        // On the line between the two; the end that stayed again counts half as much as before.
        let last = tried.last()?.0;
        let kept = if last == a.0 { b.0 } else { a.0 };
        *stayed = if stayed.0 == Some(kept) { (Some(kept), stayed.1 * 0.5) } else { (Some(kept), 1.0) };
        let weight = |end: (i64, f64)| end.1.abs() * if end.0 == kept { stayed.1 } else { 1.0 };
        let share = weight(a) / (weight(a) + weight(b));
        let at = a.0 + ((b.0 - a.0) as f64 * share).round() as i64;
        Some(at.clamp(a.0 + 1, b.0 - 1))
    }

    /// Where a value on the other side of the target may be: between the best value and one beside it
    /// that fails, then in any eighth of the range not looked at, then on both sides of the best value,
    /// where the results may come to their highest or lowest.
    fn other_side(&self, tried: &[Try]) -> Option<i64> {
        let range = self.ends[1] - self.ends[0];
        let best = best(tried).map(|at| tried[at].0);
        let mut sorted = tried.to_vec();
        sorted.sort_unstable_by_key(|(k, _)| *k);
        // The widest gap of more than one part in `parts` of the range that `wanted` takes.
        let widest = |parts: i64, wanted: &dyn Fn(Try, Try) -> bool| {
            let gaps = sorted.windows(2).map(|pair| (pair[0], pair[1])).filter(|(a, b)| b.0 - a.0 > 1 && (b.0 - a.0) * parts > range);
            gaps.filter(|(a, b)| wanted(*a, *b)).max_by_key(|(a, b)| b.0 - a.0)
        };
        let beside_best = |a: Try, b: Try| best == Some(a.0) || best == Some(b.0);
        let inside = best.is_some_and(|best| !self.ends.contains(&best));
        let (a, b) = widest(1000, &|a, b| beside_best(a, b) && (a.1.is_none() || b.1.is_none()))
            .or_else(|| widest(8, &|_, _| true))
            .or_else(|| widest(1000, &|a, b| inside && beside_best(a, b)))?;
        Some(a.0 + (b.0 - a.0) / 2)
    }
}

/// The place in `tried` of the value whose result is nearest to the target.
fn best(tried: &[Try]) -> Option<usize> {
    let results = tried.iter().enumerate().filter_map(|(at, (_, off))| Some((at, (*off)?.abs())));
    results.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(at, _)| at)
}

/// The nearest two values with results on both sides of the target, with none tried between them.
fn between(tried: &[Try]) -> Option<((i64, f64), (i64, f64))> {
    let mut sorted = tried.to_vec();
    sorted.sort_unstable_by_key(|(k, _)| *k);
    sorted
        .windows(2)
        .filter_map(|pair| Some(((pair[0].0, pair[0].1?), (pair[1].0, pair[1].1?))))
        .filter(|(a, b)| (a.1 < 0.0) != (b.1 < 0.0))
        .min_by_key(|(a, b)| b.0 - a.0)
}

#[cfg(test)]
#[path = "parameter_goal_tests.rs"]
mod tests;

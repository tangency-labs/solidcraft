//! Estimate Print Weight (`inspect.print_weight`, #36385): roughly what bodies weigh when 3D
//! printed, from their exact volume and area. The Properties window shows the same figure, worked
//! out by [`PrintSettings::mass_g`] from what it measured. Nothing is saved in the design.

use serde_json::Value;

use super::CommandSpec;
use super::inspect::measure_sheet;
use crate::params::{bad, finite, string_list};
use crate::schema::inspect::BodyOutcome;
use crate::schema::print_weight::{
    BodyPrintWeight, DENSITY_MESSAGE, INFILL_MESSAGE, LINE_WIDTH_MESSAGE, PrintWeight, PrintWeightParams, WALLS_MESSAGE, density_ok, infill_ok,
    line_width_ok, walls_ok,
};
use crate::schema::sketch_inspect::SkippedBody;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.print_weight";

const CONTRACT: TypedContract<PrintWeightParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("inspect.print_weight", "Estimate Print Weight", crate::checked!("inspect.print_weight", print_weight))
        .icon("measure")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<PrintWeight>)
        .params(
            "bodies?: [names] (default all), walls?: 0…1000 (default 2), line_width?: mm (default 0.4), infill?: percent, 0…100 (default 20), \
             density?: the filament's, g/cm³ (default 1.24, PLA; the design's materials are not used) → a rough estimate of the printed weight: \
             walls × line_width × the body's exact area is solid, never more than its exact volume, and the rest is filled to infill; supports, \
             brim and waste are not counted. mass_g (all together), the settings used, bodies: [{body, mass_g, solid_mass_g (printed solid)}], \
             skipped: [{body, reason}] (bodies that enclose no volume, are left out of the mass or could not be measured). Read-only",
        )];

/// How a part is printed, as far as its weight goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrintSettings {
    walls: f64,
    line_width: f64,
    infill: f64,
    density: f64,
}

impl Default for PrintSettings {
    /// Two walls of a 0.4 mm nozzle, a fifth filled, in PLA.
    fn default() -> Self {
        PrintSettings { walls: 2.0, line_width: 0.4, infill: 20.0, density: 1.24 }
    }
}

impl PrintSettings {
    /// `walls` lines of `line_width` mm, the inside filled to `infill` percent, in a filament of
    /// `density` g/cm³; or why one of them can't be.
    pub fn new(walls: f64, line_width: f64, infill: f64, density: f64) -> std::result::Result<Self, &'static str> {
        for (ok, message) in [
            (walls_ok(walls), WALLS_MESSAGE),
            (line_width_ok(line_width), LINE_WIDTH_MESSAGE),
            (infill_ok(infill), INFILL_MESSAGE),
            (density_ok(density), DENSITY_MESSAGE),
        ] {
            if !ok {
                return Err(message);
            }
        }
        Ok(PrintSettings { walls, line_width, infill, density })
    }

    pub fn walls(&self) -> f64 {
        self.walls
    }

    /// In mm.
    pub fn line_width(&self) -> f64 {
        self.line_width
    }

    /// In percent.
    pub fn infill(&self) -> f64 {
        self.infill
    }

    /// In g/cm³.
    pub fn density(&self) -> f64 {
        self.density
    }

    /// Roughly what a body of `volume` mm³ and `area` mm² weighs printed, in g. The walls lie
    /// under the whole surface, tops and bottoms too, and count twice where they meet in an edge;
    /// so a part thinner than its walls comes out solid, and one with many edges a little heavy.
    pub fn mass_g(&self, volume: f64, area: f64) -> f64 {
        let shell = (self.walls * self.line_width * area).min(volume);
        (shell + (volume - shell) * self.infill / 100.0) * self.density / 1000.0
    }
}

fn settings(p: &Value) -> Result<PrintSettings> {
    let default = PrintSettings::default();
    let read = |key: &str, default: f64, message: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_f64().and_then(finite).ok_or_else(|| bad(CMD, message)),
    };
    PrintSettings::new(
        read("walls", default.walls, WALLS_MESSAGE)?,
        read("line_width", default.line_width, LINE_WIDTH_MESSAGE)?,
        read("infill", default.infill, INFILL_MESSAGE)?,
        read("density", default.density, DENSITY_MESSAGE)?,
    )
    .map_err(|message| bad(CMD, message))
}

fn print_weight(s: &mut Session, p: &Value) -> Result<Value> {
    let settings = settings(p)?;
    let names = string_list(CMD, p, "bodies")?;
    let definitions = s.model.state();
    // The world state, as Measure reads: each placement of a part is printed once.
    let st = s.world_state()?;
    if let Some(n) = names.iter().find(|n| st.body(n).is_none()) {
        return Err(bad(CMD, super::no_body(n, st.bodies.iter().map(|b| b.name.as_str()))));
    }
    let picked: Vec<_> = st.bodies.iter().filter(|b| names.is_empty() || names.contains(&b.name)).collect();
    let measured = solidcraft_kernel::map_on_threads(&picked, 16, |b| measure_sheet(b, Some(&definitions)));
    let (mut bodies, mut skipped) = (Vec::new(), Vec::new());
    for (b, measured) in picked.iter().zip(measured) {
        let mut skip = |reason: &str| skipped.push(SkippedBody { body: b.name.clone(), reason: reason.to_string() });
        let figures = match measured.map(|m| m.outcome) {
            Some(BodyOutcome::Measured(figures)) => figures,
            Some(BodyOutcome::Failed(failed)) => {
                skip(&failed.error);
                continue;
            }
            None => {
                skip("measuring this body failed");
                continue;
            }
        };
        let Some(volume) = figures.volume_mm3 else {
            skip("it encloses no volume");
            continue;
        };
        if !s.doc.adds_mass(b.definition_name()) {
            skip("it is left out of the mass (body.mass)");
            continue;
        }
        let mass_g = settings.mass_g(volume, figures.area_mm2);
        if !mass_g.is_finite() {
            skip("its measure is not finite");
            continue;
        }
        bodies.push(BodyPrintWeight { body: b.name.clone(), mass_g, solid_mass_g: volume * settings.density / 1000.0 });
    }
    let reply = PrintWeight {
        estimate: true,
        mass_g: bodies.iter().map(|b| b.mass_g).sum::<f64>() + 0.0,
        walls: settings.walls,
        line_width_mm: settings.line_width,
        infill_percent: settings.infill,
        density_g_cm3: settings.density,
        bodies,
        skipped,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(format!("{CMD}: {e}")))
}

#[cfg(test)]
#[path = "../../tests/unit/cmd/print_weight_tests.rs"]
mod tests;

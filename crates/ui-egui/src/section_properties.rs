//! Section readouts share Measure's command results, units and copy controls.
//! No path, temporary member or design edit is needed for a library section.
use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::frame_section_picker::SectionSource;
use crate::tool_form::{Content, Field, Report};
use serde_json::{Value, json};
use solidcraft_engine::Sel;

fn moment_values(app: &SolveApp, host: &mut impl ToolBody, values: [f64; 3], dual: bool) {
    let rows = [("Ixx", "ixx_mm4"), ("Iyy", "iyy_mm4"), ("Ixy", "ixy_mm4")]
        .into_iter()
        .zip(values)
        .map(|((name, key), value)| solidcraft_ui_intent::form::Readout {
            key: key.to_owned(),
            name: name.to_owned(),
            value: crate::prefs::show_mm(app, value, 4),
            secondary: dual.then(|| crate::prefs::show_measure_secondary(app, value, 4)),
            copy_text: crate::prefs::show_measure(app, value, 4, dual),
            copy: true,
            ..Default::default()
        })
        .collect();
    let (mut chosen, mut hovered, mut acted) = (None, None, None);
    render(
        host,
        [Field::accessory(
            "measure_area_moment_values",
            crate::tool_form::Accessory::Readouts {
                namespace: "measure_moment",
                secondary_label: dual.then(|| match crate::prefs::dual_measure_unit(app) {
                    "mm" => tr!("unit.mm.short"),
                    _ => tr!("unit.inch.short"),
                }),
                wrapped: false,
                rows,
                chosen: &mut chosen,
                hovered: &mut hovered,
                acted: &mut acted,
            },
        )],
    );
    render(host, [Field::hint("section_product", tr!(app, "section_properties.product"))]);
}

fn measured_axes(app: &SolveApp, host: &mut impl ToolBody, moments: &Value) {
    let triple = |key: &str, show: &dyn Fn(f64) -> String| {
        moments[key].as_array().into_iter().flatten().filter_map(Value::as_f64).map(show).collect::<Vec<_>>().join(", ")
    };
    // A direction's part that is only rounding reads as 0, never as -0.
    let direction = |v: f64| format!("{:.4}", if v.abs() < 5e-5 { 0.0 } else { v });
    let lines = [
        ("centroid", tr!("measure.area_centroid"), triple("centroid", &|v| crate::prefs::show_mm(app, v, 1))),
        ("x_axis", tr!("measure.area_x_axis"), triple("x_axis", &direction)),
        ("y_axis", tr!("measure.area_y_axis"), triple("y_axis", &direction)),
    ]
    .map(|(key, name, value)| Report::line(&format!("measure_area_{key}"), format!("{name}  {value}")));
    render(host, [Field::content("measure_area_axes", Content::Report(&lines))]);
}

/// A blank entry permits an assigned material. A malformed override must never
/// silently switch back to that material or to the previous valid number.
fn density(app: &SolveApp, host: &mut impl ToolBody, text: &mut String, material: Option<&str>) -> Option<f64> {
    render(host, [Field::text("section_density", tr!(app, "section_properties.density"), text, "").target("section:density")]);
    if text.trim().is_empty() {
        let name = material?;
        let rho = app.session.doc.material_density(name)? * 1000.0;
        let source = format!("{name} · {rho} kg/m³");
        render(host, [Field::hint("section_material", &source)]);
        return Some(rho);
    }
    let rho = crate::ui_kit::parse_number(text).filter(|v| *v > 0.0 && *v <= 1e6);
    if rho.is_none() {
        render(host, [Field::warning("section_density_error", tr!(app, "section_properties.invalid_density"))]);
    }
    rho
}

fn mass(app: &SolveApp, host: &mut impl ToolBody, value: Option<f64>) {
    let line = match value.filter(|v| v.is_finite() && *v > 0.0) {
        Some(kg) => format!("{}  {kg:.6} kg/m", tr!(app, "section_properties.mass")),
        None => tr!(app, "section_properties.no_mass").to_owned(),
    };
    render(host, [Field::hint("section_mass", &line)]);
}

fn single_area(result: &Value) -> Option<f64> {
    let [item] = result["items"].as_array()?.as_slice() else { return None };
    item["area_mm2"].as_f64().filter(|v| *v > 0.0)
}

fn measured_mass(app: &SolveApp, host: &mut impl ToolBody, area: f64, text: &mut String, material: Option<&str>) {
    let rho = density(app, host, text, material);
    // Measure returns mm². One metre of the section has area × 10⁻⁶ m³ of material.
    mass(app, host, rho.map(|r| area * 1e-6 * r));
}

/// Keep the existing face disclosure, including a reference line that sets X.
/// Return whether the viewport should show the reported centroidal axes.
pub(crate) fn measure(app: &SolveApp, host: &mut impl ToolBody, result: &Value, picks: &[Sel], dual: bool, text: &mut String) -> bool {
    let moments = &result["area_moments"];
    let region = matches!(picks, [Sel::Profile { .. }]);
    if !moments.is_object() && !region {
        if picks.iter().any(|p| matches!(p, Sel::Profile { .. } | Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. }))
            && host.expanded("measure_section", tr!(app, "section_properties.title"), false)
        {
            render(host, [Field::hint("section_pick", tr!(app, "section_properties.select"))]);
        }
        return false;
    }
    let (id, label) =
        if region { ("measure_section", tr!(app, "section_properties.title")) } else { ("measure_area_moments", tr!("measure.area_moments")) };
    if !host.expanded(id, label, false) {
        return false;
    }
    let values = ["ixx_mm4", "iyy_mm4", "ixy_mm4"].map(|key| moments[key].as_f64());
    if let [Some(xx), Some(yy), Some(xy)] = values {
        moment_values(app, host, [xx, yy, xy], dual);
        measured_axes(app, host, moments);
    } else {
        render(host, [Field::hint("section_missing", tr!(app, "section_properties.no_moments"))]);
    }
    let (area, body) = match picks {
        [Sel::Face { body, .. }] | [Sel::Face { body, .. }, Sel::Edge { .. }] => (result["items"][0]["area_mm2"].as_f64(), Some(body)),
        [Sel::Edge { .. }, Sel::Face { body, .. }] => (result["items"][1]["area_mm2"].as_f64(), Some(body)),
        _ => (single_area(result), None),
    };
    if let Some(area) = area.filter(|v| *v > 0.0) {
        let material = body.and_then(|name| {
            let world = crate::open_meshing::session_world(&app.session);
            app.session.doc.resolved_body_material(world.body(name)?.definition_name())
        });
        measured_mass(app, host, area, text, material);
    }
    values.iter().all(Option::is_some)
}

#[derive(Clone, Debug, PartialEq)]
enum Input {
    Library(Value),
    Region(Sel),
}

#[derive(Clone, Debug)]
struct Cached {
    design: (String, usize, u64),
    input: Input,
    reply: Option<Value>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ProfileReadout {
    density: String,
    cached: Option<Box<Cached>>,
    pub(crate) axes: bool,
}

impl ProfileReadout {
    /// Neither a path nor beam length is part of the query. Cache failures too,
    /// so a partially typed dimension doesn't rerun a command every frame.
    fn query(&mut self, app: &SolveApp, input: Input) -> Option<&Value> {
        let design = crate::dialogs::measured_design(&app.session);
        if !self.cached.as_ref().is_some_and(|c| c.design == design && c.input == input) {
            let reply = match &input {
                Input::Library(params) => app.session.scratch().execute("frame.profile.properties", params).ok(),
                Input::Region(pick) => Some(app.session.measure_items(std::slice::from_ref(pick))),
            };
            self.cached = Some(Box::new(Cached { design, input, reply }));
        }
        self.cached.as_ref()?.reply.as_ref()
    }

    pub(crate) fn rows(&mut self, app: &SolveApp, host: &mut impl ToolBody, source: SectionSource, profile: Option<Value>, picks: &[Sel]) {
        if source == SectionSource::Sketch {
            let area = match picks {
                [pick @ Sel::Profile { .. }] => self.query(app, Input::Region(pick.clone())).and_then(single_area),
                _ => None,
            };
            let Some(area) = area else {
                render(host, [Field::hint("section_pick", tr!(app, "section_properties.select"))]);
                return;
            };
            render(
                host,
                [
                    Field::value("section_area", tr!(app, "Area"), &crate::prefs::show_mm(app, area, 2)),
                    Field::hint("section_missing", tr!(app, "section_properties.no_moments")),
                ],
            );
            measured_mass(app, host, area, &mut self.density, None);
            return;
        }
        let rho = density(app, host, &mut self.density, None);
        let mut params = json!({"profile": profile});
        if let Some(value) = rho {
            params["density"] = json!(value);
        }
        let Some(reply) = self.query(app, Input::Library(params)) else {
            render(host, [Field::warning("section_invalid", tr!(app, "section_properties.invalid_profile"))]);
            return;
        };
        let values = ["area", "ixx", "iyy", "ixy"].map(|key| reply[key].as_f64());
        let ([Some(area), Some(xx), Some(yy), Some(xy)], Ok([x, y])) = (values, serde_json::from_value::<[f64; 2]>(reply["centroid"].clone())) else {
            render(host, [Field::warning("section_invalid", tr!(app, "section_properties.invalid_profile"))]);
            return;
        };
        let mm = |v| crate::prefs::show_mm(app, v, 1);
        let lines = [
            Report::line("section_area", format!("{}  {}", tr!(app, "Area"), crate::prefs::show_mm(app, area, 2))),
            Report::line("section_centroid", format!("{}  X {}, Y {}", tr!(app, "measure.area_centroid"), mm(x), mm(y))),
        ];
        render(host, [Field::content("section_geometry", Content::Report(&lines)), Field::hint("section_axes", tr!(app, "section_properties.axes"))]);
        moment_values(app, host, [xx, yy, xy], false);
        mass(app, host, reply["mass_per_m"].as_f64());
        self.axes = true;
    }
}

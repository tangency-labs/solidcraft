//! Surface analyses: zebra stripes, draft, overhang and curvature map shading of the model's faces.
//! View state only: no geometry changes and no undo step. The view analyses (these shadings,
//! continuity seams, isocurves and curvature combs) are one group: one at a time is on, and
//! `inspect.analysis` says which or turns it off.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_feature_fabrication::overhang::{Settings, report_body};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use crate::params::{bad, bool_, direction3, num, num_any, str_, vec3};
use crate::schema::{TypedContract, output_schema_for, surface_analysis as contract};
use crate::{ContinuityOpen, ContinuitySeam, ContinuityUnmeasured, Result, Session, SurfaceAnalysis, kernel, status_details};

const ZEBRA: TypedContract<contract::ZebraParams> = TypedContract::new();
const DRAFT: TypedContract<contract::DraftParams> = TypedContract::new();
const OVERHANG: TypedContract<contract::OverhangParams> = TypedContract::new();
const OVERHANG_REPORT: TypedContract<contract::OverhangReportParams> = TypedContract::new();
const OVERHANG_COMMAND: &str = "inspect.overhang";
const OVERHANG_REPORT_COMMAND: &str = "inspect.overhang.report";
const MAX_OVERHANG_FACES: usize = 10_000;
const ENVIRONMENT: TypedContract<contract::EnvironmentParams> = TypedContract::new();
const ACCESSIBILITY: TypedContract<contract::AccessibilityParams> = TypedContract::new();
const CURVATURE: TypedContract<contract::CurvatureParams> = TypedContract::new();
const THICKNESS: TypedContract<contract::ThicknessParams> = TypedContract::new();
const CONTINUITY: TypedContract<contract::ContinuityParams> = TypedContract::new();
/// Most edges one call may pick, and most bodies one call may analyse at once.
const MAX_PICKS: usize = 512;
const MAX_BODIES: usize = 64;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.zebra", "Zebra Analysis", crate::checked!("inspect.zebra", zebra))
        .contract(&ZEBRA)
        .output(output_schema_for::<contract::AnalysisResult>)
        .at("SKETCH", "INSPECT")
        .icon("zebra")
        .noundo()
        .params(
            "stripes?: number across the view (default 12); pattern?: reflection (default: light bars mirrored to the viewer, so the stripes move \
             over the model as the view turns) or isophote (bands of equal angle to the light, which stay where they are on the model); \
             light?: {direction: X, Y, Z or [x,y,z]} for isophote only (default +Z); clear?: true turns the analysis off",
        ),
    CommandSpec::new("inspect.draft", "Draft Analysis", crate::checked!("inspect.draft", draft))
        .contract(&DRAFT)
        .output(output_schema_for::<contract::AnalysisResult>)
        .at("SKETCH", "INSPECT")
        .icon("draft_analysis")
        .noundo()
        .params("pull?: [x,y,z] direction (default Z); angle?: degrees (default 1); clear?: true turns the analysis off"),
    CommandSpec::new(OVERHANG_COMMAND, "Overhang Analysis", crate::checked!("inspect.overhang", overhang))
        .contract(&OVERHANG)
        .output(output_schema_for::<contract::AnalysisResult>)
        .at("SKETCH", "INSPECT")
        .icon("overhang_analysis")
        .noundo()
        .params(
            "direction?: X, Y, Z or [x,y,z] build direction (default +Z); angle?: limit in degrees from vertical, 0…90 (default 45); \
             angle_tolerance_deg?: degrees added to the limit (default 0, capped with the limit at 90); clear?: true turns the analysis off",
        ),
    CommandSpec::new(OVERHANG_REPORT_COMMAND, "Measure Overhangs", crate::checked!("inspect.overhang.report", overhang_report))
        .contract(&OVERHANG_REPORT)
        .output(output_schema_for::<contract::OverhangReport>)
        .icon("measure")
        .noundo()
        .read_only()
        .params(
            "body?: a placed body name (default visible bodies); direction?: X, Y, Z or [x,y,z] (default +Z); angle?: degrees from vertical (default 45); \
             angle_tolerance_deg?: degrees added to the limit (default 0, capped with the limit at 90). Measures overhangs above the lowest point of the chosen scope, \
             as numerical estimates from trimmed B-rep faces. Returns the area, steepest angle and its location, and lowest location for each measured face; \
             totals cover the measured faces. Check complete and unchecked to find geometry the report could not measure.",
        ),
    CommandSpec::new("inspect.environment_map", "Environment Map Analysis", crate::checked!("inspect.environment_map", environment))
        .contract(&ENVIRONMENT)
        .output(output_schema_for::<contract::AnalysisResult>)
        .at("SKETCH", "INSPECT")
        .icon("environment_map")
        .noundo()
        .params("clear?: true turns the analysis off"),
    CommandSpec::new("inspect.accessibility", "Accessibility Analysis", crate::checked!("inspect.accessibility", accessibility))
        .contract(&ACCESSIBILITY)
        .output(output_schema_for::<contract::AnalysisResult>)
        .at("SKETCH", "INSPECT")
        .icon("accessibility")
        .noundo()
        .params("direction?: [x,y,z] the tool comes from (default Z, from above); clear?: true turns the analysis off"),
    CommandSpec::new("inspect.curvature_map", "Curvature Map Analysis", crate::checked!("inspect.curvature_map", curvature_map))
        .contract(&CURVATURE)
        .output(output_schema_for::<contract::AnalysisResult>)
        .at("SKETCH", "INSPECT")
        .icon("curvature_map")
        .noundo()
        .params("radius?: mm shown red (default: a tenth of the model's size); clear?: true turns the analysis off"),
    CommandSpec::new("inspect.thickness", "Thickness Analysis", crate::checked!("inspect.thickness", thickness))
        .contract(&THICKNESS)
        .output(output_schema_for::<contract::ThicknessResult>)
        .at("SKETCH", "INSPECT")
        .icon("shell")
        .noundo()
        .params(
            "min?: the thinnest wall wanted, a length (default 1 mm); points thinner than `min` are clipped to hatched black; \
             max?: the thickest wall wanted, a length (default none; without it, dark blue starts at twice `min` and thicker \
             points are not clipped); when given, points thicker than `max` are clipped to hatched white; method?: `ray` \
             (default, inward normal to opposite face) or `ball` (largest inscribed sphere diameter, for thick spots at \
             junctions and corners); focus?: true draws in-range points in the body's own shading and highlights only \
             clipped out-of-range regions (default false); edge_margin?: a length (default 0) leaving out points within \
             that distance of a sharp convex edge (counted in `near_edge`, not `below_min`, and drawn in the body's own \
             colour); places?: 1 to 256, lists the thin places (`thin_places` of each body: the thinnest point of every face \
             that has points under `min`, with its face name and count, thinnest first; default none); limits given as \
             expressions follow the parameters they name; clear?: true turns the analysis off. \
             Measured on the exact faces within a bounded amount of work (in the desktop app, beside the window; Esc stops \
             it). → complete (false: some points or bodies were not checked, so below_min 0 is no pass; incomplete says \
             which), method, for each body measured/unmeasured/near_edge counts, thinnest and thickest ({thickness, point, \
             face, center? in ball mode}), below_min/above_max counts (null when none were measured), overall thinnest and thickest \
             places, and left_out",
        ),
    CommandSpec::new("inspect.analysis", "View Analysis", crate::checked!("inspect.analysis", analysis))
        .icon("zebra")
        .noundo()
        .doc_only()
        .contract(&ANALYSIS_CONTRACT)
        .output(crate::schema::output_schema_for::<crate::schema::surface_analysis::AnalysisState>)
        .params(
            "off?: true turns the view analysis on now off. → active: the command id of the view analysis on (inspect.zebra, \
             inspect.draft, inspect.overhang, inspect.curvature_map, inspect.environment_map, inspect.accessibility, inspect.thickness, \
             inspect.continuity, inspect.isocurve or inspect.curvature_comb), or null. One is on at a time: turning one on turns the one on before \
             off. Read-only without `off`",
        ),
    CommandSpec::new("inspect.continuity", "Continuity Analysis", crate::checked!("inspect.continuity", continuity))
        .contract(&CONTINUITY)
        .output(output_schema_for::<contract::ContinuityResult>)
        .at("SURFACE", "INSPECT")
        .icon("continuity")
        .noundo()
        .params(
            "body?: name (default: the visible bodies); edges?: [x,y,z] points or {\"index\": i} (default: every edge of the body; \
             a pick must match one body); between?: two surface bodies that are not joined, each its name or \
             {\"body\": name, \"edges\": [picks of its open edges]}: measures the seams where their open edges run along each other \
             within search_mm? (default 0.5); samples?: 3…257 stations along each edge, ends included (default 33); \
             gap_tolerance_mm? (default 0.001), angle_tolerance_deg? (default 1), curvature_tolerance_per_mm? (default 0.01), \
             curvature_change_tolerance_per_mm2? (default 0.001), curvature_change_rate_tolerance_per_mm3? (default 0.0001); \
             add?: true keeps the seams already shaded and adds these (measuring an edge again, or a pair of edges between the same \
             two bodies, replaces it); \
             clear?: true turns the analysis off. → each edge's worst gap (G0), normal angle (G1), curvature jump (G2), \
             jump of the curvature's change across the seam dκ/ds (G3) and of that change's rate d²κ/ds² (G4), from the \
             faces' exact derivatives, as {value, at: [x,y,z], edge_fraction}; its order (g0…g4: the highest every station \
             meets within the tolerances, null where the faces do not meet), its limit (the measure that keeps it from the next \
             order: {order, measure, value, tolerance, at, edge_fraction}; absent at g4), its two faces, its verdict (smooth: g2 or better, \
             curvature_jump, sharp or gap) and a summary; unmeasured_samples counts stations where a face has no derivatives, and \
             unmeasured_edges names edges without any: neither is a failure; the seams are shaded in the viewport. With between: seams (the same values, \
             bodies, edges and edge_fractions the seam runs over) and open: the parts of those edges without a partner, each with \
             length_mm; unmeasured_seams names the edges that run along each other where a face has no derivatives: neither open nor \
             a failure; summary.worst is open while there is an open part, a pair not measured or no seam",
        ),
];

const ANALYSIS_CONTRACT: crate::schema::TypedContract<crate::schema::surface_analysis::AnalysisParams> = crate::schema::TypedContract::new();

/// The view analyses, by the command that turns each on: the shadings, the continuity seams, the
/// isocurves and the curvature combs. One at a time is on.
impl Session {
    /// The view analysis on now, by its command id, or `None`.
    pub fn active_analysis(&self) -> Option<&'static str> {
        if let Some(a) = self.analysis {
            Some(a.command())
        } else if self.comb.is_some() {
            Some("inspect.curvature_comb")
        } else if !self.isocurves.is_empty() {
            Some("inspect.isocurve")
        } else if self.continuity_shown() {
            Some("inspect.continuity")
        } else {
            None
        }
    }

    /// Turn every view analysis off but the one command `keep` turns on (`None`: all of them).
    /// Turning one on leaves the others on while the preference to show several is set
    /// ([`Session::single_surface_analysis`]).
    pub fn analyses_off(&mut self, keep: Option<&str>) {
        if keep.is_some() && !self.single_surface_analysis() {
            return;
        }
        if self.analysis.is_some_and(|a| Some(a.command()) != keep) {
            self.analysis = None;
        }
        if keep != Some("inspect.curvature_comb") {
            self.comb = None;
        }
        if keep != Some("inspect.isocurve") {
            self.isocurves.clear();
        }
        if keep != Some("inspect.continuity") {
            self.clear_continuity();
        }
        self.status_analysis_changed(None);
        // Only what is shown: an open feature editor stays valid (#10687).
        self.refresh_display();
    }
}

impl SurfaceAnalysis {
    /// The command that turns this analysis on.
    pub fn command(self) -> &'static str {
        match self {
            SurfaceAnalysis::Zebra { .. } => "inspect.zebra",
            SurfaceAnalysis::Draft { .. } => "inspect.draft",
            SurfaceAnalysis::Overhang { .. } => OVERHANG_COMMAND,
            SurfaceAnalysis::Curvature { .. } => "inspect.curvature_map",
            SurfaceAnalysis::Environment => "inspect.environment_map",
            SurfaceAnalysis::Access { .. } => "inspect.accessibility",
            SurfaceAnalysis::Thickness { .. } => "inspect.thickness",
        }
    }
}

/// `inspect.analysis`: which view analysis is on, and `off` turns it off.
fn analysis(s: &mut Session, p: &Value) -> Result<Value> {
    let off = match p.get("off") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad("inspect.analysis", "`off` must be true or false")),
    };
    if off {
        s.analyses_off(None);
    }
    Ok(json!({"active": s.active_analysis()}))
}

fn environment(s: &mut Session, p: &Value) -> Result<Value> {
    set(s, p, SurfaceAnalysis::Environment)
}

fn set(s: &mut Session, p: &Value, a: SurfaceAnalysis) -> Result<Value> {
    let analysis = turn_on(s, p, a);
    serde_json::to_value(contract::AnalysisResult { analysis, param_warnings: Vec::new() }).map_err(|e| bad("surface analysis", e.to_string()))
}

/// Turn analysis `a` on (`clear: true` in `p`: turn the analysis on now off), and say which is on.
fn turn_on(s: &mut Session, p: &Value, a: SurfaceAnalysis) -> Option<contract::Analysis> {
    if bool_(p, "clear").unwrap_or(false) {
        s.analysis = None;
    } else {
        // In this order: a replaced analysis keeps its status slot.
        s.analysis = Some(a);
        s.analyses_off(Some(a.command()));
    }
    s.status_analysis_changed((!bool_(p, "clear").unwrap_or(false)).then_some(crate::status_items::StatusId::SurfaceAnalysis));
    s.refresh_display();
    let vector = |v: Vec3| [v.x, v.y, v.z];
    s.analysis.map(|a| match a {
        SurfaceAnalysis::Zebra { stripes, light } => {
            let (pattern, light) = contract::ZebraLight::shown(light);
            contract::Analysis::Zebra { stripes, pattern, light }
        }
        SurfaceAnalysis::Draft { pull, angle } => contract::Analysis::Draft { pull: vector(pull), angle },
        SurfaceAnalysis::Overhang { direction, angle, angle_tolerance_deg } => {
            contract::Analysis::Overhang { direction: vector(direction), angle, angle_tolerance_deg }
        }
        SurfaceAnalysis::Curvature { radius } => contract::Analysis::Curvature { radius },
        SurfaceAnalysis::Environment => contract::Analysis::Environment,
        SurfaceAnalysis::Access { dir } => contract::Analysis::Access { dir: vector(dir) },
        SurfaceAnalysis::Thickness { min, max, method, focus, edge_margin } => contract::Analysis::Thickness { min, max, method, focus, edge_margin },
    })
}

fn zebra(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.zebra";
    let stripes = num_any(p, "stripes").unwrap_or(12.0);
    if !(stripes.is_finite() && (1.0..=200.0).contains(&stripes)) {
        return Err(bad(cmd, "`stripes` must be 1…200"));
    }
    // Only these two are read by the contract: the older keys keep their looser reading.
    let lines: contract::ZebraParams = crate::schema::read(cmd, &json!({"pattern": p.get("pattern"), "light": p.get("light")}))?;
    let light = match lines.pattern.unwrap_or_default() {
        contract::ZebraPattern::Isophote => Some(lines.light.map_or(Vec3::Z, |light| light.direction.into())),
        contract::ZebraPattern::Reflection if lines.light.is_some() => {
            return Err(bad(cmd, "`light` needs `pattern`: \"isophote\"; a reflection has no light to place"));
        }
        contract::ZebraPattern::Reflection => None,
    };
    set(s, p, SurfaceAnalysis::Zebra { stripes, light })
}

fn draft(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.draft";
    let pull = match p.get("pull") {
        Some(v) => direction3(v).and_then(Vec3::normalized).ok_or_else(|| bad(cmd, "`pull` must be a non-zero [x,y,z]"))?,
        None => Vec3::Z,
    };
    let angle = num_any(p, "angle").unwrap_or(1.0);
    if !(angle.is_finite() && (0.0..90.0).contains(&angle)) {
        return Err(bad(cmd, "`angle` must be 0…90 degrees"));
    }
    set(s, p, SurfaceAnalysis::Draft { pull, angle })
}

fn overhang(s: &mut Session, p: &Value) -> Result<Value> {
    let request: contract::OverhangParams = crate::schema::read(OVERHANG_COMMAND, p)?;
    let Settings { direction, angle_deg, angle_tolerance_deg } =
        overhang_settings(OVERHANG_COMMAND, request.direction, request.angle, request.angle_tolerance_deg)?;
    set(s, p, SurfaceAnalysis::Overhang { direction, angle: angle_deg, angle_tolerance_deg })
}

fn overhang_settings(cmd: &str, direction: Option<crate::schema::AxisDir>, angle: Option<f64>, tolerance: Option<f64>) -> Result<Settings> {
    let angle_deg = angle.unwrap_or(45.0);
    let angle_tolerance_deg = tolerance.unwrap_or(0.0);
    if !(0.0..=90.0).contains(&angle_deg) {
        return Err(bad(cmd, "`angle` must be 0…90 degrees from vertical"));
    }
    if !(0.0..=90.0).contains(&angle_tolerance_deg) {
        return Err(bad(cmd, "`angle_tolerance_deg` must be 0…90 degrees"));
    }
    Ok(Settings { direction: direction.map_or(Vec3::Z, |d| d.0), angle_deg, angle_tolerance_deg })
}

fn overhang_report(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = OVERHANG_REPORT_COMMAND;
    let request: contract::OverhangReportParams = crate::schema::read(cmd, p)?;
    let settings = overhang_settings(cmd, request.direction, request.angle, request.angle_tolerance_deg)?;
    let world = s.world_state()?;
    let bodies: Vec<_> = match request.body.as_deref() {
        Some(name) => vec![world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?],
        None => world.bodies.iter().filter(|b| s.overhang_body_visible(b)).take(MAX_BODIES + 1).collect(),
    };
    if bodies.len() > MAX_BODIES {
        return Err(bad(cmd, format!("at most {MAX_BODIES} visible bodies (pass `body`)")));
    }
    if bodies.iter().map(|b| b.body.face_count()).fold(0, usize::saturating_add) > MAX_OVERHANG_FACES {
        return Err(bad(cmd, format!("at most {MAX_OVERHANG_FACES} faces can be measured at a time")));
    }
    let plate_level_mm = if request.body.is_some() {
        crate::view::overhang_plate_for_bodies(bodies.iter().map(|b| &b.body), settings.direction)
    } else {
        s.overhang_plate_level(settings.direction)
    };
    let mut faces = Vec::new();
    let mut unchecked = Vec::new();
    for b in bodies {
        let unmeasured_body = |reason: String| contract::UncheckedOverhang { body: b.name.clone(), face: None, reason };
        if b.body.is_mesh() {
            unchecked.push(unmeasured_body("mesh body has no trimmed B-rep faces".into()));
            continue;
        }
        let Some(plate_level) = plate_level_mm else {
            unchecked.push(unmeasured_body("could not find the automatic build plate".into()));
            continue;
        };
        let body = match report_body(&b.body, settings, plate_level) {
            Ok(body) => body,
            Err(error) => {
                unchecked.push(unmeasured_body(error.to_string()));
                continue;
            }
        };
        faces.extend(body.faces.into_iter().map(|f| contract::OverhangFace {
            body: b.name.clone(),
            face: f.face,
            area_mm2: f.area_mm2,
            steepest_angle_deg: f.steepest_angle_deg,
            steepest_point_mm: f.steepest_point_mm,
            lowest_point_mm: f.lowest_point_mm,
        }));
        unchecked.extend(body.unchecked_faces.into_iter().map(|face| contract::UncheckedOverhang {
            body: b.name.clone(),
            face: Some(face),
            reason: "could not measure the overhang on the trimmed face".into(),
        }));
    }
    let direction = settings.direction.into();
    let height = |f: &contract::OverhangFace| kernel::affine::distance_along([0.0; 3], direction, f.lowest_point_mm);
    let steepest = faces.iter().max_by(|a, b| a.steepest_angle_deg.total_cmp(&b.steepest_angle_deg));
    let lowest = faces.iter().min_by(|a, b| height(a).total_cmp(&height(b)));
    let report = contract::OverhangReport {
        direction,
        angle_deg: settings.angle_deg,
        angle_tolerance_deg: settings.angle_tolerance_deg,
        effective_angle_deg: settings.effective_angle_deg(),
        plate_level_mm,
        // An empty f64 sum is -0.0, which the report would print as "-0.0"; an area total is never negative.
        total_area_mm2: faces.iter().map(|f| f.area_mm2).sum::<f64>().abs(),
        face_count: faces.len(),
        steepest_angle_deg: steepest.map(|f| f.steepest_angle_deg),
        steepest_point_mm: steepest.map(|f| f.steepest_point_mm),
        lowest_point_mm: lowest.map(|f| f.lowest_point_mm),
        faces,
        complete: unchecked.is_empty(),
        unchecked,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(report).map_err(|e| bad(cmd, e.to_string()))
}

fn accessibility(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = match p.get("direction") {
        Some(v) => direction3(v).and_then(Vec3::normalized).ok_or_else(|| bad("inspect.accessibility", "`direction` must be a non-zero [x,y,z]"))?,
        None => Vec3::Z,
    };
    set(s, p, SurfaceAnalysis::Access { dir })
}

fn curvature_map(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.curvature_map";
    // A number of 1e9 or more is no `num`: it is out of range, not left out.
    let radius = match num(p, "radius").or_else(|| p.get("radius").and_then(Value::as_f64)) {
        Some(r) if r.is_finite() && r > 1e-6 && r < 1e9 => r,
        Some(r) if r.is_finite() && r > 0.0 => return Err(bad(cmd, "`radius` must be between 1e-6 and 1e9 (more than 1e-6, less than 1e9)")),
        Some(_) => return Err(bad(cmd, "`radius` must be positive")),
        None => {
            // The box each body keeps: a pattern copy's mesh, its source's every triangle moved,
            // would be made and kept with the copy just to read its box.
            let st = s.model.state();
            let size = st.bodies.iter().map(|b| b.mesh_bounds().diagonal()).fold(0.0_f64, f64::max);
            if size > 0.0 { size / 10.0 } else { 10.0 }
        }
    };
    set(s, p, SurfaceAnalysis::Curvature { radius })
}

/// What a Thickness analysis did not check, a sentence for each reason (#36377): bodies it checked
/// at only some of their points (its work was spent, or a point such as a cone's tip gives none), those it has no numbers for, those past the most one call
/// measures and those still being measured. Empty when it checked every shown body whole.
fn thickness_incomplete(bodies: &[contract::BodyThickness], left_out: &[String], measuring: &[String]) -> Vec<String> {
    /// The most bodies one sentence names.
    const NAMED: usize = 8;
    let named = |names: &[&str]| {
        let more = names.len().saturating_sub(NAMED);
        let first = names.iter().take(NAMED).copied().collect::<Vec<_>>().join(", ");
        if more > 0 { format!("{first} and {more} more") } else { first }
    };
    let mut out = Vec::new();
    for (spent, advice) in [
        (true, " (check a piece of the body at a time)"),
        (false, "; they lie on a sharp edge or a tip: give `edge_margin`, such as 0.5 mm, to leave those out"),
    ] {
        let partly: Vec<&contract::BodyThickness> =
            bodies.iter().filter(|b| b.skipped.is_none() && b.not_measured.is_some() == spent && (spent || b.unmeasured > 0)).collect();
        if partly.is_empty() {
            continue;
        }
        let (measured, not): (usize, usize) = partly.iter().fold((0, 0), |(m, n), b| (m + b.measured, n + b.unmeasured));
        out.push(format!(
            "{not} of {} points were not measured on {}: a thin wall there is not in `below_min` or `thinnest`{advice}",
            measured + not,
            named(&partly.iter().map(|b| b.body.as_str()).collect::<Vec<_>>())
        ));
    }
    let skipped: Vec<&str> = bodies.iter().filter(|b| b.skipped.is_some()).map(|b| b.body.as_str()).collect();
    if !skipped.is_empty() {
        out.push(format!("nothing was measured on {} (`skipped` says why)", named(&skipped)));
    }
    for (names, why) in [(left_out, "past the bodies one call measures"), (measuring, "still being measured: run the command again")] {
        if !names.is_empty() {
            out.push(format!("{}: {why}", named(&names.iter().map(String::as_str).collect::<Vec<_>>())));
        }
    }
    out
}

/// `inspect.thickness`: shade each shown solid body by the thickness of material behind its
/// faces, and say where it is thinnest and thickest. Each thickness is measured on the body's
/// exact faces, at points of its display mesh ([`Session::thickness_map`]), within a bounded
/// amount of work ([`ThicknessBudget`]). View state only, as the other analyses are.
///
/// On the window's thread (the desktop app, [`crate::mark_window_thread`]) nothing is measured
/// here: the bodies not measured yet are named in `measuring`, and the app measures them on a
/// worker ([`Session::start_thickness_job`]), colouring each as it is done.
fn thickness(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.thickness";
    if bool_(p, "clear").unwrap_or(false) {
        s.thickness_limits = [None, None, None];
        let analysis = turn_on(
            s,
            p,
            SurfaceAnalysis::Thickness { min: DEFAULT_THICKNESS, max: None, method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 },
        );
        let result = contract::ThicknessResult {
            complete: None,
            incomplete: Vec::new(),
            analysis,
            method: crate::ThicknessMethod::Ray,
            bodies: Vec::new(),
            left_out: Vec::new(),
            measuring: Vec::new(),
            thinnest: None,
            thickest: None,
            param_warnings: Vec::new(),
        };
        return serde_json::to_value(result).map_err(|e| bad(cmd, e.to_string()));
    }
    let min = match p.get("min") {
        None | Some(Value::Null) => DEFAULT_THICKNESS,
        Some(_) => length_mm(s, p, "min", cmd)?,
    };
    let max = match p.get("max") {
        None | Some(Value::Null) => None,
        Some(_) => Some(length_mm(s, p, "max", cmd)?),
    };
    let method = match p.get("method") {
        None | Some(Value::Null) => crate::ThicknessMethod::Ray,
        Some(Value::String(m)) if m == "ray" => crate::ThicknessMethod::Ray,
        Some(Value::String(m)) if m == "ball" => crate::ThicknessMethod::Ball,
        Some(_) => return Err(bad(cmd, "`method` must be `ray` or `ball`")),
    };
    let focus = match p.get("focus") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`focus` must be true or false")),
    };
    let edge_margin = match p.get("edge_margin") {
        None | Some(Value::Null) => 0.0,
        Some(_) => length_mm(s, p, "edge_margin", cmd)?,
    };
    let places = match p.get("places") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_THIN_PLACES).contains(n))
            .ok_or_else(|| bad(cmd, format!("`places` must be a whole number from 1 to {MAX_THIN_PLACES}")))?,
    };
    if !(min > 0.0 && min < MAX_THICKNESS) {
        return Err(bad(cmd, format!("`min` must be more than 0 and less than {MAX_THICKNESS} mm")));
    }
    if let Some(max) = max
        && !(max > min && max < MAX_THICKNESS)
    {
        return Err(bad(cmd, format!("`max` must be more than `min` and less than {MAX_THICKNESS} mm")));
    }
    if !(0.0..MAX_THICKNESS).contains(&edge_margin) {
        return Err(bad(cmd, format!("`edge_margin` must be at least 0 and less than {MAX_THICKNESS} mm")));
    }
    // A measurement stopped before it was done (Esc) is measured again when asked for again,
    // and one a stopped worker keeps after this no longer stands for a measurement.
    s.thickness_request += 1;
    s.thickness.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|m| !m.stopped);
    // The bodies as the view shows them: a moved occurrence's where it stands.
    let st = s.world_state()?;
    // An expression is kept, so the limit follows the parameters it names ([`Session::follow_thickness_limits`]).
    let text = |key: &str| p.get(key).and_then(Value::as_str).map(str::to_string);
    s.thickness_limits = [text("min"), text("max"), text("edge_margin")];
    let analysis = turn_on(s, p, SurfaceAnalysis::Thickness { min, max, method, focus, edge_margin });
    let shown = s.thickness_bodies(&st);
    let left_out: Vec<String> = shown.iter().skip(MAX_BODIES).map(|b| b.name.clone()).collect();
    let measured: Vec<&solidcraft_doc::ModelBody> = shown.iter().copied().take(MAX_BODIES).collect();
    let window = crate::on_window_thread();
    let shares = if window { Vec::new() } else { thickness_shares(&measured, method, edge_margin) };
    let mut bodies = Vec::new();
    let mut measuring = Vec::new();
    for (k, b) in measured.iter().enumerate() {
        let budget = shares.get(k).copied().unwrap_or_else(|| ThicknessBudget::share(1));
        // A body with nothing to measure (not a closed solid) says so at once, on any thread.
        let map = if window && measurable(b) { s.thickness_kept(b) } else { Some(s.thickness_map_within(b, budget)) };
        match map {
            Some(m) => {
                // The faces' names are worked out only when the places are asked for and a point is thin.
                let thin = places > 0 && m.thickness.iter().any(|t| t.is_finite() && *t < min);
                let names = if thin { solidcraft_doc::naming::face_names(b) } else { Default::default() };
                bodies.push(body_thickness(&m, min, max, places, &names));
            }
            None => measuring.push(b.name.clone()),
        }
    }
    let thinnest = bodies
        .iter()
        .filter_map(|b| b.thinnest.as_ref().map(|t| (b, t)))
        .min_by(|(_, a), (_, b)| a.thickness.total_cmp(&b.thickness))
        .map(|(b, t)| contract::BodyPlace { body: b.body.clone(), thickness: t.thickness, point: t.point, face: t.face, center: t.center });
    let thickest = bodies
        .iter()
        .filter_map(|b| b.thickest.as_ref().map(|t| (b, t)))
        .max_by(|(_, a), (_, b)| a.thickness.total_cmp(&b.thickness))
        .map(|(b, t)| contract::BodyPlace { body: b.body.clone(), thickness: t.thickness, point: t.point, face: t.face, center: t.center });
    let incomplete = thickness_incomplete(&bodies, &left_out, &measuring);
    let result = contract::ThicknessResult {
        complete: Some(incomplete.is_empty()),
        incomplete,
        analysis,
        method,
        bodies,
        left_out,
        measuring,
        thinnest,
        thickest,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(result).map_err(|e| bad(cmd, e.to_string()))
}

/// Most thin places `inspect.thickness` lists for one body.
const MAX_THIN_PLACES: usize = 256;
/// The thinnest wall a Thickness analysis looks for when none is given (mm).
const DEFAULT_THICKNESS: f64 = 1.0;
/// Thicknesses a Thickness analysis takes stay under this (mm): far past any real part.
const MAX_THICKNESS: f64 = 1.0e6;
/// Most display mesh points a Thickness analysis looks at on one body: a body with more is left
/// unmeasured, saying so.
const MAX_THICKNESS_POINTS: usize = 400_000;
/// The work one Thickness analysis does at most, over all the bodies it measures, so it answers
/// in about a second on ordinary parts and never grinds through a large design: the points it
/// cannot afford are left unmeasured, and the result says how many and why.
///
/// Closed-form rays ([`solidcraft_kernel::query::Query::ray_known`]), counted as the faces they
/// are tested against (each ray is tested against every face of its body) plus
/// [`THICKNESS_RAY_COST`] for the ray itself. About a microsecond each.
pub(crate) const THICKNESS_FACE_TESTS: usize = 1_000_000;
/// What a closed-form ray costs beyond its face tests, in face tests: placing its meetings on
/// their faces and telling a ray along a face from one that meets it.
const THICKNESS_RAY_COST: usize = 256;
/// Rays fired with the kernel's general ray fire (about ten milliseconds each, after the body's
/// ray fire is first made ready): those whose ray may meet a face the closed form cannot answer
/// for (a torus, a spline, a blend).
pub(crate) const THICKNESS_GENERAL_RAYS: usize = 96;
/// Rays measured by every hit along them (tens of milliseconds each): those whose general ray
/// would start on the surface.
pub(crate) const THICKNESS_SLOW_RAYS: usize = 16;
/// Fewest closed-form rays tried on a body before it is taken as one whose every ray meets a face
/// the closed form cannot answer for (a body with a blend): when all of these did, the rest go
/// straight to the general ray fire, whose share decides how many are measured. A body with more
/// faces has one ray tried from each, up to a [`THICKNESS_BATCH`]: its first faces can all be
/// splines, with flat and round walls after them (#36377).
const THICKNESS_PROBE_RAYS: usize = 16;
/// Points whose way into the material is worked out at once, before they are measured.
const THICKNESS_BATCH: usize = 256;
/// Maximum shrinking-ball iterations per point before the point is counted as unsettled.
const MAX_BALL_ITERS: usize = 32;
/// Dihedral angle threshold (5 degrees) past which an outward edge counts as a sharp convex edge
/// for `edge_margin` exclusion.
const SHARP_CONVEX_ANGLE_RAD: f64 = 5.0 * std::f64::consts::PI / 180.0;
/// Geometric crease threshold (~0.06 degrees) past which an outward edge admits no positive
/// tangent inscribed sphere strictly on the edge vertex.
const CONVEX_CREASE_ANGLE_RAD: f64 = 1e-3;
/// Most threads a Thickness analysis measures its bodies on beside the window.
#[cfg(not(target_arch = "wasm32"))]
const MAX_THICKNESS_WORKERS: usize = 4;

/// One body's share of a Thickness analysis's work ([`THICKNESS_FACE_TESTS`],
/// [`THICKNESS_GENERAL_RAYS`], [`THICKNESS_SLOW_RAYS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ThicknessBudget {
    pub(crate) face_tests: usize,
    pub(crate) general_rays: usize,
    pub(crate) slow_rays: usize,
}

impl ThicknessBudget {
    /// One body's share when the analysis measures `bodies` solid bodies: an even split. Over
    /// all of them it never passes the analysis's own.
    #[must_use]
    pub(crate) fn share(bodies: usize) -> ThicknessBudget {
        let n = bodies.max(1);
        ThicknessBudget { face_tests: THICKNESS_FACE_TESTS / n, general_rays: THICKNESS_GENERAL_RAYS / n, slow_rays: THICKNESS_SLOW_RAYS / n }
    }

    /// The shares of bodies whose closed-form rays would cost `needs` each to measure every
    /// point: a body needing less than an even split takes what it needs, and what it leaves is
    /// split over the others, so a few large bodies are not starved by many small ones. The
    /// general and slow rays are split evenly. Over all of them it never passes the analysis's
    /// own.
    #[must_use]
    pub(crate) fn shares(needs: &[usize]) -> Vec<ThicknessBudget> {
        let even = ThicknessBudget::share(needs.len());
        let mut order: Vec<usize> = (0..needs.len()).collect();
        order.sort_by_key(|&k| needs.get(k).copied().unwrap_or(0));
        let mut face_tests = vec![0; needs.len()];
        let mut left = THICKNESS_FACE_TESTS;
        for (taken, &k) in order.iter().enumerate() {
            let fair = left / (needs.len() - taken);
            let take = needs.get(k).copied().unwrap_or(0).min(fair);
            if let Some(slot) = face_tests.get_mut(k) {
                *slot = take;
            }
            left -= take;
        }
        face_tests.into_iter().map(|face_tests| ThicknessBudget { face_tests, ..even }).collect()
    }
}

#[cfg(test)]
thread_local! {
    /// Bodies [`thickness_shares`] has read on this thread: the work a test counts.
    static SHARED_BODIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How often a ray of body `b` may be asked in closed form: twice where the body has a face the
/// closed form cannot answer for (the second time only up to the wall found), else once.
fn closed_form_queries(b: &solidcraft_doc::ModelBody) -> usize {
    use solidcraft_kernel::FaceKind;
    let known = |k: &FaceKind| {
        matches!(k, FaceKind::Plane | FaceKind::PlaneThrough | FaceKind::Cylinder | FaceKind::Cone | FaceKind::Sphere | FaceKind::BallPatch)
    };
    if solidcraft_kernel::face_kinds(&b.body).iter().all(known) { 1 } else { 2 }
}

/// The share of a Thickness analysis's work each of `bodies` (the ones it measures) may do ([`ThicknessBudget::shares`]): a body that is not a closed solid needs
/// none.
fn thickness_shares(bodies: &[&solidcraft_doc::ModelBody], method: crate::ThicknessMethod, edge_margin: f64) -> Vec<ThicknessBudget> {
    #[cfg(test)]
    SHARED_BODIES.with(|n| n.set(n.get() + bodies.len()));
    let needs: Vec<usize> = bodies
        .iter()
        .map(|b| {
            if !measurable(b) {
                return 0;
            }
            let faces = b.body.face_count();
            let added = MAX_BALL_SUBDIV_VERTS.max(faces);
            let closed = closed_form_queries(b) * (faces + THICKNESS_RAY_COST);
            match method {
                crate::ThicknessMethod::Ray => {
                    let pts = if edge_margin > 0.0 {
                        b.mesh().positions.len().saturating_add(added).min(MAX_THICKNESS_POINTS)
                    } else {
                        b.mesh().positions.len()
                    };
                    pts.saturating_mul(closed)
                }
                crate::ThicknessMethod::Ball => {
                    // Rolling-ball mode subdivides coarse planar faces by up to
                    // `MAX_BALL_SUBDIV_VERTS` (at least one vertex per face) and runs several
                    // closed-form shrinking-ball steps per point.
                    let pts = b.mesh().positions.len().saturating_add(added).min(MAX_THICKNESS_POINTS);
                    pts.saturating_mul(closed + 6 * (faces + 64))
                }
            }
        })
        .collect();
    let solids = needs.iter().filter(|n| **n > 0).count();
    let mut shares = ThicknessBudget::shares(&needs);
    // The rays only solids fire are split over the solids alone.
    let even = ThicknessBudget::share(solids);
    for share in &mut shares {
        share.general_rays = even.general_rays;
        share.slow_rays = even.slow_rays;
    }
    shares
}

/// Length parameter `key` in mm: a number in the design's length unit or an expression.
fn length_mm(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<f64> {
    let e = crate::params::req_expr(cmd, p, key)?;
    expr_mm(s, &e).map_err(|err| bad(cmd, format!("{key}: {err}")))
}

/// Expression `e` as a length in mm, a bare number in the design's length unit.
fn expr_mm(s: &Session, e: &str) -> std::result::Result<f64, String> {
    let typed: solidcraft_doc::Expr = s.doc.with_design_unit(e, solidcraft_doc::expr::Kind::Length).into();
    let v = crate::cmd::features::typed_value(&s.doc, &typed, solidcraft_doc::expr::Kind::Length).map_err(|err| err.to_string())?;
    if v.is_finite() { Ok(v) } else { Err("not a finite length".to_string()) }
}

/// What one body's [`crate::ThicknessMap`] says: how many points were measured, the thinnest and
/// thickest of them, how many are thinner than `min` (and thicker than `max`, each `None` when no
/// points were measured), and why the points not measured were not.
fn body_thickness(m: &crate::ThicknessMap, min: f64, max: Option<f64>, places: usize, names: &[String]) -> contract::BodyThickness {
    let place = |i: usize| {
        let at = m.mesh.positions.get(i).copied().unwrap_or_default();
        contract::ThicknessPlace {
            thickness: m.thickness.get(i).copied().unwrap_or(f64::NAN),
            point: [at.x, at.y, at.z],
            face: m.face.get(i).map_or(0, |f| *f as usize),
            center: m.centers.get(i).copied().flatten(),
        }
    };
    let measured: Vec<(usize, f64)> = m.thickness.iter().copied().enumerate().filter(|(_, t)| t.is_finite()).collect();
    let thinnest = measured.iter().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| place(*i));
    let thickest = measured.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| place(*i));
    // A mesh position no triangle uses is no point of the surface: nothing there to measure.
    let unused = if m.skipped.is_none() && !m.stopped { m.face.iter().filter(|f| **f == u32::MAX).count() } else { 0 };
    let has_measured = !measured.is_empty();
    contract::BodyThickness {
        body: m.body.clone(),
        measured: measured.len(),
        unmeasured: m.thickness.len().saturating_sub(measured.len()).saturating_sub(m.near_edge).saturating_sub(unused),
        near_edge: m.near_edge,
        skipped: m.skipped.map(str::to_string),
        not_measured: m.not_measured(),
        thinnest,
        thickest,
        below_min: has_measured.then(|| measured.iter().filter(|(_, t)| *t < min).count()),
        thin_places: thin_places(m, &measured, min, places, names),
        above_max: max.map(|max| has_measured.then(|| measured.iter().filter(|(_, t)| *t > max).count())),
    }
}

/// The thinnest point of each face that has `measured` points thinner than `min`, thinnest first
/// and at most `places` of them (none when `places` is 0). A wall left thin in two places shows
/// as two entries, which the one thinnest place of the body cannot say.
fn thin_places(m: &crate::ThicknessMap, measured: &[(usize, f64)], min: f64, places: usize, names: &[String]) -> Vec<contract::ThinPlace> {
    if places == 0 {
        return Vec::new();
    }
    // Per face: the index of its thinnest point and how many points are under `min`.
    let mut faces: std::collections::BTreeMap<u32, (usize, f64, usize)> = std::collections::BTreeMap::new();
    for &(i, t) in measured.iter().filter(|(_, t)| *t < min) {
        let Some(&face) = m.face.get(i).filter(|f| **f != u32::MAX) else { continue };
        let entry = faces.entry(face).or_insert((i, t, 0));
        if t < entry.1 {
            entry.0 = i;
            entry.1 = t;
        }
        entry.2 += 1;
    }
    let mut found: Vec<(u32, (usize, f64, usize))> = faces.into_iter().collect();
    found.sort_by(|a, b| a.1.1.total_cmp(&b.1.1).then(a.0.cmp(&b.0)));
    found
        .into_iter()
        .take(places)
        .map(|(face, (i, thickness, points))| {
            let at = m.mesh.positions.get(i).copied().unwrap_or_default();
            contract::ThinPlace {
                face_name: names.get(face as usize).filter(|n| !n.is_empty()).cloned(),
                face: face as usize,
                thickness,
                point: [at.x, at.y, at.z],
                points,
            }
        })
        .collect()
}

impl Session {
    /// Active Thickness analysis measurement settings `(method, edge_margin)`, or the default
    /// `(Ray, 0.0)` when another analysis (or none) is active.
    fn thickness_settings(&self) -> (crate::ThicknessMethod, f64) {
        match self.analysis {
            Some(SurfaceAnalysis::Thickness { method, edge_margin, .. }) => (method, edge_margin),
            _ => (crate::ThicknessMethod::Ray, 0.0),
        }
    }

    /// The shown bodies a Thickness analysis measures, in the model's order.
    pub(crate) fn thickness_bodies<'a>(&self, st: &'a solidcraft_doc::ModelState) -> Vec<&'a solidcraft_doc::ModelBody> {
        st.bodies.iter().filter(|b| self.body_visible(&b.name) && self.display_opacity(&b.name) > 0.0).collect()
    }

    /// What a Thickness analysis measured on body `b`'s display mesh, if it is measured (or being
    /// shown as far as it got): never measures, so the window's thread can ask each frame.
    #[must_use]
    pub fn thickness_kept(&self, b: &solidcraft_doc::ModelBody) -> Option<std::sync::Arc<crate::ThicknessMap>> {
        let mesh = b.mesh();
        let (method, edge_margin) = self.thickness_settings();
        self.thickness
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|m| {
                m.body == b.name
                    && std::ptr::eq(m.source_mesh.as_ptr(), std::sync::Arc::as_ptr(&mesh))
                    && m.method == method
                    && m.edge_margin.to_bits() == edge_margin.to_bits()
                    && !(m.stopped && m.request != self.thickness_request)
            })
            .cloned()
    }

    /// Changes whenever a Thickness analysis's measurement is kept for this session, here or on a
    /// worker: a view that colours by them draws its scene again when it changes.
    #[must_use]
    pub fn thickness_generation(&self) -> u64 {
        self.thickness_kept_count.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The thickness of material behind body `b` at points of its display mesh
    /// ([`crate::ThicknessMap`]): measured when first asked for and kept while that mesh lives,
    /// so the viewport, a picture and `inspect.thickness` read one measurement. Measured here,
    /// within the share of a Thickness analysis over the shown solid bodies; on the window's
    /// thread only what is kept is answered (the app measures on a worker,
    /// [`Session::start_thickness_job`]), and `None` until it is.
    pub fn thickness_map(&self, b: &solidcraft_doc::ModelBody) -> Option<std::sync::Arc<crate::ThicknessMap>> {
        if crate::on_window_thread() {
            return self.thickness_kept(b);
        }
        // What is kept is answered before the share is worked out: `thickness_map_within` hands
        // a kept map back without reading its budget, and the share reads every shown body's
        // faces, which a view asking for each body in turn would do once per body.
        if let Some(m) = self.thickness_kept(b) {
            return Some(m);
        }
        let (method, edge_margin) = self.thickness_settings();
        let budget = self.world_state().ok().and_then(|st| {
            let shown = self.thickness_bodies(&st);
            let k = shown.iter().position(|m| m.name == b.name)?;
            thickness_shares(&shown, method, edge_margin).get(k).copied()
        });
        let budget = budget.unwrap_or_else(|| ThicknessBudget::share(1));
        Some(self.thickness_map_within(b, budget))
    }

    /// [`Session::thickness_map`] measured here, within `budget`.
    fn thickness_map_within(&self, b: &solidcraft_doc::ModelBody, budget: ThicknessBudget) -> std::sync::Arc<crate::ThicknessMap> {
        if let Some(m) = self.thickness_kept(b) {
            return m;
        }
        let (method, edge_margin) = self.thickness_settings();
        let made = std::sync::Arc::new(measure_thickness(b, b.mesh(), budget, method, edge_margin));
        // A cancelled measurement can leave points unmeasured: it is not kept, so the next asks again.
        if solidcraft_doc::progress::cancelled() {
            return made;
        }
        keep_thickness(&Kept { maps: self.thickness.clone(), count: self.thickness_kept_count.clone() }, made.clone());
        made
    }

    /// A Thickness analysis's limits given as expressions follow the parameters they name: after a
    /// refresh each is worked out again from the design as it is now. One that no longer gives a
    /// usable limit (its parameter deleted, a maximum no longer past the minimum) keeps the limit
    /// it had.
    pub(crate) fn follow_thickness_limits(&mut self) {
        let Some(SurfaceAnalysis::Thickness { min, max, method, focus, edge_margin }) = self.analysis else { return };
        if self.thickness_limits.iter().all(Option::is_none) {
            return;
        }
        let now = |text: &Option<String>, was: f64| text.as_deref().map_or(Some(was), |e| expr_mm(self, e).ok());
        let new_min = now(&self.thickness_limits[0], min).filter(|v| *v > 0.0 && *v < MAX_THICKNESS).unwrap_or(min);
        let new_max = match max {
            Some(was) => Some(now(&self.thickness_limits[1], was).filter(|v| *v > new_min && *v < MAX_THICKNESS).unwrap_or(was)),
            None => None,
        };
        let new_margin = now(&self.thickness_limits[2], edge_margin).filter(|v| *v >= 0.0 && *v < MAX_THICKNESS).unwrap_or(edge_margin);
        // Both together, or the pair as it was: a maximum the new minimum passes is not usable.
        let (new_min, new_max) = if new_max.is_some_and(|m| m <= new_min) { (min, max) } else { (new_min, new_max) };
        if (new_min, new_max, new_margin) != (min, max, edge_margin) {
            self.analysis = Some(SurfaceAnalysis::Thickness { min: new_min, max: new_max, method, focus, edge_margin: new_margin });
        }
    }

    /// Whether a Thickness analysis is on and a shown solid body has no measurement yet: what
    /// [`Session::start_thickness_job`] would measure.
    #[must_use]
    pub fn thickness_wanted(&self) -> bool {
        if !matches!(self.analysis, Some(SurfaceAnalysis::Thickness { .. })) {
            return false;
        }
        let Ok(st) = self.world_state() else { return false };
        self.thickness_bodies(&st).iter().any(|b| measurable(b) && self.thickness_kept(b).is_none())
    }

    /// Measure the shown solid bodies a Thickness analysis has no measurement of yet on a worker
    /// thread, so the window keeps drawing: each body's measurement is kept as it is done (the
    /// view colours it at once), and [`ThicknessJob::cancel`] stops the work at its next check,
    /// keeping what it measured. `None` when nothing is wanted ([`Session::thickness_wanted`])
    /// or there is no thread to measure on (the browser, which measures as it draws).
    #[must_use]
    pub fn start_thickness_job(&self) -> Option<ThicknessJob> {
        if !self.thickness_wanted() {
            return None;
        }
        let st = self.world_state().ok()?;
        let (method, edge_margin) = self.thickness_settings();
        // Every shown solid is coloured, past the 64 a report names too; the work is shared
        // over all of them (on the worker: it reads their faces).
        let shown = self.thickness_bodies(&st);
        let all: Vec<String> = shown.iter().map(|b| b.name.clone()).collect();
        let wanted: Vec<String> = shown.iter().filter(|b| measurable(b) && self.thickness_kept(b).is_none()).map(|b| b.name.clone()).collect();
        let kept = Kept { maps: self.thickness.clone(), count: self.thickness_kept_count.clone() };
        ThicknessJob::start(st, all, wanted, self.thickness_request, method, edge_margin, kept)
    }
}

/// Whether something outside `m` itself (the model or an undo step) still holds `m.source_mesh`.
/// When `m.mesh` is the same allocation as `m.source_mesh` (unsubdivided ray map), `m.mesh`
/// accounts for one strong count of its own.
fn source_mesh_alive(m: &crate::ThicknessMap) -> bool {
    let own_ref = usize::from(std::ptr::eq(m.source_mesh.as_ptr(), std::sync::Arc::as_ptr(&m.mesh)));
    m.source_mesh.strong_count() > own_ref
}

/// Keep `made` beside the measurements already kept. A map is kept while something else holds
/// its source mesh (the model or an undo step), bounded to at most one entry per
/// `(body, source_mesh, method)` so changing `edge_margin` replaces the previous margin map
/// while toggling methods or changing `min`/`max`/`focus` keeps reuse.
fn keep_thickness(kept: &Kept, made: std::sync::Arc<crate::ThicknessMap>) {
    let mut maps = kept.maps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    maps.retain(|m| {
        source_mesh_alive(m) && !(m.body == made.body && std::ptr::eq(m.source_mesh.as_ptr(), made.source_mesh.as_ptr()) && m.method == made.method)
    });
    maps.push(made);
    kept.count.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// A session's kept Thickness measurements and how many times one was kept
/// ([`Session::thickness_generation`]), shared with the worker that measures for it.
struct Kept {
    maps: std::sync::Arc<std::sync::Mutex<Vec<std::sync::Arc<crate::ThicknessMap>>>>,
    count: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// Whether body `b` has exact faces with material behind them to measure: a closed solid.
fn measurable(b: &solidcraft_doc::ModelBody) -> bool {
    b.is_closed() && !b.body.is_mesh()
}

/// A Thickness analysis measuring bodies on a worker thread ([`Session::start_thickness_job`]).
#[derive(Debug)]
pub struct ThicknessJob {
    /// Watches the work: its cancel stops it at the next check.
    pub progress: std::sync::Arc<solidcraft_doc::progress::Progress>,
    /// Bodies done (measured or stopped), and how many there are.
    done: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    total: usize,
    finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl ThicknessJob {
    #[cfg(not(target_arch = "wasm32"))]
    fn start(
        st: std::sync::Arc<solidcraft_doc::ModelState>,
        all: Vec<String>,
        names: Vec<String>,
        request: u64,
        method: crate::ThicknessMethod,
        edge_margin: f64,
        kept: Kept,
    ) -> Option<ThicknessJob> {
        use std::sync::atomic::Ordering;
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let job = ThicknessJob { progress: progress.clone(), done: done.clone(), total: names.len(), finished: finished.clone() };
        let spawned = std::thread::Builder::new().name("thickness".into()).spawn(move || {
            let body = |name: &String| st.bodies.iter().find(|b| &b.name == name);
            let shown: Vec<&solidcraft_doc::ModelBody> = all.iter().filter_map(body).collect();
            let shares = thickness_shares(&shown, method, edge_margin);
            let share = |name: &String| shown.iter().position(|b| &b.name == name).and_then(|k| shares.get(k).copied());
            // The bodies are shared out over a few threads of their own, each taking the next.
            let workers = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, MAX_THICKNESS_WORKERS)).min(names.len().max(1));
            let next = std::sync::atomic::AtomicUsize::new(0);
            let measure = || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    solidcraft_doc::progress::watch_nested(Some(progress.clone()), || {
                        while let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                            let (Some(b), Some(budget)) = (body(name), share(name)) else {
                                done.fetch_add(1, Ordering::Relaxed);
                                continue;
                            };
                            let mut map = if progress.is_cancelled() {
                                stopped_map(b, b.mesh(), method, edge_margin)
                            } else {
                                measure_thickness(b, b.mesh(), budget, method, edge_margin)
                            };
                            // Stopped part way: kept as far as it got, and measured again when asked.
                            map.stopped |= progress.is_cancelled();
                            map.request = request;
                            keep_thickness(&kept, std::sync::Arc::new(map));
                            done.fetch_add(1, Ordering::Relaxed);
                        }
                    });
                }));
            };
            std::thread::scope(|scope| {
                // A helper that cannot start leaves its bodies to the others.
                for _ in 1..workers {
                    let _ = std::thread::Builder::new().name("thickness".into()).spawn_scoped(scope, measure);
                }
                measure();
            });
            finished.store(true, Ordering::Release);
        });
        spawned.ok().map(|_| job)
    }

    #[cfg(target_arch = "wasm32")]
    fn start(
        _st: std::sync::Arc<solidcraft_doc::ModelState>,
        _all: Vec<String>,
        _names: Vec<String>,
        _request: u64,
        _method: crate::ThicknessMethod,
        _edge_margin: f64,
        _kept: Kept,
    ) -> Option<ThicknessJob> {
        None
    }

    /// Bodies done of how many.
    #[must_use]
    pub fn steps(&self) -> (usize, usize) {
        (self.done.load(std::sync::atomic::Ordering::Relaxed).min(self.total), self.total)
    }

    /// Whether the worker is done: every body measured, or stopped.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.finished.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Stop at the next check: the body under way keeps the points it measured, the bodies after
    /// it are kept unmeasured (both marked stopped, measured again when the analysis is run again).
    pub fn cancel(&self) {
        self.progress.cancel();
    }
}

/// Body `b`'s map with nothing measured, as a stopped analysis leaves it.
#[cfg(not(target_arch = "wasm32"))]
fn stopped_map(
    b: &solidcraft_doc::ModelBody,
    mesh: std::sync::Arc<solidcraft_geom::Mesh>,
    method: crate::ThicknessMethod,
    edge_margin: f64,
) -> crate::ThicknessMap {
    let n = mesh.positions.len();
    crate::ThicknessMap {
        body: b.name.clone(),
        thickness: vec![f64::NAN; n],
        face: point_faces(&mesh),
        values: std::sync::Arc::new(vec![f32::NAN; n]),
        source_mesh: std::sync::Arc::downgrade(&mesh),
        mesh,
        method,
        edge_margin,
        centers: vec![None; n],
        near_edge: 0,
        unsettled: 0,
        skipped: None,
        over_budget: 0,
        spent: [0; 3],
        stopped: true,
        request: 0,
    }
}

/// At each position of `mesh`, the face of the first triangle that uses it; `u32::MAX` for a
/// position no triangle uses.
fn point_faces(mesh: &solidcraft_geom::Mesh) -> Vec<u32> {
    let mut face = vec![u32::MAX; mesh.positions.len()];
    for (t, f) in mesh.triangle_indices().iter().zip(&mesh.tri_face) {
        for &v in t {
            if let Some(slot) = face.get_mut(v as usize)
                && *slot == u32::MAX
            {
                *slot = *f;
            }
        }
    }
    face
}

/// The order a body's points are measured in, so that whatever its share of the work affords is
/// spread over every face: round by round one more point of each face, each face's points in an
/// order that halves the gaps between those taken ([`spread_order`]). Points no triangle uses are
/// left out.
#[cfg(test)]
fn measuring_order(face: &[u32]) -> Vec<usize> {
    measuring_order_interior_first(face, face.len())
}

/// Like [`measuring_order`], placing newly subdivided interior vertices (`>= orig_n`) ahead of
/// original vertices (`< orig_n`) within each face while still taking one point from every face
/// (subdivided or curved/original-only) in round 0 before any face takes a second sample.
fn measuring_order_interior_first(face: &[u32], orig_n: usize) -> Vec<usize> {
    let mut by_face: std::collections::BTreeMap<u32, (Vec<usize>, Vec<usize>)> = std::collections::BTreeMap::new();
    for (i, &f) in face.iter().enumerate() {
        if f == u32::MAX {
            continue;
        }
        let entry = by_face.entry(f).or_default();
        if i >= orig_n {
            entry.0.push(i);
        } else {
            entry.1.push(i);
        }
    }
    let mut ranked: Vec<(usize, usize, usize)> = Vec::new();
    for (k, (added, orig)) in by_face.into_values().enumerate() {
        let merged = spread_order(added).into_iter().chain(spread_order(orig));
        ranked.extend(merged.enumerate().map(|(round, i)| (round, k, i)));
    }
    ranked.sort_unstable();
    ranked.into_iter().map(|(_, _, i)| i).collect()
}

/// `at` in the bit-reversed order of their places: the first 2, 4, 8, … taken lie evenly through
/// the list.
fn spread_order(at: Vec<usize>) -> Vec<usize> {
    let n = at.len();
    if n < 3 {
        return at;
    }
    let bits = usize::BITS - (n - 1).leading_zeros();
    (0..(1usize << bits)).filter_map(|k| at.get(k.reverse_bits() >> (usize::BITS - bits)).copied()).collect()
}

/// The values a viewport colours body `b` by ([`crate::ThicknessMap::values`]): each measured
/// point's thickness negated, and each point not measured the value of the measured point
/// nearest it across the triangles of its own face (fewest triangles away), so a face measured
/// at a few points is coloured whole rather than left grey. Display only: the thicknesses the
/// analysis reports stay unmeasured there. A face with no point measured, and any point excluded
/// by `near_edge`, stays uncoloured (NaN, drawn in the body's own colour).
fn display_values(mesh: &solidcraft_geom::Mesh, thickness: &[f64], face: &[u32], near_edge: &[bool]) -> Vec<f32> {
    let n = thickness.len();
    let mut values: Vec<f32> = thickness.iter().map(|t| -(*t as f32)).collect();
    let tris = mesh.triangle_indices();
    // The triangles at each point, in one list.
    let mut start = vec![0usize; n + 1];
    for t in tris {
        for &v in t {
            if let Some(c) = start.get_mut(v as usize + 1) {
                *c += 1;
            }
        }
    }
    for i in 0..n {
        let before = start.get(i).copied().unwrap_or(0);
        if let Some(c) = start.get_mut(i + 1) {
            *c += before;
        }
    }
    let mut fill = start.clone();
    let mut at = vec![0usize; start.get(n).copied().unwrap_or(0)];
    for (k, t) in tris.iter().enumerate() {
        for &v in t {
            if let Some(slot) = fill.get_mut(v as usize)
                && let Some(cell) = at.get_mut(*slot)
            {
                *cell = k;
                *slot += 1;
            }
        }
    }
    let mut queue: std::collections::VecDeque<usize> = (0..n).filter(|&i| values.get(i).is_some_and(|v| v.is_finite())).collect();
    while let Some(a) = queue.pop_front() {
        let (Some(&own), Some(&value)) = (face.get(a), values.get(a)) else { continue };
        let (lo, hi) = (start.get(a).copied().unwrap_or(0), start.get(a + 1).copied().unwrap_or(0));
        for &k in at.get(lo..hi).unwrap_or(&[]) {
            if mesh.tri_face.get(k) != Some(&own) {
                continue;
            }
            for &v in tris.get(k).map_or(&[][..], |t| &t[..]) {
                let v = v as usize;
                if face.get(v) == Some(&own)
                    && !near_edge.get(v).copied().unwrap_or(false)
                    && let Some(slot) = values.get_mut(v)
                    && !slot.is_finite()
                {
                    *slot = value;
                    queue.push_back(v);
                }
            }
        }
    }
    values
}

/// Maximum additional vertices produced when subdividing coarse planar/ruling triangles for
/// rolling-ball and `edge_margin` thickness sampling so interior wall regions (away from sharp
/// outer edges and under ribs/bosses) are sampled and coloured accurately without exceeding the
/// measurement budget.
const MAX_BALL_SUBDIV_VERTS: usize = 1_200;

/// Shrunk inscribed-ball radius `|q - p|^2 / (2 n.(q - p))` for a sphere tangent at `p` with
/// inward unit normal `n` that passes through boundary point `q`. Returns `None` when `q` does
/// not lie strictly on the inward side of the tangent plane, coincides with `p` within `accept`,
/// or does not strictly shrink `r`.
fn shrink_ball_radius(p: Vec3, n: Vec3, q: Vec3, r: f64, accept: f64) -> Option<f64> {
    let [px, py, pz] = [p.x, p.y, p.z];
    let [nx, ny, nz] = [n.x, n.y, n.z];
    let [qx, qy, qz] = [q.x, q.y, q.z];
    let (dx, dy, dz) = (qx - px, qy - py, qz - pz);
    let d2 = dx * dx + dy * dy + dz * dz;
    let proj = nx * dx + ny * dy + nz * dz;
    if !(d2.is_finite() && proj.is_finite() && d2 > accept * accept && proj > accept) {
        return None;
    }
    let next = d2 / (2.0 * proj);
    (next.is_finite() && next > 0.0 && next < r).then_some(next)
}

/// Measure [`crate::ThicknessMap`] for body `b` at points of `source_mesh`, its display mesh
/// (subdivided on coarse planar/ruling faces in rolling-ball mode or when `edge_margin > 0`),
/// within `budget`, using `method` (`Ray` or `Ball`) and excluding points within `edge_margin` of
/// a sharp convex edge.
fn measure_thickness(
    b: &solidcraft_doc::ModelBody,
    source_mesh: std::sync::Arc<solidcraft_geom::Mesh>,
    budget: ThicknessBudget,
    method: crate::ThicknessMethod,
    edge_margin: f64,
) -> crate::ThicknessMap {
    let is_ball = method == crate::ThicknessMethod::Ball;
    let orig_n = source_mesh.positions.len();
    let mesh = if (is_ball || edge_margin > 0.0) && !b.body.is_mesh() && b.is_closed() {
        let q_sub = solidcraft_kernel::query::Query::of(&b.body);
        let max_edge = (b.body.size() / 14.0).clamp(0.5, 3.0);
        let added_budget = MAX_BALL_SUBDIV_VERTS.max(b.body.face_count());
        let max_verts = orig_n.saturating_add(added_budget).min(MAX_THICKNESS_POINTS);
        q_sub.subdivide_flat_edges(&source_mesh, max_edge, max_verts).map_or_else(|| source_mesh.clone(), std::sync::Arc::new)
    } else {
        source_mesh.clone()
    };
    let n = mesh.positions.len();
    let mut thickness = vec![f64::NAN; n];
    let mut centers: Vec<Option<[f64; 3]>> = vec![None; n];
    let mut near_edge_mask = vec![false; n];
    let mut near_edge_count = 0usize;
    let mut unsettled = 0usize;
    let face = point_faces(&mesh);
    let skipped = if b.body.is_mesh() {
        Some("a mesh body has no exact faces to measure from")
    } else if !b.is_closed() {
        Some("a body that is not closed has no material behind its faces")
    } else if n > MAX_THICKNESS_POINTS {
        Some("too many display mesh points to measure")
    } else {
        None
    };
    let mut over_budget = 0;
    // The closed-form face tests, general ray/closest calls and slow rays this body's measuring did.
    let mut spent = [0usize; 3];
    if skipped.is_none() {
        let q = solidcraft_kernel::query::Query::of(&b.body);
        let faces = b.body.face_count().max(1);
        let accept = (b.body.ray_tolerance().max(b.body.size() * 1e-9) * 10.0).max(1e-9);
        let near = accept.max(b.body.size() * 1e-6);
        let mut order = measuring_order_interior_first(&face, orig_n);
        // Reserve at least half of `budget.face_tests` for thickness measuring so the
        // pre-filtering passes (edge-margin and ball-mode crease checks) cannot exhaust
        // the budget on parts with many faces and sharp edges.
        let precheck_face_budget = budget.face_tests / 2;
        let sharp = if edge_margin > 0.0 { q.sharp_convex_edges(SHARP_CONVEX_ANGLE_RAD, near) } else { Vec::new() };
        // Any point lying strictly on a convex crease (> CONVEX_CREASE_ANGLE_RAD outward
        // turn) has an exact inscribed sphere radius of 0; record it directly without spending
        // rays or shrinking-ball iterations, separating this geometric crease decision from
        // the user-facing 5-degree `edge_margin` threshold.
        let creases =
            if is_ball && !solidcraft_doc::progress::cancelled() { q.sharp_convex_edges(CONVEX_CREASE_ANGLE_RAD, near) } else { Vec::new() };
        if !sharp.is_empty() || !creases.is_empty() {
            let sharp_cost = sharp.len();
            let crease_cost = creases.len();
            let mut kept_order = Vec::with_capacity(order.len());
            let mut checked = 0usize;
            'precheck: for chunk in order.chunks(THICKNESS_BATCH) {
                if solidcraft_doc::progress::cancelled() {
                    break;
                }
                for &i in chunk {
                    if !sharp.is_empty() {
                        if spent[0].saturating_add(sharp_cost) > precheck_face_budget {
                            over_budget += order.len().saturating_sub(checked);
                            break 'precheck;
                        }
                        spent[0] += sharp_cost;
                        if mesh.positions.get(i).is_some_and(|&p| q.point_near_edges(&sharp, p, edge_margin)) {
                            if let Some(slot) = near_edge_mask.get_mut(i) {
                                *slot = true;
                            }
                            near_edge_count += 1;
                            checked += 1;
                            continue;
                        }
                    }
                    if !creases.is_empty() {
                        if spent[0].saturating_add(crease_cost) > precheck_face_budget {
                            over_budget += order.len().saturating_sub(checked);
                            break 'precheck;
                        }
                        spent[0] += crease_cost;
                        let Some(&p) = mesh.positions.get(i) else {
                            checked += 1;
                            continue;
                        };
                        if q.point_near_edges(&creases, p, near) {
                            if let Some(slot) = thickness.get_mut(i) {
                                *slot = 0.0;
                            }
                            if let Some(slot) = centers.get_mut(i) {
                                *slot = Some([p.x, p.y, p.z]);
                            }
                            checked += 1;
                            continue;
                        }
                    }
                    checked += 1;
                    kept_order.push(i);
                }
            }
            order = kept_order;
        }
        let unit_cost = faces + THICKNESS_RAY_COST;
        let ball_cost = faces + 64;
        let remaining_face_budget = budget.face_tests.saturating_sub(spent[0]);
        let ray_face_budget = if is_ball && remaining_face_budget >= 2 * unit_cost { remaining_face_budget / 3 } else { remaining_face_budget };
        let ray_general_budget = if is_ball && budget.general_rays >= 3 { budget.general_rays / 3 } else { budget.general_rays };
        let affordable = ray_face_budget / unit_cost;
        let chosen: Vec<usize> = order.iter().copied().take(affordable).collect();
        over_budget += order.len() - chosen.len();
        let position = |i: usize| mesh.positions.get(i).copied();
        // Whether the ray from `p` along `d` runs along face `g`, not the point's `own`, to where it
        // is said to meet it `s` further on (a hole's wall, from the hole's rim): such a face is not
        // the other side of a wall, wherever along it rounding puts the meeting.
        let along = |g: usize, own: u32, p: Vec3, d: Vec3, s: f64| {
            g as u32 != own && q.face_contains(g, p, accept) && q.face_contains(g, p + d * (0.5 * s), accept)
        };
        let mut inward: std::collections::HashMap<usize, (Vec3, Vec3)> = std::collections::HashMap::new();
        let mut exact: Vec<usize> = Vec::new();
        let mut answered = 0usize;
        let mut tried = 0usize;
        let mut blended_from: Option<usize> = None;
        let probes = faces.clamp(THICKNESS_PROBE_RAYS, THICKNESS_BATCH);
        // Only a body with such a face has the work for a second question ([`thickness_shares`]). Of
        // flat and round faces, a ray left open (along a hole's wall) is fired like any other.
        let twice = closed_form_queries(b) > 1;
        // A ray asked twice costs twice, so the points `affordable` allows are not all reached then.
        let closed_end = spent[0].saturating_add(ray_face_budget);
        'closed: for (c, batch) in chosen.chunks(THICKNESS_BATCH).enumerate() {
            if solidcraft_doc::progress::cancelled() {
                break;
            }
            inward.extend(inward_normals(b, &q, near, &mesh.positions, &face, batch));
            for (j, &i) in batch.iter().enumerate() {
                let at = c * THICKNESS_BATCH + j;
                if tried >= probes && answered == 0 {
                    blended_from = Some(at);
                    break 'closed;
                }
                if spent[0].saturating_add(unit_cost) > closed_end {
                    if answered == 0 {
                        // A very large body whose rays all meet such a face: as above.
                        blended_from = Some(at);
                        break 'closed;
                    }
                    over_budget += chosen.len() - at;
                    break 'closed;
                }
                let (Some((d, p)), Some(&own)) = (inward.get(&i).copied(), face.get(i)) else { continue };
                tried += 1;
                let (meets, mut untested) = q.ray_known(p, d, accept, f64::INFINITY);
                spent[0] += unit_cost;
                let wall = meets.iter().find(|(s, g, _)| !along(*g, own, p, d, *s)).map(|(s, _, _)| *s);
                // A face left untested matters only where it could come before the wall found: one
                // the ray reaches past that wall (a block's curved side behind a hole) does not.
                if let (true, Some(_), Some(s)) = (twice, untested, wall)
                    && spent[0].saturating_add(unit_cost) <= closed_end
                {
                    untested = q.ray_known(p, d, accept, s).1;
                    spent[0] += unit_cost;
                }
                if untested.is_some() {
                    exact.push(i);
                    continue;
                }
                answered += 1;
                if let (Some(s), Some(slot)) = (wall, thickness.get_mut(i)) {
                    *slot = s;
                }
            }
        }
        if let Some(from) = blended_from {
            let rest = chosen.get(from..).unwrap_or(&[]);
            let more: Vec<usize> = rest.iter().copied().take(ray_general_budget.saturating_sub(exact.len())).collect();
            over_budget += rest.len() - more.len();
            inward.extend(inward_normals(b, &q, near, &mesh.positions, &face, &more));
            exact.extend(more);
        }
        let way = |i: usize| inward.get(&i).copied();
        let start = 2.0 * accept;
        let fired: Vec<(usize, (Vec3, Vec3))> = exact
            .iter()
            .take(ray_general_budget)
            .filter_map(|&i| {
                let (d, p) = way(i)?;
                Some((i, (p + d * start, d)))
            })
            .collect();
        over_budget += exact.len().saturating_sub(ray_general_budget);
        let mut on_surface: Vec<usize> = Vec::new();
        for group in fired.chunks(8) {
            if solidcraft_doc::progress::cancelled() {
                break;
            }
            let rays: Vec<(Vec3, Vec3)> = group.iter().map(|(_, r)| *r).collect();
            spent[1] += rays.len();
            for ((i, _), hit) in group.iter().zip(b.body.fire_rays(&rays)) {
                let runs_along = |hit: &solidcraft_kernel::RayPick| {
                    let (Some((d, p)), Some(&own)) = (way(*i), face.get(*i)) else { return false };
                    along(hit.face, own, p, d, hit.depth + start)
                };
                match (hit, thickness.get_mut(*i)) {
                    // Only the first meeting is told here: every one along the ray is looked at below.
                    (Ok(Some(hit)), _) if runs_along(&hit) => on_surface.push(*i),
                    (Ok(Some(hit)), Some(slot)) if hit.depth.is_finite() => *slot = hit.depth + start,
                    (Ok(_), _) => {}
                    (Err(_), _) => on_surface.push(*i),
                }
            }
        }
        over_budget += on_surface.len().saturating_sub(budget.slow_rays);
        for &i in on_surface.iter().take(budget.slow_rays) {
            if solidcraft_doc::progress::cancelled() {
                break;
            }
            let (Some((d, p)), Some(&own)) = (way(i), face.get(i)) else { continue };
            spent[2] += 1;
            let Ok(hits) = b.body.face_hits_by_ray([p.x, p.y, p.z], [d.x, d.y, d.z]) else { continue };
            let other_side = |h: &&solidcraft_kernel::api::FaceHit| h.distance > accept && !along(h.face, own, p, d, h.distance);
            if let (Some(hit), Some(slot)) = (hits.iter().find(other_side), thickness.get_mut(i)) {
                *slot = hit.distance;
            }
        }
        // Rolling-ball (shrinking ball) refinement: at each ray-measured point `p` with inward
        // normal `n`, start from `r = ray / 2` (exact upper bound) and shrink against the nearest
        // boundary point `q` inside `B(p + r*n, r)` until settled, staying within `budget`.
        if is_ball {
            let mut last_hit_by_face: std::collections::HashMap<u32, Vec3> = std::collections::HashMap::new();
            let mut ball_over_budget = false;
            for &i in &chosen {
                let ray_t = thickness.get(i).copied().unwrap_or(f64::NAN);
                if !ray_t.is_finite() {
                    continue;
                }
                if solidcraft_doc::progress::cancelled() {
                    if let Some(slot) = thickness.get_mut(i) {
                        *slot = f64::NAN;
                    }
                    continue;
                }
                if ball_over_budget || spent[0].saturating_add(ball_cost) > budget.face_tests {
                    ball_over_budget = true;
                    if let Some(slot) = thickness.get_mut(i) {
                        *slot = f64::NAN;
                    }
                    over_budget += 1;
                    continue;
                }
                let Some((n_in, p)) = way(i).or_else(|| position(i).map(|_| (Vec3::ZERO, Vec3::ZERO))).filter(|(d, _)| *d != Vec3::ZERO) else {
                    continue;
                };
                let own_face = face.get(i).copied().unwrap_or(u32::MAX);
                let mut r = 0.5 * ray_t;
                // Warm-start upper bound from the previous converged contact point on this face:
                // any real boundary point gives a valid upper bound on the inscribed radius.
                if let Some(&prev_q) = last_hit_by_face.get(&own_face)
                    && let Some(r_warm) = shrink_ball_radius(p, n_in, prev_q, r, accept)
                {
                    r = r_warm;
                }
                let mut last_q: Option<Vec3> = None;
                let mut settled = false;
                let mut hit_budget = false;
                for _ in 0..MAX_BALL_ITERS {
                    if solidcraft_doc::progress::cancelled() {
                        break;
                    }
                    if spent[0].saturating_add(ball_cost) > budget.face_tests {
                        hit_budget = true;
                        break;
                    }
                    let tol = (1e-4 * r).max(1e-5);
                    let center = p + n_in * r;
                    let (known, untested) = q.closest_in_ball_known(center, r, accept);
                    spent[0] += ball_cost;
                    let mut best_q = known.map(|(d, _, pt)| (d, pt));
                    // Only query non-analytic (`untested`) faces once analytic faces no longer
                    // shrink the ball: any analytic point strictly inside the ball is already a
                    // valid upper bound and shrinks `r` before paying for a general closest query.
                    let analytic_shrinks = best_q.is_some_and(|(d, _)| d < r - tol);
                    if !analytic_shrinks && !untested.is_empty() {
                        if spent[1] >= budget.general_rays {
                            hit_budget = true;
                            break;
                        }
                        spent[1] += 1;
                        match b.body.closest_to_point(&untested, &[], [center.x, center.y, center.z]) {
                            Ok(Some(c)) if c.distance.is_finite() => {
                                if c.distance < r && best_q.is_none_or(|(d, _)| c.distance < d) {
                                    best_q = Some((c.distance, Vec3::new(c.to[0], c.to[1], c.to[2])));
                                }
                            }
                            Ok(None) => {}
                            Ok(Some(_)) | Err(_) => {
                                // Solver refused or returned a non-finite distance on an untested
                                // face: cannot claim the ball is clear, leave the point unsettled.
                                break;
                            }
                        }
                    }
                    match best_q {
                        None => {
                            settled = true;
                            break;
                        }
                        Some((d, _)) if d >= r - tol => {
                            settled = true;
                            break;
                        }
                        Some((_, q_pt)) => match shrink_ball_radius(p, n_in, q_pt, r, accept) {
                            Some(r_next) => {
                                r = r_next;
                                last_q = Some(q_pt);
                            }
                            None => {
                                // A point strictly inside the ball (`d < r - tol`) failed to
                                // produce a smaller positive radius: cannot claim `r` is clear.
                                break;
                            }
                        },
                    }
                }
                if settled {
                    let diameter = (2.0 * r).min(ray_t);
                    let final_r = 0.5 * diameter;
                    let c = p + n_in * final_r;
                    if let Some(slot) = thickness.get_mut(i) {
                        *slot = diameter;
                    }
                    if let Some(slot) = centers.get_mut(i) {
                        *slot = Some([c.x, c.y, c.z]);
                    }
                    if let Some(q_pt) = last_q {
                        last_hit_by_face.insert(own_face, q_pt);
                    }
                } else {
                    if let Some(slot) = thickness.get_mut(i) {
                        *slot = f64::NAN;
                    }
                    if hit_budget {
                        over_budget += 1;
                    } else if !solidcraft_doc::progress::cancelled() {
                        unsettled += 1;
                    }
                }
            }
        }
    }
    let values = std::sync::Arc::new(display_values(&mesh, &thickness, &face, &near_edge_mask));
    crate::ThicknessMap {
        body: b.name.clone(),
        source_mesh: std::sync::Arc::downgrade(&source_mesh),
        mesh,
        thickness,
        face,
        values,
        method,
        edge_margin,
        centers,
        near_edge: near_edge_count,
        unsettled,
        skipped,
        over_budget,
        spent,
        stopped: false,
        request: 0,
    }
}

/// The way into the material at each of `chosen`, positions of `positions` on face `face[i]` of
/// body `b`: `(inward_normal, exact_point)` where `inward_normal` is the face's exact outward
/// unit normal reversed, and `exact_point` is the exact point on the face's surface when `face_uv`
/// places it (else `positions[i]`).
fn inward_normals(
    b: &solidcraft_doc::ModelBody,
    q: &solidcraft_kernel::query::Query<'_>,
    near: f64,
    positions: &[Vec3],
    face: &[u32],
    chosen: &[usize],
) -> std::collections::HashMap<usize, (Vec3, Vec3)> {
    use solidcraft_kernel::points::{ClassifiedPoint, PointNormalFace};
    let mut inward = std::collections::HashMap::with_capacity(chosen.len());
    let mut by_face: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
    for &i in chosen {
        let (Some(&f), Some(&p)) = (face.get(i), positions.get(i)) else { continue };
        if f == u32::MAX {
            continue;
        }
        match q.face_uv(f as usize, p, near).and_then(|uv| Some((q.face_normal(f as usize, uv)?, q.face_point(f as usize, uv).unwrap_or(p)))) {
            Some((n, exact_p)) => {
                inward.insert(i, (-n, exact_p));
            }
            None => by_face.entry(f).or_default().push(i),
        }
    }
    for (f, at) in &by_face {
        if solidcraft_doc::progress::cancelled() {
            break;
        }
        let points: Vec<Vec3> = at.iter().map(|&i| positions.get(i).copied().unwrap_or_default()).collect();
        match b.body.classify_points_with_normals(&points, Some(PointNormalFace::Index(*f as usize))) {
            Ok(classes) => {
                for ((&i, &p), c) in at.iter().zip(&points).zip(classes) {
                    if let ClassifiedPoint::On { normal, .. } = c {
                        inward.insert(i, (-Vec3::from(normal.value), p));
                    }
                }
            }
            // One point the face has no normal at (a pole) refuses them all: each on its own
            // ([`solidcraft_kernel::Body::face_normal_at`]).
            Err(_) => {
                for (&i, p) in at.iter().zip(points) {
                    if let Ok(Some(n)) = b.body.face_normal_at(*f as usize, p) {
                        inward.insert(i, (-n, p));
                    }
                }
            }
        }
    }
    inward
}

/// `inspect.continuity`: measure how far the two faces meeting at each picked edge (or at every
/// edge of a body) depart from sharing a curve (G0), a tangent plane (G1) and a curvature (G2),
/// and keep the seams so the viewport can shade them. View state only: the design and its undo
/// history are untouched (`noundo`), as with the other analyses.
fn continuity(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.continuity";
    if bool_(p, "clear").unwrap_or(false) {
        s.clear_continuity();
        s.status_analysis_changed(None);
        s.refresh_display();
        return serde_json::to_value(contract::ContinuityResult::Cleared {
            analysis: "continuity".into(),
            cleared: true,
            param_warnings: Vec::new(),
        })
        .map_err(|e| bad(cmd, e.to_string()));
    }
    let samples = match p.get("samples") {
        None => kernel::DEFAULT_SAMPLES,
        Some(v) => match v.as_f64().filter(|n| n.is_finite() && n.fract() == 0.0 && (3.0..=257.0).contains(n)) {
            Some(n) => n as usize,
            None => return Err(bad(cmd, "`samples` must be 3…257 stations along each edge")),
        },
    };
    let default = kernel::ContinuityTolerances::default();
    let tolerances = kernel::ContinuityTolerances {
        gap_mm: tolerance(p, "gap_tolerance_mm", default.gap_mm)?,
        angle_deg: tolerance(p, "angle_tolerance_deg", default.angle_deg)?,
        curvature_per_mm: tolerance(p, "curvature_tolerance_per_mm", default.curvature_per_mm)?,
        curvature_change_per_mm2: tolerance(p, "curvature_change_tolerance_per_mm2", default.curvature_change_per_mm2)?,
        curvature_change_rate_per_mm3: tolerance(p, "curvature_change_rate_tolerance_per_mm3", default.curvature_change_rate_per_mm3)?,
    };
    if p.get("between").is_some() {
        return continuity_between(s, p, samples, tolerances);
    }
    if p.get("search_mm").is_some() {
        return Err(bad(cmd, "`search_mm` goes with `between`: the distance within which two bodies' edges are one seam"));
    }
    let picks = edge_picks(p.get("edges"))?;
    let st = s.world_state()?;
    let named = str_(p, "body");
    let candidates: Vec<&solidcraft_doc::ModelBody> = match named {
        Some(name) => vec![st.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?],
        None => st.bodies.iter().filter(|b| s.body_visible(&b.name)).collect(),
    };
    if candidates.is_empty() {
        return Err(bad(cmd, "there are no visible bodies to analyse: name a `body`"));
    }
    if candidates.len() > MAX_BODIES {
        return Err(bad(cmd, format!("more than {MAX_BODIES} bodies are shown: name the `body` to analyse")));
    }
    let mut targets: Vec<(&solidcraft_doc::ModelBody, Vec<usize>)> = Vec::new();
    if picks.is_empty() {
        targets.extend(candidates.into_iter().map(|b| (b, Vec::new())));
    } else {
        // Picks mean edges of one body (a design may stack bodies at the same place): a list
        // that lands on one body's edges only is analysed, and anything else is refused.
        let mut hits = Vec::new();
        let mut refused = None;
        for b in candidates {
            match kernel::pick_edges(&b.body, &picks) {
                Ok(edges) => hits.push((b, edges)),
                Err(e) => refused = refused.or(Some(e)),
            }
        }
        if hits.is_empty() {
            return Err(match (named, refused) {
                (Some(_), Some(e)) => e.into(),
                _ => bad(cmd, "no visible body has an edge matching `edges`"),
            });
        }
        if hits.len() > 1 {
            return Err(bad(cmd, "`edges` matches edges of more than one body: name the `body` to analyse"));
        }
        targets.extend(hits);
    }
    let mut seams: Vec<ContinuitySeam> = Vec::new();
    let mut unread: Vec<ContinuityUnmeasured> = Vec::new();
    let mut bodies = Vec::new();
    let mut summary = Summary::default();
    for (body, edges) in &targets {
        let report = kernel::seam_diagnostics(&body.body, edges, samples, tolerances)?;
        let mut rows = Vec::new();
        for seam in &report.seams {
            summary.count(seam.verdict, seam.order);
            let faces = body.body.topology().edge_faces(seam.edge);
            seams.push(shown_seam(body, seam, faces.clone(), tolerances, [report.skipped, report.unmeasured], None));
            rows.push(contract::EdgeReport {
                edge: seam.edge,
                faces,
                length_mm: seam.length,
                samples: seam.samples,
                unmeasured_samples: seam.unmeasured_samples,
                gap_mm: metric(seam.gap_mm),
                normal_angle_deg: metric(seam.normal_angle_deg),
                curvature_jump_per_mm: metric(seam.curvature_jump_per_mm),
                curvature_change_jump_per_mm2: metric(seam.curvature_change_jump_per_mm2),
                curvature_change_rate_jump_per_mm3: metric(seam.curvature_change_rate_jump_per_mm3),
                order: order(seam),
                limit: limit(seam, tolerances),
                verdict: verdict(seam.verdict),
            });
        }
        summary.skipped += report.skipped;
        summary.unmeasured += report.unmeasured;
        unread.extend(report.unmeasured_edges.iter().map(|&edge| ContinuityUnmeasured::of(body, edge, samples, tolerances)));
        bodies.push(contract::BodyReport {
            body: body.name.clone(),
            edges: rows,
            skipped: report.skipped,
            unmeasured: report.unmeasured,
            unmeasured_edges: report.unmeasured_edges,
        });
    }
    if bool_(p, "add").unwrap_or(false) {
        // The seams shown stay; an edge measured again takes its new reading.
        let again = |body: &str, edge: usize| {
            seams.iter().any(|new| new.body == body && new.edge == edge)
                || unread.iter().any(|new| new.details.body == body && new.details.edge == edge)
        };
        s.continuity.retain(|kept| kept.details.between.is_some() || !again(&kept.body, kept.edge));
        s.continuity_unmeasured.retain(|kept| kept.details.between.is_some() || !again(&kept.details.body, kept.details.edge));
    } else {
        s.clear_continuity();
    }
    s.continuity.extend(seams);
    s.continuity_unmeasured.extend(unread);
    show_continuity(s);
    serde_json::to_value(contract::ContinuityResult::Measured {
        analysis: "continuity".into(),
        samples,
        tolerances: tolerances_used(tolerances),
        bodies,
        summary: contract::Summary {
            edges: summary.edges,
            smooth: summary.smooth,
            curvature_jump: summary.curvature_jump,
            sharp: summary.sharp,
            gap: summary.gap,
            skipped: summary.skipped,
            unmeasured: summary.unmeasured,
            orders: summary.orders(),
            worst: summary.worst().map(verdict),
        },
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

/// Continuity Analysis just measured: it is the view analysis on now, if it shows anything.
fn show_continuity(s: &mut Session) {
    if s.continuity_shown() {
        s.analyses_off(Some("inspect.continuity"));
    }
    s.status_analysis_changed(Some(crate::status_items::StatusId::Continuity));
    s.refresh_display();
}

/// `inspect.continuity` with `between`: the seams between the open edges of two bodies that are
/// not joined, measured and judged as the seams inside one body are, and the parts of those edges
/// the other body has nothing along. The two bodies are taken in the design's order, so a reply
/// does not depend on which was named first.
fn continuity_between(s: &mut Session, p: &Value, samples: usize, tolerances: kernel::ContinuityTolerances) -> Result<Value> {
    let cmd = "inspect.continuity";
    if p.get("body").is_some() || p.get("edges").is_some() {
        return Err(bad(cmd, "`between` names its bodies and edges itself: leave `body` and `edges` out"));
    }
    let search_mm = match p.get("search_mm") {
        None => kernel::DEFAULT_SEARCH_MM,
        Some(v) => match v.as_f64() {
            Some(x) if x > 0.0 && x < 1e9 => x,
            _ => return Err(bad(cmd, "`search_mm` must be a finite number above 0")),
        },
    };
    let two = || bad(cmd, "`between` is two bodies, each a name or {\"body\": name, \"edges\": [picks]}");
    let [one, other] = p.get("between").and_then(Value::as_array).map(Vec::as_slice).ok_or_else(two)? else { return Err(two()) };
    let st = s.world_state()?;
    let mut sides = Vec::with_capacity(2);
    for entry in [one, other] {
        let name = entry.as_str().or_else(|| str_(entry, "body")).ok_or_else(two)?;
        let at = st.bodies.iter().position(|b| b.name == name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
        let picks = edge_picks(entry.get("edges"))?;
        if entry.is_object() && picks.is_empty() {
            return Err(bad(cmd, format!("name an open edge of `{name}` in `edges`, or give its name alone for all of them")));
        }
        sides.push((at, picks));
    }
    sides.sort_by_key(|(at, _)| *at);
    let mut found: Vec<(&solidcraft_doc::ModelBody, Vec<usize>)> = Vec::with_capacity(2);
    let mut asked = Vec::with_capacity(2);
    for (at, picks) in &sides {
        let body = st.bodies.get(*at).ok_or_else(two)?;
        let edges = open_edges(body, picks)?;
        let edges = if picks.is_empty() { Vec::new() } else { edges };
        asked.push(status_details::ContinuitySide::of(body, edges.clone()));
        found.push((body, edges));
    }
    let ([(first, edges_a), (second, edges_b)], Ok(bodies)) = (found.as_slice(), <[status_details::ContinuitySide; 2]>::try_from(asked)) else {
        return Err(two());
    };
    if first.name == second.name {
        return Err(bad(cmd, format!("`between` names `{}` twice: leave it out to measure the seams inside one body", first.name)));
    }
    let report = kernel::seams_between([&first.body, &second.body], [edges_a, edges_b], search_mm, samples, tolerances)?;
    let search = status_details::ContinuitySearch { search_mm, bodies };
    let names = [first.name.clone(), second.name.clone()];
    let mut summary = Summary { skipped: report.skipped, unmeasured: report.unmeasured, ..Summary::default() };
    let mut shown = Vec::new();
    let mut seams = Vec::new();
    let other_side = |edges: &[usize; 2], along: &[[f64; 2]; 2]| status_details::ContinuityBetween {
        body: second.name.clone(),
        edge: edges[1],
        edge_fractions: *along,
        search: search.clone(),
    };
    for kernel::SeamBetween { edges, along, report: seam } in &report.seams {
        summary.count(seam.verdict, seam.order);
        let between = other_side(edges, along);
        let faces: Vec<usize> = [first, second].iter().zip(edges).filter_map(|(b, &e)| b.body.topology().edge_faces(e).first().copied()).collect();
        shown.push(shown_seam(first, seam, faces.clone(), tolerances, [report.skipped, report.unmeasured], Some(between)));
        seams.push(contract::BetweenSeam {
            bodies: names.clone(),
            edges: *edges,
            faces,
            edge_fractions: *along,
            length_mm: seam.length,
            samples: seam.samples,
            unmeasured_samples: seam.unmeasured_samples,
            gap_mm: metric(seam.gap_mm),
            normal_angle_deg: metric(seam.normal_angle_deg),
            curvature_jump_per_mm: metric(seam.curvature_jump_per_mm),
            curvature_change_jump_per_mm2: metric(seam.curvature_change_jump_per_mm2),
            curvature_change_rate_jump_per_mm3: metric(seam.curvature_change_rate_jump_per_mm3),
            order: order(seam),
            limit: limit(seam, tolerances),
            verdict: verdict(seam.verdict),
        });
    }
    let mut unread = Vec::new();
    let mut unmeasured_seams = Vec::new();
    for kernel::UnmeasuredBetween { edges, along } in &report.unmeasured_seams {
        let row = ContinuityUnmeasured::between([first, second], edges[0], other_side(edges, along), samples, tolerances);
        unmeasured_seams.push(contract::UnmeasuredSeam {
            bodies: names.clone(),
            edges: *edges,
            faces: row.details.faces.clone(),
            edge_fractions: *along,
        });
        unread.push(row);
    }
    let mut pieces = Vec::new();
    let mut open = Vec::new();
    for piece in &report.open {
        let body = if piece.body == 0 { first } else { second };
        let (Some(start), Some(end)) = (piece.points.first(), piece.points.last()) else { continue };
        open.push(contract::OpenEdge {
            body: body.name.clone(),
            edge: piece.edge,
            edge_fractions: piece.along,
            length_mm: piece.length,
            ends: [(*start).into(), (*end).into()],
        });
        pieces.push(ContinuityOpen {
            points: piece.points.clone(),
            details: status_details::ContinuityOpenDetail {
                body: body.name.clone(),
                edge: piece.edge,
                edge_fractions: piece.along,
                length_mm: piece.length,
                samples,
                gap_tolerance_mm: tolerances.gap_mm,
                angle_tolerance_deg: tolerances.angle_deg,
                curvature_tolerance_per_mm: tolerances.curvature_per_mm,
                curvature_change_tolerance_per_mm2: tolerances.curvature_change_per_mm2,
                curvature_change_rate_tolerance_per_mm3: tolerances.curvature_change_rate_per_mm3,
                search: search.clone(),
                current: true,
            },
        });
    }
    if bool_(p, "add").unwrap_or(false) {
        // Everything shown stays but what an earlier measurement of these two bodies found along the
        // edges looked at now.
        s.continuity.retain(|kept| !kept.details.between.as_ref().is_some_and(|b| search.repeats(&kept.body, kept.edge, b)));
        s.continuity_unmeasured
            .retain(|kept| !kept.details.between.as_ref().is_some_and(|b| search.repeats(&kept.details.body, kept.details.edge, b)));
        s.continuity_open.retain(|kept| !(kept.details.search.same_bodies(&search) && search.covers(&kept.details.body, kept.details.edge)));
    } else {
        s.clear_continuity();
    }
    s.continuity.extend(shown);
    s.continuity_unmeasured.extend(unread);
    s.continuity_open.extend(pieces);
    show_continuity(s);
    let worst = match summary.worst() {
        // Nothing passes that was not measured whole.
        Some(worst) if open.is_empty() && summary.unmeasured == 0 => match worst {
            kernel::SeamVerdict::Smooth => contract::BetweenVerdict::Smooth,
            kernel::SeamVerdict::CurvatureJump => contract::BetweenVerdict::CurvatureJump,
            kernel::SeamVerdict::Sharp => contract::BetweenVerdict::Sharp,
            kernel::SeamVerdict::Gap => contract::BetweenVerdict::Gap,
        },
        _ => contract::BetweenVerdict::Open,
    };
    serde_json::to_value(contract::ContinuityResult::Between {
        analysis: "continuity".into(),
        samples,
        search_mm,
        tolerances: tolerances_used(tolerances),
        between: names,
        seams,
        summary: contract::BetweenSummary {
            edges: summary.edges,
            smooth: summary.smooth,
            curvature_jump: summary.curvature_jump,
            sharp: summary.sharp,
            gap: summary.gap,
            open: open.len(),
            // From 0: a sum of no floats is -0.
            open_length_mm: open.iter().fold(0.0, |length, piece| length + piece.length_mm),
            skipped: summary.skipped,
            unmeasured: summary.unmeasured,
            orders: summary.orders(),
            worst,
        },
        open,
        unmeasured_seams,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

/// The open edges of `body` that `picks` mean (none: all of them), for a measurement between two
/// bodies: refused, with the body named, where it has none to measure along.
fn open_edges(body: &solidcraft_doc::ModelBody, picks: &[kernel::EdgePick]) -> Result<Vec<usize>> {
    let cmd = "inspect.continuity";
    if body.body.is_mesh() {
        return Err(bad(cmd, format!("`{}` is a mesh body: continuity between two bodies needs the exact faces of surface bodies", body.name)));
    }
    let edges = kernel::pick_open_edges(&body.body, picks)?;
    if edges.is_empty() {
        return Err(bad(
            cmd,
            format!("`{}` has no open edge: continuity between two bodies is measured along the open edges of surface bodies", body.name),
        ));
    }
    Ok(edges)
}

impl Session {
    /// Whether `body` (with `edge`: that edge of it) can be one of the two `inspect.continuity`
    /// measures `between`: what a pick in the window asks before it takes the body.
    ///
    /// # Errors
    /// As the command refuses it: an unknown body, a mesh body, a body without an open edge, an
    /// edge that is not open.
    pub fn continuity_side(&self, body: &str, edge: Option<usize>) -> Result<()> {
        let st = self.world_state()?;
        let found = st.body(body).ok_or_else(|| bad("inspect.continuity", format!("no body `{body}`")))?;
        let picks: Vec<kernel::EdgePick> = edge.map(kernel::EdgePick::Index).into_iter().collect();
        open_edges(found, &picks).map(|_| ())
    }
}

/// The highest order `seam` meets, by its word.
fn order(seam: &kernel::SeamReport) -> Option<String> {
    seam.order.map(|g| g.as_str().to_string())
}

/// The measure of each order G0 … G4, as a seam's report names it.
const MEASURES: [&str; 5] =
    ["gap_mm", "normal_angle_deg", "curvature_jump_per_mm", "curvature_change_jump_per_mm2", "curvature_change_rate_jump_per_mm3"];

/// What keeps `seam` from the next order, judged with `tolerances`.
fn limit(seam: &kernel::SeamReport, tolerances: kernel::ContinuityTolerances) -> Option<contract::SeamLimit> {
    let limit = seam.limit()?;
    let at = limit.order.order();
    Some(contract::SeamLimit {
        order: limit.order.as_str().to_string(),
        measure: (*MEASURES.get(at)?).to_string(),
        value: limit.worst.value,
        tolerance: *tolerances.by_order().get(at)?,
        at: limit.worst.at.into(),
        edge_fraction: limit.worst.edge_fraction,
    })
}

/// The seam `seam` of `body` between `faces` as the viewport shades it and its details list it;
/// `counts`: the edges its measurement left out and could not measure.
fn shown_seam(
    body: &solidcraft_doc::ModelBody,
    seam: &kernel::SeamReport,
    faces: Vec<usize>,
    tolerances: kernel::ContinuityTolerances,
    [skipped, unmeasured]: [usize; 2],
    between: Option<status_details::ContinuityBetween>,
) -> ContinuitySeam {
    ContinuitySeam {
        body: body.name.clone(),
        edge: seam.edge,
        points: seam.points.clone(),
        verdict: seam.verdict,
        order: seam.order,
        details: status_details::ContinuityDetail {
            body: body.name.clone(),
            edge: seam.edge,
            faces,
            samples: seam.samples,
            unmeasured_samples: seam.unmeasured_samples,
            gap_tolerance_mm: tolerances.gap_mm,
            angle_tolerance_deg: tolerances.angle_deg,
            curvature_tolerance_per_mm: tolerances.curvature_per_mm,
            curvature_change_tolerance_per_mm2: tolerances.curvature_change_per_mm2,
            curvature_change_rate_tolerance_per_mm3: tolerances.curvature_change_rate_per_mm3,
            gap_mm: seam.gap_mm.value,
            normal_angle_deg: seam.normal_angle_deg.value,
            curvature_jump_per_mm: seam.curvature_jump_per_mm.value,
            curvature_change_jump_per_mm2: seam.curvature_change_jump_per_mm2.value,
            curvature_change_rate_jump_per_mm3: seam.curvature_change_rate_jump_per_mm3.value,
            length_mm: seam.length,
            order: order(seam),
            limit: limit(seam, tolerances),
            verdict: seam.verdict.into(),
            gap_at: [seam.gap_mm.at.x, seam.gap_mm.at.y, seam.gap_mm.at.z],
            gap_fraction: seam.gap_mm.edge_fraction,
            normal_angle_at: [seam.normal_angle_deg.at.x, seam.normal_angle_deg.at.y, seam.normal_angle_deg.at.z],
            normal_angle_fraction: seam.normal_angle_deg.edge_fraction,
            curvature_jump_at: [seam.curvature_jump_per_mm.at.x, seam.curvature_jump_per_mm.at.y, seam.curvature_jump_per_mm.at.z],
            curvature_jump_fraction: seam.curvature_jump_per_mm.edge_fraction,
            curvature_change_jump_at: seam.curvature_change_jump_per_mm2.at.into(),
            curvature_change_jump_fraction: seam.curvature_change_jump_per_mm2.edge_fraction,
            curvature_change_rate_jump_at: seam.curvature_change_rate_jump_per_mm3.at.into(),
            curvature_change_rate_jump_fraction: seam.curvature_change_rate_jump_per_mm3.edge_fraction,
            skipped,
            unmeasured,
            between,
            current: true,
            geometry_key: body.geometry_key(),
            feature: body.feature,
        },
    }
}

/// The tolerances a reply names.
fn tolerances_used(tolerances: kernel::ContinuityTolerances) -> contract::Tolerances {
    contract::Tolerances {
        gap_mm: tolerances.gap_mm,
        angle_deg: tolerances.angle_deg,
        curvature_per_mm: tolerances.curvature_per_mm,
        curvature_change_per_mm2: tolerances.curvature_change_per_mm2,
        curvature_change_rate_per_mm3: tolerances.curvature_change_rate_per_mm3,
    }
}

fn verdict(value: kernel::SeamVerdict) -> contract::Verdict {
    match value {
        kernel::SeamVerdict::Smooth => contract::Verdict::Smooth,
        kernel::SeamVerdict::CurvatureJump => contract::Verdict::CurvatureJump,
        kernel::SeamVerdict::Sharp => contract::Verdict::Sharp,
        kernel::SeamVerdict::Gap => contract::Verdict::Gap,
    }
}
fn metric(value: kernel::SeamWorst) -> contract::Metric {
    contract::Metric { value: value.value, at: [value.at.x, value.at.y, value.at.z], edge_fraction: value.edge_fraction }
}

/// A tolerance parameter. A value that is given but unusable (NaN, infinity, negative, a
/// string, a bare `null`) is refused: `num` would fold it into "not given".
fn tolerance(p: &Value, key: &str, default: f64) -> Result<f64> {
    match p.get(key) {
        None => Ok(default),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && (0.0..1e9).contains(&x) => Ok(x),
            _ => Err(bad("inspect.continuity", format!("`{key}` must be a finite number, 0 or more"))),
        },
    }
}

/// An `edges` list: points on the edges to measure, or `{"index": i}` entries in the display
/// mesh's edge order. Absent (or an empty list) means every edge of the body.
fn edge_picks(value: Option<&Value>) -> Result<Vec<kernel::EdgePick>> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let Some(list) = value.as_array() else {
        return Err(bad("inspect.continuity", "`edges` must be a list of [x,y,z] points or {\"index\": i} entries"));
    };
    if list.len() > MAX_PICKS {
        return Err(bad("inspect.continuity", format!("pick at most {MAX_PICKS} edges")));
    }
    let mut out = Vec::new();
    for item in list {
        if let Some(index) = item.get("index").and_then(Value::as_u64) {
            let index = usize::try_from(index).map_err(|_| bad("inspect.continuity", "`index` is too large"))?;
            out.push(kernel::EdgePick::Index(index));
        } else if let Some(point) = vec3(item) {
            out.push(kernel::EdgePick::Point(point));
        } else {
            return Err(bad("inspect.continuity", "each `edges` entry is a point [x,y,z] or {\"index\": i}"));
        }
    }
    Ok(out)
}

/// Counts of a continuity reply, and the worst verdict over every edge measured.
#[derive(Clone, Copy, Debug, Default)]
struct Summary {
    edges: usize,
    smooth: usize,
    curvature_jump: usize,
    sharp: usize,
    gap: usize,
    skipped: usize,
    unmeasured: usize,
    /// Seams by the highest order they meet, indexed by [`kernel::Continuity::order`].
    by_order: [usize; 5],
}

impl Summary {
    fn count(&mut self, verdict: kernel::SeamVerdict, order: Option<kernel::Continuity>) {
        self.edges += 1;
        if let Some(slot) = order.and_then(|g| self.by_order.get_mut(g.order())) {
            *slot += 1;
        }
        match verdict {
            kernel::SeamVerdict::Smooth => self.smooth += 1,
            kernel::SeamVerdict::CurvatureJump => self.curvature_jump += 1,
            kernel::SeamVerdict::Sharp => self.sharp += 1,
            kernel::SeamVerdict::Gap => self.gap += 1,
        }
    }

    /// How many seams meet each order at best, by its word (`g0` … `g4`).
    fn orders(&self) -> serde_json::Map<String, Value> {
        kernel::Continuity::ALL.into_iter().zip(self.by_order).map(|(g, n)| (g.as_str().to_string(), json!(n))).collect()
    }

    /// The worst verdict over the edges measured (`None` when there was nothing to measure).
    /// [`kernel::SeamVerdict`] runs from the best continuity to the worst.
    fn worst(&self) -> Option<kernel::SeamVerdict> {
        [
            (self.smooth, kernel::SeamVerdict::Smooth),
            (self.curvature_jump, kernel::SeamVerdict::CurvatureJump),
            (self.sharp, kernel::SeamVerdict::Sharp),
            (self.gap, kernel::SeamVerdict::Gap),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, verdict)| verdict)
        .max()
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use serde_json::{Value, json};

    use super::{
        THICKNESS_FACE_TESTS, THICKNESS_GENERAL_RAYS, THICKNESS_SLOW_RAYS, ThicknessBudget, body_thickness, contract, measuring_order, spread_order,
        thickness_incomplete,
    };
    use crate::{Session, SurfaceAnalysis};

    fn boxed(s: &mut Session, size: f64) {
        s.execute("solid.box", &json!({"length": size, "width": size, "height": size})).unwrap();
    }

    /// A number of 1e9 or more for the stripes or the draft angle meets the range check, instead of
    /// being replaced by the default.
    #[test]
    fn a_huge_zebra_stripe_count_or_draft_angle_is_refused_not_replaced_by_the_default() {
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        for (id, key, message) in
            [("inspect.zebra", "stripes", "`stripes` must be 1…200"), ("inspect.draft", "angle", "`angle` must be 0…90 degrees")]
        {
            for huge in [json!(1e9), json!(1e12), json!(1e300), json!(-1e12)] {
                let e = s.execute(id, &json!({key: huge})).unwrap_err().to_string();
                assert!(e.contains(message), "{id} {key} {huge}: {e}");
            }
        }
    }

    #[test]
    fn a_curvature_map_radius_outside_the_limits_is_named_as_out_of_range_not_as_not_positive() {
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        for radius in [0.0, -5.0, 1e-7, 1e9, 1e12] {
            let e = s.execute("inspect.curvature_map", &json!({"radius": radius})).unwrap_err().to_string();
            if radius <= 0.0 {
                assert!(e.contains("`radius` must be positive"), "{radius}: {e}");
            } else {
                assert!(e.contains("`radius` must be between 1e-6 and 1e9"), "{radius}: {e}");
            }
        }
        assert!(s.execute("inspect.curvature_map", &json!({"radius": 1e-6 * 2.0})).is_ok(), "a radius inside the limits is still taken");
    }

    #[test]
    fn command_state_tracks_persistent_effects_and_transient_analyses() {
        use crate::cmd::state::{COMPONENT_COLORS, CommandState, PERSISTENT_COMMANDS, SURFACE_TYPES, StateOverlay, command_state, ribbon_pressed};
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        let overlay = StateOverlay::default();
        for &id in PERSISTENT_COMMANDS.iter().chain([&COMPONENT_COLORS, &SURFACE_TYPES]) {
            let (on, off) = match id {
                "inspect.section" => (json!({"plane": "XY"}), json!({"clear": true})),
                "inspect.continuity" => (json!({"edges": [[5, 0, 0]]}), json!({"clear": true})),
                COMPONENT_COLORS | SURFACE_TYPES => (json!({"enabled": true}), json!({"enabled": false})),
                _ => (json!({}), json!({"clear": true})),
            };
            for (params, active) in [(on, true), (off, false)] {
                s.execute(id, &params).unwrap();
                assert_eq!(command_state(&s, &overlay, id), CommandState { checked: Some(active), pressed: active }, "{id}");
                assert!(!ribbon_pressed(&s, &overlay, id, true), "{id} has a separate persistent mark");
            }
        }
        for (id, params) in [("inspect.isocurve", json!({"faces": [[5, 5, 0]]})), ("inspect.curvature_comb", json!({"edges": [[5, 0, 0]]}))] {
            s.execute(id, &params).unwrap();
            assert_eq!(command_state(&s, &overlay, id), CommandState { checked: None, pressed: true });
            assert!(ribbon_pressed(&s, &overlay, id, true));
            s.execute(id, &json!({"clear": true})).unwrap();
            assert_eq!(command_state(&s, &overlay, id), CommandState::default());
        }
    }

    #[test]
    fn command_state_combines_running_and_open_without_checking_ordinary_commands() {
        use crate::cmd::state::{CommandState, StateOverlay, command_state, ribbon_pressed};
        let s = Session::default();
        let overlay = StateOverlay { running: Some("inspect.section".into()), open: ["parameters.change".into(), "view.shots_strip".into()].into() };
        assert!(command_state(&s, &overlay, "inspect.section").pressed);
        assert!(ribbon_pressed(&s, &overlay, "inspect.section", true));
        assert_eq!(command_state(&s, &overlay, "parameters.change"), CommandState { checked: None, pressed: true });
        assert_eq!(command_state(&s, &overlay, "view.shots_strip"), CommandState { checked: Some(true), pressed: true });
        assert_eq!(command_state(&s, &StateOverlay::default(), "view.shots_strip"), CommandState { checked: Some(false), pressed: false });
        assert_eq!(command_state(&s, &overlay, "solid.extrude"), CommandState::default());
    }

    fn status(s: &mut Session) -> Vec<crate::status_items::StatusItem> {
        serde_json::from_value::<crate::status_items::StatusItems>(s.execute("view.status_items", &json!({})).unwrap()).unwrap().items
    }

    #[test]
    fn newest_status_uses_activation_not_row_order_and_filters_unpresented_effects() {
        use crate::status_items::StatusId::{Continuity, Section, SurfaceAnalysis};
        let mut s = Session::default();
        s.execute("inspect.zebra", &json!({})).unwrap();
        s.execute("inspect.section", &json!({"plane":"XY"})).unwrap();
        s.execute("inspect.draft", &json!({"angle":7})).unwrap();
        assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), [SurfaceAnalysis, Section]);
        assert_eq!(s.newest_status_item(&[SurfaceAnalysis, Continuity, Section]).unwrap().command, "inspect.draft");
        s.execute("inspect.section", &json!({"plane":"XZ"})).unwrap();
        assert_eq!(s.newest_status_item(&[SurfaceAnalysis, Continuity, Section]).unwrap().id, Section);
        let before = (s.revision, s.undo.len(), s.doc.to_json(), s.status_activation.clone());
        assert_eq!(s.newest_status_item(&[SurfaceAnalysis, Continuity]).unwrap().command, "inspect.draft");
        assert_eq!((s.revision, s.undo.len(), s.doc.to_json(), s.status_activation.clone()), before);
        assert!(s.execute("inspect.zebra", &json!({"stripes":-1})).is_err());
        assert_eq!(s.status_activation, before.3);
        s.execute("inspect.draft", &json!({"clear":true})).unwrap();
        assert!(s.newest_status_item(&[SurfaceAnalysis, Continuity]).is_none());
        s.execute("inspect.zebra", &json!({})).unwrap();
        assert_eq!(s.newest_status_item(&[SurfaceAnalysis, Continuity, Section]).unwrap().command, "inspect.zebra");
    }

    #[test]
    fn newest_status_tracks_independent_continuity_and_policy_normalisation() {
        use crate::status_items::StatusId::{Continuity, SurfaceAnalysis};
        for continuity_first in [false, true] {
            let mut s = Session::default();
            boxed(&mut s, 10.0);
            s.set_single_surface_analysis(false);
            let shading = ("inspect.zebra", json!({}));
            let seams = ("inspect.continuity", json!({"edges":[[5,0,0]],"samples":5}));
            for (cmd, params) in if continuity_first { [seams, shading] } else { [shading, seams] } {
                s.execute(cmd, &params).unwrap();
            }
            let latest = if continuity_first { "inspect.zebra" } else { "inspect.continuity" };
            assert_eq!(s.newest_status_item(&[SurfaceAnalysis, Continuity]).unwrap().command, latest);
            s.set_single_surface_analysis(true);
            assert_eq!(s.newest_status_item(&[SurfaceAnalysis]).unwrap().command, latest);
            s.set_single_surface_analysis(false);
            let clear = s.newest_status_item(&[SurfaceAnalysis, Continuity]).unwrap().clear;
            s.execute(&clear.command, &json!({"clear":true})).unwrap();
            assert!(s.newest_status_item(&[SurfaceAnalysis, Continuity]).is_none());
        }
    }

    #[test]
    fn status_items_zero_seam_continuity_never_leaves_a_phantom_winner() {
        use crate::status_items::StatusId;
        for single in [false, true] {
            let mut empty = Session::default();
            empty.set_single_surface_analysis(single);
            empty.execute("inspect.zebra", &json!({"stripes":14.5})).unwrap();
            let before = (status(&mut empty), empty.latest_analysis, empty.revision);
            assert!(empty.execute("inspect.continuity", &json!({})).is_err());
            assert_eq!((status(&mut empty), empty.latest_analysis, empty.revision), before, "empty-model failure is atomic");
            for had_continuity in [false, true] {
                let mut s = Session::default();
                s.set_single_surface_analysis(single);
                boxed(&mut s, 10.0);
                for (command, params) in [
                    ("sketch.create", json!({"plane":"XY","name":"Boundary"})),
                    ("sketch.rectangle.two_point", json!({"p0":[20,20],"p1":[30,30]})),
                    ("sketch.finish", json!({})),
                    ("surface.patch", json!({"sketch":"Boundary","body_name":"Sheet"})),
                    ("inspect.zebra", json!({"stripes":14.5})),
                    ("inspect.section", json!({"plane":"XY"})),
                ] {
                    s.execute(command, &params).unwrap();
                }
                if had_continuity {
                    s.execute("inspect.continuity", &json!({"body":"Body1","edges":[[5,0,0]],"samples":5})).unwrap();
                    assert_eq!(s.continuity.len(), 1);
                    if single {
                        s.execute("inspect.zebra", &json!({"stripes":14.5})).unwrap();
                    }
                }
                s.mark_saved();
                let doc = s.doc.clone();
                let undo = s.undo.len();
                let result = s.execute("inspect.continuity", &json!({"body":"Sheet","samples":5})).unwrap();
                assert_eq!(result["summary"]["edges"], 0);
                assert_eq!(result["summary"]["skipped"], 4, "an actual one-face sheet has four open boundaries");
                assert!(s.continuity.is_empty());
                assert_eq!(s.latest_analysis, if single { None } else { Some(StatusId::SurfaceAnalysis) });
                if single {
                    assert_eq!(s.analysis, None, "single-mode successful zero-result replacement retains its existing clear semantics");
                } else {
                    assert_eq!(s.analysis, Some(SurfaceAnalysis::Zebra { stripes: 14.5, light: None }), "legacy zero result preserves shading");
                }
                let expected = if single { vec![StatusId::Section] } else { vec![StatusId::SurfaceAnalysis, StatusId::Section] };
                for policy in [true, false, true] {
                    s.set_single_surface_analysis(policy);
                    assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), expected);
                }
                assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
                assert!(!s.is_dirty());
                assert_eq!(s.undo.len(), undo);
            }
        }
    }

    #[test]
    fn status_items_legacy_policy_keeps_independent_effects_and_clears_in_both_orders() {
        use crate::status_items::StatusId::{Continuity, Section, SurfaceAnalysis};
        for continuity_first in [false, true] {
            let mut s = Session::default();
            boxed(&mut s, 10.0);
            s.mark_saved();
            let doc = s.doc.clone();
            let undo = s.undo.len();
            s.set_single_surface_analysis(false);
            let shading = ("inspect.zebra", json!({"stripes": 14.5}));
            let continuity = ("inspect.continuity", json!({"edges": [[5, 0, 0]], "samples": 5}));
            for (command, params) in if continuity_first { [continuity, shading] } else { [shading, continuity] } {
                s.execute(command, &params).unwrap();
            }
            s.execute("inspect.section", &json!({"plane": "XY"})).unwrap();
            let items = status(&mut s);
            let expected = if continuity_first { vec![Continuity, SurfaceAnalysis, Section] } else { vec![SurfaceAnalysis, Continuity, Section] };
            assert_eq!(items.iter().map(|item| item.id).collect::<Vec<_>>(), expected);
            assert_eq!(s.analysis, Some(crate::SurfaceAnalysis::Zebra { stripes: 14.5, light: None }));
            assert_eq!(s.continuity.len(), 1);
            let before = (items.clone(), s.status_order.clone(), s.latest_analysis, s.revision, s.continuity.clone());
            for (command, params) in [
                ("inspect.continuity", json!({"body": "missing"})),
                ("inspect.draft", json!({"pull": [0, 0, 0]})),
                ("inspect.zebra", json!({"stripes": -2})),
            ] {
                assert!(s.execute(command, &params).is_err());
                assert_eq!((status(&mut s), s.status_order.clone(), s.latest_analysis, s.revision, s.continuity.clone()), before);
            }
            // The legacy generic shading clear still ends Zebra, never Continuity or Section.
            s.execute("inspect.curvature_map", &json!({"clear": true})).unwrap();
            assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), vec![Continuity, Section]);
            let clear = items.iter().find(|item| item.id == Continuity).unwrap().clear.clone();
            for _ in 0..2 {
                s.execute(&clear.command, &serde_json::to_value(&clear.params).unwrap()).unwrap();
                assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), vec![Section]);
            }
            // Clear in the opposite direction leaves the shading active too.
            s.execute("inspect.zebra", &json!({})).unwrap();
            s.execute("inspect.continuity", &json!({"edges": [[5, 0, 0]]})).unwrap();
            s.execute("inspect.continuity", &json!({"clear": true})).unwrap();
            assert!(s.analysis.is_some());
            assert!(!s.section.is_empty());
            assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
            assert!(!s.is_dirty());
            assert_eq!(s.undo.len(), undo + 1, "the section's step alone");
        }
    }

    #[test]
    fn status_items_policy_switch_keeps_latest_replacement_at_oldest_group_position() {
        use crate::status_items::{StatusId, StatusSetting};
        for continuity_first in [false, true] {
            for latest_continuity in [false, true] {
                let mut s = Session::default();
                boxed(&mut s, 10.0);
                s.mark_saved();
                let doc = s.doc.clone();
                let undo = s.undo.len();
                s.set_single_surface_analysis(false);
                let shading = ("inspect.zebra", json!({}));
                let continuity = ("inspect.continuity", json!({"edges": [[5, 0, 0]], "samples": 5}));
                let (first, last) = if continuity_first { (continuity, shading) } else { (shading, continuity) };
                s.execute(first.0, &first.1).unwrap();
                s.execute("inspect.section", &json!({"plane": "XY"})).unwrap();
                s.execute(last.0, &last.1).unwrap();
                // Replacement does not move the slot, but determines the policy-switch winner.
                if latest_continuity {
                    s.execute("inspect.continuity", &json!({"edges": [[0, 5, 0]], "add": true})).unwrap();
                } else {
                    s.execute("inspect.draft", &json!({"angle": 7.5})).unwrap();
                }
                let before = status(&mut s);
                for _ in 0..3 {
                    assert_eq!(status(&mut s), before);
                }
                s.set_single_surface_analysis(true);
                let items = status(&mut s);
                assert_eq!(items.iter().map(|item| item.id).collect::<Vec<_>>(), vec![StatusId::SurfaceAnalysis, StatusId::Section]);
                assert_eq!(items[0].command, if latest_continuity { "inspect.continuity" } else { "inspect.draft" });
                if latest_continuity {
                    assert_eq!(s.analysis, None);
                    assert_eq!(items[0].setting, StatusSetting::Continuity { edge_count: 2 });
                } else {
                    assert!(s.continuity.is_empty());
                    assert!(matches!(s.analysis, Some(SurfaceAnalysis::Draft { angle, .. }) if angle == 7.5));
                }
                let revision = s.revision;
                s.set_single_surface_analysis(true);
                assert_eq!(s.revision, revision, "idempotent policy application");
                s.set_single_surface_analysis(false);
                assert_eq!(status(&mut s)[0].id, if latest_continuity { StatusId::Continuity } else { StatusId::SurfaceAnalysis });
                assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
                assert!(!s.is_dirty());
                assert_eq!(s.undo.len(), undo + 1, "the section's step alone");
                assert!(!s.scratch().single_surface_analysis());
                s.execute("file.new", &json!({})).unwrap();
                assert!(!s.single_surface_analysis(), "new/open retain SDK session configuration");
                assert!(status(&mut s).is_empty());
            }
        }
    }

    #[test]
    fn status_items_describe_every_effect_and_execute_their_own_clear() {
        use crate::status_items::{StatusId, StatusKind, StatusSetting};
        let mut s = Session::default();
        assert!(status(&mut s).is_empty());
        for (command, params, setting, has_key) in [
            (
                "inspect.zebra",
                json!({"stripes": 12.5}),
                StatusSetting::Zebra { stripes: 12.5, pattern: contract::ZebraPattern::Reflection, light: None },
                false,
            ),
            (
                "inspect.zebra",
                json!({"stripes": 12.5, "pattern": "isophote", "light": {"direction": [0, -2, 0]}}),
                StatusSetting::Zebra {
                    stripes: 12.5,
                    pattern: contract::ZebraPattern::Isophote,
                    light: Some(contract::ZebraLight { direction: [0.0, -1.0, 0.0] }),
                },
                false,
            ),
            ("inspect.draft", json!({"pull": [0, -2, 0], "angle": 3.25}), StatusSetting::Draft { pull: [0.0, -1.0, 0.0], angle_deg: 3.25 }, true),
            ("inspect.environment_map", json!({}), StatusSetting::Environment, false),
            ("inspect.accessibility", json!({"direction": [-3, 0, 0]}), StatusSetting::Accessibility { direction: [-1.0, 0.0, 0.0] }, true),
            ("inspect.curvature_map", json!({"radius": 2.75}), StatusSetting::Curvature { radius_mm: 2.75 }, true),
            (
                "inspect.thickness",
                json!({"min": 2.5, "max": "7 mm"}),
                StatusSetting::Thickness { min_mm: 2.5, max_mm: Some(7.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin_mm: 0.0 },
                true,
            ),
        ] {
            s.execute(command, &params).unwrap();
            let items = status(&mut s);
            assert_eq!(items.len(), 1);
            let item = &items[0];
            assert_eq!(item.id, StatusId::SurfaceAnalysis);
            assert_eq!(item.kind, StatusKind::Mode);
            assert_eq!(item.command, command);
            assert_eq!(item.setting, setting);
            assert_eq!(item.has_key, has_key);
            assert_eq!(item.clear.command, command);
            let params = serde_json::to_value(&item.clear.params).unwrap();
            for _ in 0..2 {
                s.execute(&item.clear.command, &params).unwrap();
                assert!(status(&mut s).is_empty());
            }
        }
        for (params, origin, normal, hatch) in [
            (json!({"plane": "XY", "at": 20, "hatch": false}), [0.0, 0.0, 20.0], [0.0, 0.0, 1.0], false),
            (json!({"plane": {"origin": [1, 2, 3], "normal": [0, 3, 4]}}), [1.0, 2.0, 3.0], [0.0, 0.6, 0.8], true),
        ] {
            s.execute("inspect.section", &params).unwrap();
            let item = status(&mut s).remove(0);
            assert_eq!(item.id, StatusId::Section);
            assert_eq!(item.kind, StatusKind::Mode);
            assert_eq!(item.command, "inspect.section");
            assert_eq!(item.setting, StatusSetting::Section { origin_mm: origin, normal, hatch });
            assert!(!item.has_key);
            s.execute(&item.clear.command, &serde_json::to_value(item.clear.params).unwrap()).unwrap();
            assert!(status(&mut s).is_empty());
        }
    }

    #[test]
    fn status_items_order_slots_by_activation_and_retain_replacement_position() {
        use crate::status_items::StatusId::{Section, SurfaceAnalysis};
        for section_first in [false, true] {
            let mut s = Session::default();
            let section = ("inspect.section", json!({"plane": "XY"}));
            let zebra = ("inspect.zebra", json!({}));
            for (command, params) in if section_first { [section, zebra] } else { [zebra, section] } {
                s.execute(command, &params).unwrap();
            }
            let expected = if section_first { vec![Section, SurfaceAnalysis] } else { vec![SurfaceAnalysis, Section] };
            assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), expected);
            s.execute("inspect.draft", &json!({"angle": 7})).unwrap();
            s.execute("inspect.section", &json!({"plane": "YZ", "at": 9})).unwrap();
            assert_eq!(
                status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(),
                expected,
                "analysis and Section replacements retain their slots"
            );
            s.execute("inspect.draft", &json!({"clear": true})).unwrap();
            assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), vec![Section]);
            s.execute("inspect.zebra", &json!({})).unwrap();
            assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), vec![Section, SurfaceAnalysis]);
            s.execute("inspect.section", &json!({"clear": true})).unwrap();
            assert_eq!(status(&mut s).len(), 1);
            s.execute("inspect.section", &json!({"plane": "XZ"})).unwrap();
            assert_eq!(status(&mut s).iter().map(|item| item.id).collect::<Vec<_>>(), vec![SurfaceAnalysis, Section]);
        }
    }

    /// The status item shows the section's planes on show: every plane hidden (or undone away)
    /// gives up its slot, and the section shown again comes after what was turned on meanwhile.
    #[test]
    fn status_items_section_slot_follows_the_planes_on_show() {
        use crate::status_items::StatusId::{Section, SurfaceAnalysis};
        let ids = |s: &mut Session| status(s).iter().map(|item| item.id).collect::<Vec<_>>();
        let mut s = Session::default();
        s.execute("inspect.section", &json!({"plane": "XY"})).unwrap();
        s.execute("inspect.section", &json!({"plane": "XZ", "add": true})).unwrap();
        s.execute("inspect.section", &json!({"hide": 1})).unwrap();
        let shown = status(&mut s);
        assert!(
            matches!(&shown[..], [item] if item.setting == crate::status_items::StatusSetting::Section { origin_mm: s.section[0].origin.into(), normal: s.section[0].normal.into(), hatch: true })
        );
        s.execute("inspect.section", &json!({"hide": 2})).unwrap();
        assert_eq!(ids(&mut s), vec![], "every plane hidden: no section on show");
        s.execute("inspect.zebra", &json!({})).unwrap();
        s.execute("inspect.section", &json!({"show": [1, 2]})).unwrap();
        assert_eq!(ids(&mut s), vec![SurfaceAnalysis, Section]);
        // The Analysis folder's eye: hidden, no section on show; shown, or a plane added, it is back.
        s.execute("inspect.section", &json!({"folder": false})).unwrap();
        assert_eq!(ids(&mut s), vec![SurfaceAnalysis], "the folder hidden: no section on show");
        s.execute("inspect.section", &json!({"folder": true})).unwrap();
        assert_eq!(ids(&mut s), vec![SurfaceAnalysis, Section]);
        s.execute("inspect.section", &json!({"folder": false})).unwrap();
        s.execute("inspect.section", &json!({"plane": "YZ", "add": true})).unwrap();
        assert_eq!(ids(&mut s), vec![SurfaceAnalysis, Section], "a plane added shows the folder again");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(ids(&mut s), vec![SurfaceAnalysis], "undone to the folder hidden");

        let mut s = Session::default();
        s.execute("inspect.section", &json!({"plane": "XY"})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.section.is_empty() && ids(&mut s).is_empty());
        s.execute("inspect.zebra", &json!({})).unwrap();
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(ids(&mut s), vec![SurfaceAnalysis, Section], "redone after Zebra, it comes after it");
    }

    /// A plane made or brought on show, or the section undone back, makes it the newest effect;
    /// hiding a plane does not.
    #[test]
    fn newest_status_follows_section_planes_made_or_shown() {
        use crate::status_items::StatusId::{Continuity, Section, SurfaceAnalysis};
        let all = [SurfaceAnalysis, Continuity, Section];
        let mut s = Session::default();
        s.execute("inspect.section", &json!({"plane": "XY"})).unwrap();
        s.execute("inspect.section", &json!({"plane": "XZ", "add": true})).unwrap();
        s.execute("inspect.zebra", &json!({})).unwrap();
        s.execute("inspect.section", &json!({"hide": 2})).unwrap();
        assert_eq!(s.newest_status_item(&all).unwrap().command, "inspect.zebra", "hiding a plane activates nothing");
        s.execute("inspect.section", &json!({"show": 2})).unwrap();
        assert_eq!(s.newest_status_item(&all).unwrap().id, Section);
        s.execute("inspect.zebra", &json!({})).unwrap();
        s.execute("inspect.section", &json!({"plane": "YZ", "add": true})).unwrap();
        assert_eq!(s.newest_status_item(&all).unwrap().id, Section);
        s.execute("inspect.zebra", &json!({})).unwrap();
        s.execute("inspect.section", &json!({"clear": true})).unwrap();
        assert_eq!(s.newest_status_item(&all).unwrap().command, "inspect.zebra");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.newest_status_item(&all).unwrap().id, Section, "undone back on show");
    }

    #[test]
    fn status_items_continuity_shares_the_analysis_slot_and_failures_keep_effects() {
        use crate::status_items::{StatusId, StatusSetting};
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        s.execute("inspect.zebra", &json!({})).unwrap();
        s.execute("inspect.section", &json!({"plane": "XY"})).unwrap();
        s.execute("inspect.continuity", &json!({"edges": [[5, 0, 0]]})).unwrap();
        assert_eq!(s.analysis, None);
        let continuity = status(&mut s)[0].clone();
        assert_eq!(continuity.id, StatusId::SurfaceAnalysis);
        assert_eq!(continuity.command, "inspect.continuity");
        assert_eq!(continuity.setting, StatusSetting::Continuity { edge_count: 1 });
        assert!(!continuity.has_key);
        s.execute("inspect.continuity", &json!({"edges": [[0, 5, 0]], "add": true})).unwrap();
        assert_eq!(status(&mut s)[0].setting, StatusSetting::Continuity { edge_count: 2 });
        let before = status(&mut s);
        let order = s.status_order.clone();
        let effects = (s.analysis, s.continuity.clone(), s.section.clone(), s.section_hatch, s.revision);
        for (command, params) in [
            ("inspect.continuity", json!({"body": "missing"})),
            ("inspect.continuity", json!({"samples": 2})),
            ("inspect.draft", json!({"pull": [0, 0, 0]})),
            ("inspect.zebra", json!({"stripes": -1})),
            ("inspect.section", json!({"plane": {"normal": [0, 0, 0]}})),
        ] {
            assert!(s.execute(command, &params).is_err());
            assert_eq!(status(&mut s), before);
            assert_eq!(s.status_order, order);
            assert_eq!((s.analysis, s.continuity.clone(), s.section.clone(), s.section_hatch, s.revision), effects);
        }
        s.execute("inspect.draft", &json!({})).unwrap();
        assert!(s.continuity.is_empty());
        let before = status(&mut s);
        assert!(s.execute("inspect.continuity", &json!({"body": "missing"})).is_err());
        assert_eq!(status(&mut s), before, "failed Continuity activation keeps surface shading and ordering");
        s.execute(&continuity.clear.command, &serde_json::to_value(continuity.clear.params).unwrap()).unwrap();
        assert_eq!(status(&mut s)[0].command, "inspect.draft", "stale continuity clear keeps replacement");
        s.execute("inspect.continuity", &json!({"edges": [[5, 0, 0]]})).unwrap();
        let item = status(&mut s).remove(0);
        s.execute(&item.clear.command, &serde_json::to_value(item.clear.params).unwrap()).unwrap();
        assert_eq!(status(&mut s).len(), 1);
        assert_eq!(status(&mut s)[0].id, StatusId::Section);
    }

    #[test]
    fn status_items_queries_are_read_only_even_during_a_stale_live_drag() {
        use std::sync::Arc;
        let mut s = Session::default();
        for (command, params) in [
            ("sketch.create", json!({"plane":"XY"})),
            ("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[25,20]})),
            ("sketch.dimension", json!({"entities":["l1"],"value":20})),
            ("sketch.dimension", json!({"entities":["l2"],"value":15})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance":5})),
            ("inspect.zebra", json!({"stripes": 10.5})),
            ("inspect.section", json!({"plane":"XY", "at": 2})),
            ("sketch.edit", json!({"sketch":"Sketch1","restore_marker":false})),
        ] {
            s.execute(command, &params).unwrap();
        }
        let effects = status(&mut s);
        s.execute("sketch.drag", &json!({"entity":"l1.start","from":[5,5],"to":[4,5],"live":true})).unwrap();
        assert!(s.model.is_stale());
        let doc = s.doc.clone();
        let model = s.model.state();
        let selection = s.selection.clone();
        let before = (s.revision, s.undo.len(), s.redo.len(), s.is_dirty(), s.evaluations, s.status_order.clone());
        for _ in 0..3 {
            assert_eq!(status(&mut s), effects);
        }
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert!(Arc::ptr_eq(&model, &s.model.state()));
        assert!(s.model.is_stale());
        assert_eq!(s.selection, selection);
        assert_eq!((s.revision, s.undo.len(), s.redo.len(), s.is_dirty(), s.evaluations, s.status_order.clone()), before);
        assert!(s.scratch().status_items().is_empty(), "scratch sessions have no persistent view effects");
        s.execute("file.new", &json!({})).unwrap();
        assert!(status(&mut s).is_empty());
        assert!(s.status_order.is_empty(), "new design resets transient chronology");
    }

    #[test]
    fn continuity_details_never_validate_old_matching_geometry_during_a_live_drag() {
        use std::sync::Arc;
        let mut s = Session::default();
        for (command, params) in [
            ("sketch.create", json!({"plane":"XY"})),
            ("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[25,20]})),
            ("sketch.dimension", json!({"entities":["l1"],"value":20})),
            ("sketch.dimension", json!({"entities":["l2"],"value":15})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance":5})),
            ("inspect.continuity", json!({"samples":5})),
            ("sketch.edit", json!({"sketch":"Sketch1","restore_marker":false})),
        ] {
            s.execute(command, &params).unwrap();
        }
        let records = s.continuity.clone();
        assert!(!records.is_empty());
        assert!(s.continuity_details().iter().all(|row| row.current));
        let before_drag = s.model.state();
        s.execute("sketch.drag", &json!({"entity":"l1.start","from":[5,5],"to":[4,5],"live":true})).unwrap();
        assert!(s.model.is_stale());
        // The live solver replaces ModelState to show the moved sketch, while retaining
        // its old downstream B-rep body. That body/key, not the whole container Arc,
        // is the misleading geometry the pure descriptor must refuse.
        let retained_model = s.model.state();
        assert!(before_drag.body(&records[0].body).unwrap().body.same_shape(&retained_model.body(&records[0].body).unwrap().body));
        assert_eq!(
            retained_model.body(&records[0].body).unwrap().geometry_key(),
            records[0].details.geometry_key,
            "this real pending edit retains exactly the misleading old matching geometry key"
        );
        let document = s.doc.clone();
        let before = (s.revision, s.undo.len(), s.redo.len(), s.is_dirty(), s.evaluations, s.status_order.clone());
        for _ in 0..3 {
            let reply = s.execute("view.status_details", &json!({})).unwrap();
            assert!(reply["continuity"].as_array().unwrap().iter().all(|row| row["current"] == false));
            assert!(s.continuity_target_points(&records[0].body, records[0].edge).is_none());
        }
        assert!(s.model.is_stale());
        assert!(Arc::ptr_eq(&document, &s.doc));
        assert!(Arc::ptr_eq(&retained_model, &s.model.state()));
        assert_eq!(s.continuity, records, "query does not clean or fabricate measurements");
        assert_eq!((s.revision, s.undo.len(), s.redo.len(), s.is_dirty(), s.evaluations, s.status_order.clone()), before);
        s.execute("sketch.drag_end", &json!({})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("inspect.continuity", &json!({"samples":5})).unwrap();
        assert!(!s.model.is_stale());
        assert!(s.continuity_details().iter().all(|row| row.current));
        let fresh = &s.continuity[0];
        assert!(s.continuity_target_points(&fresh.body, fresh.edge).is_some(), "normal fresh evaluation/measurement restores valid targets");
    }

    /// The edges of the first body of a continuity reply.
    fn edges(v: &Value) -> &Vec<Value> {
        v["bodies"][0]["edges"].as_array().unwrap_or_else(|| panic!("no edges in {v}"))
    }

    /// The seams that read as tangent (within 0.01° of the neighbouring face).
    fn tangent(edges: &[Value]) -> Vec<&Value> {
        edges.iter().filter(|e| e["normal_angle_deg"]["value"].as_f64().unwrap_or(f64::NAN) < 0.01).collect()
    }

    #[test]
    fn surface_analyses_are_view_state() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let undo = s.undo.len();
        s.execute("inspect.zebra", &json!({"stripes": 20})).unwrap();
        assert_eq!(s.analysis, Some(SurfaceAnalysis::Zebra { stripes: 20.0, light: None }));
        s.execute("inspect.draft", &json!({"pull": [0, 0, 2], "angle": 3})).unwrap();
        assert!(matches!(s.analysis, Some(SurfaceAnalysis::Draft { angle, .. }) if angle == 3.0));
        s.execute("inspect.curvature_map", &json!({})).unwrap();
        assert!(matches!(s.analysis, Some(SurfaceAnalysis::Curvature { radius }) if (radius - 300f64.sqrt() / 10.0).abs() < 1e-6));
        s.execute("inspect.environment_map", &json!({})).unwrap();
        assert_eq!(s.analysis, Some(SurfaceAnalysis::Environment));
        s.execute("inspect.accessibility", &json!({"direction": [0, 0, -3]})).unwrap();
        assert_eq!(s.analysis, Some(SurfaceAnalysis::Access { dir: cad_values::Vec3::new(0.0, 0.0, -1.0) }));
        s.execute("inspect.curvature_map", &json!({"clear": true})).unwrap();
        assert_eq!(s.analysis, None);
        assert_eq!(s.undo.len(), undo, "no undo steps");
        assert!(s.execute("inspect.zebra", &json!({"stripes": 0})).is_err());
        assert!(s.execute("inspect.draft", &json!({"pull": [0, 0, 0]})).is_err());
    }

    /// A box edge: the faces meet exactly (G0) and square to each other (G1), so the analysis
    /// must read 0 gap and 90°, and must keep its seams as view state without an undo step.
    #[test]
    fn continuity_reports_a_box_edge_as_a_gap_free_right_angle() {
        let mut s = Session::default();
        boxed(&mut s, 20.0);
        let undo = s.undo.len();
        let v = s.execute("inspect.continuity", &json!({})).unwrap();
        assert_eq!(edges(&v).len(), 12);
        for e in edges(&v) {
            let gap = e["gap_mm"]["value"].as_f64().unwrap();
            let angle = e["normal_angle_deg"]["value"].as_f64().unwrap();
            let jump = e["curvature_jump_per_mm"]["value"].as_f64().unwrap();
            assert!(gap < 1e-6, "gap {gap} in {e}");
            assert!((angle - 90.0).abs() < 1e-9, "angle {angle} in {e}");
            assert!(jump < 1e-9, "curvature jump {jump} in {e}");
            assert_eq!(e["verdict"], json!("sharp"), "{e}");
            assert_eq!(e["order"], json!("g0"), "{e}");
            assert_eq!(e["samples"], json!(33), "{e}");
            assert!((e["length_mm"].as_f64().unwrap() - 20.0).abs() < 1e-9, "{e}");
            assert_eq!(e["normal_angle_deg"]["at"].as_array().map(Vec::len), Some(3), "{e}");
            let f = e["normal_angle_deg"]["edge_fraction"].as_f64().unwrap();
            assert!((0.0..=1.0).contains(&f), "{e}");
        }
        assert_eq!(v["analysis"], json!("continuity"));
        assert_eq!(v["samples"], json!(33));
        assert_eq!(
            v["tolerances"],
            json!({"gap_mm": 1e-3, "angle_deg": 1.0, "curvature_per_mm": 0.01, "curvature_change_per_mm2": 1e-3, "curvature_change_rate_per_mm3": 1e-4})
        );
        assert_eq!(v["summary"]["orders"], json!({"g0": 12, "g1": 0, "g2": 0, "g3": 0, "g4": 0}));
        assert_eq!(v["summary"]["edges"], json!(12));
        assert_eq!(v["summary"]["sharp"], json!(12));
        assert_eq!(v["summary"]["worst"], json!("sharp"));
        assert_eq!(s.continuity.len(), 12, "the seams are kept for the viewport");
        assert_eq!(s.undo.len(), undo, "no undo step");
        assert_eq!(s.analysis, None, "only the Continuity analysis is active");
    }

    /// A rolling-ball fillet is tangent to the faces it joins but not curvature continuous: its
    /// two seams read ~0° with the fillet's 1 / radius curvature jump against the planes.
    #[test]
    fn continuity_finds_the_fillet_seams_tangent_and_their_curvature_jump() {
        let mut s = Session::default();
        boxed(&mut s, 20.0);
        s.execute("solid.fillet", &json!({"edges": [[20, 20, 10]], "radius": 4})).unwrap();
        let v = s.execute("inspect.continuity", &json!({})).unwrap();
        assert_eq!(edges(&v).len(), 15, "the rounded edge leaves three new edges behind: {v}");
        let seams = tangent(edges(&v));
        assert_eq!(seams.len(), 2, "the fillet meets its two neighbours tangentially: {v}");
        for e in seams {
            assert!(e["gap_mm"]["value"].as_f64().unwrap() < 1e-6, "{e}");
            let jump = e["curvature_jump_per_mm"]["value"].as_f64().unwrap();
            assert!((jump - 0.25).abs() < 1e-6, "1 / radius 4: {e}");
            assert_eq!(e["verdict"], json!("curvature_jump"), "{e}");
            assert_eq!(e["order"], json!("g1"), "a plane tangent to a cylinder is G1, not G2: {e}");
            assert!(e["curvature_change_jump_per_mm2"]["value"].as_f64().unwrap() < 1e-9, "{e}");
            assert!(e["curvature_change_rate_jump_per_mm3"]["value"].as_f64().unwrap() < 1e-9, "{e}");
        }
        assert_eq!(v["summary"]["orders"]["g1"], json!(2));
        assert_eq!(s.continuity.iter().filter(|seam| seam.order == Some(crate::kernel::Continuity::G1)).count(), 2);
        assert_eq!(v["summary"]["curvature_jump"], json!(2));
        assert_eq!(v["summary"]["sharp"], json!(13));
        assert_eq!(v["summary"]["smooth"], json!(0));
    }

    /// A slot's straight wall runs tangentially into its arc wall: the join is G1 but its
    /// curvature jumps by the arc's 1 / radius, which is exactly what a Class-A check looks for.
    #[test]
    fn continuity_reports_one_over_the_radius_where_a_line_meets_an_arc() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.slot.center_point", &json!({"center": [0, 0], "end": [20, 0], "width": 10})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 5})).unwrap();
        let v = s.execute("inspect.continuity", &json!({"angle_tolerance_deg": 0.01})).unwrap();
        let seams = tangent(edges(&v));
        assert_eq!(seams.len(), 4, "a slot has four line-to-arc joins: {v}");
        for e in seams {
            assert!(e["gap_mm"]["value"].as_f64().unwrap() < 1e-6, "{e}");
            let jump = e["curvature_jump_per_mm"]["value"].as_f64().unwrap();
            assert!((jump - 0.2).abs() < 1e-6, "1 / radius 5: {e}");
            assert_eq!(e["verdict"], json!("curvature_jump"), "{e}");
        }
        assert_eq!(v["summary"]["curvature_jump"], json!(4));
    }

    /// `clear` takes the shading away, and every continuity call stays view state.
    #[test]
    fn continuity_is_view_state_and_clears() {
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        let undo = s.undo.len();
        s.execute("inspect.continuity", &json!({"samples": 5})).unwrap();
        assert_eq!(s.continuity.len(), 12);
        assert_eq!(s.undo.len(), undo, "no undo step");
        let cleared = s.execute("inspect.continuity", &json!({"clear": true})).unwrap();
        assert_eq!(cleared["cleared"], json!(true));
        assert!(s.continuity.is_empty(), "clear leaves nothing shaded");
        assert_eq!(s.undo.len(), undo);
    }

    /// `add` keeps what is shaded and adds the picked edges: an edge measured again replaces its
    /// seam instead of drawing it twice, and a call without `add` starts over.
    #[test]
    fn continuity_add_keeps_the_seams_shown() {
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        s.execute("inspect.continuity", &json!({"edges": [[5, 0, 0]]})).unwrap();
        assert_eq!(s.continuity.len(), 1);
        let v = s.execute("inspect.continuity", &json!({"edges": [[0, 5, 0]], "add": true})).unwrap();
        assert_eq!(edges(&v).len(), 1, "the reply covers the edges this call measured: {v}");
        assert_eq!(s.continuity.len(), 2, "the first seam stays");
        s.execute("inspect.continuity", &json!({"edges": [[5, 0, 0]], "add": true, "samples": 5})).unwrap();
        assert_eq!(s.continuity.len(), 2, "measured again, not added twice");
        assert!(s.continuity.iter().any(|seam| seam.points.len() == 5), "with its new reading");
        assert!(s.continuity.iter().all(|seam| seam.body == "Body1"), "{:?}", s.continuity);
        s.execute("inspect.continuity", &json!({"edges": [[10, 5, 0]]})).unwrap();
        assert_eq!(s.continuity.len(), 1, "without `add` the shading starts over");
        s.execute("inspect.continuity", &json!({"add": true})).unwrap();
        assert_eq!(s.continuity.len(), 12, "every edge once");
    }

    /// A sheet named `name`: the sketched curve `curve` extruded `height` along Z.
    fn sheet(s: &mut Session, name: &str, curve: (&str, Value), height: f64) {
        let sketch = format!("{name} path");
        s.execute("sketch.create", &json!({"plane": "XY", "name": sketch})).unwrap();
        let drawn = s.execute(curve.0, &curve.1).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let params = json!({"sketch": sketch, "curves": drawn["created"]["curves"], "distance": height, "body_name": name});
        s.execute("surface.extrude", &params).unwrap();
    }

    fn line(from: [f64; 2], to: [f64; 2]) -> (&'static str, Value) {
        ("sketch.line", json!({"points": [from, to]}))
    }

    /// A design with sheet Side, the line (0, 0) to (20, 0) extruded 8 mm, and sheet Top beside it
    /// from `curve`.
    fn side_and_top(curve: (&str, Value), height: f64) -> Session {
        let mut s = Session::default();
        sheet(&mut s, "Side", line([0.0, 0.0], [20.0, 0.0]), 8.0);
        sheet(&mut s, "Top", curve, height);
        s
    }

    /// The five sheets Top of #40197's table with their heights: in line with Side, moved 0.02 mm
    /// across it, turned 1.5 degrees about the seam, a tangent arc of diameter 20, and in line but
    /// only 5 mm high.
    fn tops() -> [((&'static str, Value), f64); 5] {
        let turn = 1.5f64.to_radians();
        [
            (line([20.0, 0.0], [32.0, 0.0]), 8.0),
            (line([20.0, 0.02], [32.0, 0.02]), 8.0),
            (line([20.0, 0.0], [20.0 + 12.0 * turn.det_cos(), 12.0 * turn.det_sin()]), 8.0),
            (("sketch.arc.center_point", json!({"center": [20, 10], "start": [20, 0], "end": [30, 10]})), 8.0),
            (line([20.0, 0.0], [32.0, 0.0]), 5.0),
        ]
    }

    /// The gap, angle and curvature jump a seam row reads.
    fn measures(row: &Value) -> [f64; 3] {
        ["gap_mm", "normal_angle_deg", "curvature_jump_per_mm"].map(|key| row[key]["value"].as_f64().unwrap_or_else(|| panic!("no {key} in {row}")))
    }

    fn near(a: f64, b: f64, by: f64) -> bool {
        (a - b).abs() <= by
    }

    /// The seam between two bodies that are not joined (#40197), with the default tolerances: its
    /// gap, angle, curvature jump, order and length are what the two sheets were drawn with, the
    /// part of the taller sheet's edge past the shorter one is open with its length, and the reply
    /// is the same whichever body is named first. The design is not touched.
    #[test]
    fn continuity_between_two_sheets_reads_what_they_were_drawn_with() {
        let expected = [
            ([0.0, 0.0, 0.0], json!("g4"), "smooth", 8.0),
            ([0.02, 0.0, 0.0], json!(null), "gap", 8.0),
            ([0.0, 1.5, 0.0], json!("g0"), "sharp", 8.0),
            ([0.0, 0.0, 0.1], json!("g1"), "curvature_jump", 8.0),
            ([0.0, 0.0, 0.0], json!("g4"), "open", 5.0),
        ];
        for ((curve, height), (values, order, worst, length)) in tops().into_iter().zip(expected) {
            let mut s = side_and_top(curve, height);
            let (doc, undo, bodies) = (s.doc.clone(), s.undo.len(), s.model.state());
            let v = s.execute("inspect.continuity", &json!({"between": ["Side", "Top"]})).unwrap();
            let [seam] = v["seams"].as_array().unwrap().as_slice() else { panic!("one seam: {v}") };
            for (got, want) in measures(seam).into_iter().zip(values) {
                assert!(near(got, want, 1e-9), "{got} for {want}: {seam}");
            }
            assert_eq!(seam["order"], order, "{seam}");
            assert!(near(seam["length_mm"].as_f64().unwrap(), length, 1e-9), "{seam}");
            assert_eq!(seam["bodies"], json!(["Side", "Top"]));
            assert_eq!(v["search_mm"], json!(0.5), "the distance used is in the reply");
            assert_eq!(v["summary"]["worst"], json!(worst), "{v}");
            let open = v["open"].as_array().unwrap();
            if height < 8.0 {
                let [piece] = open.as_slice() else { panic!("one open piece: {v}") };
                assert_eq!(piece["body"], json!("Side"));
                assert!(near(piece["length_mm"].as_f64().unwrap(), 3.0, 1e-9), "{piece}");
                assert_eq!((v["summary"]["smooth"].clone(), v["summary"]["open"].clone()), (json!(1), json!(1)), "{v}");
            } else {
                assert!(open.is_empty(), "{v}");
                assert_eq!(v["summary"]["open_length_mm"].to_string(), "0.0", "{v}");
            }
            // The worst spot is a point of the seam.
            let at: [f64; 3] = serde_json::from_value(seam["normal_angle_deg"]["at"].clone()).unwrap();
            assert!(near(at[0], 20.0, 1e-9) && near(at[1], 0.0, 1e-9) && (0.0..=8.0).contains(&at[2]), "{seam}");
            assert_eq!(s.execute("inspect.continuity", &json!({"between": ["Top", "Side"]})).unwrap(), v, "the order of the bodies");
            // Shaded and listed as a seam inside a body, with the other body beside it.
            assert_eq!((s.continuity.len(), s.continuity_open.len()), (1, open.len()));
            let details = s.execute("view.status_details", &json!({})).unwrap();
            let row = &details["continuity"][0];
            assert_eq!(row["gap_mm"], seam["gap_mm"]["value"]);
            assert_eq!(
                (row["between"]["body"].clone(), row["between"]["search_mm"].clone(), row["current"].clone()),
                (json!("Top"), json!(0.5), json!(true))
            );
            assert_eq!(s.active_analysis(), Some("inspect.continuity"));
            assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && std::sync::Arc::ptr_eq(&bodies, &s.model.state()));
            assert_eq!(s.undo.len(), undo, "no undo step");
        }
    }

    /// Sheet Side, the line (0, 0) to (40, 0) extruded 20 mm, and sheet Hood, lofted from its upper
    /// edge with the same curvature there (G2) to a spline 16 mm above: the change of the curvature
    /// jumps along the seam, most at a point inside it. Nothing asks the loft for G3.
    fn side_and_hood() -> Session {
        let mut s = Session::default();
        sheet(&mut s, "Side", line([0.0, 0.0], [40.0, 0.0]), 20.0);
        s.execute("sketch.create", &json!({"plane": "XY", "offset": 36, "name": "Rail"})).unwrap();
        let rail = s.execute("sketch.spline.fit_point", &json!({"points": [[0, 2], [12, 8], [28, 10], [40, 4]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        let sections = json!([{"body": "Side", "edges": [[20, 0, 20]]}, {"sketch": "Rail", "curves": rail["created"]["curves"]}]);
        s.execute("surface.loft", &json!({"sections": sections, "continuity": ["g2", "g0"], "body_name": "Hood"})).unwrap();
        s
    }

    /// A join that meets G2 (#44727), inside a body and between two: its limit is the G3 measure,
    /// its largest value and where that is. Moving only the G3 limit across that value moves the
    /// order between G2 and G3, and G4, whose limit stays, is what limits it then. The verdict
    /// asks for G2 only and stays.
    #[test]
    fn a_g3_limit_across_the_worst_jump_moves_the_order_of_a_g2_join() {
        for between in [false, true] {
            let mut s = side_and_hood();
            let mut call = json!({"between": ["Side", "Hood"]});
            if !between {
                s.execute("surface.stitch", &json!({"bodies": ["Side", "Hood"], "allow_open": true, "body_name": "Skin"})).unwrap();
                call = json!({"body": "Skin", "edges": [[20, 0, 20]]});
            }
            let mut read = |limit: Option<f64>| {
                if let Some(limit) = limit {
                    call["curvature_change_tolerance_per_mm2"] = json!(limit);
                }
                let v = s.execute("inspect.continuity", &call).unwrap();
                let seam = if between { v["seams"][0].clone() } else { edges(&v)[0].clone() };
                let row = s.continuity_details().remove(0);
                assert_eq!(serde_json::to_value(row.limit).unwrap(), seam["limit"], "the details name the same limit");
                assert_eq!((json!(row.order), json!(row.faces)), (seam["order"].clone(), seam["faces"].clone()));
                assert_eq!(seam["faces"].as_array().map(Vec::len), Some(2), "{seam}");
                (seam, row.curvature_change_tolerance_per_mm2, row.curvature_change_rate_tolerance_per_mm3)
            };
            let (seam, change, rate) = read(None);
            assert_eq!((change, rate), (1e-3, 1e-4), "the defaults");
            let worst = seam["curvature_change_jump_per_mm2"].clone();
            let most = worst["value"].as_f64().unwrap();
            assert!(measures(&seam)[2] < 1e-6 && most > 0.1, "{seam}");
            assert_eq!((seam["order"].clone(), seam["verdict"].clone()), (json!("g2"), json!("smooth")), "{seam}");
            assert_eq!(
                seam["limit"],
                json!({"order": "g3", "measure": "curvature_change_jump_per_mm2", "value": most, "tolerance": 1e-3,
                       "at": worst["at"], "edge_fraction": worst["edge_fraction"]})
            );
            let at: [f64; 3] = serde_json::from_value(worst["at"].clone()).unwrap();
            assert!(at[0] > 1.0 && at[0] < 39.0 && near(at[1], 0.0, 1e-6) && near(at[2], 20.0, 1e-6), "inside the seam: {seam}");
            for (limit, order, next) in [(most * 0.999, "g2", "g3"), (most, "g3", "g4"), (most * 1.001, "g3", "g4")] {
                let (seam, change, rate) = read(Some(limit));
                assert_eq!((change, rate), (limit, 1e-4), "only the G3 limit moves");
                assert_eq!((seam["order"].clone(), seam["limit"]["order"].clone()), (json!(order), json!(next)), "{limit}: {seam}");
                assert_eq!((seam["verdict"].clone(), seam["curvature_change_jump_per_mm2"].clone()), (json!("smooth"), worst.clone()));
            }
        }
    }

    /// A 90 degree edge with the limits of the report #44727 stays at G0 and is limited by its
    /// angle; a limit below 0 is refused for each order, and leaves what is shown.
    #[test]
    fn the_g3_and_g4_limits_neither_pass_a_right_angle_nor_go_below_zero() {
        let mut s = Session::default();
        boxed(&mut s, 40.0);
        let call = json!({"edges": [[20, 0, 0]], "samples": 5, "curvature_change_tolerance_per_mm2": 0.002, "curvature_change_rate_tolerance_per_mm3": 0.0003});
        let v = s.execute("inspect.continuity", &call).unwrap();
        let [edge] = edges(&v).as_slice() else { panic!("one edge: {v}") };
        assert_eq!((edge["order"].clone(), edge["verdict"].clone()), (json!("g0"), json!("sharp")), "{edge}");
        assert_eq!((edge["samples"].clone(), edge["unmeasured_samples"].clone()), (json!(5), json!(0)));
        assert_eq!((edge["limit"]["order"].clone(), edge["limit"]["tolerance"].clone()), (json!("g1"), json!(1.0)), "{edge}");
        assert!(near(edge["limit"]["value"].as_f64().unwrap(), 90.0, 1e-9), "{edge}");
        let shown = s.continuity.clone();
        assert_eq!(shown[0].details.tolerances()[3..], [0.002, 0.0003]);
        for limit in ["curvature_change_tolerance_per_mm2", "curvature_change_rate_tolerance_per_mm3"] {
            let error = s.execute("inspect.continuity", &json!({limit: -0.001})).unwrap_err().to_string();
            assert!(error.contains(limit), "{error}");
            assert_eq!(s.continuity, shown);
        }
    }

    /// The tip of a cone has no tangent plane: the two edges that end there read one station less,
    /// say so, and stay at the order of the stations that were read.
    #[test]
    fn a_station_without_derivatives_is_counted_apart_from_the_failures() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XZ"})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [10, 0], [0, 20], [0, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.revolve", &json!({"axis": "Z", "angle": 90})).unwrap();
        let v = s.execute("inspect.continuity", &json!({})).unwrap();
        let unread = |e: &&Value| e["unmeasured_samples"] == 1;
        assert_eq!(edges(&v).iter().filter(unread).count(), 2, "{v}");
        for e in edges(&v) {
            assert_eq!(e["samples"].as_u64().unwrap() + e["unmeasured_samples"].as_u64().unwrap(), 33, "{e}");
            assert_eq!(e["order"], json!("g0"), "{e}");
        }
        assert!(v["bodies"][0].get("unmeasured_edges").is_none(), "each edge has an order: {v}");
        let rows = s.continuity_details();
        assert_eq!(rows.iter().filter(|row| row.unmeasured_samples == 1 && row.samples == 32).count(), 2);
    }

    /// Stitched, the seam inside the new body reads the numbers measured between the two before.
    #[test]
    fn continuity_between_two_sheets_reads_as_their_stitched_seam() {
        let [flat, _, turned, arc, _] = tops();
        for (curve, height) in [flat, turned, arc] {
            let mut s = side_and_top(curve, height);
            let v = s.execute("inspect.continuity", &json!({"between": ["Side", "Top"]})).unwrap();
            let before = v["seams"][0].clone();
            s.execute("surface.stitch", &json!({"bodies": ["Side", "Top"], "allow_open": true})).unwrap();
            let v = s.execute("inspect.continuity", &json!({"body": "Side", "edges": [[20, 0, 4]]})).unwrap();
            let after = &edges(&v)[0];
            for (a, b) in measures(&before).into_iter().zip(measures(after)) {
                assert!(near(a, b, 1e-9), "{before} then {after}");
            }
            assert_eq!((&before["order"], &before["verdict"]), (&after["order"], &after["verdict"]));
            assert!(near(before["length_mm"].as_f64().unwrap(), after["length_mm"].as_f64().unwrap(), 1e-9), "{before} then {after}");
        }
    }

    /// Edges that cross at a point are no seam: nothing was measured, so nothing passes.
    #[test]
    fn continuity_between_sheets_that_cross_finds_no_seam() {
        let mut s = side_and_top(line([10.0, -5.0], [10.0, 5.0]), 8.0);
        let v = s.execute("inspect.continuity", &json!({"between": ["Side", "Top"]})).unwrap();
        assert_eq!((v["seams"].clone(), v["summary"]["edges"].clone(), v["summary"]["worst"].clone()), (json!([]), json!(0), json!("open")), "{v}");
        assert_eq!(v["summary"]["skipped"], json!(8), "both outlines: {v}");
        // An edge asked for is open over its whole length.
        let v = s.execute("inspect.continuity", &json!({"between": [{"body": "Side", "edges": [[5, 0, 8]]}, "Top"]})).unwrap();
        assert_eq!((v["seams"].clone(), v["summary"]["open"].clone()), (json!([]), json!(1)), "{v}");
        assert!(near(v["summary"]["open_length_mm"].as_f64().unwrap(), 20.0, 1e-9), "{v}");
        assert_eq!((s.continuity.len(), s.continuity_open.len()), (0, 1), "shaded as open");
        assert!(status(&mut s).iter().any(|item| item.command == "inspect.continuity"), "an open piece alone is on show");
        s.execute("inspect.continuity", &json!({"clear": true})).unwrap();
        assert!(!s.continuity_shown() && s.active_analysis().is_none());
    }

    /// One free edge of each body measures that pair alone, and the search distance decides what
    /// is one seam.
    #[test]
    fn continuity_between_two_free_edges_and_a_search_distance() {
        let mut s = side_and_top(line([20.3, 0.0], [32.0, 0.0]), 8.0);
        let picked = json!([{"body": "Side", "edges": [[20, 0, 4]]}, {"body": "Top", "edges": [[20.3, 0, 4]]}]);
        let v = s.execute("inspect.continuity", &json!({"between": picked})).unwrap();
        // A slit in the plane of both sheets is a gap though their surfaces run on.
        assert!(near(measures(&v["seams"][0])[0], 0.3, 1e-9), "{v}");
        assert_eq!((v["summary"]["worst"].clone(), v["summary"]["open"].clone()), (json!("gap"), json!(0)), "{v}");
        let index = v["seams"][0]["edges"].clone();
        let by_index = json!([{"body": "Side", "edges": [{"index": index[0]}]}, {"body": "Top", "edges": [{"index": index[1]}]}]);
        assert_eq!(s.execute("inspect.continuity", &json!({"between": by_index})).unwrap(), v);
        // Closer than the slit there is no partner: both edges are open.
        let v = s.execute("inspect.continuity", &json!({"between": picked, "search_mm": 0.1})).unwrap();
        assert_eq!(
            (v["summary"]["edges"].clone(), v["summary"]["open"].clone(), v["summary"]["worst"].clone()),
            (json!(0), json!(2), json!("open")),
            "{v}"
        );
        assert!(near(v["summary"]["open_length_mm"].as_f64().unwrap(), 16.0, 1e-9), "{v}");
        // Of the whole bodies nothing was asked for by name: all eight edges are outline, none is
        // listed as open and no pair is left unmeasured. Without a seam nothing passes.
        let v = s.execute("inspect.continuity", &json!({"between": ["Side", "Top"], "search_mm": 0.1})).unwrap();
        assert_eq!((v["seams"].clone(), v["open"].clone()), (json!([]), json!([])), "{v}");
        let count = |key: &str| v["summary"][key].as_u64();
        assert_eq!(["edges", "open", "skipped", "unmeasured"].map(count), [0, 0, 8, 0].map(Some), "{v}");
        assert_eq!(v["summary"]["worst"], json!("open"), "{v}");
    }

    /// What is left of the longer edge is open however far off the other runs: 0.3 mm of an 8 mm
    /// edge beside one 7.7 mm long and 0.4 mm away.
    #[test]
    fn continuity_between_lists_a_remainder_shorter_than_the_gap() {
        let mut s = side_and_top(line([20.0, 0.4], [32.0, 0.4]), 7.7);
        let v = s.execute("inspect.continuity", &json!({"between": ["Side", "Top"]})).unwrap();
        let [seam] = v["seams"].as_array().unwrap().as_slice() else { panic!("one seam: {v}") };
        assert!(near(measures(seam)[0], 0.4, 1e-9) && near(seam["length_mm"].as_f64().unwrap(), 7.7, 1e-9), "{seam}");
        let [piece] = v["open"].as_array().unwrap().as_slice() else { panic!("one open piece: {v}") };
        assert_eq!(piece["body"], json!("Side"));
        assert!(near(piece["length_mm"].as_f64().unwrap(), 0.3, 1e-9), "{piece}");
        assert_eq!(v["summary"]["worst"], json!("open"), "{v}");
    }

    /// `add` replaces what an earlier measurement of the same two bodies found and keeps the rest;
    /// a change of either body ends the reading's hold on the geometry.
    #[test]
    fn continuity_between_joins_the_seams_shown_and_follows_both_bodies() {
        let mut s = side_and_top(line([20.0, 0.0], [32.0, 0.0]), 5.0);
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0], "body_name": "Block"})).unwrap();
        s.execute("inspect.continuity", &json!({"body": "Block"})).unwrap();
        for between in [["Side", "Top"], ["Top", "Side"]] {
            s.execute("inspect.continuity", &json!({"between": between, "add": true})).unwrap();
            assert_eq!((s.continuity.len(), s.continuity_open.len()), (13, 1), "measured again, not added twice");
        }
        let undo = s.undo.len();
        assert!(s.continuity_details().iter().all(|row| row.current) && s.continuity_open_details().iter().all(|row| row.current));
        s.execute("solid.move", &json!({"bodies": ["Top"], "translate": [0, 1, 0]})).unwrap();
        assert_eq!(s.continuity_details().iter().filter(|row| !row.current).count(), 1, "the seam to the moved body alone");
        assert!(s.continuity_open_details().iter().all(|row| !row.current));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.undo.len(), undo);
        assert!(s.continuity_details().iter().all(|row| row.current));
        s.execute("inspect.continuity", &json!({"body": "Block", "edges": [{"index": 0}]})).unwrap();
        assert_eq!((s.continuity.len(), s.continuity_open.len()), (1, 0), "without `add` the shading starts over");
    }

    /// With `add` a measurement of two bodies replaces what an earlier one found along the same edges
    /// and keeps what lies along others (solidcraft#44799). Top goes round from one upright edge of Side
    /// to the other, 5 high beside 8, so each of the two seams leaves 3 mm of Side's edge open.
    #[test]
    fn continuity_between_other_edges_of_the_same_bodies_keeps_the_first_ones() {
        let mut s = side_and_top(("sketch.line", json!({"points": [[20, 0], [20, 10], [0, 10], [0, 0]]})), 5.0);
        let measure = |s: &mut Session, x: i32, search_mm: f64| {
            let edge = |body: &str| json!({"body": body, "edges": [[x, 0, 3]]});
            s.execute("inspect.continuity", &json!({"between": [edge("Side"), edge("Top")], "search_mm": search_mm, "add": true})).unwrap()
        };
        let searched = |s: &Session| {
            let mut seams: Vec<f64> = s.continuity.iter().map(|seam| seam.details.between.as_ref().unwrap().search.search_mm).collect();
            let mut open: Vec<f64> = s.continuity_open.iter().map(|piece| piece.details.search.search_mm).collect();
            seams.sort_by(f64::total_cmp);
            open.sort_by(f64::total_cmp);
            (seams, open)
        };
        measure(&mut s, 20, 0.5);
        assert_eq!(searched(&s), (vec![0.5], vec![0.5]));
        let v = measure(&mut s, 0, 0.4);
        assert_eq!((v["seams"].as_array().unwrap().len(), v["open"].as_array().unwrap().len()), (1, 1), "{v}");
        assert_eq!(searched(&s), (vec![0.4, 0.5], vec![0.4, 0.5]), "the first seam and its open piece stay");
        measure(&mut s, 20, 0.3);
        assert_eq!(searched(&s), (vec![0.3, 0.4], vec![0.3, 0.4]), "the same edges again, both replaced");
        s.execute("inspect.continuity", &json!({"between": ["Top", "Side"], "search_mm": 0.2, "add": true})).unwrap();
        assert_eq!(searched(&s), (vec![0.2; 2], vec![0.2; 2]), "all the edges, all replaced");
        // One edge of each seam, which are no pair: both seams stay.
        for (side, top) in [(20, 0), (0, 20)] {
            let between = json!([{"body": "Side", "edges": [[side, 0, 3]]}, {"body": "Top", "edges": [[top, 0, 3]]}]);
            s.execute("inspect.continuity", &json!({"between": between, "add": true})).unwrap();
            assert_eq!(searched(&s).0, [0.2; 2]);
        }
    }

    /// A seam between two bodies no station of which measured: its row lies along the part of the first
    /// body's edge beside the second's, names both faces, follows both bodies, and is replaced when the
    /// two are measured again, not when one is measured alone. No design of our own has one: the row is
    /// made from a measured seam as the command makes it from the kernel's report.
    #[test]
    fn a_seam_between_two_bodies_not_measured_is_a_row_of_both() {
        let mut s = side_and_top(line([20.0, 0.0], [32.0, 0.0]), 5.0);
        let between = json!({"between": ["Side", "Top"], "add": true});
        s.execute("inspect.continuity", &between).unwrap();
        let seam = s.continuity.remove(0).details;
        let (world, tolerances) = (s.world_state().unwrap(), crate::kernel::ContinuityTolerances::default());
        let [side, top] = ["Side", "Top"].map(|name| world.body(name).unwrap());
        let row = crate::ContinuityUnmeasured::between([side, top], seam.edge, seam.between.clone().unwrap(), 9, tolerances);
        assert_eq!((row.points.len(), &row.details.faces), (9, &seam.faces));
        assert!(row.points.iter().all(|p| near(p.x, 20.0, 1e-9) && p.z > -1e-9 && p.z < 5.0 + 1e-9), "{:?}", row.points);
        s.continuity_unmeasured.push(row);
        let _ = s.execute("inspect.continuity", &json!({"body": "Side", "add": true}));
        assert!(s.continuity_unmeasured_details()[0].current);
        s.execute("solid.move", &json!({"bodies": ["Top"], "translate": [0, 1, 0]})).unwrap();
        assert!(!s.continuity_unmeasured_details()[0].current, "the other body moved");
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("inspect.continuity", &between).unwrap();
        assert_eq!((s.continuity.len(), s.continuity_unmeasured.len()), (1, 0), "measured again");
    }

    /// Top moved before Side in the timeline turns the design's order of the two round: measured
    /// again they are still the same two bodies, not added twice.
    #[test]
    fn continuity_between_two_bodies_is_one_measurement_whatever_their_order() {
        let mut s = side_and_top(line([20.0, 0.0], [32.0, 0.0]), 5.0);
        let measure =
            |s: &mut Session| s.execute("inspect.continuity", &json!({"between": ["Side", "Top"], "add": true})).unwrap()["between"].clone();
        assert_eq!(measure(&mut s), json!(["Side", "Top"]));
        let top = s.doc.features.last().unwrap().name.clone();
        for (position, feature) in ["Top path", top.as_str()].into_iter().enumerate() {
            s.execute("timeline.reorder", &json!({"feature": feature, "position": position})).unwrap();
        }
        assert_eq!(s.continuity.len(), 1, "a move in the timeline leaves what is shown");
        assert_eq!(measure(&mut s), json!(["Top", "Side"]));
        assert_eq!((s.continuity.len(), s.continuity_open.len()), (1, 1));
    }

    /// Bodies of components are measured where they stand.
    #[test]
    fn continuity_between_bodies_of_moved_components() {
        let mut s = Session::default();
        sheet(&mut s, "Side", line([0.0, 0.0], [20.0, 0.0]), 8.0);
        let component = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
        let occurrence = component["occurrence"].as_u64().unwrap();
        sheet(&mut s, "Top", line([20.0, 30.0], [32.0, 30.0]), 8.0);
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        let far = s.execute("inspect.continuity", &json!({"between": ["Side", "Top"]})).unwrap();
        assert_eq!(far["summary"]["edges"], json!(0), "{far}");
        s.execute("occurrence.move", &json!({"occurrence": occurrence, "translate": [0, -29.98, 0], "capture": false})).unwrap();
        let v = s.execute("inspect.continuity", &json!({"between": ["Side", "Top"]})).unwrap();
        assert_eq!(v["summary"]["edges"], json!(1), "{v}");
        assert!(near(measures(&v["seams"][0])[0], 0.02, 1e-9), "{v}");
    }

    /// What `between` cannot measure is refused with the reason, and leaves what is shown alone.
    #[test]
    fn continuity_between_refuses_what_it_cannot_measure() {
        let mut s = side_and_top(line([20.0, 0.0], [32.0, 0.0]), 8.0);
        boxed(&mut s, 5.0);
        s.execute("inspect.continuity", &json!({"between": ["Side", "Top"]})).unwrap();
        let shown = s.continuity.clone();
        let seam = s.continuity[0].edge;
        let solid = s.model.state().bodies.iter().find(|b| !b.body.is_surface()).unwrap().name.clone();
        for (params, says) in [
            (json!({"between": []}), "two bodies"),
            (json!({"between": ["Side"]}), "two bodies"),
            (json!({"between": ["Side", "Top", "Side"]}), "two bodies"),
            (json!({"between": "Side"}), "two bodies"),
            (json!({"between": null}), "two bodies"),
            (json!({"between": ["Side", 3]}), "two bodies"),
            (json!({"between": ["Side", {"edges": [[20, 0, 4]]}]}), "two bodies"),
            (json!({"between": ["Side", "Side"]}), "twice"),
            (json!({"between": ["Side", "Nope"]}), "no body `Nope`"),
            (json!({"between": ["Side", solid]}), "no open edge"),
            (json!({"between": ["Side", "Top"], "body": "Side"}), "leave `body`"),
            (json!({"between": ["Side", "Top"], "edges": [[20, 0, 4]]}), "leave `body`"),
            (json!({"between": ["Side", {"body": "Top", "edges": []}]}), "name an open edge"),
            (json!({"between": ["Side", {"body": "Top", "edges": [{"index": 99999}]}]}), "not an open edge"),
            (json!({"between": ["Side", {"body": "Top", "edges": [[500, 0, 0]]}]}), "edge"),
            (json!({"between": ["Side", "Top"], "search_mm": 0}), "search_mm"),
            (json!({"between": ["Side", "Top"], "search_mm": -1}), "search_mm"),
            (json!({"between": ["Side", "Top"], "search_mm": 1e300}), "search_mm"),
            (json!({"between": ["Side", "Top"], "search_mm": null}), "search_mm"),
            (json!({"between": ["Side", "Top"], "search_mm": "wide"}), "search_mm"),
            (json!({"between": ["Side", "Top"], "samples": 2}), "samples"),
            (json!({"search_mm": 0.5}), "`between`"),
        ] {
            let e = s.execute("inspect.continuity", &params).map(|v| v.to_string()).unwrap_err().to_string();
            assert!(e.contains(says), "{params}: {e}");
            assert_eq!(s.continuity, shown, "{params}");
        }
        assert_eq!(s.continuity[0].edge, seam);
    }

    /// A mesh body has no exact faces to measure: refused by name.
    #[test]
    fn continuity_between_refuses_a_mesh_body() {
        let mut s = side_and_top(line([20.0, 0.0], [32.0, 0.0]), 8.0);
        let dir = std::env::temp_dir().join(format!("solidcraft-continuity-between-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stl = dir.join("box.stl");
        let mut source = Session::default();
        boxed(&mut source, 5.0);
        source.execute("file.export_stl", &json!({"path": stl.to_string_lossy()})).unwrap();
        s.execute("file.insert_mesh", &json!({"path": stl.to_string_lossy()})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).unwrap().name.clone();
        let e = s.execute("inspect.continuity", &json!({"between": ["Side", mesh]})).map(|v| v.to_string()).unwrap_err().to_string();
        assert!(e.contains(&mesh) && e.contains("mesh body"), "{e}");
        assert!(!s.continuity_shown());
    }

    /// Hostile parameters are refused with an error, never a panic.
    #[test]
    fn continuity_details_keep_successful_per_record_settings_and_query_is_pure() {
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        let first = s
            .execute(
                "inspect.continuity",
                &json!({"edges":[[5,0,0]],"samples":5,"gap_tolerance_mm":0.002,"angle_tolerance_deg":2,"curvature_tolerance_per_mm":0.03}),
            )
            .unwrap();
        let old = s.continuity[0].clone();
        s.execute(
            "inspect.continuity",
            &json!({"edges":[[0,5,0]],"samples":9,"gap_tolerance_mm":0.007,"angle_tolerance_deg":4,"curvature_tolerance_per_mm":0.06,"add":true}),
        )
        .unwrap();
        let rows = s.continuity_details();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].samples, 5);
        assert_eq!(rows[0].gap_tolerance_mm, 0.002);
        assert_eq!(rows[1].samples, 9);
        assert_eq!(rows[1].angle_tolerance_deg, 4.0);
        assert!(rows.iter().all(|row| row.current));
        assert_eq!(rows[0].gap_mm, first["bodies"][0]["edges"][0]["gap_mm"]["value"].as_f64().unwrap());
        assert_eq!(rows[0].gap_at, serde_json::from_value::<[f64; 3]>(first["bodies"][0]["edges"][0]["gap_mm"]["at"].clone()).unwrap());
        let before = (s.revision, s.doc.to_json(), s.undo.len(), s.status_activation.clone(), s.continuity.clone(), s.is_dirty());
        for _ in 0..3 {
            let query = s.execute("view.status_details", &json!({})).unwrap();
            assert_eq!(query["continuity"][0]["samples"], 5);
            assert_eq!(query["continuity"][1]["samples"], 9);
        }
        assert_eq!((s.revision, s.doc.to_json(), s.undo.len(), s.status_activation.clone(), s.continuity.clone(), s.is_dirty()), before);
        assert!(s.execute("view.status_details", &json!({"extra":true})).is_err());
        assert!(s.execute("inspect.continuity", &json!({"body":old.body,"edges":[{"index":old.edge}],"samples":2,"add":true})).is_err());
        assert_eq!(s.continuity, before.4, "failed live update is atomic across mixed settings");
        s.execute("inspect.continuity",&json!({"body":old.body,"edges":[{"index":old.edge}],"samples":7,"gap_tolerance_mm":old.details.gap_tolerance_mm,"angle_tolerance_deg":old.details.angle_tolerance_deg,"curvature_tolerance_per_mm":old.details.curvature_tolerance_per_mm,"add":true})).unwrap();
        let remaining = s.continuity.iter().find(|row| row.edge != old.edge).unwrap();
        assert_eq!(remaining.details, rows[1]);
        assert_eq!(s.continuity.iter().find(|row| row.edge == old.edge).unwrap().details.samples, 7);
    }

    #[test]
    fn continuity_targets_follow_geometry_identity_rather_than_view_revision() {
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        s.execute("inspect.continuity", &json!({"edges":[[5,0,0]],"samples":5})).unwrap();
        let seam = s.continuity[0].clone();
        let revision = s.revision;
        s.execute("view.apply", &json!({"camera":{"target":[1,2,3],"yaw":0,"pitch":0,"distance":40}})).unwrap();
        assert_eq!(s.camera.unwrap().target, cad_values::Vec3::new(1.0, 2.0, 3.0));
        // Camera apply is an echo; these real display changes advance Session's view revision.
        s.execute("browser.visibility", &json!({"items":[seam.body],"visible":false})).unwrap();
        s.execute("browser.visibility", &json!({"items":[seam.body],"visible":true})).unwrap();
        assert!(s.revision > revision);
        assert!(s.continuity_target_points(&seam.body, seam.edge).is_some());
        s.execute("body.rename", &json!({"body":seam.body,"name":"Renamed"})).unwrap();
        assert!(!s.continuity_details()[0].current);
        assert!(s.continuity_target_points(&seam.body, seam.edge).is_none());
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.continuity_details()[0].current, "restored matching geometry may be targeted again");
        let feature = s.doc.features[0].id;
        s.execute("timeline.redefine", &json!({"feature":feature,"command":"solid.box","params":{"length":20,"width":10,"height":10}})).unwrap();
        assert!(!s.continuity_details()[0].current);
        assert!(s.continuity_target_points(&seam.body, seam.edge).is_none());
        s.execute("edit.undo", &json!({})).unwrap();
        let restored_key = s.model.state().body(&seam.body).unwrap().geometry_key();
        assert_eq!(restored_key, seam.details.geometry_key, "undoing the redefinition takes back the body the report measured");
        assert!(s.continuity_details()[0].current, "restored matching geometry may be targeted again");
        assert!(s.continuity_target_points(&seam.body, seam.edge).is_some());
        s.execute("inspect.continuity",&json!({"body":seam.body,"edges":[{"index":seam.edge}],"samples":seam.details.samples,
            "gap_tolerance_mm":seam.details.gap_tolerance_mm,"angle_tolerance_deg":seam.details.angle_tolerance_deg,"curvature_tolerance_per_mm":seam.details.curvature_tolerance_per_mm})).unwrap();
        assert!(s.continuity_details()[0].current, "a real fresh report validates the restored geometry generation");
        assert!(s.continuity_target_points(&seam.body, seam.edge).is_some());
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(!s.continuity_details()[0].current);
        s.execute("inspect.continuity", &json!({"clear":true})).unwrap();
        assert!(s.continuity_details().is_empty());
    }

    #[test]
    fn continuity_details_reject_changed_occurrence_placement_without_query_evaluation() {
        let mut s = Session::default();
        let component = s.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
        let occurrence = component["occurrence"].as_u64().unwrap();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"PartBody"})).unwrap();
        s.execute("component.activate", &json!({"component":0})).unwrap();
        s.execute("inspect.continuity", &json!({"body":"PartBody","edges":[[5,0,0]],"samples":5})).unwrap();
        let record = s.continuity[0].clone();
        assert!(s.continuity_details()[0].current);
        s.execute("occurrence.move", &json!({"occurrence":occurrence,"translate":[0,20,0],"capture":false})).unwrap();
        assert!(s.pending_moves.contains_key(&occurrence), "this test intentionally exercises a pending, revertible placement");
        let revision = s.revision;
        assert!(!s.continuity_details()[0].current);
        assert_eq!(s.revision, revision, "descriptor does not prepare a stale world or mutate it");
        let _placed = s.world_state().unwrap();
        assert!(!s.continuity_details()[0].current, "a warmed moved occurrence is still different geometry placement");
        assert!(s.continuity_target_points(&record.body, record.edge).is_none());
        s.execute("component.revert_position", &json!({"occurrences":[occurrence]})).unwrap();
        assert!(!s.pending_moves.contains_key(&occurrence));
        let _restored = s.world_state().unwrap();
        assert!(s.continuity_details()[0].current, "matching restored placement is validated by real geometry identity");
    }

    #[test]
    fn hostile_continuity_params_are_refused() {
        let mut s = Session::default();
        boxed(&mut s, 10.0);
        for params in [
            json!({"samples": 0}),
            json!({"samples": 2}),
            json!({"samples": 258}),
            json!({"samples": 3.5}),
            json!({"samples": "33"}),
            json!({"samples": null}),
            json!({"gap_tolerance_mm": -1}),
            json!({"gap_tolerance_mm": 1e12}),
            json!({"angle_tolerance_deg": f64::NAN}),
            json!({"curvature_tolerance_per_mm": "tight"}),
            json!({"curvature_change_tolerance_per_mm2": -0.5}),
            json!({"curvature_change_rate_tolerance_per_mm3": null}),
            json!({"edges": 3}),
            json!({"edges": [[1, 2]]}),
            json!({"edges": [[]]}),
            json!({"edges": [{"index": 99999}]}),
            json!({"edges": [[500, 500, 500]]}),
            json!({"body": "Nope"}),
        ] {
            assert!(s.execute("inspect.continuity", &params).is_err(), "accepted {params}");
        }
        let many: Vec<Value> = (0..513).map(|i| json!([i as f64, 0.0, 0.0])).collect();
        assert!(s.execute("inspect.continuity", &json!({"edges": many})).is_err(), "513 picks");
        assert!(s.continuity.is_empty(), "a refused call shades nothing");
        assert_eq!(s.undo.len(), 1, "only the box is an undo step");
    }

    /// What `inspect.thickness` says of the one shown body.
    fn thickness_of(s: &mut Session, params: Value) -> Value {
        let out = s.execute("inspect.thickness", &params).unwrap();
        assert_eq!(out["bodies"].as_array().map(Vec::len), Some(1), "{out}");
        out["bodies"][0].clone()
    }

    /// Every thickness measured on the one shown body, in mm.
    fn thicknesses(s: &Session) -> Vec<f64> {
        let st = s.model.state();
        let map = s.thickness_map(&st.bodies[0]).expect("measured off the window's thread");
        map.thickness.iter().copied().filter(|t| t.is_finite()).collect()
    }

    /// A box is as thick, from each face, as it is across to the face opposite: every point of
    /// a 40 x 20 x 4 box reads 4, 20 or 40 mm, the thinnest is on its top or bottom and the
    /// thickest on its ends; `min` and `max` count the points past them.
    #[test]
    fn a_thickness_analysis_reads_a_box_across_each_face() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 4})).unwrap();
        let body = thickness_of(&mut s, json!({"min": 5, "max": 30}));
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 5.0, max: Some(30.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        let all = thicknesses(&s);
        assert_eq!(body["measured"].as_u64(), Some(all.len() as u64));
        assert_eq!(body["unmeasured"].as_u64(), Some(0), "{body}");
        let near = |t: f64, want: f64| (t - want).abs() < 1e-9;
        assert!(all.iter().all(|t| near(*t, 4.0) || near(*t, 20.0) || near(*t, 40.0)), "{all:?}");
        let (thin, thick) = (all.iter().filter(|t| near(**t, 4.0)).count(), all.iter().filter(|t| near(**t, 40.0)).count());
        assert!(thin > 0 && thick > 0);
        assert_eq!(body["below_min"].as_u64(), Some(thin as u64));
        assert_eq!(body["above_max"].as_u64(), Some(thick as u64));
        let thinnest = &body["thinnest"];
        assert!(near(thinnest["thickness"].as_f64().unwrap(), 4.0), "{thinnest}");
        let z = thinnest["point"][2].as_f64().unwrap();
        assert!(near(z, 0.0) || near(z, 4.0), "the thinnest place is on the top or the bottom: {thinnest}");
        assert!(near(body["thickest"]["thickness"].as_f64().unwrap(), 40.0));
        // The viewport colours by the thicknesses negated, so the thin end reads as the ramp's
        // tight colour.
        let st = s.model.state();
        let map = s.thickness_map(&st.bodies[0]).expect("measured off the window's thread");
        assert!(map.thickness.iter().zip(map.values.iter()).all(|(t, v)| *v == -(*t as f32)));
        assert_eq!(
            SurfaceAnalysis::Thickness { min: 5.0, max: Some(30.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 }.mode(),
            solidcraft_viewport::AnalysisMode::Thickness { low: -30.0, high: -5.0, clip_low: true, focus: false }
        );
        assert_eq!(
            SurfaceAnalysis::Thickness { min: 5.0, max: None, method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 }.mode(),
            solidcraft_viewport::AnalysisMode::Thickness { low: -10.0, high: -5.0, clip_low: false, focus: false }
        );
    }

    /// A Ø6 hole 8 mm from the end of a 40 x 20 x 10 block leaves a 5 mm wall, the thinnest
    /// anywhere: no point reads less, and the thinnest point is on the hole's wall facing the
    /// end, where the ray from a point at angle a off that direction runs 8 / cos(a) - 3 mm to
    /// the end face.
    #[test]
    fn the_wall_beside_a_hole_is_measured_on_the_exact_faces() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 10})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 3, "height": 10, "base": [8, 10, 0], "axis": "Z", "operation": "cut"})).unwrap();
        let body = thickness_of(&mut s, json!({"min": 6}));
        assert_eq!(body["unmeasured"].as_u64(), Some(0), "{body}");
        assert!(thicknesses(&s).iter().all(|t| *t >= 5.0 - 1e-9));
        let thinnest = &body["thinnest"];
        let t = thinnest["thickness"].as_f64().unwrap();
        let [x, y] = [thinnest["point"][0].as_f64().unwrap(), thinnest["point"][1].as_f64().unwrap()];
        // On the hole's wall, on the side toward the end face, and within 20 degrees of facing it
        // (any display of a 3 mm circle has a point that close).
        assert!((((x - 8.0).det_powi(2) + (y - 10.0).det_powi(2)).sqrt() - 3.0).abs() < 1e-6, "{thinnest}");
        let cos = (8.0 - x) / 3.0;
        assert!(cos > 20f64.to_radians().det_cos(), "{thinnest}");
        assert!((t - (8.0 / cos - 3.0)).abs() < 1e-6, "{t} at {x}, {y}");
        assert!(t < 5.5);
        assert!(body["below_min"].as_u64().unwrap() > 0);
        assert!(body.get("above_max").is_none(), "no maximum, nothing counted above it: {body}");
    }

    /// A ball reads its diameter everywhere: the ray from each point goes through the centre.
    #[test]
    fn a_ball_is_as_thick_as_it_is_wide_everywhere() {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"radius": 10})).unwrap();
        let body = thickness_of(&mut s, json!({}));
        assert_eq!(body["unmeasured"].as_u64(), Some(0), "{body}");
        let all = thicknesses(&s);
        assert!(!all.is_empty());
        assert!(all.iter().all(|t| (t - 20.0).abs() < 1e-6), "{all:?}");
    }

    /// A tube of 10 and 8 mm radii, 30 long: its walls read 2 mm, its ends 30. A point on a rim,
    /// whose ray runs down the bore's wall rather than meeting it, reads the tube's length too.
    #[test]
    fn a_tube_reads_its_wall_and_its_length_along_the_rims() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 10, "height": 30, "base": [0, 0, 0], "axis": "Z"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 8, "height": 30, "base": [0, 0, 0], "axis": "Z", "operation": "cut"})).unwrap();
        let body = thickness_of(&mut s, json!({"min": 3}));
        assert_eq!(body["unmeasured"].as_u64(), Some(0), "{body}");
        let all = thicknesses(&s);
        assert!(all.iter().all(|t| (t - 2.0).abs() < 1e-6 || (t - 30.0).abs() < 1e-6), "{all:?}");
        assert!((body["thinnest"]["thickness"].as_f64().unwrap() - 2.0).abs() < 1e-6);
    }

    /// A 10 mm slug with two blind bores from below that stop 0.5 and 0.1 mm short of its top:
    /// the thinnest place alone names one of them, `places` lists each face that has thin
    /// points, thinnest first, with where it is and how many points are thin there.
    #[test]
    fn places_lists_each_face_that_has_thin_points() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 10, "height": 10, "base": [0, 0, 0], "axis": "Z"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 2, "height": 9.5, "base": [5, 0, 0], "axis": "Z", "operation": "cut"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 2, "height": 9.9, "base": [-5, 0, 0], "axis": "Z", "operation": "cut"})).unwrap();
        // Not asked for: the answer is what it was, the counts and the one thinnest place.
        let plain = thickness_of(&mut s, json!({"min": 1}));
        assert!(plain.get("thin_places").is_none(), "{plain}");
        let thin = plain["below_min"].as_u64().unwrap();
        assert!(thin >= 2, "{plain}");
        assert!((plain["thinnest"]["thickness"].as_f64().unwrap() - 0.1).abs() < 1e-6, "{plain}");

        let body = thickness_of(&mut s, json!({"min": 1, "places": 10}));
        let found = body["thin_places"].as_array().expect("thin_places is listed");
        let mut faces: Vec<u64> = found.iter().map(|p| p["face"].as_u64().unwrap()).collect();
        faces.sort_unstable();
        faces.dedup();
        assert_eq!(faces.len(), found.len(), "one entry for each face: {body}");
        let thicknesses: Vec<f64> = found.iter().map(|p| p["thickness"].as_f64().unwrap()).collect();
        assert!(thicknesses.windows(2).all(|w| w[0] <= w[1]), "thinnest first: {thicknesses:?}");
        assert!(thicknesses.iter().all(|t| *t < 1.0));
        // Each bore's end face is listed, 2 mm from its axis at most, with a name.
        for (thickness, x, z) in [(0.1, -5.0, 9.9), (0.5, 5.0, 9.5)] {
            let place = found
                .iter()
                .find(|p| (p["thickness"].as_f64().unwrap() - thickness).abs() < 1e-6 && (p["point"][2].as_f64().unwrap() - z).abs() < 1e-6)
                .unwrap_or_else(|| panic!("the end face at {z}: {body}"));
            let at = &place["point"];
            assert!((at[0].as_f64().unwrap() - x).abs() <= 2.0 + 1e-6, "{place}");
            assert!(at[1].as_f64().unwrap().abs() <= 2.0 + 1e-6, "{place}");
            assert!(place["face_name"].as_str().is_some_and(|n| !n.is_empty()), "{place}");
        }
        assert!((found[0]["thickness"].as_f64().unwrap() - 0.1).abs() < 1e-6, "{body}");
        let counted: u64 = found.iter().map(|p| p["points"].as_u64().unwrap()).sum();
        assert_eq!(counted, thin, "every thin point is on a listed face: {body}");

        // The list is cut at `places`, keeping the thinnest.
        let one = thickness_of(&mut s, json!({"min": 1, "places": 1}));
        assert_eq!(one["thin_places"].as_array().map(Vec::len), Some(1), "{one}");
        assert!((one["thin_places"][0]["thickness"].as_f64().unwrap() - 0.1).abs() < 1e-6);
        // A wall not thinner than `min` is not listed.
        let none = thickness_of(&mut s, json!({"min": 0.05, "places": 10}));
        assert!(none.get("thin_places").is_none(), "{none}");
        for bad in [json!({"places": 0}), json!({"places": 257}), json!({"places": -1}), json!({"places": 1.5}), json!({"places": "all"})] {
            assert!(s.execute("inspect.thickness", &bad).is_err(), "{bad}");
        }
    }

    /// The limits take a length expression (a bare number in the design's unit) and refuse what
    /// is no wall: none, a negative one, a maximum not past the minimum, something not a length.
    #[test]
    fn thickness_limits_are_lengths_and_refuse_what_is_no_wall() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("parameters.add", &json!({"name": "wall", "expression": "3 mm"})).unwrap();
        s.execute("inspect.thickness", &json!({"min": "wall / 2", "max": "1 cm"})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 1.5, max: Some(10.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        for bad in [
            json!({"min": 0}),
            json!({"min": -1}),
            json!({"min": 2, "max": 2}),
            json!({"min": 3, "max": 2}),
            json!({"min": "wide"}),
            json!({"min": 1e7}),
            json!({"min": true}),
            json!({"method": "invalid"}),
            json!({"edge_margin": -1}),
            json!({"edge_margin": 1e7}),
        ] {
            assert!(s.execute("inspect.thickness", &bad).is_err(), "{bad}");
            assert_eq!(
                s.analysis,
                Some(SurfaceAnalysis::Thickness { min: 1.5, max: Some(10.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 }),
                "a refusal leaves the analysis as it was: {bad}"
            );
        }
        let off = s.execute("inspect.thickness", &json!({"clear": true})).unwrap();
        assert!(off["analysis"].is_null() && s.analysis.is_none(), "{off}");
        s.execute("inspect.thickness", &json!({})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 1.0, max: None, method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        assert_eq!(s.active_analysis(), Some("inspect.thickness"));
    }

    /// The analysis stays on through an edit and measures the body as it is now: a 4 mm plate
    /// made 6 mm reads 6, and the old measurement is let go.
    #[test]
    fn a_thickness_analysis_follows_an_edit() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 4})).unwrap();
        assert!((thickness_of(&mut s, json!({"min": 2}))["thinnest"]["thickness"].as_f64().unwrap() - 4.0).abs() < 1e-9);
        let feature = s.doc.features[0].id;
        s.execute("timeline.redefine", &json!({"feature": feature, "command": "solid.box", "params": {"length": 30, "width": 20, "height": 6}}))
            .unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 2.0, max: None, method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        let all = thicknesses(&s);
        assert!((all.iter().copied().fold(f64::INFINITY, f64::min) - 6.0).abs() < 1e-9, "{all:?}");
        // A measurement is kept only while something else (the model, an undo step) keeps its
        // source mesh, and an orphaned entry (whose source mesh is dropped) is pruned on the next
        // insertion.
        assert!(s.thickness.lock().unwrap().iter().all(|m| super::source_mesh_alive(m)));
        let orphan_mesh = std::sync::Arc::new(solidcraft_geom::Mesh::default());
        let orphan_map = std::sync::Arc::new(crate::ThicknessMap {
            body: "Orphan".to_string(),
            source_mesh: std::sync::Arc::downgrade(&orphan_mesh),
            mesh: orphan_mesh.clone(),
            thickness: Vec::new(),
            face: Vec::new(),
            values: std::sync::Arc::new(Vec::new()),
            method: crate::ThicknessMethod::Ray,
            edge_margin: 0.0,
            centers: Vec::new(),
            near_edge: 0,
            unsettled: 0,
            skipped: None,
            over_budget: 0,
            spent: [0; 3],
            stopped: false,
            request: 0,
        });
        let kept = super::Kept { maps: s.thickness.clone(), count: s.thickness_kept_count.clone() };
        super::keep_thickness(&kept, orphan_map);
        drop(orphan_mesh);
        // Trigger retention with a fresh margin change on the live body: orphan must be pruned,
        // and repeated edge_margin changes must not accumulate maps per source mesh.
        s.execute("inspect.thickness", &json!({"min": 2, "edge_margin": 0.5})).unwrap();
        s.execute("inspect.thickness", &json!({"min": 2, "edge_margin": 1.0})).unwrap();
        let kept_maps = s.thickness.lock().unwrap();
        assert!(kept_maps.iter().all(|m| m.body != "Orphan"), "orphaned map must be pruned");
        assert!(kept_maps.iter().all(|m| super::source_mesh_alive(m)), "all retained maps must be live");
        let live_mesh = s.model.state().bodies[0].mesh();
        let same_live = kept_maps
            .iter()
            .filter(|m| std::ptr::eq(m.source_mesh.as_ptr(), std::sync::Arc::as_ptr(&live_mesh)) && m.method == crate::ThicknessMethod::Ray)
            .count();
        assert_eq!(same_live, 1, "edge_margin changes must replace rather than accumulate maps");
    }

    #[test]
    fn shrink_ball_radius_computes_exact_tangent_sphere() {
        let p = super::Vec3::ZERO;
        let n = super::Vec3::Z;
        let q = super::Vec3::new(2.0, 0.0, 2.0);
        let r = super::shrink_ball_radius(p, n, q, 5.0, 1e-9).unwrap();
        assert!((r - 2.0).abs() < 1e-12, "r = {r}");
        assert_eq!(super::shrink_ball_radius(p, n, q, 1.5, 1e-9), None);
        assert_eq!(super::shrink_ball_radius(p, n, super::Vec3::new(2.0, 0.0, -1.0), 5.0, 1e-9), None);
        assert_eq!(super::shrink_ball_radius(p, n, p, 5.0, 1e-9), None);
    }

    /// Ray mode with a positive `edge_margin` on a plain box still measures interior face points
    /// (4 mm thickness) while excluding the rim points near sharp convex edges.
    #[test]
    fn ray_mode_with_edge_margin_measures_plain_box_interior() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 4})).unwrap();
        let out = s.execute("inspect.thickness", &json!({"min": 2, "method": "ray", "edge_margin": 0.5})).unwrap();
        let body = &out["bodies"][0];
        assert!(body["measured"].as_u64().unwrap() > 0, "interior points must be measured: {out}");
        assert!(body["near_edge"].as_u64().unwrap() > 0, "rim points must be excluded: {out}");
        let thinnest = out["thinnest"]["thickness"].as_f64().unwrap();
        assert!((thinnest - 4.0).abs() < 1e-3, "box thickness must stay 4 mm: {out}");
    }

    /// A limit given as an expression follows the parameter it names; one that stops evaluating
    /// (its parameter deleted) keeps the limit it had, and a number stays as given.
    #[test]
    fn thickness_limits_follow_their_parameters() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("parameters.add", &json!({"name": "wall", "expression": "3 mm"})).unwrap();
        s.execute("inspect.thickness", &json!({"min": "wall / 2", "max": 8})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 1.5, max: Some(8.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        s.execute("parameters.change", &json!({"name": "wall", "expression": "6 mm"})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 3.0, max: Some(8.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        // Past the maximum: the pair is not usable, so it stays as it was.
        s.execute("parameters.change", &json!({"name": "wall", "expression": "20 mm"})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 3.0, max: Some(8.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        s.execute("parameters.change", &json!({"delete": "wall"})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 3.0, max: Some(8.0), method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
        // Numbers are kept as given.
        s.execute("parameters.add", &json!({"name": "wall", "expression": "1 mm"})).unwrap();
        s.execute("inspect.thickness", &json!({"min": 2})).unwrap();
        s.execute("parameters.change", &json!({"name": "wall", "expression": "4 mm"})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 2.0, max: None, method: crate::ThicknessMethod::Ray, focus: false, edge_margin: 0.0 })
        );
    }

    /// The command measures the bodies where the view shows them: a plate made a component and
    /// moved 100 mm along X reads its thinnest place where it now stands, not where its part is.
    /// (The first part made, a thicker base, is grounded and stays.)
    #[test]
    fn a_moved_occurrence_is_measured_where_it_stands() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Base"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 2, "corner": [0, 0, 20], "body_name": "Plate"})).unwrap();
        s.execute("component.from_bodies", &json!({"bodies": ["Base", "Plate"]})).unwrap();
        let plate = s.doc.occurrences.iter().find(|o| o.name.starts_with("Plate")).unwrap().name.clone();
        s.execute("occurrence.move", &json!({"occurrence": plate, "translate": [100, 0, 0], "capture": false})).unwrap();
        let out = s.execute("inspect.thickness", &json!({"min": 1})).unwrap();
        let thinnest = &out["thinnest"];
        assert!((thinnest["thickness"].as_f64().unwrap() - 2.0).abs() < 1e-9, "{out}");
        let x = thinnest["point"][0].as_f64().unwrap();
        assert!((100.0 - 1e-9..=120.0 + 1e-9).contains(&x), "where the plate stands now: {out}");
    }

    /// A design of many filleted bodies, built here: `n` plates 30 x 20 x 10 in a row, each with
    /// a Ø6 hole through it and its four upright edges rounded 2 mm, so every ray from it may meet
    /// a blend the closed-form ray cannot answer for.
    fn filleted_plates(n: usize) -> Session {
        let mut s = Session::default();
        for k in 0..n {
            let x = 50.0 * k as f64;
            let name = format!("Plate{k}");
            s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
            s.execute(
                "solid.cylinder",
                &json!({"radius": 3, "height": 10, "base": [x + 15.0, 10, 0], "axis": "Z", "operation": "cut", "targets": [name]}),
            )
            .unwrap();
            let edges = json!([[x, 0, 5], [x + 30.0, 0, 5], [x, 20, 5], [x + 30.0, 20, 5]]);
            s.execute("solid.fillet", &json!({"body": name, "edges": edges, "radius": 2})).unwrap();
        }
        s
    }

    /// T-4815: on a design of many filleted bodies the analysis does a bounded amount of work,
    /// whatever the design's size: over all its bodies, no more closed-form face tests, general
    /// rays or slow rays than one analysis may do. What it could not afford is left unmeasured
    /// and said; the points it measured are spread over every face, so each face (the fillets'
    /// too) has some, and the view colours every point of a face from its own measured ones.
    #[test]
    fn a_thickness_analysis_of_many_filleted_bodies_does_bounded_work() {
        let mut s = filleted_plates(12);
        let out = s.execute("inspect.thickness", &json!({"min": 2})).unwrap();
        let bodies = out["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 12, "{out}");
        assert!(out.get("measuring").is_none(), "measured here, off the window's thread: {out}");
        let st = s.model.state();
        let mut spent = [0usize; 3];
        for b in &st.bodies {
            let map = s.thickness_kept(b).expect("each body's measurement is kept");
            for (all, one) in spent.iter_mut().zip(map.spent) {
                *all += one;
            }
            let measured: std::collections::BTreeSet<u32> =
                map.thickness.iter().zip(&map.face).filter(|(t, _)| t.is_finite()).map(|(_, f)| *f).collect();
            let faces: std::collections::BTreeSet<u32> = map.face.iter().copied().filter(|f| *f != u32::MAX).collect();
            assert_eq!(measured, faces, "{}: every face has a measured point", b.name);
            assert!(map.values.iter().zip(&map.face).all(|(v, f)| *f == u32::MAX || v.is_finite()), "{}: every face is coloured whole", b.name);
            // A thickness is a distance inside the plate: more than none and no more than its
            // box's diagonal, √(30² + 20² + 10²) ≈ 37.42 mm.
            let diagonal = (30f64 * 30.0 + 20.0 * 20.0 + 10.0 * 10.0).sqrt();
            assert!(map.thickness.iter().filter(|t| t.is_finite()).all(|t| *t > 0.0 && *t <= diagonal + 1e-6), "{}", b.name);
        }
        assert!(spent[0] <= THICKNESS_FACE_TESTS, "{spent:?}");
        assert!(spent[1] <= THICKNESS_GENERAL_RAYS, "{spent:?}");
        assert!(spent[2] <= THICKNESS_SLOW_RAYS, "{spent:?}");
    }

    /// The work an analysis may do is split over its bodies and never passes its own, for any
    /// number of bodies; the closed-form tests a body may do cover a point at least.
    #[test]
    fn a_thickness_budget_is_shared_over_the_bodies() {
        for n in [0, 1, 2, 7, 25, 64, 65, 10_000] {
            let share = ThicknessBudget::share(n);
            let bodies = n.max(1);
            assert!(share.face_tests * bodies <= THICKNESS_FACE_TESTS, "{n}");
            assert!(share.general_rays * bodies <= THICKNESS_GENERAL_RAYS, "{n}");
            assert!(share.slow_rays * bodies <= THICKNESS_SLOW_RAYS, "{n}");
            assert!(share.face_tests > 0, "{n}");
        }
        // The order spreads points over every face: the first round takes one of each.
        let face = [0, 0, 0, 0, 1, 1, 2, u32::MAX];
        let order = measuring_order(&face);
        assert_eq!(order.len(), 7, "a point no triangle uses is left out");
        let first: std::collections::BTreeSet<u32> = order.iter().take(3).map(|&i| face[i]).collect();
        assert_eq!(first.len(), 3, "{order:?}");
        assert_eq!(spread_order((0..8).collect()), vec![0, 4, 2, 6, 1, 5, 3, 7]);
        // A body needing less than an even split takes what it needs, and the rest goes to the
        // others; together they never pass the analysis's own.
        let needs = [10, THICKNESS_FACE_TESTS, 0, 3 * THICKNESS_FACE_TESTS, 1000];
        let shares = ThicknessBudget::shares(&needs);
        assert_eq!(shares.iter().map(|s| s.face_tests).collect::<Vec<_>>()[..1], [10]);
        assert_eq!(shares[2].face_tests, 0);
        assert_eq!(shares[4].face_tests, 1000);
        let total: usize = shares.iter().map(|s| s.face_tests).sum();
        assert!(total <= THICKNESS_FACE_TESTS && total + 2 >= THICKNESS_FACE_TESTS, "{shares:?}");
        assert_eq!(shares[1].face_tests, (THICKNESS_FACE_TESTS - 1010) / 2);
    }

    /// Run `f` on a thread of its own marked as the window's, as the desktop app's is.
    fn on_window_thread<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
        std::thread::spawn(move || {
            crate::mark_window_thread();
            f()
        })
        .join()
        .unwrap()
    }

    /// Wait for `job` to be done (it ends: no timing is asserted).
    fn wait_for(job: &crate::ThicknessJob) {
        while !job.finished() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// T-4815: on the window's thread the command never measures: it turns the analysis on and
    /// names the bodies still to measure, and a worker measures them beside the window. Asked
    /// again once they are done, it answers their numbers.
    #[test]
    fn on_the_window_thread_thickness_is_measured_on_a_worker() {
        on_window_thread(|| {
            let mut s = filleted_plates(2);
            s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 4, "corner": [0, 50, 0], "body_name": "Thin"})).unwrap();
            let out = s.execute("inspect.thickness", &json!({"min": 5})).unwrap();
            assert_eq!(out["measuring"], json!(["Plate0", "Plate1", "Thin"]), "{out}");
            assert!(out.get("bodies").is_none() && out["thinnest"].is_null(), "{out}");
            let st = s.model.state();
            assert!(st.bodies.iter().all(|b| s.thickness_map(b).is_none()), "nothing measured on the window's thread");
            assert!(s.thickness_wanted());
            let job = s.start_thickness_job().expect("a worker measures them");
            wait_for(&job);
            assert_eq!(job.steps(), (3, 3));
            assert!(!s.thickness_wanted(), "every body is measured");
            assert!(s.start_thickness_job().is_none(), "nothing more to measure");
            let out = s.execute("inspect.thickness", &json!({"min": 5})).unwrap();
            assert!(out.get("measuring").is_none(), "{out}");
            assert_eq!(out["bodies"].as_array().map(Vec::len), Some(3), "{out}");
            assert_eq!(out["thinnest"]["body"], "Thin", "{out}");
            assert!((out["thinnest"]["thickness"].as_f64().unwrap() - 4.0).abs() < 1e-9, "{out}");
        });
    }

    /// Esc stops the worker at its next check: every body it had not finished is kept as
    /// stopped (so it is not started again at once, and says why it is not measured), and
    /// running the analysis again measures those again.
    #[test]
    fn a_stopped_thickness_worker_keeps_what_it_did_and_measures_the_rest_when_asked() {
        on_window_thread(|| {
            let mut s = filleted_plates(3);
            s.execute("inspect.thickness", &json!({})).unwrap();
            let job = s.start_thickness_job().expect("a worker measures them");
            job.cancel();
            wait_for(&job);
            assert!(!s.thickness_wanted(), "a stopped analysis is not started again by itself");
            let st = s.model.state();
            let stopped: Vec<String> = st
                .bodies
                .iter()
                .filter_map(|b| {
                    let map = s.thickness_kept(b).expect("each body is kept, done or stopped");
                    map.stopped.then(|| {
                        assert!(map.not_measured().is_some_and(|why| why.contains("stopped")));
                        b.name.clone()
                    })
                })
                .collect();
            assert!(!stopped.is_empty(), "cancelled before the last body was done");
            let out = s.execute("inspect.thickness", &json!({})).unwrap();
            assert_eq!(out["measuring"], json!(stopped), "{out}");
            assert!(s.thickness_wanted());
            // Run again while a stopped worker is still finishing: what it keeps after the run
            // is for the run before, so it does not stand for a measurement.
            let job = s.start_thickness_job().expect("a worker measures the rest");
            job.cancel();
            s.execute("inspect.thickness", &json!({})).unwrap();
            wait_for(&job);
            let st = s.model.state();
            assert!(st.bodies.iter().filter_map(|b| s.thickness_kept(b)).all(|m| !m.stopped), "a late stopped map is not taken");
            assert_eq!(s.thickness_wanted(), st.bodies.iter().any(|b| s.thickness_kept(b).is_none()));
        });
    }

    /// A surface body has no material behind its faces: it is shown but not measured, and says so.
    #[test]
    fn a_surface_body_is_not_measured() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
        s.execute("sketch.line", &json!({"points": [[0, 0], [10, 0]], "ids": ["l1"]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("surface.extrude", &json!({"sketch": "S", "curves": ["l1"], "distance": 4, "body_name": "Wall"})).unwrap();
        let body = thickness_of(&mut s, json!({}));
        assert_eq!(body["body"], "Wall");
        assert!(
            body["skipped"].is_string()
                && body["measured"].as_u64() == Some(0)
                && body["thinnest"].is_null()
                && body["below_min"].is_null()
                && body.get("above_max").is_none(),
            "{body}"
        );
        let out = s.execute("inspect.thickness", &json!({})).unwrap();
        assert_eq!((&out["complete"], &out["incomplete"]), (&json!(false), &json!(["nothing was measured on Wall (`skipped` says why)"])), "{out}");
    }

    /// A check that ran out of its work says so at the top of its reply (#36377): a 210 x 210 x 6
    /// plate with 20 x 20 holes of 6, and one of 3.8 between two of them at (105, 100), which leaves
    /// 10 / 2 - 3 - 1.9 = 0.1 mm walls. Too many points for one run, so some are not measured, and the
    /// reply is `complete: false` with how many, the body's own counts. A plain box is checked
    /// whole; with the analysis turned off there is nothing to say.
    #[test]
    fn a_thickness_check_that_ran_out_of_work_says_it_is_incomplete() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 5, "body_name": "Whole"})).unwrap();
        let whole = s.execute("inspect.thickness", &json!({"min": 1})).unwrap();
        assert!(whole["complete"] == json!(true) && whole.get("incomplete").is_none(), "{whole}");
        let off = s.execute("inspect.thickness", &json!({"clear": true})).unwrap();
        assert!(off.get("complete").is_none(), "{off}");

        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY", "name": "S"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [210, 210]})).unwrap();
        for i in 0..20 {
            for j in 0..20 {
                s.execute("sketch.circle.center", &json!({"center": [10 + 10 * i, 10 + 10 * j], "radius": 3})).unwrap();
            }
        }
        s.execute("sketch.circle.center", &json!({"center": [105, 100], "radius": 1.9})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": "S", "profiles": [{"point": [1, 1]}], "distance": 6, "body_name": "Plate"})).unwrap();
        let out = s.execute("inspect.thickness", &json!({"min": 0.12})).unwrap();
        let body = &out["bodies"][0];
        let (measured, not) = (body["measured"].as_u64().unwrap(), body["unmeasured"].as_u64().unwrap());
        assert!(body["not_measured"].is_string() && not > 0, "{body}");
        assert_eq!(out["complete"], json!(false));
        let why = out["incomplete"][0].as_str().unwrap();
        assert!(why.starts_with(&format!("{not} of {} points were not measured on Plate", measured + not)), "{why}");
    }

    /// A 100 x 100 x 30 mm block lofted through three outlines whose sides bulge, `pieces` splines
    /// to a side.
    fn lofted_block(pieces: usize) -> Session {
        let mut s = Session::default();
        for (k, (z, bulge)) in [(0.0, 10.0), (15.0, 16.0), (30.0, 10.0)].into_iter().enumerate() {
            s.execute("sketch.create", &json!({"plane": "XY", "offset": z, "name": format!("S{k}")})).unwrap();
            for side in 0..4 {
                // `t` runs along the side, from one corner of the square to the next.
                let at = |step: usize| {
                    let t = step as f64 / (2 * pieces) as f64;
                    let (along, out) = (100.0 * t, bulge * 4.0 * t * (1.0 - t));
                    match side {
                        0 => [along, -out],
                        1 => [100.0 + out, along],
                        2 => [100.0 - along, 100.0 + out],
                        _ => [-out, 100.0 - along],
                    }
                };
                for piece in 0..pieces {
                    let points = [at(2 * piece), at(2 * piece + 1), at(2 * piece + 2)];
                    s.execute("sketch.spline.fit_point", &json!({"points": points})).unwrap();
                }
            }
            s.execute("sketch.finish", &json!({})).unwrap();
        }
        let sections = json!([{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}]);
        s.execute("solid.loft", &json!({"sections": sections, "operation": "new", "body_name": "Block"})).unwrap();
        s
    }

    /// A block with curved sides is measured as one with flat sides is: a wall between two holes,
    /// or a floor under a pocket, is found in closed form although the ray would reach a curved
    /// side further on. Before, 16 points of 38,094 were measured and the thin floor was missed
    /// (#36377). With five splines to a side the curved faces outnumber the first rays tried.
    /// An 11 x 11 grid of 4 mm holes goes through the block, and a 5 mm pocket leaves 0.5 mm.
    #[test]
    fn a_thin_floor_in_a_block_with_curved_sides_is_found() {
        let grid = (0..11).flat_map(|i| (0..11).map(move |j| (15.0 + 7.0 * f64::from(i), 15.0 + 7.0 * f64::from(j), 2.0)));
        let holes: Vec<(f64, f64, f64)> = grid.collect();
        let pocket = (18.5, 18.5, 2.5);
        for pieces in [1, 5] {
            let mut s = lofted_block(pieces);
            s.execute("solid.hole", &json!({"position": [15, 15, 30], "diameter": 4, "name": "H"})).unwrap();
            let rows = json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 11, "spacing1": 7, "dir2": [0, 1, 0], "count2": 11, "spacing2": 7});
            s.execute("solid.pattern.rectangular", &rows).unwrap();
            let blind = json!({"position": [18.5, 18.5, 30], "diameter": 5, "depth": 29.5, "type": "simple", "tip_angle": 180});
            s.execute("solid.hole", &blind).unwrap();
            let out = s.execute("inspect.thickness", &json!({"min": 2, "places": 10})).unwrap();
            let body = &out["bodies"][0];
            assert!(body["measured"].as_u64().unwrap() > 500, "{pieces}: {body}");
            assert!(body["below_min"].as_u64().unwrap() > 0, "{pieces}: {body}");
            let st = s.world_state().unwrap();
            let map = s.thickness_kept(st.body("Block").unwrap()).unwrap();
            assert!(map.spent[0] <= THICKNESS_FACE_TESTS, "{pieces}: {:?}", map.spent);
            assert!(map.spent[1] <= THICKNESS_GENERAL_RAYS && map.spent[2] <= THICKNESS_SLOW_RAYS, "{pieces}: {:?}", map.spent);

            // The heights each face's points lie at: one for a flat face across Z.
            let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
            let mut heights: std::collections::BTreeMap<u32, (f64, f64)> = std::collections::BTreeMap::new();
            for (f, p) in map.face.iter().zip(&map.mesh.positions) {
                let h = heights.entry(*f).or_insert((p.z, p.z));
                *h = (h.0.min(p.z), h.1.max(p.z));
            }
            // What a thickness must be, from the holes' circles alone: the floor's 0.5 mm, 30 mm
            // from one end of the block to the other, and from a hole's wall the next hole.
            let (mut floors, mut ends, mut walls) = (0, 0, 0);
            for ((t, f), p) in map.thickness.iter().zip(&map.face).zip(&map.mesh.positions).filter(|((t, _), _)| t.is_finite()) {
                let (low, high) = heights[f];
                let at_hole = |c: &(f64, f64, f64)| same((p.x - c.0).det_hypot(p.y - c.1), c.2);
                let there: Vec<(f64, f64, f64)> = holes.iter().copied().chain((p.z > 1.0).then_some(pocket)).collect();
                let Some(own) = there.iter().find(|c| at_hole(c)) else {
                    if same(low, 0.5) && same(high, 0.5) {
                        floors += 1;
                        assert!(same(*t, 0.5), "{pieces}: the floor at {p:?}: {t}");
                    }
                    continue;
                };
                if same(low, high) {
                    ends += 1;
                    // Down the pocket's own wall the ray meets the floor's rim first.
                    let through = if *own == pocket { 29.5 } else { 30.0 };
                    assert!(same(*t, through), "{pieces}: from end to end at {p:?}: {t}");
                    continue;
                }
                if !(same(p.z, 0.0) || same(p.z, 30.0)) {
                    continue;
                }
                let (ux, uy) = ((p.x - own.0) / own.2, (p.y - own.1) / own.2);
                let mut next = f64::INFINITY;
                let mut grazes = false;
                for c in there.iter().filter(|c| *c != own) {
                    let (wx, wy) = (c.0 - p.x, c.1 - p.y);
                    let ahead = wx * ux + wy * uy;
                    let off = wx * wx + wy * wy - ahead * ahead;
                    let room = c.2 * c.2 - off;
                    grazes |= ahead > 0.0 && room.abs() < 0.01;
                    if ahead > 0.0 && room > 0.0 {
                        next = next.min(ahead - room.sqrt());
                    }
                }
                if next.is_finite() && !grazes {
                    walls += 1;
                    assert!((t - next).abs() < 1e-5, "{pieces}: from the hole at {own:?} at {p:?}: {t}, not {next}");
                }
            }
            assert!(floors > 0 && ends > 0 && walls > 100, "{pieces}: {floors} floor points, {ends} on the ends, {walls} on hole walls");
        }
    }

    /// A body with a face the closed form cannot answer for has room for the second time each ray
    /// may be asked, so a small one is not left incomplete while most of the work is unused; a
    /// body of flat faces takes no more than it needs (#36377).
    #[test]
    fn a_body_with_curved_sides_has_work_for_two_rays_a_point() {
        let mut flat = Session::default();
        boxed(&mut flat, 20.0);
        for (s, queries) in [(flat, 1), (lofted_block(1), 2)] {
            let st = s.world_state().unwrap();
            let b = &st.bodies[0];
            let one = b.mesh().positions.len() * (b.body.face_count() + super::THICKNESS_RAY_COST);
            assert!(queries * one < THICKNESS_FACE_TESTS, "{one}");
            let shares = super::thickness_shares(&[b], crate::ThicknessMethod::Ray, 0.0);
            assert_eq!(shares.iter().map(|s| s.face_tests).collect::<Vec<_>>(), [queries * one]);
        }
    }

    /// A mesh position no triangle uses is not on the surface, so it does not make a check
    /// incomplete (#36377).
    #[test]
    fn a_mesh_position_no_triangle_uses_is_not_counted_as_unmeasured() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 5})).unwrap();
        s.execute("inspect.thickness", &json!({"min": 1})).unwrap();
        let mut map = (*s.thickness_map(&s.model.state().bodies[0]).unwrap()).clone();
        let whole = body_thickness(&map, 1.0, None, 5, &[]);
        assert_eq!(whole.unmeasured, 0);
        map.thickness.push(f64::NAN);
        map.face.push(u32::MAX);
        let with_unused = body_thickness(&map, 1.0, None, 5, &[]);
        assert_eq!((with_unused.measured, with_unused.unmeasured), (whole.measured, 0));
        // A point of a face without a thickness still counts.
        map.thickness.push(f64::NAN);
        map.face.push(0);
        assert_eq!(body_thickness(&map, 1.0, None, 5, &[]).unmeasured, 1);
    }

    /// A box whose sides lean 3° has edges sharper than 90°, where a line straight into the part
    /// leaves it at once: the check says to give `edge_margin`, and with one it is complete (#36377).
    #[test]
    fn a_drafted_box_is_checked_whole_with_an_edge_margin() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [20, 20]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 10, "taper": "-3 deg", "body_name": "Drafted"})).unwrap();
        let out = s.execute("inspect.thickness", &json!({"min": 1})).unwrap();
        assert_eq!(out["complete"], json!(false), "{out}");
        let why = out["incomplete"][0].as_str().unwrap();
        assert!(why.contains("not measured on Drafted") && why.contains("give `edge_margin`"), "{why}");
        let out = s.execute("inspect.thickness", &json!({"min": 1, "edge_margin": 0.5})).unwrap();
        assert!(out["complete"] == json!(true) && out.get("incomplete").is_none(), "{out}");
    }

    /// Points with no thickness and no reason of their own (a cone's tip has no surface direction)
    /// were not checked either: the reply is no pass (#36377).
    #[test]
    fn points_that_gave_no_thickness_make_the_check_incomplete() {
        let body = |name: &str, unmeasured: usize, not_measured: Option<&str>, skipped: Option<&str>| contract::BodyThickness {
            body: name.into(),
            measured: 99,
            unmeasured,
            near_edge: 0,
            skipped: skipped.map(str::to_owned),
            not_measured: not_measured.map(str::to_owned),
            thinnest: None,
            thickest: None,
            below_min: Some(0),
            above_max: None,
            thin_places: Vec::new(),
        };
        assert!(thickness_incomplete(&[body("Box", 0, None, None)], &[], &[]).is_empty());
        let said = thickness_incomplete(&[body("Box", 0, None, None), body("Cone", 1, None, None)], &[], &[]);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with("1 of 100 points were not measured on Cone:") && said[0].contains("give `edge_margin`"), "{said:?}");
        // Each body under its own reason, once.
        let said = thickness_incomplete(
            &[body("Cone", 1, None, None), body("Big", 101, Some("spent"), None), body("Mesh", 9, None, Some("mesh"))],
            &[],
            &[],
        );
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said[0].contains("on Big:") && said[1].contains("on Cone:") && said[2].contains("on Mesh"), "{said:?}");
    }

    /// When no points are measured, `below_min` (and `above_max` when `max` is set) serialize as
    /// `null` rather than `0`, and `not_measured` does not claim measured points were spread over
    /// every face. When at least one point is measured, counts stay numbers (including `0`).
    #[test]
    fn zero_measured_thickness_reports_null_counts_and_accurate_summary() {
        let make_map = |thickness: Vec<f64>, over_budget: usize| {
            let n = thickness.len();
            let mesh = std::sync::Arc::new(solidcraft_geom::Mesh { positions: vec![cad_values::Vec3::ZERO; n], ..solidcraft_geom::Mesh::default() });
            crate::ThicknessMap {
                body: "Body1".to_string(),
                source_mesh: std::sync::Arc::downgrade(&mesh),
                mesh,
                thickness,
                face: vec![0; n],
                values: std::sync::Arc::new(vec![f32::NAN; n]),
                method: crate::ThicknessMethod::Ray,
                edge_margin: 0.0,
                centers: vec![None; n],
                near_edge: 0,
                unsettled: 0,
                skipped: None,
                over_budget,
                spent: [0; 3],
                stopped: false,
                request: 0,
            }
        };

        let none_measured = make_map(vec![f64::NAN; 3], 3);
        let without_max = serde_json::to_value(super::body_thickness(&none_measured, 2.0, None, 3, &[])).unwrap();
        assert_eq!(without_max["measured"], json!(0));
        assert!(without_max["below_min"].is_null(), "{without_max}");
        assert!(without_max.get("above_max").is_none(), "{without_max}");
        let why = without_max["not_measured"].as_str().expect("over_budget explains why none were measured");
        assert!(why.contains("no points were measured"), "{why}");
        assert!(!why.contains("spread over every face"), "{why}");
        assert!(!why.contains("coloured from its own"), "{why}");

        let with_max = serde_json::to_value(super::body_thickness(&none_measured, 2.0, Some(5.0), 3, &[])).unwrap();
        assert!(with_max["below_min"].is_null(), "{with_max}");
        assert!(with_max.get("above_max").is_some_and(Value::is_null), "{with_max}");

        let some_measured = make_map(vec![3.0, f64::NAN], 1);
        let measured_no_max = serde_json::to_value(super::body_thickness(&some_measured, 2.0, None, 3, &[])).unwrap();
        assert_eq!(measured_no_max["measured"], json!(1));
        assert_eq!(measured_no_max["below_min"], json!(0));
        assert!(measured_no_max.get("above_max").is_none(), "{measured_no_max}");
        let measured_why = measured_no_max["not_measured"].as_str().expect("over_budget explains partial measurement");
        assert!(measured_why.contains("spread over every face"), "{measured_why}");
        // Faces with no measured point are counted, not passed over (#36377).
        let mut two_faces = make_map(vec![3.0, f64::NAN, f64::NAN, f64::NAN], 3);
        two_faces.face = vec![0, 0, 1, u32::MAX];
        for unsettled in [0, 2] {
            two_faces.unsettled = unsettled;
            let why = two_faces.not_measured().unwrap();
            assert!(why.contains("no point was measured on 1 of the 2 faces") && !why.contains("every face"), "{why}");
        }

        let measured_with_max = serde_json::to_value(super::body_thickness(&some_measured, 4.0, Some(5.0), 3, &[])).unwrap();
        assert_eq!(measured_with_max["below_min"], json!(1));
        assert_eq!(measured_with_max["above_max"], json!(0));
    }

    /// Rolling ball on a 4 mm plate: away from sharp outer edges every point reads 4 mm (equal to
    /// ray), and every measured point satisfies ball <= ray.
    #[test]
    fn rolling_ball_reads_plate_thickness_and_stays_at_or_below_ray() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 4})).unwrap();
        let ray_out = s.execute("inspect.thickness", &json!({"min": 2, "method": "ray"})).unwrap();
        assert_eq!(ray_out["method"], "ray");
        let st = s.model.state();
        let ray_map = s.thickness_map(&st.bodies[0]).unwrap();
        let ball_out = s.execute("inspect.thickness", &json!({"min": 2, "method": "ball", "edge_margin": 3})).unwrap();
        assert_eq!(ball_out["method"], "ball");
        let ball_map = s.thickness_map(&st.bodies[0]).unwrap();
        // Away from the sharp edges (3 mm margin), the top and bottom faces read 4 mm.
        assert!(ball_out["bodies"][0]["near_edge"].as_u64().unwrap() > 0, "{ball_out}");
        assert!(ball_out["thickest"]["center"].is_array(), "{ball_out}");
        let thickest = ball_out["thickest"]["thickness"].as_f64().unwrap();
        assert!((thickest - 4.0).abs() < 1e-4, "4 mm plate ball thickness = {thickest}");
        // Invariant: ball <= ray at every point measured by both.
        for (&b, &r) in ball_map.thickness.iter().zip(&ray_map.thickness) {
            if b.is_finite() && r.is_finite() {
                assert!(b <= r + 1e-4, "ball {b} exceeded ray {r}");
            }
        }
    }

    /// A 2 mm wall with a 2 mm rib (T-junction): the rolling-ball method finds the thick spot at
    /// the root (exact closed form: 2.50 mm without fillet, larger than the 2 mm wall), and a
    /// boss on a wall likewise puts its thickest ball at the junction.
    #[test]
    fn rolling_ball_finds_thick_spot_at_t_junction_and_boss() {
        // 2 mm plate (z in [0, 2]) with a 2 mm rib (x in [-1, 1], z in [2, 10]).
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 2, "corner": [-15, -10, 0], "body_name": "Plate"})).unwrap();
        s.execute("solid.box", &json!({"length": 2, "width": 20, "height": 8, "corner": [-1, -10, 2], "operation": "join", "targets": ["Plate"]}))
            .unwrap();
        let ball_out = s.execute("inspect.thickness", &json!({"min": 1.5, "max": 2.2, "method": "ball"})).unwrap();
        let thickest = &ball_out["thickest"];
        let t = thickest["thickness"].as_f64().unwrap();
        // Exact inscribed ball at (0, y, 0) touching z=0 and edges (±1, y, 2) has r = 5/4 = 1.25 mm, diameter 2.50 mm.
        assert!(t > 2.05 && t <= 2.50 + 1e-3, "T-junction thickest ball should exceed 2 mm wall (exact 2.50 mm): {ball_out}");
        assert!(thickest["center"].is_array(), "ball thickest reports centre: {thickest}");
        assert!(ball_out["bodies"][0]["above_max"].as_u64().unwrap() > 0, "thick spot exceeds max=2.2: {ball_out}");

        // Boss (Ø6, height 8) on a 2 mm wall: thickest ball is at the boss junction (> 2 mm).
        let mut sb = Session::default();
        sb.execute("solid.box", &json!({"length": 30, "width": 30, "height": 2, "corner": [-15, -15, 0], "body_name": "Wall"})).unwrap();
        sb.execute("solid.cylinder", &json!({"radius": 3, "height": 8, "base": [0, 0, 2], "axis": "Z", "operation": "join", "targets": ["Wall"]}))
            .unwrap();
        let boss_out = sb.execute("inspect.thickness", &json!({"min": 1.5, "max": 3.0, "method": "ball"})).unwrap();
        let boss_t = boss_out["thickest"]["thickness"].as_f64().unwrap();
        assert!(boss_t > 3.0 && boss_t <= 6.5 + 1e-2, "boss junction thick spot > 3 mm: {boss_out}");
    }

    /// `edge_margin` removes the thin rim along sharp convex edges from `below_min` and counts
    /// those points in `near_edge`, leaving them uncoloured (NaN in display values). With
    /// `edge_margin: 0`, `near_edge` is 0.
    #[test]
    fn edge_margin_excludes_sharp_convex_edge_rim_from_below_min() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 4})).unwrap();
        let zero = s.execute("inspect.thickness", &json!({"min": 3.5, "method": "ball", "edge_margin": 0})).unwrap();
        assert_eq!(zero["bodies"][0]["near_edge"].as_u64(), Some(0));
        let thin_without_margin = zero["bodies"][0]["below_min"].as_u64().unwrap();
        let with_margin = s.execute("inspect.thickness", &json!({"min": 3.5, "method": "ball", "edge_margin": 2.5})).unwrap();
        let near_edge = with_margin["bodies"][0]["near_edge"].as_u64().unwrap();
        let thin_with_margin = with_margin["bodies"][0]["below_min"].as_u64().unwrap();
        assert!(near_edge > 0, "{with_margin}");
        assert!(thin_with_margin <= thin_without_margin, "margin must not add thin points: {thin_with_margin} vs {thin_without_margin}");
        let st = s.model.state();
        let map = s.thickness_map(&st.bodies[0]).unwrap();
        assert!(map.values.iter().any(|v| !v.is_finite()), "near_edge vertices stay NaN so they draw in body colour");
    }

    /// Rolling ball on many filleted bodies stays within the shared work budget and reports
    /// `not_measured` when over budget.
    #[test]
    fn rolling_ball_stays_within_bounded_work_on_filleted_bodies() {
        let mut s = filleted_plates(4);
        let out = s.execute("inspect.thickness", &json!({"min": 2, "method": "ball", "focus": true})).unwrap();
        assert_eq!(out["method"], "ball");
        assert_eq!(out["analysis"]["focus"], true);
        let st = s.model.state();
        let mut spent = [0usize; 3];
        for b in &st.bodies {
            let map = s.thickness_kept(b).expect("each body's ball measurement is kept");
            for (all, one) in spent.iter_mut().zip(map.spent) {
                *all += one;
            }
        }
        assert!(spent[0] <= THICKNESS_FACE_TESTS, "{spent:?}");
        assert!(spent[1] <= THICKNESS_GENERAL_RAYS, "{spent:?}");
        assert!(spent[2] <= THICKNESS_SLOW_RAYS, "{spent:?}");
    }

    /// A 2 mm wall + 2 mm rib with 1 mm root rounds has an exact 3.00 mm inscribed ball at the
    /// junction (larger than the 2.50 mm sharp T-junction), and an L-corner with a 1 mm inner
    /// round and sharp outer edge likewise puts its thickest ball at the corner.
    #[test]
    fn rolling_ball_t_junction_with_root_round_and_l_corner() {
        // 2 mm wall (z in [0, 2]) + 2 mm rib (x in [-1, 1], z in [2, 10]) with 1 mm root rounds.
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 2, "corner": [-15, -10, 0], "body_name": "Tee"})).unwrap();
        s.execute("solid.box", &json!({"length": 2, "width": 20, "height": 8, "corner": [-1, -10, 2], "operation": "join", "targets": ["Tee"]}))
            .unwrap();
        s.execute("solid.fillet", &json!({"body": "Tee", "edges": [[-1, 0, 2], [1, 0, 2]], "radius": 1.0})).unwrap();
        let tee_out = s.execute("inspect.thickness", &json!({"min": 1.5, "max": 2.6, "method": "ball"})).unwrap();
        let tee_t = tee_out["thickest"]["thickness"].as_f64().unwrap();
        // Exact inscribed ball touching z=0 and both R=1 root fillets has r = 1.5 mm, diameter 3.00 mm.
        assert!(tee_t > 2.75 && tee_t <= 3.00 + 2e-2, "filleted T-junction thickest ball ~3.00 mm: {tee_out}");
        assert!(tee_out["thickest"]["center"].is_array(), "{tee_out}");
        assert!(tee_out["bodies"][0]["above_max"].as_u64().unwrap() > 0, "{tee_out}");

        // L-corner: two 2 mm walls meeting at x=0, z=0 with a 1 mm inner round at (2, 0, 2).
        let mut sl = Session::default();
        sl.execute("solid.box", &json!({"length": 20, "width": 20, "height": 2, "corner": [0, -10, 0], "body_name": "L"})).unwrap();
        sl.execute("solid.box", &json!({"length": 2, "width": 20, "height": 18, "corner": [0, -10, 2], "operation": "join", "targets": ["L"]}))
            .unwrap();
        sl.execute("solid.fillet", &json!({"body": "L", "edges": [[2, 0, 2]], "radius": 1.0})).unwrap();
        let l_ray = sl.execute("inspect.thickness", &json!({"min": 1.5, "method": "ray"})).unwrap();
        assert_eq!(l_ray["method"], "ray");
        let st_l = sl.model.state();
        let ray_map = sl.thickness_map(&st_l.bodies[0]).unwrap();
        let l_ball = sl.execute("inspect.thickness", &json!({"min": 1.5, "max": 2.3, "method": "ball"})).unwrap();
        let ball_map = sl.thickness_map(&st_l.bodies[0]).unwrap();
        let l_t = l_ball["thickest"]["thickness"].as_f64().unwrap();
        // Exact inscribed ball at corner touching x=0, z=0, and inner R=1 round: d ≈ 2.686 mm.
        assert!(l_t > 2.30 && l_t <= 2.70 + 2e-2, "L-corner thickest ball ~2.69 mm: {l_ball}");
        let center = l_ball["thickest"]["center"].as_array().unwrap();
        let (cx, cz) = (center[0].as_f64().unwrap(), center[2].as_f64().unwrap());
        assert!(cx < 3.0 && cz < 3.0, "L-corner thickest ball sits at the junction: {l_ball}");
        for (&b, &r) in ball_map.thickness.iter().zip(&ray_map.thickness) {
            if b.is_finite() && r.is_finite() {
                assert!(b <= r + 1e-4, "L-corner ball {b} exceeded ray {r}");
            }
        }
    }

    /// `min`, `max`, and `edge_margin` given as parameter expressions follow parameter changes.
    #[test]
    fn thickness_limits_and_edge_margin_follow_design_parameters() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 20, "height": 4})).unwrap();
        s.execute("parameters.add", &json!({"name": "wall", "expression": "2.0"})).unwrap();
        s.execute("parameters.add", &json!({"name": "thick", "expression": "5.0"})).unwrap();
        s.execute("parameters.add", &json!({"name": "margin", "expression": "1.0"})).unwrap();
        s.execute("inspect.thickness", &json!({"min": "wall", "max": "thick", "edge_margin": "margin", "method": "ball"})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 2.0, max: Some(5.0), method: crate::ThicknessMethod::Ball, focus: false, edge_margin: 1.0 })
        );
        s.execute("parameters.change", &json!({"name": "wall", "expression": "3.5"})).unwrap();
        s.execute("parameters.change", &json!({"name": "thick", "expression": "4.2"})).unwrap();
        s.execute("parameters.change", &json!({"name": "margin", "expression": "2.5"})).unwrap();
        assert_eq!(
            s.analysis,
            Some(SurfaceAnalysis::Thickness { min: 3.5, max: Some(4.2), method: crate::ThicknessMethod::Ball, focus: false, edge_margin: 2.5 })
        );
    }

    /// #35350: `edge_margin > 0` must still sample planar face interiors on bodies whose display
    /// mesh already exceeds `MAX_BALL_SUBDIV_VERTS` (and on thin fins smaller than `max_edge`), so
    /// thin walls are found in both ray and ball modes instead of reporting `below_min: 0`.
    #[test]
    fn edge_margin_still_finds_thin_wall_on_large_body_and_small_fin() {
        // 1. Exact #35350 repro: 0.2 mm plate + 8 mm block + Ø20×80 cylinder (>1200 mesh vertices).
        {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"corner": [0, 2, -0.1], "length": 14, "width": 6, "height": 0.2, "body_name": "P"})).unwrap();
            s.execute("solid.box", &json!({"corner": [-4, 0, -4], "length": 8, "width": 10, "height": 8, "body_name": "Q1"})).unwrap();
            s.execute("solid.cylinder", &json!({"diameter": 20, "height": 80, "base": [-12, -35, 0], "axis": "Y", "body_name": "Z1"})).unwrap();
            s.execute("solid.combine", &json!({"target": "P", "tools": ["Q1", "Z1"]})).unwrap();
            let orig_verts = s.model.state().bodies[0].mesh().positions.len();
            assert!(orig_verts > super::MAX_BALL_SUBDIV_VERTS, "precondition: body mesh has >{} verts ({orig_verts})", super::MAX_BALL_SUBDIV_VERTS);

            for method in ["ray", "ball"] {
                let out = s.execute("inspect.thickness", &json!({"min": "0.3", "method": method, "edge_margin": 0.05})).unwrap();
                let body = &out["bodies"][0];
                let below_min = body["below_min"].as_u64().unwrap();
                let thinnest = body["thinnest"]["thickness"].as_f64().unwrap();
                assert!(below_min > 0, "{method}: 0.2 mm plate must have below_min > 0: {out}");
                assert!((thinnest - 0.2).abs() < 1e-3, "{method}: thinnest must be ~0.2 mm, got {thinnest}: {out}");
            }
        }

        // 2. Small thin fin (2 × 2 × 0.2 mm) on a 100 × 100 × 10 mm block: its face diagonal
        // (2.83 mm) is shorter than the body's `max_edge` (3.0 mm), yet its planar interior must
        // still be sampled when `edge_margin > 0`.
        {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 10, "body_name": "Part"})).unwrap();
            s.execute("solid.box", &json!({"corner": [99, 49, 5], "length": 3, "width": 2, "height": 0.2, "body_name": "Fin"})).unwrap();
            s.execute("solid.combine", &json!({"target": "Part", "tools": ["Fin"]})).unwrap();
            let out = s.execute("inspect.thickness", &json!({"min": "0.3", "method": "ray", "edge_margin": 0.05})).unwrap();
            let body = &out["bodies"][0];
            let below_min = body["below_min"].as_u64().unwrap();
            let thinnest = body["thinnest"]["thickness"].as_f64().unwrap();
            assert!(below_min > 0, "small 2×2×0.2 mm fin must have below_min > 0: {out}");
            assert!((thinnest - 0.2).abs() < 1e-3, "small fin thinnest must be ~0.2 mm, got {thinnest}: {out}");
        }

        // 3. Round-robin fairness: an unsubdivided curved face (only original vertices `< orig_n`)
        // must still receive a round-0 sample before any subdivided planar face takes a second
        // generated sample.
        {
            // Face 0 (planar): original verts 0..2, generated verts 4..8.
            // Face 1 (curved): original verts 2..4, no generated verts.
            let faces = [0, 0, 1, 1, 0, 0, 0, 0];
            let order = super::measuring_order_interior_first(&faces, 4);
            assert_eq!(faces[order[0]], 0, "round 0 takes planar face's first generated vertex");
            assert!(order[0] >= 4, "planar face starts with generated interior vertex: {order:?}");
            assert_eq!(faces[order[1]], 1, "round 0 takes curved face before planar face's second point: {order:?}");
        }

        // 4. #35363 review: on a multi-feature part (30 × 30 × 10 box with 16 R1×10 posts and
        // ten 6 × 0.2 × 2 mm fins) in ball mode with edge_margin = 0.05, edge-margin + crease
        // prechecks must leave budget for measuring so thin points are measured and the 0.2 mm
        // fins are found.
        {
            let mut s = Session::default();
            s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 30, "width": 30, "height": 10, "body_name": "Part"})).unwrap();
            for ix in 0..4 {
                for iy in 0..4 {
                    let x = 4.0 + 6.0 * f64::from(ix);
                    let y = 4.0 + 6.0 * f64::from(iy);
                    s.execute(
                        "solid.cylinder",
                        &json!({"radius": 1, "height": 10, "base": [x, y, 10], "axis": "Z", "operation": "join", "targets": ["Part"]}),
                    )
                    .unwrap();
                }
            }
            for i in 0..10 {
                let y = 1.0 + 2.8 * f64::from(i);
                s.execute(
                    "solid.box",
                    &json!({"corner": [29, y, 4], "length": 6, "width": 0.2, "height": 2, "operation": "join", "targets": ["Part"]}),
                )
                .unwrap();
            }
            let out = s.execute("inspect.thickness", &json!({"min": "0.3", "method": "ball", "edge_margin": 0.05})).unwrap();
            let body = &out["bodies"][0];
            let measured = body["measured"].as_u64().unwrap();
            let below_min = body["below_min"].as_u64().unwrap();
            let thinnest = body["thinnest"]["thickness"].as_f64().unwrap();
            assert!(measured > 0, "multi-feature ball mode must measure points: {out}");
            assert!(below_min > 0, "multi-feature ball mode must find 0.2 mm fins: {out}");
            assert!((thinnest - 0.2).abs() < 1e-3, "thinnest must be ~0.2 mm, got {thinnest}: {out}");
        }
    }

    /// The thickness checks of a 40 x 20 x 5 plate with what `steps` do to it, upright and then turned
    /// about each of `axes` by each of `angles` degrees: how many points were measured, how many are
    /// under 1 mm, and the thinnest.
    fn turned_thicknesses(steps: &[(&str, Value)], axes: &[[i32; 3]], angles: impl Iterator<Item = u32> + Clone) -> Vec<(String, u64, u64, f64)> {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 5, "body_name": "Plate"})).unwrap();
        for (command, params) in steps {
            s.execute(command, params).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
        }
        let read = |s: &mut Session, what: String| {
            let b = thickness_of(s, json!({}));
            let count = |key: &str| b[key].as_u64().unwrap();
            (what, count("measured"), count("below_min"), b["thinnest"]["thickness"].as_f64().unwrap())
        };
        let mut all = vec![read(&mut s, "upright".into())];
        for axis in axes {
            for angle in angles.clone() {
                let turn = json!({"bodies": ["Plate"], "axis": axis, "origin": [0, 0, 0], "angle": format!("{angle} deg")});
                s.execute("solid.move", &turn).unwrap();
                all.push(read(&mut s, format!("{angle} deg about {axis:?}")));
                s.execute("edit.undo", &json!({})).unwrap();
            }
        }
        all
    }

    /// #41970: turning a part doesn't change its walls. A ray from a hole's rim runs along the hole's
    /// wall; turned, rounding lets it meet that wall somewhere on the way, and the plate came out
    /// 0.0036 mm thick at 39° about X, 2.725 mm at 21° about Y, and too thin at 25 angles in all.
    #[test]
    fn a_plate_with_a_hole_is_as_thick_at_every_angle() {
        let hole = [("solid.hole", json!({"position": [10, 10, 5], "diameter": 6}))];
        let angles = (1..=90).chain((100..360).step_by(10));
        for (at, measured, below, thinnest) in turned_thicknesses(&hole, &[[1, 0, 0], [0, 1, 0]], angles) {
            assert!(measured == 233 && below == 0 && (thinnest - 5.0).abs() < 1e-9, "{at}: {measured} measured, {below} below, {thinnest}");
        }
    }

    /// A wall that really is thin is still found beside a ray that runs along another face (#41970),
    /// at every angle: 0.3 and 0.01 mm of plate between a hole and the plate's side, which the rays
    /// from the hole's rim run along as well. The display mesh's points on the hole read a little more.
    #[test]
    fn a_thin_wall_beside_a_hole_is_found_at_every_angle() {
        for (x, wall) in [(3.3, 0.3), (3.01, 0.01)] {
            let hole = [("solid.hole", json!({"position": [x, 10, 5], "diameter": 6}))];
            let all = turned_thicknesses(&hole, &[[1, 0, 0], [0, 1, 0]], (3..=90).step_by(3));
            let (_, measured, below, upright) = all[0].clone();
            assert!(upright >= wall - 1e-9 && upright < wall + 0.002 && below > 0, "{wall}: {upright}, {below} below");
            for (at, m, b, thinnest) in &all {
                assert!((*m, *b) == (measured, below) && (thinnest - upright).abs() < 1e-9, "{wall}, {at}: {m}, {b}, {thinnest}, upright {upright}");
            }
        }
    }

    /// The same for faces a ray nearly runs along, and for bodies with a round, whose rays go to the
    /// kernel's general ray fire (#41970). The plate is 5 mm thick with a hole that widens by 0.044 or
    /// 0.01 mm over it, and with a rounded corner. With a 1 mm round on the rim of a second hole it is
    /// 4 mm thick there: at that hole's wall the round begins 1 mm under the top. It came out 2.725 mm,
    /// upright as well. A ray up that wall only touches the round, so rounding may let a turned one
    /// pass it; the plate's 5 mm is then the thinnest found.
    #[test]
    fn a_plate_with_tapered_or_rounded_edges_is_as_thick_at_every_angle() {
        let hole = |x: i32| ("solid.hole", json!({"position": [x, 10, 5], "diameter": 6}));
        let taper = |radius: f64| ("solid.cone", json!({"radius": radius, "top_radius": 3, "height": 5, "base": [10, 10, 0], "operation": "cut"}));
        let round = |edge: [f64; 3], radius: i32| ("solid.fillet", json!({"edges": [edge], "radius": radius}));
        for (what, steps, wall) in [
            ("a taper of 0.044", vec![taper(3.044)], 5.0),
            ("a taper of 0.01", vec![taper(3.01)], 5.0),
            ("a rounded corner", vec![hole(10), round([40.0, 0.0, 2.5], 2)], 5.0),
            ("a rounded rim", vec![hole(10), hole(30), round([33.0, 10.0, 5.0], 1)], 4.0),
        ] {
            for (at, measured, below, thinnest) in turned_thicknesses(&steps, &[[1, 0, 0], [0, 1, 0]], [9, 21, 30, 39, 45, 62, 78].into_iter()) {
                let most = if at == "upright" { wall } else { 5.0 };
                assert!(
                    measured > 0 && below == 0 && thinnest > wall - 1e-6 && thinnest < most + 1e-6,
                    "{what}, {at}: {measured}, {below}, {thinnest}, wanted {wall}"
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "surface_analysis_thickness_tests.rs"]
mod thickness_tests;

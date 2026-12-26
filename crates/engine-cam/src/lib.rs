//! Parametric multi-stage radial lift cam generator (#24700): builds exact radial cam profiles
//! (dwell, linear / Archimedean spiral, harmonic, cycloidal) with exact translating roller-follower
//! offset geometry and analytical kinematic diagnostics, optionally extruded into a solid cam body
//! with a coaxial shaft bore.
//!
//! All cam kinematics, offset curve geometry, curvature, and undercutting checks live in the
//! cam feature crate (`solidcraft_feature_cam`). This command validates parameters, runs its planner,
//! builds the exact closed spline sketch atomically, optionally extrudes and bores the solid, and
//! returns the kinematic and B-rep measurement report.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use serde_json::{Value, json};
use solidcraft_feature_cam::{
    CamPlan, CamRefusal, CamSpec, CamStage, DEFAULT_SAMPLES_PER_STAGE, LiftLaw, MAX_RADIUS, MAX_SAMPLES_PER_STAGE, MAX_STAGES, MIN_SAMPLES_PER_STAGE,
};
use solidcraft_kernel::api::Vec2;
use solidcraft_sketch::CurveKind;

use solidcraft_engine::cmd::CommandSpec;
use solidcraft_engine::cmd::family_support::{active_sketch, read_sketch, sketch_edit};
use solidcraft_engine::params::{bad, num, str_};
use solidcraft_engine::schema::cam::{CamLiftLaw, CamParams, CamPlane, CamResult, CamStageReport};
use solidcraft_engine::schema::{TypedContract, output_schema_for};
use solidcraft_engine::{EngineError, Result, Session};

const CMD: &str = "solid.cam";
const CONTRACT: TypedContract<CamParams> = TypedContract::new();
/// Minimum radial wall thickness left between a coaxial bore and the minimum cam radius (mm).
const MIN_BORE_WALL_MM: f64 = 0.5;
/// Default spline fitting tolerance (mm).
const DEFAULT_FIT_TOLERANCE_MM: f64 = 0.01;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Lift Cam", solidcraft_engine::checked!("solid.cam", build_atomic))
    .icon("gear")
    .contract(&CONTRACT)
    .output(output_schema_for::<CamResult>)
    .params(
        "base_radius (mm, > 0), roller_radius? (mm, >= 0, default 0), stages ([{law: dwell|linear|harmonic|cycloidal, sweep_deg, end_lift, start_lift?}]: \
         sweeps summing to 360 deg), thickness? (mm: extrude solid body when given), bore_diameter? (mm: coaxial through-bore, requires thickness), \
         plane? (XY|XZ|YZ, default XY), offset? (mm, default 0), fit_tolerance? (mm, 0.0001..10, default 0.01), samples_per_stage? (8..360, default 36), name? \
         -> sketch, body?, volume_mm3?, area_mm2?, max_lift, min_lift, max_lever_radius, max_pressure_angle_deg, min_curvature_radius, c0_continuous, c1_continuous, stages",
    )];

struct ParsedCam {
    spec: CamSpec,
    thickness: Option<f64>,
    bore_diameter: Option<f64>,
    plane: CamPlane,
    offset: f64,
    fit_tolerance: f64,
    name: Option<String>,
}

fn parse_law(s: &str, stage_idx: usize) -> Result<LiftLaw> {
    match s.trim().to_ascii_lowercase().as_str() {
        "dwell" => Ok(LiftLaw::Dwell),
        "linear" => Ok(LiftLaw::Linear),
        "harmonic" => Ok(LiftLaw::Harmonic),
        "cycloidal" => Ok(LiftLaw::Cycloidal),
        other => Err(bad(CMD, format!("stage {stage_idx}: unknown `law` `{other}` (expected dwell, linear, harmonic, or cycloidal)"))),
    }
}

fn schema_law(law: LiftLaw) -> CamLiftLaw {
    match law {
        LiftLaw::Dwell => CamLiftLaw::Dwell,
        LiftLaw::Linear => CamLiftLaw::Linear,
        LiftLaw::Harmonic => CamLiftLaw::Harmonic,
        LiftLaw::Cycloidal => CamLiftLaw::Cycloidal,
    }
}

fn parse_plane(p: &Value) -> Result<CamPlane> {
    match p.get("plane") {
        None | Some(Value::Null) => Ok(CamPlane::XY),
        Some(v) => match v.as_str().map(|s| s.trim().to_ascii_uppercase()).as_deref() {
            Some("XY") => Ok(CamPlane::XY),
            Some("XZ") => Ok(CamPlane::XZ),
            Some("YZ") => Ok(CamPlane::YZ),
            _ => Err(bad(CMD, "`plane` must be XY, XZ, or YZ")),
        },
    }
}

fn plane_name_and_axis(plane: CamPlane) -> (&'static str, [f64; 3]) {
    match plane {
        CamPlane::XY => ("XY", [0.0, 0.0, 1.0]),
        CamPlane::XZ => ("XZ", [0.0, -1.0, 0.0]),
        CamPlane::YZ => ("YZ", [1.0, 0.0, 0.0]),
    }
}

fn parse_params(p: &Value) -> Result<ParsedCam> {
    let base_radius = num(p, "base_radius")
        .filter(|r| r.is_finite() && *r > 0.0 && *r <= MAX_RADIUS)
        .ok_or_else(|| bad(CMD, format!("`base_radius` must be finite and between 0 and {MAX_RADIUS} mm")))?;

    let roller_radius = match p.get("roller_radius") {
        None | Some(Value::Null) => 0.0,
        Some(_) => num(p, "roller_radius")
            .filter(|r| r.is_finite() && *r >= 0.0 && *r <= MAX_RADIUS)
            .ok_or_else(|| bad(CMD, format!("`roller_radius` must be finite and between 0 and {MAX_RADIUS} mm")))?,
    };

    let raw_stages = p.get("stages").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`stages` must be a non-empty array of stage objects"))?;
    if raw_stages.is_empty() {
        return Err(bad(CMD, "`stages` must contain at least one stage"));
    }
    if raw_stages.len() > MAX_STAGES {
        return Err(bad(CMD, format!("`stages` cannot exceed {MAX_STAGES} entries")));
    }

    let mut stages = Vec::with_capacity(raw_stages.len());
    let mut prev_end_lift: Option<f64> = None;
    for (idx, item) in raw_stages.iter().enumerate() {
        if !item.is_object() {
            return Err(bad(CMD, format!("stage {idx}: must be an object")));
        }
        let law_str = str_(item, "law").ok_or_else(|| bad(CMD, format!("stage {idx}: `law` is required")))?;
        let law = parse_law(law_str, idx)?;
        let sweep_deg = num(item, "sweep_deg")
            .filter(|v| v.is_finite() && *v > 0.0 && *v <= 360.0)
            .ok_or_else(|| bad(CMD, format!("stage {idx}: `sweep_deg` must be a finite number in (0, 360]")))?;
        let end_lift = num(item, "end_lift")
            .filter(|v| v.is_finite() && v.abs() <= MAX_RADIUS)
            .ok_or_else(|| bad(CMD, format!("stage {idx}: `end_lift` must be a finite number in mm")))?;
        let start_lift = match item.get("start_lift") {
            None | Some(Value::Null) => prev_end_lift.unwrap_or(0.0),
            Some(_) => num(item, "start_lift")
                .filter(|v| v.is_finite() && v.abs() <= MAX_RADIUS)
                .ok_or_else(|| bad(CMD, format!("stage {idx}: `start_lift` must be a finite number in mm")))?,
        };
        prev_end_lift = Some(end_lift);
        stages.push(CamStage { law, sweep_deg, start_lift, end_lift });
    }

    let thickness = match p.get("thickness") {
        None | Some(Value::Null) => None,
        Some(_) => Some(
            num(p, "thickness")
                .filter(|t| t.is_finite() && *t > 0.0 && *t <= MAX_RADIUS)
                .ok_or_else(|| bad(CMD, format!("`thickness` must be finite and between 0 and {MAX_RADIUS} mm")))?,
        ),
    };

    let bore_diameter = match p.get("bore_diameter") {
        None | Some(Value::Null) => None,
        Some(_) => {
            if thickness.is_none() {
                return Err(bad(CMD, "`bore_diameter` requires `thickness` to extrude a solid cam body"));
            }
            Some(
                num(p, "bore_diameter")
                    .filter(|d| d.is_finite() && *d > 0.0 && *d <= 2.0 * MAX_RADIUS)
                    .ok_or_else(|| bad(CMD, "`bore_diameter` must be finite and positive (mm)"))?,
            )
        }
    };

    let plane = parse_plane(p)?;

    let offset = match p.get("offset") {
        None | Some(Value::Null) => 0.0,
        Some(_) => num(p, "offset")
            .filter(|v| v.is_finite() && v.abs() <= MAX_RADIUS)
            .ok_or_else(|| bad(CMD, format!("`offset` must be finite and within +/-{MAX_RADIUS} mm")))?,
    };

    let fit_tolerance = match p.get("fit_tolerance") {
        None | Some(Value::Null) => DEFAULT_FIT_TOLERANCE_MM,
        Some(_) => num(p, "fit_tolerance")
            .filter(|t| t.is_finite() && (1e-4..=10.0).contains(t))
            .ok_or_else(|| bad(CMD, "`fit_tolerance` must be a number of mm from 0.0001 to 10"))?,
    };

    let samples_per_stage = match p.get("samples_per_stage") {
        None | Some(Value::Null) => DEFAULT_SAMPLES_PER_STAGE,
        Some(v) => {
            v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| (MIN_SAMPLES_PER_STAGE..=MAX_SAMPLES_PER_STAGE).contains(n)).ok_or_else(
                || bad(CMD, format!("`samples_per_stage` must be a whole number from {MIN_SAMPLES_PER_STAGE} to {MAX_SAMPLES_PER_STAGE}")),
            )?
        }
    };

    let name = match p.get("name") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let trimmed = v.as_str().map(str::trim).ok_or_else(|| bad(CMD, "`name` must be a string"))?;
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    };

    Ok(ParsedCam {
        spec: CamSpec { base_radius, roller_radius, stages, samples_per_stage },
        thickness,
        bore_diameter,
        plane,
        offset,
        fit_tolerance,
        name,
    })
}

fn run(s: &mut Session, id: &str, p: Value) -> Result<Value> {
    s.execute(id, &p)
}

fn fix_all(s: &mut Session) -> Result<()> {
    let sketch = active_sketch(s).and_then(|id| read_sketch(&s.doc, id).ok());
    let entities: Vec<String> =
        sketch.map(|sk| sk.points.iter().map(|p| p.id.clone()).chain(sk.curves.iter().map(|c| c.id.clone())).collect()).unwrap_or_default();
    if !entities.is_empty() {
        run(s, "sketch.constraint.fix", json!({"entities": entities, "fixed": true}))?;
    }
    Ok(())
}

/// Build the cam profile sketch (either one periodic cubic spline for C1 cams or one open cubic
/// spline per segment with shared exact corners for C0 cams). Returns `(sketch_id, curves, deviation)`.
fn sketch_cam_profile(
    s: &mut Session,
    plan: &CamPlan,
    plane: CamPlane,
    offset: f64,
    fit_tolerance: f64,
    sketch_name: &str,
) -> Result<(u64, usize, f64)> {
    let (plane_name, _) = plane_name_and_axis(plane);
    run(s, "sketch.create", json!({"plane": plane_name, "offset": format!("{offset} mm"), "name": sketch_name}))?;
    let sketch_id = active_sketch(s).ok_or_else(|| EngineError::Internal(CMD.to_string(), "created sketch is not active".into()))?;

    let (curve_count, max_dev) = if plan.c1_continuous {
        let mut pts: Vec<Vec2> = plan.profile_points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        if let Some(first) = pts.first().copied() {
            pts.push(first);
        }
        let fit = solidcraft_sketch::fit_within_tolerance(&pts, fit_tolerance, true)?;
        let dev = fit.deviation;
        sketch_edit(s, &json!({}), CMD, false, |sk, _| {
            let mut ids = Vec::with_capacity(fit.chosen.len() + 1);
            for q in &fit.chosen {
                ids.push(sk.add_point(*q, None)?);
            }
            if let Some(&first_id) = ids.first() {
                ids.push(first_id);
            }
            sk.add_curve(CurveKind::Spline { pts: ids, control: false, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, None)?;
            Ok(())
        })?;
        (1_usize, dev)
    } else {
        let mut fits = Vec::with_capacity(plan.segment_curves.len());
        let mut dev = 0.0_f64;
        for seg in &plan.segment_curves {
            let pts: Vec<Vec2> = seg.iter().map(|p| Vec2::new(p[0], p[1])).collect();
            let fit = solidcraft_sketch::fit_within_tolerance(&pts, fit_tolerance, false)?;
            dev = dev.max(fit.deviation);
            fits.push(fit.chosen);
        }
        let n_fits = fits.len();
        sketch_edit(s, &json!({}), CMD, false, |sk, _| {
            let mut first_loop_pt: Option<usize> = None;
            let mut prev_end_pt: Option<usize> = None;
            for (seg_idx, chosen) in fits.iter().enumerate() {
                let is_last_seg = seg_idx + 1 == n_fits;
                let mut ids = Vec::with_capacity(chosen.len());
                for (pt_idx, q) in chosen.iter().enumerate() {
                    let is_first_pt = pt_idx == 0;
                    let is_last_pt = pt_idx + 1 == chosen.len();
                    let id = if is_first_pt {
                        if let Some(prev) = prev_end_pt {
                            prev
                        } else {
                            let created = sk.add_point(*q, None)?;
                            first_loop_pt = Some(created);
                            created
                        }
                    } else if is_last_seg && is_last_pt {
                        if let Some(first) = first_loop_pt { first } else { sk.add_point(*q, None)? }
                    } else {
                        sk.add_point(*q, None)?
                    };
                    ids.push(id);
                }
                prev_end_pt = ids.last().copied();
                sk.add_curve(CurveKind::Spline { pts: ids, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)?;
            }
            Ok(())
        })?;
        (n_fits, dev)
    };

    s.refresh();
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    Ok((sketch_id, curve_count, max_dev))
}

/// Run `solid.cam` atomically in a scratch session so a failure leaves the document untouched.
fn build_atomic(s: &mut Session, p: &Value) -> Result<Value> {
    let mut computed = s.scratch();
    let result = build_cam(&mut computed, p)?;
    computed.undo.clear();
    computed.active_component = s.active_component;
    computed.active_occurrence_path = s.active_occurrence_path.clone();
    computed.active_sketch = s.active_sketch.filter(|id| computed.doc.feature(*id).is_some());
    computed.sketching_view = computed.active_sketch.and(s.sketching_view);
    s.accept_computed(computed)?;
    Ok(result)
}

/// The message a refused cam specification gives the user.
fn refusal_message(refusal: &CamRefusal) -> String {
    format!("invalid input: cam: {refusal}")
}

fn build_cam(s: &mut Session, p: &Value) -> Result<Value> {
    let parsed = parse_params(p)?;
    let plan = solidcraft_feature_cam::plan(&parsed.spec).map_err(|e| bad(CMD, refusal_message(&e)))?;

    if let Some(d) = parsed.bore_diameter {
        let min_cam_r = plan.base_radius + plan.min_lift;
        let max_bore = 2.0 * (min_cam_r - MIN_BORE_WALL_MM);
        if max_bore <= 0.0 || d > max_bore {
            return Err(bad(
                CMD,
                format!(
                    "`bore_diameter` ({d} mm) leaves less than {MIN_BORE_WALL_MM} mm wall inside minimum cam radius ({min_cam_r:.2} mm); max bore is {:.2} mm",
                    max_bore.max(0.0)
                ),
            ));
        }
    }

    let base_name = parsed.name.unwrap_or_else(|| "Cam".to_string());
    let sketch_name = format!("{base_name} Profile");
    let (sketch_id, profile_curves, fit_deviation_mm) =
        sketch_cam_profile(s, &plan, parsed.plane, parsed.offset, parsed.fit_tolerance, &sketch_name)?;

    let (body, volume_mm3, area_mm2) = if let Some(thickness) = parsed.thickness {
        let extrude = run(
            s,
            "solid.extrude",
            json!({
                "sketch": sketch_id,
                "distance": format!("{thickness} mm"),
                "direction": "positive",
                "operation": "new",
                "profiles": "all",
                "body_name": base_name
            }),
        )?;
        let body_name = extrude
            .get("created_bodies")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| EngineError::Internal(CMD.to_string(), "extrude did not return a created body".into()))?;

        if let Some(d) = parsed.bore_diameter {
            let (_, axis) = plane_name_and_axis(parsed.plane);
            let start = parsed.offset - 1.0;
            let base = [axis[0] * start, axis[1] * start, axis[2] * start];
            let height = thickness + 2.0;
            run(
                s,
                "solid.cylinder",
                json!({
                    "diameter": format!("{d} mm"),
                    "height": format!("{height} mm"),
                    "base": base,
                    "axis": axis,
                    "operation": "cut",
                    "targets": [body_name]
                }),
            )?;
        }

        let measured = s
            .model
            .state()
            .bodies
            .iter()
            .find(|b| b.name == body_name)
            .ok_or_else(|| EngineError::Internal(CMD.to_string(), format!("extruded cam body `{body_name}` not found")))?
            .measure()
            .map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))?;

        (Some(body_name), Some(measured.volume), Some(measured.area))
    } else {
        (None, None, None)
    };

    let stages = plan
        .stages
        .iter()
        .map(|st| CamStageReport {
            law: schema_law(st.law),
            start_angle_deg: st.start_angle_deg,
            end_angle_deg: st.end_angle_deg,
            start_lift: st.start_lift,
            end_lift: st.end_lift,
            max_lever_radius: st.max_lever_radius,
            max_pressure_angle_deg: st.max_pressure_angle_deg,
            min_curvature_radius: st.min_curvature_radius,
            c1_entry: st.c1_entry,
        })
        .collect();

    let out = CamResult {
        sketch: sketch_id,
        body,
        volume_mm3,
        area_mm2,
        base_radius: plan.base_radius,
        roller_radius: plan.roller_radius,
        max_lift: plan.max_lift,
        min_lift: plan.min_lift,
        max_lever_radius: plan.max_lever_radius,
        max_pressure_angle_deg: plan.max_pressure_angle_deg,
        min_curvature_radius: plan.min_curvature_radius,
        c0_continuous: plan.c0_continuous,
        c1_continuous: plan.c1_continuous,
        profile_curves,
        fit_deviation_mm,
        stages,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(out).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}

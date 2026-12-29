//! Hole callouts (W29a, #7605): what a drawing's callout of one hole says, worked out from the
//! model's Hole feature ([`solidcraft_doc::drawing::hole_callout`]). Read-only: nothing is saved
//! and nothing is placed on a sheet. It works with a drawing open or with none; with one open,
//! the drawing's fixed unit and its content language are the defaults.

use serde_json::Value;
use solidcraft_doc::display_units::DecimalMarker;
use solidcraft_doc::drawing::Units;
use solidcraft_doc::drawing::hole_callout::{self, DEFAULT_DECIMALS, HoleRef, Resolution};
use solidcraft_doc::expr;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::drawing_dimension::ToleranceParam;
use crate::schema::hole_callout::{
    CalloutParams, CalloutResult, CalloutValues, HoleResult, MeasurementParam, MeasurementToleranceParam, MeasurementsParam,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "drawing.hole_callout";
const CONTRACT: TypedContract<CalloutParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Hole Callout", crate::checked!("drawing.hole_callout", callout))
    .icon("inspect")
    .any_part()
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<CalloutResult>)
    .params(
        "feature: the Hole feature's id; point?: its sketch point id (one of the holes it drills at sketch points; none for a hole placed by \
         position); units?: a length unit (mm, in, yd, …; default the open drawing's fixed unit, else the design's); decimals?: 0…6 (default 2; \
         inches show at least 3); measurements?: {pilot_diameter?, counterbore_diameter?, counterbore_depth?}, each {decimals?, tolerance?: \
         {plus, minus} in the callout's unit or {fit: \"H7\"}}; \
         language?: the content language, a BCP 47 tag (default the open drawing's, else en), which a through hole's word follows; \
         numbers take the open drawing's decimal mark (its profile's, as its dimensions'), else a point; count?: before (default, `2× ⌀6 THRU`) or after (`⌀6 THRU (x2)`), where the count of holes alike goes → hole: {feature, \
         point?}; status: resolved | suppressed (the feature is) | failed (it did not evaluate; a later feature removed the hole, moved it \
         some way other than solid.move, or changed its diameter or depth; or it is in sheet metal, not supported yet) | lost (the feature or \
         the point is gone; never moved to another hole); reason? (failed, lost); callout? {count (holes the feature drills and the copies of them, made by later patterns and mirrors, that read alike), unlike? (copies that read otherwise, not counted), diameter (the \
         drilled one), thread? (its standard designation: M8x1, a coarse one without its pitch, M8), thread_class? (the feature's, such as 6H or 2B), hand? (right | left, with thread; the text writes the thread as ISO 965-1 and ASME B1.1 designate it: M22x1-6H-LH, 1/4-20 UNC-2B-LH), thread_depth? (from the face the hole starts on, past any counterbore or countersink), extent (this hole's): {type: through} | {type: blind, depth (from the face the \
         hole starts on)}, form: {type: simple} | {type: drilled, tip_angle} | {type: counterbore, diameter, depth} | {type: countersink, \
         diameter, angle}, start, start_face, direction (in the model as it is now, after a solid.move of the body, in the hole's own \
         component)} in mm and radians; lines?, text? (the lines joined by newlines); measurement_warnings? names settings with no matching length \
         or rounding outside tolerance. Works with a drawing open or with none. Holes of other \
         features are not supported yet",
    )];

fn measurements(params: MeasurementsParam, units: &str) -> hole_callout::Measurements {
    let from_param = |p: MeasurementParam| hole_callout::MeasurementStyle {
        decimals: p.decimals.map(|d| d.0),
        tolerance: p.tolerance.map(|t| {
            let param = match t {
                MeasurementToleranceParam::Deviations(d) => ToleranceParam::PlusMinus(d),
                MeasurementToleranceParam::Fit(f) => ToleranceParam::Fit(f),
            };
            super::drawing_dimension::tolerance_in(param, false, units)
        }),
    };
    hole_callout::Measurements {
        pilot_diameter: params.pilot_diameter.map(from_param),
        counterbore_diameter: params.counterbore_diameter.map(from_param),
        counterbore_depth: params.counterbore_depth.map(from_param),
    }
}

fn callout(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CalloutParams = crate::schema::read(CMD, p)?;
    // With a drawing open, its fixed unit and its language; else the design's unit and English.
    let drawing = s.open_drawing.and_then(|id| s.doc.drawing(id));
    let units = match (request.units, drawing.map(|d| &d.units)) {
        (Some(u), _) => u,
        (None, Some(Units::Fixed { unit })) => unit.clone(),
        (None, _) => expr::length_unit_or_mm(&s.doc.units).to_string(),
    };
    let language = request.language.or_else(|| drawing.map(|d| d.language.clone())).unwrap_or_else(|| "en".to_string());
    // The open drawing's decimal mark, as its dimensions'; a point with none open.
    let marker = drawing.map_or(DecimalMarker::Point, |d| d.decimal_marker());
    let decimals = request.decimals.map_or(DEFAULT_DECIMALS, |d| d.0);
    let style = crate::drawing_hardware_callout::text_style(
        units,
        decimals,
        language,
        request.count.into(),
        marker,
        drawing.is_some_and(|d| d.prints_as_saved),
    );
    style.validate().map_err(|e| bad(CMD, e.to_string()))?;
    let settings = measurements(request.measurements.unwrap_or_default(), &style.units);
    let hole = HoleRef { feature: request.feature.0, point: request.point };
    let resolution = hole_callout::resolve(&s.doc, &s.model, &hole).map_err(|e| bad(CMD, e.to_string()))?;
    let mut reply = CalloutResult {
        hole: HoleResult { feature: hole.feature, point: hole.point },
        status: String::new(),
        reason: None,
        callout: None,
        lines: None,
        text: None,
        measurement_warnings: Vec::new(),
        param_warnings: Vec::new(),
    };
    if !matches!(resolution, Resolution::Resolved { .. }) {
        settings.validate().map_err(|e| bad(CMD, e.to_string()))?;
        reply.measurement_warnings = settings.unused_warnings();
    }
    match &resolution {
        Resolution::Resolved { callout } => {
            let hole_callout::CalloutText { lines, warnings } =
                hole_callout::text_with_measurements(callout, &style, settings).map_err(|e| bad(CMD, e.to_string()))?;
            reply.measurement_warnings = warnings;
            reply.status = "resolved".into();
            reply.callout = Some(CalloutValues::from(callout));
            reply.text = Some(lines.join("\n"));
            reply.lines = Some(lines);
        }
        Resolution::Suppressed => reply.status = "suppressed".into(),
        Resolution::Failed { reason } => {
            reply.status = "failed".into();
            reply.reason = Some(reason.clone());
        }
        Resolution::Lost { reason } => {
            reply.status = "lost".into();
            reply.reason = Some(reason.clone());
        }
    }
    serde_json::to_value(&reply).map_err(|e| bad(CMD, e.to_string()))
}

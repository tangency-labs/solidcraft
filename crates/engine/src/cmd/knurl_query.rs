//! Read-only measurements for a Knurl editor's current face and expressions.

use cad_geom::cylinder::full_turn_error;
use cad_geom::v_grooves::{Profile, Refusal, axial_band};
use cad_geom::vec_geom::Vec2Geom;
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{Expr, KnurlReport, ModelBody};
use solidcraft_kernel::{Body, CylinderFace, EdgeCurveKind};
use solidcraft_ui_text::{format as localize, tr_by_id};

use super::features::{built_length, optional_expr};
use super::knurl::{CMD, pattern_from_params};
use crate::params::{bad, req_expr};
use crate::{EngineError, Result, Session};

/// An exact face in the current or upstream solid and its persistent command reference.
#[derive(Clone, Debug)]
pub struct KnurlFace {
    /// Displayed body name, including its occurrence if placed.
    pub body: String,
    /// Persistent face name for the command parameters.
    pub face: String,
    /// Cylinder diameter in millimetres.
    pub diameter: f64,
    /// Cylinder length in millimetres.
    pub length: f64,
    stock: Body,
    cylinder: CylinderFace,
    direct_stock: bool,
    bore_radius: Option<f64>,
}

fn diameter(radius: f64) -> f64 {
    Vec2::new(radius, 0.0).dist(Vec2::new(-radius, 0.0))
}

/// Inspect the canonical B-rep face addressed by the viewport pick.
pub fn knurl_face(body: &ModelBody, face: usize) -> Result<KnurlFace> {
    let stock = &body.body;
    #[cfg(feature = "solidcore")]
    let supported = solidcraft_kernel::knurl::supports_stock(stock);
    #[cfg(not(feature = "solidcore"))]
    let supported = stock.held_body().is_none();
    if !supported || stock.is_mesh() || stock.is_surface() || stock.shell_count() != 1 || stock.material_region_count() != 1 {
        return Err(validation_error("knurl.validation.pick_solid"));
    }
    if face >= stock.face_count() {
        return Err(validation_error("knurl.validation.invalid_face_reference"));
    }
    let cylinder = solidcraft_kernel::exact_cylinder_face(stock, face)
        .filter(|cylinder| !cylinder.internal)
        .ok_or_else(|| validation_error("knurl.validation.external_cylinder"))?;
    solidcraft_kernel::cylinder_between_rims(stock, face).ok_or_else(|| validation_error("knurl.validation.circular_rims"))?;
    let names = solidcraft_doc::naming::face_names(body);
    let name = names.get(face).filter(|name| !name.is_empty()).ok_or_else(|| validation_error("knurl.validation.invalid_face_reference"))?;
    if names.iter().filter(|other| *other == name).count() != 1 {
        return Err(validation_error("knurl.validation.invalid_face_reference"));
    }
    let face_count = stock.face_count();
    let planar_caps = (0..face_count).filter(|&index| index != face && stock.planar_face(index).is_some()).count();
    let simple_stock = matches!(face_count, 3 | 4)
        && planar_caps == 2
        && stock.split_lines().is_none_or(|lines| lines.is_empty())
        && solidcraft_kernel::revolution_axis(stock).is_ok_and(|axis| axis.is_some());
    let direct_stock = simple_stock && face_count == 3 && has_whole_cap_rims(stock, face);
    let bore_radius = (simple_stock && face_count == 4)
        .then(|| {
            (0..face_count)
                .filter(|&index| index != face)
                .find_map(|index| solidcraft_kernel::exact_cylinder_face(stock, index).filter(|bore| bore.internal).map(|bore| bore.radius))
        })
        .flatten();
    Ok(KnurlFace {
        body: body.name.clone(),
        face: name.clone(),
        diameter: diameter(cylinder.radius),
        length: Vec2::new(cylinder.end, 0.0).dist(Vec2::new(cylinder.start, 0.0)),
        stock: stock.clone(),
        cylinder,
        direct_stock,
        bore_radius,
    })
}

/// Both planar caps must be bounded by exactly one circle of the selected wall.
fn has_whole_cap_rims(stock: &Body, wall: usize) -> bool {
    let wall_edges = solidcraft_kernel::face_edge_indices(stock, wall);
    (0..stock.face_count()).filter(|&face| face != wall).all(|cap| {
        let cap_edges = solidcraft_kernel::face_edge_indices(stock, cap);
        let [edge] = cap_edges.as_slice() else { return false };
        wall_edges.contains(edge)
            && matches!(stock.edge_curve_kind(*edge), EdgeCurveKind::Circle { radius, span, .. }
                if full_turn_error(span.abs(), radius) <= band_tolerance(stock))
    })
}

fn band_tolerance(stock: &Body) -> f64 {
    #[cfg(feature = "solidcore")]
    let tolerance = solidcraft_kernel::knurl::band_tolerance(stock);
    #[cfg(not(feature = "solidcore"))]
    let tolerance = 2.0 * stock.tolerance();
    tolerance
}

impl KnurlFace {
    /// Evaluate the current expressions and measure their groove profile.
    ///
    /// Apply also checks stock topology, wall clearance and construction validity.
    pub fn measure(&self, session: &Session, params: &Value) -> Result<KnurlReport> {
        pattern_from_params(params)?;
        let pitch = length(session, &req_expr(CMD, params, "pitch")?, "knurl.ui.pitch")?;
        if pitch <= 0.0 {
            return Err(validation_error("knurl.validation.positive_pitch"));
        }
        let depth = length(session, &req_expr(CMD, params, "depth")?, "ui.depth")?;
        if depth <= 0.0 {
            return Err(validation_error("knurl.validation.positive_depth"));
        }
        let angle = optional_expr(params, "angle", CMD)?.unwrap_or_else(|| Expr::new("90 deg"));
        let angle = session.doc.eval(&angle, Kind::Angle).map_err(|error| expression_error("knurl.ui.angle", &error))?.to_degrees();
        if !(0.0 < angle && angle < 180.0) {
            return Err(validation_error("knurl.validation.groove_angle"));
        }
        let offset = optional_expr(params, "offset", CMD)?.as_ref().map(|e| length(session, e, "ui.offset")).transpose()?.unwrap_or(0.0);
        let band_length = optional_expr(params, "length", CMD)?.as_ref().map(|e| length(session, e, "ui.length")).transpose()?;
        let full_length = params.get("full_length").and_then(Value::as_bool).unwrap_or(false);
        if full_length == band_length.is_some() || (full_length && offset != 0.0) {
            return Err(validation_error("knurl.validation.axial_extent"));
        }
        let tolerance = band_tolerance(&self.stock);
        let [lo, hi] = axial_band(self.length, offset, band_length.unwrap_or(self.length), false, tolerance)
            .map_err(|_| validation_error("knurl.validation.axial_extent"))?;
        let full = lo == 0.0 && hi == self.length;
        let interior = lo > 0.0 && hi < self.length;
        if !interior && self.stock.face_count() > 4 {
            return Err(validation_error("knurl.validation.rim_clearance"));
        }
        // Direct needs an eligible three-face stock. The final kernel certifies clean caps and rims.
        let direct_candidate = self.direct_stock && (full || interior);
        #[cfg(feature = "solidcore")]
        let limit = if direct_candidate { solidcraft_kernel::knurl::DIRECT_LIMIT } else { solidcraft_kernel::knurl::CUT_LIMIT };
        #[cfg(not(feature = "solidcore"))]
        let limit = if direct_candidate { 500 } else { 100 };
        let profile = Profile::new(self.cylinder.radius, pitch, depth, angle, tolerance, limit).map_err(profile_error)?;
        if self.bore_radius.is_some_and(|bore| profile.root() <= bore + tolerance) {
            return Err(validation_error("knurl.validation.bore_wall"));
        }
        if !direct_candidate {
            profile.cutter_envelope().map_err(profile_error)?;
        }
        Ok(KnurlReport { groove_count: profile.count(), effective_pitch: profile.effective_pitch(), root_diameter: diameter(profile.root()) })
    }
}

fn validation_error(key: &str) -> EngineError {
    bad(CMD, tr_by_id(key))
}

fn length(session: &Session, expr: &Expr, label: &str) -> Result<f64> {
    built_length(session, expr).map_err(|error| expression_error(label, &error))
}

fn expression_error(label: &str, error: &solidcraft_doc::DocError) -> EngineError {
    bad(CMD, localize("knurl.validation.expression", &[("field", tr_by_id(label)), ("reason", &error.to_string())]))
}

fn profile_error(error: Refusal) -> EngineError {
    match error {
        Refusal::InvalidSize => validation_error("knurl.validation.size"),
        Refusal::Count { limit } => bad(CMD, localize("knurl.validation.groove_count", &[("limit", &limit.to_string())])),
        Refusal::Wall => validation_error("knurl.validation.wall"),
        Refusal::Land => validation_error("knurl.validation.overlap"),
    }
}

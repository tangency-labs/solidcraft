//! Compare Bodies on a part that lies somewhere else (#39284): the second body lined up with the
//! first by three points on each. The comparison runs on a moved copy, so the bodies, their
//! joints and the undo steps stay as they are. The motion is solidcore's
//! ([`solidcraft_kernel::affine::points_onto`]).

use serde_json::Value;
use solidcraft_doc::{IDENTITY, Mat, ModelBody};
use solidcraft_kernel::affine::{NoTriangle, PointsRefused, points_onto};

use super::compare_map::{COMMAND, failed};
use crate::params::bad;
use crate::schema::compare::{AlignMethod, AlignPoints, Alignment};
use crate::{EngineError, Result};

const WITH_MAP: &str = "`map` colours `a` by its distance to `b` where `b` is placed, so it cannot be combined with `align`: leave one of them out";

/// How the second body is moved for a comparison.
pub(super) struct LineUp {
    motion: Mat,
    /// What the reply says of it.
    pub(super) alignment: Alignment,
}

/// The alignment the parameters ask for, if any.
pub(super) fn asked(p: &Value) -> Result<Option<LineUp>> {
    let Some(points) = AlignPoints::read(p.get("align")).map_err(|message| bad(COMMAND, message))? else { return Ok(None) };
    if super::compare_map::settings(p)?.is_some() {
        return Err(bad(COMMAND, WITH_MAP));
    }
    let onto = points_onto(points.points_b, points.points_a).map_err(refused)?;
    let (_, angle_deg) = solidcraft_kernel::rigid_pose_delta(&IDENTITY, &onto.motion);
    let alignment = Alignment { method: AlignMethod::ThreePoints, translation: onto.shift, angle_deg, point_error_mm: onto.error };
    Ok(Some(LineUp { motion: onto.motion, alignment }))
}

/// Why three points place nothing, and on which body they are.
fn refused(e: PointsRefused) -> EngineError {
    let (key, why) = match e {
        PointsRefused::From(why) => ("points_b", why),
        PointsRefused::Onto(why) => ("points_a", why),
    };
    let why = match why {
        NoTriangle::NotFinite => "the points are too far apart",
        NoTriangle::SamePoint => "two of the three points are the same: pick three different ones",
        NoTriangle::OnOneLine => "the three points lie on one line: pick another one",
    };
    bad(COMMAND, format!("`align.{key}`: {why}"))
}

impl LineUp {
    /// The copy of `b` that is compared: `b` moved, in no design.
    pub(super) fn copy(&self, b: &ModelBody) -> Result<ModelBody> {
        let body = solidcraft_kernel::place_matrix(&b.body, self.motion).map_err(|e| failed(&b.name, e))?;
        let mut copy = ModelBody::new(b.name.clone(), body, b.feature);
        copy.sheet = b.sheet;
        Ok(copy)
    }

    /// The warning for points that do not match within `tolerance`: the bodies may then
    /// lie apart by what the points are off.
    pub(super) fn warning(&self, tolerance: f64) -> Option<String> {
        let error = self.alignment.point_error_mm;
        (error > tolerance).then(|| {
            format!(
                "the points of `align` do not match: lined up, one is still {error:.4} mm from the point it belongs to, so a deviation of that size may come from the points"
            )
        })
    }
}

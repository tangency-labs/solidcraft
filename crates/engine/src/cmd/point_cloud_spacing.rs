//! `pointcloud.spacing` (#39298): how far each point of a cloud lies from its nearest neighbours,
//! kept as the cloud's property Spacing, and the limit past which points stand apart from the
//! scanned part. It is worked out on the measured points, never on a mesh. The maths is
//! solidcore's ([`cad_geom::point_spacing`]).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use cad_geom::point_spacing::{PointSpacing, stray_limit};
use serde_json::Value;
use solidcraft_doc::point_cloud::{ColorBy, DEFAULT_NEIGHBOURS, NEIGHBOURS, Points};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::point_cloud::{PointCloudSpacingParams, PointCloudSpacingResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<PointCloudSpacingParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("pointcloud.spacing", "Find Stray Points", crate::checked!("pointcloud.spacing", spacing))
    .icon("inspect")
    .contract(&CONTRACT)
    .output(output_schema_for::<PointCloudSpacingResult>)
    .params(
        "cloud: id or name; neighbours?: 3…50 (the nearest neighbours each point's distance is averaged over, default 8). Gives the cloud a property \
         (the mean distance of a point to its nearest neighbours, in mm) and colours it by that; hides and deletes nothing → cloud, property (its name: \
         Spacing, or Spacing (2) where the file has a Spacing), neighbours, median_mm, suggested_limit_mm (null when nothing stands out), points, \
         above_limit, warnings. To hide the stray points give pointcloud.edit the filter {property, range: [0, suggested_limit_mm]} with the property \
         returned; an area scanned more coarsely stands out as they do, so look at above_limit first. Clusters of many stray points and ones very \
         close to the surface are not found",
    )];

/// The most threads the neighbours are looked for on.
const THREADS: usize = 16;
/// How many points a thread takes at once: between two looks at whether to stop.
const BATCH: usize = 4096;
/// A limit that hides more than this share of the cloud may be hiding a part of it: 1 in 20.
const SHARE: usize = 20;

/// The spacing of each of `points` over its `neighbours` nearest neighbours, for the watcher of
/// this thread to follow and to stop.
pub(super) fn spacings(points: &Points, neighbours: u32, cmd: &str) -> Result<Vec<f32>> {
    let watch = solidcraft_kernel::watch::current();
    let stopped = || watch.as_ref().is_some_and(|w| w.cancelled());
    let cancelled = || EngineError::Cancelled(cmd.into());
    let count = points.len();
    let ordered = PointSpacing::new(points.values(), &stopped).ok_or_else(cancelled)?;
    let found: Vec<AtomicU32> = std::iter::repeat_with(|| AtomicU32::new(f32::NAN.to_bits())).take(count).collect();
    let batches: Vec<usize> = (0..ordered.len()).step_by(BATCH).collect();
    let done = AtomicUsize::new(0);
    let made = solidcraft_kernel::map_on_threads(&batches, THREADS, |&start| {
        if stopped() {
            return;
        }
        ordered.each(start..(start + BATCH).min(ordered.len()), neighbours as usize, |i, mean| {
            if let Some(slot) = found.get(i as usize) {
                slot.store((mean as f32).to_bits(), Ordering::Relaxed);
            }
        });
        if let Some(w) = &watch {
            w.progress("spacing", done.fetch_add(1, Ordering::Relaxed) + 1, batches.len());
        }
    });
    if stopped() {
        return Err(cancelled());
    }
    if made.iter().any(Option::is_none) {
        return Err(EngineError::Other(format!("{cmd}: the search for neighbours stopped")));
    }
    Ok(found.into_iter().map(|v| f32::from_bits(v.into_inner())).collect())
}

/// `n` with a comma between its thousands.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() * 4 / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

fn spacing(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pointcloud.spacing";
    let neighbours = match p.get("neighbours") {
        None | Some(Value::Null) => DEFAULT_NEIGHBOURS,
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| NEIGHBOURS.contains(n))
            .ok_or_else(|| bad(cmd, format!("`neighbours` must be a whole number from {} to {}", NEIGHBOURS.start(), NEIGHBOURS.end())))?,
    };
    let i = super::point_cloud::find(s, p, cmd)?;
    let mut c = s.doc.point_clouds.get(i).cloned().ok_or_else(|| bad(cmd, "point cloud"))?;
    let points = c.len();
    if points <= neighbours as usize {
        return Err(bad(cmd, format!("point cloud `{}` has {points} points: too few for {neighbours} neighbours of each", c.name)));
    }
    let values = spacings(&c.points, neighbours, cmd)?;
    let found = stray_limit(values.clone()).ok_or_else(|| bad(cmd, "no point has a distance to its neighbours"))?;
    let above_limit = found.limit.map(|_| found.above);
    let mut warnings = Vec::new();
    match above_limit {
        None => warnings.push("Nothing stands out. Set the limit yourself.".to_string()),
        Some(n) if n.saturating_mul(SHARE) > points => {
            warnings.push(format!("{} of {} points would be hidden. Is one area scanned more coarsely?", grouped(n), grouped(points)));
        }
        Some(_) => {}
    }
    let before = c.spacing().map(|(s, _)| s.name.clone());
    let property = c.set_spacing(values, neighbours, before.as_deref());
    (c.color_by, c.color_property, c.height_range) = (ColorBy::Property, Some(property.clone()), None);
    c.check()?;
    let out = PointCloudSpacingResult {
        cloud: c.id,
        property,
        neighbours,
        median_mm: found.median,
        suggested_limit_mm: found.limit,
        points,
        above_limit,
        warnings,
        param_warnings: Vec::new(),
    };
    let out = serde_json::to_value(out).map_err(|e| EngineError::Other(e.to_string()))?;
    let slot = s.doc_mut().point_clouds.get_mut(i).ok_or_else(|| bad(cmd, "point cloud"))?;
    *slot = c;
    Ok(out)
}

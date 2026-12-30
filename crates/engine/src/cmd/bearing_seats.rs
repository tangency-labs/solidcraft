//! Review point-cloud cross sections before making a dimensioned sketch (#37833).
//! The evidence is a snapshot. No feature asks a point cloud for its inputs.

use std::collections::BTreeSet;

use cad_geom::cylinder::seats::{self, Axes, Seat};
use cad_geom::plane_geom::{PlaneGeom, normal_towards};
use cad_values::{Plane, Vec3};
use serde_json::Value;
use sha2::{Digest, Sha256};
use solidcraft_doc::point_cloud::PointCloud;
use solidcraft_feature_mesh_fit::scan_frame::fit_plane;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::bearing_seats::{Applied, Apply, Comparison, Cylinder, Errors, Fit, Relation, Report, ReportParams, Total, Worst};
use crate::schema::{TypedContract, output_schema_for, read};
use crate::{EngineError, Result, Session};

mod apply;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

const FIT: &str = "scan.fit";
const APPLY: &str = "scan.fit_apply";
const REPORT: &str = "scan.fit_report";
const COMPARE: TypedContract<Fit> = TypedContract::new();
const ACCEPT: TypedContract<Apply> = TypedContract::new();
const STORED: TypedContract<ReportParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("scan.fit", "Compare Scan Fits", crate::checked!("scan.fit", preview))
        .icon("inspect")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&COMPARE)
        .output(output_schema_for::<Report>)
        .params(
            "cloud: numeric id, plane: point indices, seats: lists of point indices (one circular section each), \
             exclude?: selected indices to omit, relation?: shared|parallel|symmetric about midpoint?: [x,y,z] mm, \
             equal_size?: bool, nominal_diameter_mm?: number, tolerance_mm: number. Zero-based indices, up to 100000 points \
             across the datum and 1 to 32 seats. All axes normal to the datum. Returns errors for each choice, warnings and a preview token",
        ),
    CommandSpec::new("scan.fit_apply", "Apply Scan Fit", crate::checked!("scan.fit_apply", apply::accept))
        .icon("inspect")
        .begins_edit()
        .contract(&ACCEPT)
        .output(output_schema_for::<Applied>)
        .params(
            "fit: the scan.fit request, preview: its token, accept_weak?: acknowledge warnings, refit?: existing fit sketch id. \
             Creates a datum, dimensioned sketch and axes in one edit, or updates them in place",
        ),
    CommandSpec::new("scan.fit_report", "Read Scan Fit Report", crate::checked!("scan.fit_report", apply::report))
        .icon("inspect")
        .noundo()
        .doc_only()
        .read_only()
        .contract(&STORED)
        .output(output_schema_for::<Applied>)
        .params("sketch: fit sketch id. Returns the accepted report and flags changed geometry or a stale scan without fitting again"),
];

fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    let fit = read(FIT, p)?;
    Ok(serde_json::to_value(compare(s, fit, FIT, None, None)?)?)
}

fn check_cancel(cmd: &str) -> Result<()> {
    if solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled() {
        return Err(EngineError::Cancelled(cmd.into()));
    }
    Ok(())
}

// Include source order, even for an unselected point. A file with the same
// number of rows is not evidence that a row still means the same thing.
fn source(cloud: &PointCloud, cmd: &str) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(cloud.id, cloud.origin, cloud.transform, &cloud.units, cloud.up, cloud.source_points))?);
    let mut buffer = Vec::with_capacity(4096 * 4);
    for chunk in cloud.points.values().chunks(4096) {
        check_cancel(cmd)?;
        buffer.clear();
        for v in chunk {
            buffer.extend_from_slice(&v.to_le_bytes());
        }
        hash.update(&buffer);
    }
    Ok(format!("{:x}", hash.finalize()))
}

struct Samples {
    points: Vec<Vec3>,
    indices: Vec<usize>,
    excluded: Vec<usize>,
}

impl Samples {
    fn select(cloud: &PointCloud, indices: &[usize], excluded: &BTreeSet<usize>, seen: &mut BTreeSet<usize>, cmd: &str) -> Result<Self> {
        let mut group = Self { points: Vec::new(), indices: Vec::new(), excluded: Vec::new() };
        for &i in indices {
            if !seen.insert(i) {
                return Err(bad(cmd, format!("sample {i} occurs more than once. Give each point one region")));
            }
            let p = cloud.world_point(i).ok_or_else(|| bad(cmd, format!("point {i} is outside this cloud. Select the region again")))?;
            if excluded.contains(&i) {
                group.excluded.push(i);
            } else {
                group.indices.push(i);
                group.points.push(p);
            }
        }
        Ok(group)
    }

    fn errors(&self, errors: Vec<f64>, tolerance: f64, cmd: &str) -> Result<Errors> {
        let rms_mm = seats::rms(&errors).ok_or_else(|| bad(cmd, "no finite residuals for this region"))?;
        let within_tolerance = errors.iter().filter(|e| e.abs() <= tolerance).count();
        let mut worst: Vec<_> =
            self.indices.iter().zip(&self.points).zip(errors).map(|((&index, &p), error_mm)| Worst { index, point_mm: p.into(), error_mm }).collect();
        worst.sort_unstable_by(|a, b| b.error_mm.abs().total_cmp(&a.error_mm.abs()).then(a.index.cmp(&b.index)));
        worst.truncate(10);
        let max_abs_mm = worst.first().map_or(0.0, |p| p.error_mm.abs());
        Ok(Errors { samples: self.points.len(), within_tolerance, rms_mm, max_abs_mm, worst })
    }

    fn cylinder(&self, seat: Seat, tolerance: f64, cmd: &str) -> Result<Cylinder> {
        let errors = self.errors(seat.errors(&self.points), tolerance, cmd)?;
        Ok(Cylinder { origin_mm: seat.origin.into(), axis: seat.axis.into(), diameter_mm: seat.diameter, errors })
    }
}

fn totals<'a>(datum: &Errors, seats: impl Iterator<Item = &'a Errors>) -> Total {
    let mut total = Total { samples: datum.samples, within_tolerance: datum.within_tolerance, max_abs_mm: datum.max_abs_mm };
    for e in seats {
        total.samples += e.samples;
        total.within_tolerance += e.within_tolerance;
        total.max_abs_mm = total.max_abs_mm.max(e.max_abs_mm);
    }
    total
}

fn compare(s: &Session, fit: Fit, cmd: &str, expected: Option<&str>, previous_normal: Option<[f64; 3]>) -> Result<Report> {
    let tol = fit.tolerance_mm;
    if !(0.0001..=1000.).contains(&tol) || fit.nominal_diameter_mm.is_some_and(|d| !(0.000001..=1e9).contains(&d)) {
        return Err(bad(cmd, "tolerance_mm must be 0.0001 to 1000 and a diameter 0.000001 to 1000000000 mm"));
    }
    if !(1..=32).contains(&fit.seats.len())
        || fit.exclude.len() > 100_000
        || fit.plane.len() + fit.seats.iter().map(Vec::len).sum::<usize>() > 100_000
    {
        return Err(bad(cmd, "give a datum and 1 to 32 circular sections, at most 100000 samples in all"));
    }
    let axes = match (fit.relation, fit.midpoint) {
        (Relation::Shared, None) => Axes::Common,
        (Relation::Parallel, None) => Axes::Parallel,
        (Relation::Symmetric, Some(m)) if fit.seats.len() == 2 && m.iter().all(|v| v.abs() <= 1e9) => Axes::Symmetric(m.into()),
        (Relation::Symmetric, _) => return Err(bad(cmd, "symmetry needs exactly two sections and a midpoint in design coordinates")),
        _ => return Err(bad(cmd, "midpoint conflicts with shared or parallel axes. Choose symmetric instead")),
    };
    let cloud = s.doc.point_clouds.iter().find(|c| c.id.number() == Some(fit.cloud)).ok_or_else(|| bad(cmd, "no point cloud with this id"))?;
    let excluded: BTreeSet<_> = fit.exclude.iter().copied().collect();
    let source = source(cloud, cmd)?;
    let preview = format!("{:x}", Sha256::digest(serde_json::to_vec(&(&fit, &source))?));
    if expected.is_some_and(|token| token != preview) {
        return Err(bad(cmd, "the selection, options or scan changed. Review a new scan.fit preview before applying"));
    }
    let mut seen = BTreeSet::new();
    let datum = Samples::select(cloud, &fit.plane, &excluded, &mut seen, cmd)?;
    let sections = fit.seats.iter().map(|list| Samples::select(cloud, list, &excluded, &mut seen, cmd)).collect::<Result<Vec<_>>>()?;
    if excluded.len() != fit.exclude.len() || !excluded.is_subset(&seen) {
        return Err(bad(cmd, "exclude each omitted sample once, from a selected region"));
    }
    let fitted = fit_plane(&datum.points, 1e-6).map_err(|why| bad(cmd, format!("datum needs three noncollinear points: {why}")))?;
    // Either sign fits the same plane. On refit keep the accepted side for dependent
    // features, signed sample errors and every axis constrained to the datum.
    let normal = previous_normal.map_or(fitted.normal, |old| normal_towards(fitted.normal, old.into(), 0.0, false).0);
    let plane = Plane::from_normal(fitted.origin, normal).ok_or_else(|| bad(cmd, "datum has no normal"))?;
    let datum_errors = datum.errors(seats::offsets(&datum.points, &plane), tol, cmd)?;
    let width = seats::transverse_rms(&datum.points, &plane).ok_or_else(|| bad(cmd, "cannot measure datum support"))?;
    let mut warnings = Vec::new();
    let mut weak = datum_errors.max_abs_mm > tol;
    // With equal noise in each direction, subtracting its variance leaves at
    // most one noise variance of support across the strip at this threshold.
    if width <= std::f64::consts::SQRT_2 * datum_errors.rms_mm {
        weak = true;
        warnings.push("The datum strip is too narrow relative to the residual noise to establish its normal. Select a wider region.".into());
    }
    if datum.points.len() == 3 {
        weak = true;
        warnings.push("Only three samples determine the datum. There is no redundancy.".into());
    }
    if datum_errors.max_abs_mm > tol {
        warnings.push("The locked datum has samples outside the requested band.".into());
    }
    if cloud.source_points > cloud.len() as u64 {
        warnings.push("The cloud was thinned at import. Indices refer to the retained points.".into());
    }
    let mut comparisons = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        check_cancel(cmd)?;
        let points = &section.points;
        let local = fit_plane(points, 1e-6).map_err(|why| bad(cmd, format!("section {} has no determined normal: {why}", i + 1)))?;
        let measured =
            seats::measure(points, local.normal, &plane).ok_or_else(|| bad(cmd, format!("section {} does not determine a circle", i + 1)))?;
        let locked = seats::measure(points, plane.normal(), &plane)
            .ok_or_else(|| bad(cmd, format!("section {} does not support an axis normal to the datum", i + 1)))?;
        if measured.shallow || locked.shallow {
            return Err(bad(
                cmd,
                format!("section {} is undetermined: arc depth is no greater than radial RMS. Select a deeper arc before using a radius", i + 1),
            ));
        }
        let mut reasons = Vec::new();
        if measured.span_deg <= 60. || measured.noise_factor > 1. || locked.noise_factor > 1. {
            reasons.push("Short or poorly distributed arc. Radial noise can dominate the size even with small residuals.".into());
        }
        if local.max_abs_residual > tol {
            reasons.push("The selected points may not form one planar section. The independent axis assumes a cross section.".into());
        }
        let independent = section.cylinder(measured.seat, tol, cmd)?;
        if independent.errors.max_abs_mm > tol {
            reasons.push("The measured cylinder has samples outside the band. No outlier was removed.".into());
        }
        if points.len() == 3 {
            reasons.push("Only three samples determine this circle. There is no redundancy.".into());
        }
        weak |= !reasons.is_empty();
        comparisons.push((measured, local.rms_residual, reasons, independent, section.cylinder(locked.seat, tol, cmd)?));
    }
    let groups: Vec<_> = sections.iter().map(|s| s.points.as_slice()).collect();
    let joint = seats::constrain(&plane, &groups, axes, fit.equal_size).ok_or_else(|| {
        bad(cmd, "no stable joint minimum for these axes and sizes. Compare separate perpendicular axes or select better supported sections")
    })?;
    check_cancel(cmd)?;
    let taper = if let [a, b] = groups.as_slice()
        && fit.relation == Relation::Shared
    {
        let distinct = if fit.equal_size { seats::constrain(&plane, &groups, axes, false) } else { Some(joint.clone()) };
        distinct.as_deref().and_then(|pair| match pair {
            [first, second] => seats::taper((a, *first), (b, *second)),
            _ => None,
        })
    } else {
        None
    };
    if taper.is_some() {
        warnings.push("Different sizes at two stations can also describe a taper. Two sections cannot distinguish this from stepped seats.".into());
    }
    let mut seats = Vec::new();
    for ((section, seat), (measured, section_plane_rms_mm, mut reasons, independent, perpendicular)) in sections.iter().zip(joint).zip(comparisons) {
        let weak = !reasons.is_empty();
        let constrained = section.cylinder(seat, tol, cmd)?;
        if constrained.errors.within_tolerance < independent.errors.within_tolerance {
            reasons.push("Locking the datum and applying the selected relations puts more samples outside the band.".into());
        }
        let nominal = fit.nominal_diameter_mm.map(|diameter| section.cylinder(Seat { diameter, ..seat }, tol, cmd)).transpose()?;
        if nominal.as_ref().is_some_and(|n| n.errors.within_tolerance < constrained.errors.within_tolerance) {
            reasons.push("The proposed diameter puts more samples outside the band with the axis held fixed.".into());
        }
        seats.push(Comparison {
            excluded: section.excluded.clone(),
            weak,
            tilt_deg: measured.tilt_deg,
            span_deg: measured.span_deg,
            arc_depth_mm: measured.depth,
            radius_noise_factor: measured.noise_factor,
            section_plane_rms_mm,
            warnings: reasons,
            measured: independent,
            perpendicular,
            constrained,
            nominal,
        });
    }
    let constrained = totals(&datum_errors, seats.iter().map(|s| &s.constrained.errors));
    let nominal = fit.nominal_diameter_mm.map(|_| totals(&datum_errors, seats.iter().filter_map(|s| s.nominal.as_ref().map(|n| &n.errors))));
    Ok(Report {
        param_warnings: Vec::new(),
        fit,
        source,
        preview,
        placement: cloud.transform,
        source_origin_mm: cloud.origin.into(),
        source_units: cloud.units.clone(),
        source_up: cloud.up.name().into(),
        source_points: cloud.source_points,
        retained_points: cloud.len(),
        datum_origin_mm: plane.origin.into(),
        datum_normal: plane.normal().into(),
        datum_errors,
        datum_excluded: datum.excluded,
        seats,
        constrained,
        nominal,
        possible_taper_half_angle_deg: taper,
        weak,
        warnings,
    })
}

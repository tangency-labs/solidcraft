//! solidcore's datum constructions ([`Datums`]), computed by solidcore-ops' datum module. This
//! module moves the record's values to ops and back; it computes nothing itself. A refusal stays
//! typed ([`DatumRefused::Refused`]).

use solidcore_ops::datum as od;
use solidcore_record::brep::{Brep, Curve, Frame};
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::datum::{DatumRefused, Datums, Line, PlaceOnCurves, Section};
use solidcraft_kernel_api::face_surface::FaceSurface;

use super::Solidcore;

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn vec3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn line((origin, direction): Line) -> od::Line {
    od::Line { origin: arr(origin), direction: arr(direction) }
}

fn line_out(l: od::Line) -> Line {
    (vec3(l.origin), vec3(l.direction))
}

fn plane(p: &Plane) -> od::Plane {
    od::Plane { origin: arr(p.origin), normal: arr(p.normal()), x: arr(p.x) }
}

/// The plane ops returns, with its y axis (`normal × x`) from ops.
fn of_plane(what: &'static str, p: od::Plane) -> Result<Plane, DatumRefused> {
    let y = od::plane_y(&p).map_err(|e| err(what, e))?;
    Ok(Plane { origin: vec3(p.origin), x: vec3(p.x), y: vec3(y) })
}

fn analytic(s: FaceSurface) -> od::Analytic {
    match s {
        FaceSurface::Plane { normal, point } => od::Analytic::Plane { point: arr(point), normal: arr(normal.vec()) },
        FaceSurface::Cylinder { origin, axis, radius } => od::Analytic::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        FaceSurface::Cone { apex, axis, half_angle } => od::Analytic::Cone { apex: arr(apex), axis: arr(axis.vec()), half_angle },
        FaceSurface::Sphere { center, radius } => od::Analytic::Sphere { centre: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => od::Analytic::Torus { centre: arr(center), axis: arr(axis.vec()), major, minor },
    }
}

/// Maps an ops error to the interface's: a refusal stays typed.
fn err(what: &'static str, e: solidcore_ops::Error) -> DatumRefused {
    match e {
        solidcore_ops::Error::Datum(r) => DatumRefused::Refused(r),
        solidcore_ops::Error::Argument => DatumRefused::Argument(what),
        solidcore_ops::Error::Internal(m) => DatumRefused::Internal(format!("{what}: {m}")),
        other => DatumRefused::Failed(format!("{what}: {other}")),
    }
}

/// The section result of an ops construction named `what`.
fn section_of(what: &'static str, s: solidcore_ops::Result<od::Section>) -> Result<Section, DatumRefused> {
    let s = s.map_err(|e| err(what, e))?;
    Ok((of_plane(what, s.plane)?, vec3(s.centre)))
}

/// The plane result of an ops construction named `what`.
fn plane_of(what: &'static str, r: solidcore_ops::Result<od::Plane>) -> Result<Plane, DatumRefused> {
    r.map_err(|e| err(what, e)).and_then(|p| of_plane(what, p))
}

/// The circle record curve of an arc ([`Datums::arc_curve`]); the adapter's path conversions
/// call it too.
pub(crate) fn arc_curve(center: Vec3, normal: Vec3, radius: f64, start: Vec3, sweep: f64) -> Result<(Curve, [f64; 2]), DatumRefused> {
    let raw = od::Plane { origin: arr(center), normal: arr(normal), x: arr(start - center) };
    let y = od::plane_y(&raw).map_err(|e| err("arc_curve", e))?;
    let f = od::plane_from_axes(arr(center), arr(start - center), y).map_err(|e| err("arc_curve", e))?;
    Ok((Curve::Circle { frame: Frame { origin: arr(center), x_axis: f.x, y_axis: y }, radius }, [0.0, sweep]))
}

impl Datums for Solidcore {
    fn planes_meet(&self, a: &Plane, b: &Plane) -> Result<Line, DatumRefused> {
        od::planes_meet(&plane(a), &plane(b)).map(line_out).map_err(|e| err("planes_meet", e))
    }

    fn three_planes(&self, a: &Plane, b: &Plane, c: &Plane) -> Result<Vec3, DatumRefused> {
        od::three_planes(&plane(a), &plane(b), &plane(c)).map(vec3).map_err(|e| err("three_planes", e))
    }

    fn line_meets_plane(&self, l: Line, p: &Plane) -> Result<Vec3, DatumRefused> {
        od::line_meets_plane(&line(l), &plane(p)).map(vec3).map_err(|e| err("line_meets_plane", e))
    }

    /// The gap between the lines is ops' and is not kept here.
    fn lines_closest(&self, a: Line, b: Line) -> Result<Vec3, DatumRefused> {
        od::lines_closest(&line(a), &line(b)).map(|(mid, _gap)| vec3(mid)).map_err(|e| err("lines_closest", e))
    }

    fn line_through_points(&self, a: Vec3, b: Vec3) -> Result<Line, DatumRefused> {
        od::line_through_points(arr(a), arr(b)).map(line_out).map_err(|e| err("line_through_points", e))
    }

    fn centroid(&self, points: &[Vec3]) -> Result<Vec3, DatumRefused> {
        let pts: Vec<[f64; 3]> = points.iter().map(|p| arr(*p)).collect();
        od::centroid(&pts).map(vec3).map_err(|e| err("centroid", e))
    }

    fn plane_through_lines(&self, a: Line, b: Line) -> Result<Plane, DatumRefused> {
        plane_of("plane_through_lines", od::plane_through_lines(&line(a), &line(b)))
    }

    fn plane_through_points(&self, a: Vec3, b: Vec3, c: Vec3) -> Result<Plane, DatumRefused> {
        plane_of("plane_through_points", od::plane_through_points(arr(a), arr(b), arr(c)))
    }

    fn plane_through_line_and_point(&self, l: Line, p: Vec3) -> Result<Plane, DatumRefused> {
        plane_of("plane_through_line_and_point", od::plane_through_line_and_point(&line(l), arr(p)))
    }

    fn midplane(&self, a: &Plane, b: &Plane) -> Result<Plane, DatumRefused> {
        plane_of("midplane", od::midplane(&plane(a), &plane(b)))
    }

    fn plane_perpendicular_through_line(&self, p: &Plane, l: Line) -> Result<Plane, DatumRefused> {
        plane_of("plane_perpendicular_through_line", od::plane_perpendicular_through_line(&plane(p), &line(l)))
    }

    fn plane_through_point(&self, base: &Plane, p: Vec3) -> Result<Plane, DatumRefused> {
        plane_of("plane_through_point", od::plane_through_point(&plane(base), arr(p)))
    }

    fn plane_at_angle(&self, p: &Plane, axis: Line, angle: f64) -> Result<Plane, DatumRefused> {
        plane_of("plane_at_angle", od::plane_at_angle(&plane(p), &line(axis), angle))
    }

    fn plane_along_path(
        &self,
        origin: Vec3,
        tangent: Vec3,
        walls: &[Vec3],
        mut direction_at: impl FnMut(f64) -> Option<Vec3>,
    ) -> Result<Plane, DatumRefused> {
        let directions = od::path_directions(|s| direction_at(s).map(arr));
        let walls: Vec<[f64; 3]> = walls.iter().map(|w| arr(*w)).collect();
        plane_of("plane_along_path", od::plane_along_path(arr(origin), arr(tangent), &walls, &directions))
    }

    fn surface_foot_and_normal(&self, s: FaceSurface, p: Vec3) -> Result<Line, DatumRefused> {
        od::surface_foot_and_normal(&analytic(s), arr(p))
            .map(|(foot, normal)| (vec3(foot), vec3(normal)))
            .map_err(|e| err("surface_foot_and_normal", e))
    }

    fn facing_point(&self, s: FaceSurface, at: Vec3, towards: Vec3, angle: f64) -> Result<Vec3, DatumRefused> {
        od::facing_point(&analytic(s), arr(at), arr(towards), angle).map(vec3).map_err(|e| err("facing_point", e))
    }

    fn surface_axis(&self, s: FaceSurface) -> Result<Line, DatumRefused> {
        od::surface_axis(&analytic(s)).map(line_out).map_err(|e| err("surface_axis", e))
    }

    fn surface_centre(&self, s: FaceSurface) -> Result<Vec3, DatumRefused> {
        od::surface_centre(&analytic(s)).map(vec3).map_err(|e| err("surface_centre", e))
    }

    fn edge_line(&self, record: &Brep, edge: usize) -> Result<Line, DatumRefused> {
        od::edge_line(record, edge).map(line_out).map_err(|e| err("edge_line", e))
    }

    fn edge_circle(&self, record: &Brep, edge: usize) -> Result<(Vec3, Vec3, f64), DatumRefused> {
        od::edge_circle(record, edge).map(|c| (vec3(c.centre), vec3(c.axis), c.radius)).map_err(|e| err("edge_circle", e))
    }

    fn point_along_edge(&self, record: &Brep, edge: usize, fraction: f64) -> Result<Line, DatumRefused> {
        od::point_along_edge(record, edge, fraction).map(|a| (vec3(a.point), vec3(a.tangent))).map_err(|e| err("point_along_edge", e))
    }

    fn curve_circle(&self, c: &Curve) -> Result<(Vec3, Vec3, f64), DatumRefused> {
        od::curve_circle(c).map(|c| (vec3(c.centre), vec3(c.axis), c.radius)).map_err(|e| err("curve_circle", e))
    }

    fn point_along_curves(&self, curves: &[(Curve, [f64; 2])], fraction: f64) -> Result<Line, DatumRefused> {
        od::point_along_curves(curves, fraction).map(|a| (vec3(a.point), vec3(a.tangent))).map_err(|e| err("point_along_curves", e))
    }

    fn section_along_edge(&self, record: &Brep, edge: usize, fraction: f64, reversed: bool) -> Result<Section, DatumRefused> {
        section_of("section_along_edge", od::section_along_edge(record, edge, fraction, reversed))
    }

    fn section_along_curves(&self, curves: &[(Curve, [f64; 2])], fraction: f64, reversed: bool) -> Result<Section, DatumRefused> {
        section_of("section_along_curves", od::section_along_curves(curves, fraction, reversed))
    }

    fn place_on_curves(&self, chain: &[(Curve, [f64; 2], bool)], p: Vec3) -> Result<PlaceOnCurves, DatumRefused> {
        let found = od::place_on_curves(chain, arr(p)).map_err(|e| err("place_on_curves", e))?;
        Ok(PlaceOnCurves { fraction: found.fraction, distance: found.distance, length: found.length })
    }

    fn arc_curve(&self, center: Vec3, normal: Vec3, radius: f64, start: Vec3, sweep: f64) -> Result<(Curve, [f64; 2]), DatumRefused> {
        arc_curve(center, normal, radius, start, sweep)
    }
}

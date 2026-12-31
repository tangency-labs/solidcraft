//! Kept measurements of what `component.properties` measures (#44982): a mass, a volume, a surface
//! area, a centre and the moments of inertia of bodies, or of a component with everything in it. The
//! numbers are those of [`measure_bodies`], the one calculation of them.
//!
//! In `measurement.list` they are in the design's coordinates, as Properties shows them. As a
//! parameter they are in the coordinates of the component measured, where its features are:
//! components are placed after every step.

use std::sync::Arc;

use solidcraft_kernel::api::record::Vec3;

use crate::component_properties::{self, About, AboutFigures, Measured, NotMeasured, Placement, measure_bodies, unit_mass};
use crate::construct::ConstructGeom;
use crate::measure_sel::MeasureError;
use crate::measured_at::{Scene, Stand, find, in_another_component, taken_along};
use crate::measurements::{KeptMeasurement, MeasuredAbout, MeasuredItem};
use crate::{Document, IDENTITY, Mat, ModelState, apply_point, apply_vector, mat_mul};

/// Whether `value` of `items` is measured here, and not of the picked shapes alone: a volume of one
/// body is measured so too, and the same.
pub fn is_physical(value: &str, items: &[MeasuredItem]) -> bool {
    match value {
        "mass" | "surface_area" | "center_of_mass" | "center_of_volume" | "inertia" | "principal_moments" | "radii_of_gyration" => true,
        "volume" => items.len() > 1 || items.iter().any(|i| i.kind == "component"),
        _ => false,
    }
}

/// What was measured of the items of one measurement: the next one of the same items, as the others
/// kept from Properties are, takes its numbers from there.
pub(crate) struct Weighed {
    items: Vec<MeasuredItem>,
    moments: bool,
    found: std::result::Result<Arc<Measured>, String>,
}

/// The numbers of `kept`, all of whose items stand in `scene`, in the order of its parts.
pub(crate) fn measure(scene: &Scene, kept: &KeptMeasurement, stands: &[Stand]) -> std::result::Result<Vec<f64>, MeasureError> {
    let value = kept.value.as_str();
    let moments = matches!(value, "inertia" | "principal_moments" | "radii_of_gyration");
    let has_place = !matches!(value, "mass" | "volume" | "surface_area");
    if scene.step && has_place && placed_inside(scene, kept) {
        return Err(MeasureError::Failed("it has placed components in it, and components are placed after every step of the timeline: only its mass, volume and surface area can be parameters".into()));
    }
    let measured = weigh(scene, kept, moments, stands)?;
    let numbers = numbers(scene, kept, &measured).map_err(MeasureError::Failed)?;
    if numbers.iter().all(|v| v.is_finite()) { Ok(numbers) } else { Err(MeasureError::Failed("it could not be measured".into())) }
}

fn numbers(scene: &Scene, kept: &KeptMeasurement, measured: &Measured) -> std::result::Result<Vec<f64>, String> {
    let total = &measured.total;
    let none = |what: &str| format!("it has no {what}");
    let point = |p: Option<Vec3>, what: &str| p.map(|p| vec![p.x, p.y, p.z]).ok_or_else(|| none(what));
    // The one about the centre of mass is known when every other one is.
    let known = || match (total.inertia_g_mm2, total.inertia_omitted_bodies.as_slice()) {
        (Some(_), _) => Ok(()),
        (None, []) => Err(none("moment of inertia")),
        (None, names) => Err(format!("the moment of inertia of {} is not known", quoted(names))),
    };
    let tensor = |t: Option<[[f64; 3]; 3]>| -> std::result::Result<Vec<f64>, String> {
        known()?;
        let [[xx, xy, xz], [_, yy, yz], [_, _, zz]] = t.ok_or_else(|| none("moment of inertia"))?;
        Ok(vec![xx, yy, zz, xy, yz, xz])
    };
    Ok(match kept.value.as_str() {
        "mass" => vec![total.mass_g],
        "volume" => vec![total.volume_mm3],
        "surface_area" => vec![total.area_mm2],
        "center_of_mass" => point(total.center_of_mass, "centre of mass: its mass is 0")?,
        "center_of_volume" => point(total.center_of_volume, "centre of volume: its volume is 0")?,
        "principal_moments" => {
            known()?;
            total.principal_moments_g_mm2.ok_or_else(|| none("principal moments"))?.to_vec()
        }
        "radii_of_gyration" => {
            known()?;
            total.radii_of_gyration_mm.ok_or_else(|| none("radii of gyration"))?.to_vec()
        }
        "inertia" => {
            let about = kept.about.as_ref().map(|about| line_or_point(scene.design(), scene, kept, about)).transpose()?;
            match about.map(|about| total.about(about)) {
                None => tensor(total.inertia_g_mm2)?,
                Some(AboutFigures::Point { inertia_g_mm2, .. }) => tensor(inertia_g_mm2)?,
                Some(AboutFigures::Axis { moment_g_mm2, .. }) => {
                    known()?;
                    vec![moment_g_mm2.ok_or_else(|| none("moment of inertia"))?]
                }
            }
        }
        _ => return Err("it is no property of a body".into()),
    })
}

fn quoted(names: &[String]) -> String {
    names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
}

/// The component measured, where the design has it.
pub fn root(kept: &KeptMeasurement) -> Option<&MeasuredItem> {
    kept.items.iter().find(|i| i.kind == "component")
}

fn placed_inside(scene: &Scene, kept: &KeptMeasurement) -> bool {
    root(kept).is_some_and(|root| scene.design().active_occurrences().any(|o| o.parent == root.component))
}

/// Measure the items of `kept`, unless another measurement of the same items did.
fn weigh(scene: &Scene, kept: &KeptMeasurement, moments: bool, stands: &[Stand]) -> std::result::Result<Arc<Measured>, MeasureError> {
    let mut held = scene.weighed.lock().unwrap_or_else(|e| e.into_inner());
    let found = match held.iter().find(|w| w.items == kept.items && (w.moments || !moments)) {
        Some(same) => same.found.clone(),
        None => {
            let found = match weigh_now(scene, kept, moments, stands) {
                Err(MeasureError::Cancelled) => return Err(MeasureError::Cancelled),
                Err(MeasureError::Failed(why)) => Err(why),
                Ok(found) => Ok(Arc::new(found)),
            };
            held.push(Weighed { items: kept.items.clone(), moments, found: found.clone() });
            found
        }
    };
    let measured = found.map_err(MeasureError::Failed)?;
    // (an open surface has an area, and nothing else that is measured here)
    if kept.value != "surface_area" {
        let open: Vec<String> = measured.bodies.iter().filter(|b| !b.closed).map(|b| b.name.clone()).collect();
        if !open.is_empty() && (root(kept).is_none() || open.len() == measured.bodies.len()) {
            let has = if open.len() == 1 { "has" } else { "have" };
            return Err(MeasureError::Failed(format!("{} {has} no closed volume", quoted(&open))));
        }
    }
    Ok(measured)
}

fn weigh_now(scene: &Scene, kept: &KeptMeasurement, moments: bool, stands: &[Stand]) -> std::result::Result<Measured, MeasureError> {
    let failed = MeasureError::Failed;
    #[cfg(any(test, feature = "test-support"))]
    crate::measured_at::TIMES_MEASURED.with(|c| c.set(c.get() + 1));
    let design = scene.design();
    let placements: Vec<Placement> = if let Some(root) = root(kept) {
        let path = if scene.step { Vec::new() } else { root.path.clone() };
        let world = scene.place(root.component, &path).map_err(failed)?;
        component_properties::under(design, (root.component, path, world), true).map_err(|e| failed(e.to_string()))?
    } else {
        let mut placements: Vec<Placement> = Vec::new();
        for (body, component, path) in stands.iter().filter_map(|s| scene.stands_on(s)) {
            match placements.iter_mut().find(|p| p.path == path && p.component == component) {
                Some(p) => p.only.get_or_insert_default().push(body.to_string()),
                None => {
                    let world = scene.place(component, path).map_err(failed)?;
                    placements.push(Placement { component, path: path.to_vec(), world, asked: path.len(), only: Some(vec![body.to_string()]) });
                }
            }
        }
        placements
    };
    let unit = |body: &solidcraft_kernel::Body| unit_mass(body).ok().flatten();
    let measured = measure_bodies(design, &scene.own, placements, moments, &unit).map_err(|e| match e {
        NotMeasured::Cancelled => MeasureError::Cancelled,
        NotMeasured::OutOfRange(why) => failed(why.into()),
        NotMeasured::Holes(e) => failed(e.to_string()),
    })?;
    if let Some(why) = measured.warnings.first() {
        return Err(failed(why.clone()));
    }
    if root(kept).is_none() && measured.bodies.len() < kept.items.len() {
        return Err(failed("one of its bodies is left out of the mass (`body.mass`)".into()));
    }
    if measured.bodies.is_empty() {
        return Err(failed("there is no body in it".into()));
    }
    Ok(measured)
}

/// The point or the line the moments are about, in the coordinates measured in.
pub fn line_or_point(doc: &Document, scene: &Scene, kept: &KeptMeasurement, about: &MeasuredAbout) -> std::result::Result<About, String> {
    let Some(first) = kept.items.first() else { return Err("it measures nothing".into()) };
    let base = base(doc, scene, first)?;
    let line = |origin: Vec3, along: Vec3| {
        let direction = solidcraft_kernel::affine::unit_axis_direction(along.into(), solidcraft_geom::EPS);
        let direction = direction.filter(|_| origin.is_finite()).ok_or("the axis it is about has no direction")?;
        Ok(About::Axis { origin, direction: direction.into() })
    };
    match (about.kind.as_str(), about.at, about.along, &about.item, about.feature) {
        ("point", Some(at), ..) => Ok(About::Point(apply_point(&base.fixed, at.into()))),
        ("axis", Some(at), Some(along), ..) => line(apply_point(&base.fixed, at.into()), apply_vector(&base.fixed, along.into())),
        ("item", .., Some(item), _) => {
            let spot = find(doc, scene, item).map_err(|(_, why)| why)?;
            if scene.step && spot.placed.component != base.component {
                return Err(in_another_component(&format!("`{}`", spot.placed.body)));
            }
            let (origin, along) = scene.axis_on(&spot, item)?;
            line(origin, along)
        }
        (kind @ ("construction_point" | "construction_axis"), .., Some(feature)) => {
            let label = || doc.feature_label(feature);
            let geom = scene.own.construct.iter().find(|c| c.feature == feature).map(|c| &c.geom);
            let geom = geom.ok_or_else(|| format!("{}, which it is about, is not in the model there", label()))?;
            let place = scene.place_of_feature(doc, feature, (base.component, &base.path))?;
            match (kind, geom.placed(&place)) {
                ("construction_point", ConstructGeom::Point(p)) => Ok(About::Point(p)),
                ("construction_axis", ConstructGeom::Axis { origin, dir }) => line(origin, dir),
                _ => Err(format!("{}, which it is about, is another kind of construction geometry now", label())),
            }
        }
        _ => Err("this version can't measure about that: update SolidCraft".into()),
    }
}

/// Where the first of the measured items is.
struct Base {
    component: u64,
    path: Vec<u64>,
    /// The coordinates a fixed point of the measurement is kept in, the item's component's, to the
    /// ones measured in.
    fixed: Mat,
}

fn base(doc: &Document, scene: &Scene, first: &MeasuredItem) -> std::result::Result<Base, String> {
    let kept_in = || scene.place(first.component, &first.path);
    // (a component is where it is kept, and so is a body as long as it is not there)
    let Some(spot) = Some(first).filter(|i| i.kind != "component").and_then(|i| find(doc, scene, i).ok()) else {
        return Ok(Base { component: first.component, path: first.path.clone(), fixed: kept_in()? });
    };
    let there = spot.placed;
    let design = scene.design();
    let along = taken_along(design, design.marker.unwrap_or(design.features.len()), spot.body, first.component, there.component);
    let fixed = match (along, scene.step) {
        (Some(along), _) => mat_mul(&scene.place(there.component, &there.path)?, &along),
        (None, false) => kept_in()?,
        (None, true) => return Err("its body is in another component at that step, and components are placed after every step".into()),
    };
    Ok(Base { component: there.component, path: there.path.clone(), fixed })
}

/// The bodies of the component `item`, and of everything placed in it, by the names `state` has.
pub fn bodies_in(doc: &Document, state: &ModelState, item: &MeasuredItem) -> Vec<String> {
    let inside: std::collections::HashSet<u64> =
        doc.placements_below(item.component, &[], IDENTITY).map(|all| all.into_iter().map(|(c, ..)| c).collect()).unwrap_or_default();
    state.bodies.iter().zip(doc.model_body_components(state)).filter(|(_, c)| inside.contains(c)).map(|(b, _)| b.name.to_string()).collect()
}

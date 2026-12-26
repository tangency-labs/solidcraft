//! What bodies weigh together: which of them count, and by how much. The Center of Mass command
//! and the construction geometry placed by the mass both read it here, so the two agree.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_geom::{MassProperties, inertia};
use solidcraft_kernel as kernel;

use crate::construct::{Construct, ConstructGeom, SourceBody};
use crate::eval::{append_warning, joined_bodies};
use crate::{BodyName, DocError, Document, Feature, FeatureKind, ModelBody, ModelState, Result};

impl Document {
    /// Whether `name` is a body's own name anywhere in the timeline, one that is suppressed or
    /// rolled back now too. A step that keeps the name of a body it weighs then means that body,
    /// and not one that is called so where it is placed (`Block (Part:2)`).
    pub fn is_own_name(&self, name: &str) -> bool {
        self.features.iter().any(|f| f.gives_name(name))
    }
}

impl FeatureKind {
    /// The bodies this step weighs together, by name: none for a step not placed by the mass.
    pub fn weighed_bodies(&self) -> &[BodyName] {
        match self {
            FeatureKind::ConstructionPoint { def } => def.bodies(),
            FeatureKind::ConstructionAxis { def, .. } => def.bodies(),
            _ => &[],
        }
    }

    pub fn weighed_bodies_mut(&mut self) -> &mut [BodyName] {
        match self {
            FeatureKind::ConstructionPoint { def } => def.bodies_mut(),
            FeatureKind::ConstructionAxis { def, .. } => def.bodies_mut(),
            _ => &mut [],
        }
    }
}

/// Principal moments this close (a share of the largest) count as equal: a round mesh body's
/// triangles tell its two equal moments apart by about 1e-4, which turns their axes at random.
pub const EQUAL_MOMENTS: f64 = 1e-3;

/// What one body adds to a centre of mass.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Weight {
    /// mm³
    pub volume: f64,
    /// g/cm³
    pub density: f64,
    /// The body's own centre of mass.
    pub centroid: Vec3,
}

impl Weight {
    /// The same body moved by `m`.
    pub(crate) fn moved(&self, m: &crate::Mat) -> Weight {
        Weight { centroid: crate::apply_point(m, self.centroid), ..*self }
    }
}

/// Why a body adds nothing to a centre of mass.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoWeight {
    /// A surface body, or a mesh that does not close.
    #[error("it encloses no volume")]
    Open,
    /// Include in Mass is off for it ([`Document::adds_mass`]).
    #[error("it is left out of the mass (body.mass)")]
    LeftOut,
    #[error("its measure is not finite")]
    NotFinite,
    #[error("{0}")]
    Unmeasured(String),
}

/// Which measure of a body to weigh it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measured {
    /// One already worked out for the body, where there is one: enough for a figure to read.
    Kept,
    /// The body's own integration. A measure kept for a placed copy can be its definition's,
    /// moved, which differs in the last digits, and a step of the timeline must not depend on
    /// what was measured before it was evaluated.
    Own,
}

/// What `b` weighs, by its exact volume and the density of its material, or why it does not
/// count. `definitions` is the model `b` is a body of, or the one it is a placed copy from.
pub fn weigh(doc: &Document, definitions: &ModelState, b: &ModelBody, measured: Measured) -> std::result::Result<Weight, NoWeight> {
    if !b.is_closed() {
        return Err(NoWeight::Open);
    }
    if !doc.adds_mass(b.definition_name()) {
        return Err(NoWeight::LeftOut);
    }
    #[cfg(test)]
    crate::eval::cost_tests::count(|c| c.weighed += 1);
    // Volume and centre alone: the topology counts a full measure adds are not wanted here,
    // and on curved faces counting them can take as long as the integration (#24991).
    // A perforated sheet's holes are not in its B-rep: they are taken off what it measures.
    let perforated = definitions.surface_sheets.iter().any(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty());
    let mass = if perforated {
        measure_body(b, Some(definitions), measured).map(|m| (m.volume, m.centroid)).map_err(|e| e.to_string())
    } else if measured == Measured::Kept && b.has_cached_measure() {
        b.measure().map(|m| (m.volume, m.centroid)).map_err(|e| e.to_string())
    } else {
        kernel::measure_mass(&b.body).map(|m| (m.volume, m.centroid)).map_err(|e| e.to_string())
    };
    match mass {
        Ok((volume, centroid)) if volume.is_finite() && centroid.is_finite() => {
            Ok(Weight { volume, density: doc.density(b.definition_name()), centroid })
        }
        Ok(_) => Err(NoWeight::NotFinite),
        Err(e) => Err(NoWeight::Unmeasured(e)),
    }
}

/// The centre of mass of bodies weighed together, or `None` where they weigh nothing.
pub fn center(weights: &[Weight]) -> Option<Vec3> {
    let parts: Vec<_> = weights.iter().map(|w| (w.volume, w.density, w.centroid)).collect();
    cad_geom::mass::weighted_center(&parts)
}

/// `b`'s full measure, a sheet's with the holes of its perforation fields (#732), which its body
/// does not have, taken off. `definitions` as for [`weigh`].
pub fn measure_body(b: &ModelBody, definitions: Option<&ModelState>, measured: Measured) -> Result<kernel::BodyMeasure> {
    let mut m = match measured {
        Measured::Kept => b.measure()?,
        Measured::Own => kernel::measure(&b.body)?,
    };
    if let Some(state) = definitions
        && let Some((sheet, placement)) = perforated_sheet(b, state)?
    {
        sheet.correct_perforation_properties(&mut m, &placement)?;
    }
    Ok(m)
}

/// Which body of the model a step starts from one of the names it weighs is.
pub(crate) struct Chosen {
    /// The body there, by its own name.
    pub own: String,
    /// Its name as the step's component sees it: a further placement's is `Block (Part:2)`.
    pub seen: String,
    /// The placement it is chosen at, as occurrence ids from the root down; empty for the body
    /// itself, where its component is placed first.
    pub path: Vec<u64>,
    /// The one chosen is gone: an earlier Combine joined it into this one.
    pub joined: bool,
}

/// A placed body, as [`Document::body_frames_with_source`] lists them.
type Placed = (String, String, u64, Vec<u64>, crate::Mat);

/// The one of `found`; `None` for more than one, which leaves open which of them is meant.
fn only<'a>(mut found: impl Iterator<Item = &'a Placed>) -> Option<&'a Placed> {
    found.next().filter(|_| found.next().is_none())
}

/// The bodies of `st`, the model step `f` starts from, that `names` choose, in their order. A
/// step of the root finds a further placement's body by the name the world gives it. A body that
/// an earlier Combine joined into another is that body now, at the placement chosen. `None` for
/// one that is not there.
pub(crate) fn chosen(doc: &Document, st: &ModelState, f: &Feature, names: &[BodyName]) -> Vec<Option<Chosen>> {
    // The placed copies have names of their own in the root alone, and are worked out for a name
    // that is no body's own.
    let placed = if f.component == 0 && !doc.occurrences.is_empty() && names.iter().any(|name| st.body(&name.0).is_none()) {
        doc.body_frames_with_source(st)
    } else {
        Vec::new()
    };
    let world = std::cell::LazyCell::new(|| crate::WorldNames::new(doc, st));
    let joined = std::cell::LazyCell::new(|| joined_bodies(doc, st, f));
    let find = |name: &str| {
        if st.body(name).is_some() {
            return Some(Chosen { own: name.to_string(), seen: name.to_string(), path: Vec::new(), joined: false });
        }
        let there = |(seen, own, _, path, _): &Placed, joined: bool| Chosen {
            own: own.clone(),
            seen: seen.clone(),
            path: if seen == own { Vec::new() } else { path.clone() },
            joined,
        };
        // A body's own name is never a placed one's, while that body isn't there either.
        let placed = if doc.is_own_name(name) { &[][..] } else { &placed[..] };
        let spelled = || only(placed.iter().filter(|(_, own, _, path, _)| world.is_spelling(name, own, path)));
        if let Some(found) = placed.iter().find(|(world, ..)| world == name).or_else(spelled) {
            return Some(there(found, false));
        }
        if let Some(base) = joined.get(name) {
            return Some(Chosen { own: base.to_string(), seen: base.to_string(), path: Vec::new(), joined: true });
        }
        // The name a joined body had at the placement where the body it is part of is now.
        let part_of = |own: &String, named: &dyn Fn(&str) -> bool| joined.iter().any(|(lost, base)| base == own && named(lost));
        let named = placed.iter().find(|(_, own, component, path, _)| part_of(own, &|lost| world.name(lost, *component, path) == name));
        let spelled = || only(placed.iter().filter(|(_, own, _, path, _)| part_of(own, &|lost| world.is_spelling(name, lost, path))));
        named.or_else(spelled).map(|found| there(found, true))
    };
    names.iter().map(|name| find(&name.0)).collect()
}

/// The sheet `b` is, with the placement that takes it from its definition in `state` to `b`, where
/// it has perforation fields.
fn perforated_sheet<'a>(b: &ModelBody, state: &'a ModelState) -> Result<Option<(&'a crate::SurfaceSheet, crate::Mat)>> {
    let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty()) else {
        return Ok(None);
    };
    let definition = state.body(b.definition_name()).ok_or_else(|| DocError::Invalid(format!("missing sheet body `{}`", sheet.body)))?;
    // A body transfer moves the geometry and sheet metadata together. Apply only
    // the placement relative to the current definition, so holes move once.
    let inverse =
        crate::mat_inverse(&definition.source_transform).ok_or_else(|| DocError::Invalid(format!("invalid sheet placement for `{}`", sheet.body)))?;
    Ok(Some((sheet, crate::mat_mul(&b.source_transform, &inverse))))
}

/// `b`'s inertia about its own centre of mass at unit density, on its exact surfaces; a mesh
/// body's on its own triangles. `definitions` as for [`weigh`]. An error where it has none.
fn own_inertia(definitions: &ModelState, b: &ModelBody) -> Result<inertia::Tensor3> {
    let Some(tensor) = kernel::measure_inertia(&b.body)? else {
        let mesh = b.body.triangle_mesh().and_then(|(points, triangles)| cad_geom::mass::closed_mesh_mass_properties(points, triangles));
        return mesh.map(|m| m.inertia).ok_or_else(|| DocError::Invalid("its inertia cannot be measured".into()));
    };
    let Some((sheet, placement)) = perforated_sheet(b, definitions)? else { return Ok(tensor) };
    let m = kernel::measure_mass(&b.body)?;
    let mut measured = MassProperties { volume: m.volume, centroid: m.centroid, inertia: tensor };
    sheet.correct_perforation_mass_properties(&mut measured, &placement)?;
    Ok(measured.inertia)
}

/// The bodies a step of the timeline weighs, as they are at that step.
pub(crate) struct Weighed<'a> {
    /// The bodies that count, each where it is chosen, and what each of them weighs.
    pub bodies: Vec<SourceBody>,
    pub weights: Vec<Weight>,
    /// The same bodies, as they are placed.
    placed: Vec<&'a ModelBody>,
    /// The model they are bodies of, or placed copies from.
    definitions: &'a ModelState,
}

impl<'a> Weighed<'a> {
    /// The bodies `names` of step `f`, which starts from the model `st`, each where `placed` (the
    /// same model as the step's component sees it) has it. A body an earlier Combine joined into
    /// another is that body now, as it is for a boolean's target (#17807), and the step says so.
    /// One that has no volume or cannot be measured is left out with a warning, and one left out
    /// of the mass without. A body that is not there, or nothing left to weigh, is an error with
    /// the reason: the step never falls back to the origin or to the other bodies alone.
    pub fn at_step(
        doc: &Document,
        f: &Feature,
        st: &'a ModelState,
        placed: &'a ModelState,
        names: &[BodyName],
        warning: &mut Option<String>,
    ) -> Result<Self> {
        let mut found: Vec<(&ModelBody, Vec<u64>)> = Vec::new();
        for (name, chosen) in names.iter().zip(chosen(doc, st, f, names)) {
            let (b, path, joined) = chosen.and_then(|c| Some((placed.body(&c.seen)?, c.path, c.joined))).ok_or_else(|| {
                DocError::Invalid(format!(
                    "`{name}` is not among the bodies at this step (it was deleted or suppressed, or is made later in the timeline): edit the step and choose its bodies again"
                ))
            })?;
            if joined {
                append_warning(warning, format!("`{name}` is part of `{}` now", b.name));
            }
            if !found.iter().any(|(x, _)| x.name == b.name) {
                found.push((b, path));
            }
        }
        let mut out = Weighed { bodies: Vec::new(), weights: Vec::new(), placed: Vec::new(), definitions: st };
        let (mut skipped, mut left_out) = (Vec::new(), Vec::new());
        for (b, path) in found {
            match weigh(doc, st, b, Measured::Own) {
                Ok(w) => {
                    out.weights.push(w);
                    out.placed.push(b);
                    out.bodies.push((b.definition_name().to_string(), path));
                }
                // Stopped, not measured: nothing is known about the body.
                Err(NoWeight::Unmeasured(e)) if kernel::watch::cancelled() => return Err(DocError::Invalid(e)),
                Err(NoWeight::LeftOut) => left_out.push(format!("Include in Mass is off for `{}`", b.name)),
                Err(why) => skipped.push(format!("`{}` is not weighed: {why}", b.name)),
            }
        }
        if out.placed.is_empty() {
            skipped.append(&mut left_out);
            let why = if skipped.is_empty() { "no bodies are chosen".to_string() } else { skipped.join("; ") };
            return Err(DocError::Invalid(format!("there is no mass to find a center of: {why}")));
        }
        for note in skipped {
            append_warning(warning, note);
        }
        Ok(out)
    }

    fn center(&self) -> Result<Vec3> {
        center(&self.weights).ok_or_else(|| DocError::Invalid("the center of mass of these bodies is not finite".into()))
    }

    /// Principal axis `number` (1, 2 or 3, by the moment about it, smallest first) of the bodies
    /// together: their centre of mass and the axis' unit direction, the ones Properties shows.
    /// Where the shape leaves the direction free (its moment equals another's, as across a
    /// cylinder), the axis takes the nearest one of the component, and the step says so.
    pub fn principal_axis(&self, number: u8, warning: &mut Option<String>) -> Result<(Vec3, Vec3)> {
        let index = match number {
            1..=3 => usize::from(number) - 1,
            _ => return Err(DocError::Invalid(format!("there is no principal axis {number}: choose 1, 2 or 3"))),
        };
        let origin = self.center()?;
        let mut parts = Vec::with_capacity(self.placed.len());
        for (b, w) in self.placed.iter().zip(&self.weights) {
            let own = own_inertia(self.definitions, b).map_err(|e| DocError::Invalid(format!("no principal axis: `{}`: {e}", b.name)))?;
            parts.push((w.volume, w.density, w.centroid, own));
        }
        let found = cad_geom::mass::weighted_inertia(&parts).and_then(|(_, tensor)| inertia::principal(&tensor, EQUAL_MOMENTS));
        let Some((moments, axes)) = found else {
            return Err(DocError::Invalid("the principal axes of these bodies are not finite".into()));
        };
        let free = inertia::free_axes(&moments, EQUAL_MOMENTS);
        if free.get(index).copied().unwrap_or(false) {
            append_warning(
                warning,
                format!(
                    "the shape does not fix the direction of principal axis {number}, as its moment of inertia equals another's: it takes the nearest axis of the component"
                ),
            );
        }
        let dir = axes.get(index).copied().ok_or_else(|| DocError::Invalid("the principal axes of these bodies are not finite".into()))?;
        Ok((origin, dir))
    }

    /// The point step `f` puts at their center of mass.
    pub fn point(mut self, f: &Feature) -> Result<Construct> {
        let at = self.center()?;
        // The center is found again by how dense they are beside each other: later steps have
        // nothing to do for a material that leaves it where it is.
        let densest = self.weights.iter().map(|w| w.density).fold(0.0, f64::max);
        if densest > 0.0 {
            self.weights.iter_mut().for_each(|w| w.density /= densest);
        }
        Ok(Construct { weights: self.weights, ..Construct::on(f, ConstructGeom::Point(at), self.bodies) })
    }
}

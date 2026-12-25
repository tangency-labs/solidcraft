//! What bodies weigh together: which of them count, and by how much. The Center of Mass command
//! and the construction geometry placed by the mass both read it here, so the two agree.

use cad_values::Vec3;
use solidcraft_kernel as kernel;

use crate::eval::{append_warning, joined_bodies};
use crate::{BodyName, DocError, Document, Feature, FeatureKind, ModelBody, ModelState, Result};

impl FeatureKind {
    /// The bodies this step weighs together, by name: none for a step not placed by the mass.
    pub fn weighed_bodies(&self) -> &[BodyName] {
        match self {
            FeatureKind::ConstructionPoint { def } => def.bodies(),
            _ => &[],
        }
    }

    pub fn weighed_bodies_mut(&mut self) -> &mut [BodyName] {
        match self {
            FeatureKind::ConstructionPoint { def } => def.bodies_mut(),
            _ => &mut [],
        }
    }
}

/// What one body adds to a centre of mass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weight {
    /// mm³
    pub volume: f64,
    /// g/cm³
    pub density: f64,
    /// The body's own centre of mass.
    pub centroid: Vec3,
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
        && let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty())
    {
        let definition = state.body(b.definition_name()).ok_or_else(|| DocError::Invalid(format!("missing sheet body `{}`", sheet.body)))?;
        // A body transfer moves the geometry and sheet metadata together. Apply only
        // the placement relative to the current definition, so holes move once.
        let inverse = crate::mat_inverse(&definition.source_transform)
            .ok_or_else(|| DocError::Invalid(format!("invalid sheet placement for `{}`", sheet.body)))?;
        let placement = crate::mat_mul(&b.source_transform, &inverse);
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
    /// The one chosen is gone: an earlier Combine joined it into this one.
    pub joined: bool,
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
            return Some(Chosen { own: name.to_string(), seen: name.to_string(), joined: false });
        }
        let spelled = || {
            let mut same = placed.iter().filter(|(_, own, _, path, _)| world.is_spelling(name, own, path));
            same.next().filter(|_| same.next().is_none())
        };
        if let Some((seen, own, ..)) = placed.iter().find(|(world, ..)| world == name).or_else(spelled) {
            return Some(Chosen { own: own.clone(), seen: seen.clone(), joined: false });
        }
        if let Some(base) = joined.get(name) {
            return Some(Chosen { own: base.to_string(), seen: base.to_string(), joined: true });
        }
        if placed.is_empty() {
            return None;
        }
        // The name a joined body had at the placement where the body it is part of is now.
        placed.iter().find_map(|(seen, own, component, path, _)| {
            let here = |(lost, base): (&&str, &&str)| base == own && world.name(lost, *component, path) == name;
            joined.iter().any(here).then(|| Chosen { own: own.clone(), seen: seen.clone(), joined: true })
        })
    };
    names.iter().map(|name| find(&name.0)).collect()
}

/// The bodies a step of the timeline weighs, as they are at that step.
pub(crate) struct Weighed {
    /// The bodies that count, by the names of their definitions.
    pub bodies: Vec<String>,
    pub weights: Vec<Weight>,
}

impl Weighed {
    /// The bodies `names` of step `f`, which starts from the model `st`, each where `placed` (the
    /// same model as the step's component sees it) has it. A body an earlier Combine joined into
    /// another is that body now, as it is for a boolean's target (#17807), and the step says so.
    /// One that has no volume or cannot be measured is left out with a warning, and one left out
    /// of the mass without. A body that is not there, or nothing left to weigh, is an error with
    /// the reason: the step never falls back to the origin or to the other bodies alone.
    pub fn at_step(
        doc: &Document,
        f: &Feature,
        st: &ModelState,
        placed: &ModelState,
        names: &[BodyName],
        warning: &mut Option<String>,
    ) -> Result<Self> {
        let mut found: Vec<&ModelBody> = Vec::new();
        for (name, chosen) in names.iter().zip(chosen(doc, st, f, names)) {
            let (b, joined) = chosen.and_then(|c| Some((placed.body(&c.seen)?, c.joined))).ok_or_else(|| {
                DocError::Invalid(format!(
                    "`{name}` is not among the bodies at this step (it was deleted or suppressed, or is made later in the timeline): edit the step and choose its bodies again"
                ))
            })?;
            if joined {
                append_warning(warning, format!("`{name}` is part of `{}` now", b.name));
            }
            if !found.iter().any(|x| x.name == b.name) {
                found.push(b);
            }
        }
        let mut out = Weighed { bodies: Vec::new(), weights: Vec::new() };
        let (mut skipped, mut left_out) = (Vec::new(), Vec::new());
        for b in found {
            match weigh(doc, st, b, Measured::Own) {
                Ok(w) => {
                    out.weights.push(w);
                    let own = b.definition_name();
                    if !out.bodies.iter().any(|x| x == own) {
                        out.bodies.push(own.to_string());
                    }
                }
                // Stopped, not measured: nothing is known about the body.
                Err(NoWeight::Unmeasured(e)) if kernel::watch::cancelled() => return Err(DocError::Invalid(e)),
                Err(NoWeight::LeftOut) => left_out.push(format!("Include in Mass is off for `{}`", b.name)),
                Err(why) => skipped.push(format!("`{}` is not weighed: {why}", b.name)),
            }
        }
        if out.weights.is_empty() {
            skipped.append(&mut left_out);
            let why = if skipped.is_empty() { "no bodies are chosen".to_string() } else { skipped.join("; ") };
            return Err(DocError::Invalid(format!("there is no mass to find a center of: {why}")));
        }
        for note in skipped {
            append_warning(warning, note);
        }
        Ok(out)
    }

    pub fn center(&self) -> Result<Vec3> {
        center(&self.weights).ok_or_else(|| DocError::Invalid("the center of mass of these bodies is not finite".into()))
    }
}

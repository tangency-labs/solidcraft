//! The holes of a design's Hole features as AP242 holes for a STEP export: which hole, with which
//! tolerance, becomes which record. The kernel's STEP writer writes the entities
//! (`solidcraft_kernel::step_export_part`, `solidcraft_kernel::step_export_products_with_holes`).
//!
//! - The holes are the features' ([`feature_holes`]), never ones found in the shape: a hole made by
//!   a sketch and a cut is not one, and a hole a later feature changed is said instead.
//! - Each hole is one of its own, also those of a pattern: the record holds the hole's place, and
//!   each keeps its own faces and may have its own tolerance. A pattern of four is four holes.
//! - A tolerance is that of a ⌀ dimension of the model annotations on the hole's wall, its
//!   counterbore's or its countersink's cone: ± deviations, limits or an ISO 286 class. `4×` gives
//!   it to the four like holes. A tolerance of a depth or an angle is not written.
//! - A hole is written on the body it is in, so once for a part however often the part is placed.
//! - What an edition of AP242 has no record for is not written and is said: Edition 1 has none for
//!   a hole of a design's part, Edition 3 none for a hole's bottom.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use solidcraft_doc::annotations::{AnnotationPlane, Annotations};
use solidcraft_doc::drawing::hole_callout::{Bottom, Extent, FeatureHole, FeatureHoles, Form, feature_holes, some_holes};
use solidcraft_doc::{Document, IDENTITY, Mat, Model, ModelBody, ModelState};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::record::step::holes::{BottomKind, HoleBottom, HoleEntry, HolePlacement, HoleSize, HoleTolerance};
use solidcraft_kernel::{Ap242Edition, ExportHole, PmiItem};
use solidcraft_sketch::{Constraint, ConstraintKind, DimensionRole, DimensionTolerance};

use crate::step_pmi::{fit_class, like_features, size_faces};

/// What a STEP export with holes wrote, and what it could not.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct HoleReport {
    /// Holes written, once for a part however often it is placed.
    pub written: usize,
    /// One line for each Hole feature, or some of its holes, not written or not said in full, with
    /// why.
    pub not_written: Vec<String>,
}

/// A ⌀ of the annotations with a tolerance.
struct Size {
    value: f64,
    tolerance: HoleTolerance,
    /// The faces it is on, each by its body in the model and its place there.
    faces: BTreeSet<(usize, usize)>,
}

/// The holes of a design for one STEP export of it.
pub struct StepHoles {
    edition: Ap242Edition,
    found: FeatureHoles,
    sizes: Vec<Size>,
    /// The model body each body of the world places, and where it puts it, by the placed body's name.
    placed: BTreeMap<String, (usize, Mat)>,
    /// The bodies of the model the export has.
    bodies: BTreeSet<usize>,
    /// The holes in them, by their place in `found`.
    met: BTreeSet<usize>,
    written: usize,
    /// What was not said of a hole's sizes.
    notes: Vec<String>,
}

impl StepHoles {
    /// The holes of `doc` as `model` has them, for a file of `edition`. `world` is the model placed
    /// in the world, on which the dimensions of `annotations` (as the model is now) are found.
    pub fn new(doc: &Document, model: &Model, world: &ModelState, annotations: &Annotations, edition: Ap242Edition) -> Self {
        let placed = placed_bodies(doc, &model.state(), world);
        let (sizes, notes) = sizes(world, &placed, annotations);
        StepHoles { edition, found: feature_holes(doc, model), sizes, placed, bodies: BTreeSet::new(), met: BTreeSet::new(), written: 0, notes }
    }

    /// The holes on `bodies` of the world, which one product of the file has in that order.
    pub(crate) fn on_placed(&mut self, bodies: &[&ModelBody]) -> Vec<ExportHole> {
        let of: Vec<Option<(usize, Mat)>> = bodies.iter().map(|b| self.placed.get(&b.name).copied()).collect();
        self.on(&of)
    }

    /// The holes on the bodies of the model `of` names by their place in it, each with where its
    /// geometry is put, which one product of the file has in that order.
    pub(crate) fn on(&mut self, of: &[Option<(usize, Mat)>]) -> Vec<ExportHole> {
        let mut out = Vec::new();
        for (at, (body, m)) in of.iter().enumerate().filter_map(|(at, of)| Some((at, of.as_ref()?))) {
            self.bodies.insert(*body);
            for (index, hole) in self.found.holes.iter().enumerate().filter(|(_, h)| h.body == *body) {
                self.met.insert(index);
                if self.edition.states_hole(entry(hole, &|_, _| None).kind()) {
                    out.push(self.export(hole, at, m));
                }
            }
        }
        out
    }

    /// Counts holes the file has.
    pub(crate) fn wrote(&mut self, holes: usize) {
        self.written += holes;
    }

    /// `hole` of body `at` of a product, its body put where `m` puts it.
    fn export(&self, hole: &FeatureHole, at: usize, m: &Mat) -> ExportHole {
        let direction = solidcraft_doc::apply_vector(m, hole.direction);
        let direction = direction * (1.0 / direction.length());
        let tolerance = |diameter: f64, faces: &[usize]| self.tolerance(hole, diameter, faces).ok().flatten();
        ExportHole {
            name: hole.name.clone(),
            entry: entry(hole, &tolerance),
            diameter: HoleSize { value: hole.diameter, tolerance: tolerance(hole.diameter, &hole.wall) },
            depth: depth(hole),
            bottom: hole.bottom.filter(|_| self.edition.states_hole_bottom()).map(bottom),
            placement: HolePlacement { point: solidcraft_doc::apply_point(m, hole.start).into(), axis: direction.into() },
            faces: hole.faces.iter().map(|face| (at, *face)).collect(),
        }
    }

    /// The tolerance of the ⌀ dimensions on `faces` that measure `diameter`. An error when two of
    /// them differ, or the one cannot be stated.
    fn tolerance(&self, hole: &FeatureHole, diameter: f64, faces: &[usize]) -> Result<Option<HoleTolerance>, String> {
        let mut found: Option<&HoleTolerance> = None;
        for size in &self.sizes {
            if (size.value - diameter).abs() > 1e-4 * (1.0 + diameter) || !faces.iter().any(|face| size.faces.contains(&(hole.body, *face))) {
                continue;
            }
            if found.is_some_and(|known| *known != size.tolerance) {
                return Err(format!("its ⌀{} is written without a tolerance: two dimensions give it different ones", short(diameter)));
            }
            found = Some(&size.tolerance);
        }
        if let Some(HoleTolerance::Deviations { lower, upper }) = found
            && lower >= upper
        {
            return Err(format!("its ⌀{} is written without a tolerance: AP242 has none whose limits are the same", short(diameter)));
        }
        Ok(found.cloned())
    }

    /// What was written and what was not.
    pub fn report(self) -> HoleReport {
        // Each sentence of a feature with how many of its holes it is about.
        let mut said: Vec<(&FeatureHole, String, usize)> = Vec::new();
        for hole in self.met.iter().filter_map(|i| self.found.holes.get(*i)) {
            for why in self.unsaid(hole) {
                match said.iter_mut().find(|(h, known, _)| h.feature == hole.feature && *known == why) {
                    Some((_, _, n)) => *n += 1,
                    None => said.push((hole, why, 1)),
                }
            }
        }
        let mut not_written: Vec<String> = said.into_iter().map(|(hole, why, n)| some_holes(&hole.name, n, hole.of, &why)).collect();
        let on_the_file = |bodies: &[usize]| bodies.is_empty() || bodies.iter().any(|b| self.bodies.contains(b));
        not_written.extend(self.found.not_read.iter().filter(|n| on_the_file(&n.bodies)).map(|n| n.why.clone()));
        not_written.extend(self.notes.iter().cloned());
        HoleReport { written: self.written, not_written }
    }

    /// What the file does not say of `hole`.
    fn unsaid(&self, hole: &FeatureHole) -> Vec<String> {
        let edition = self.edition.number();
        if !self.edition.states_hole(entry(hole, &|_, _| None).kind()) {
            return vec![format!("AP242 edition {edition} has no record for a hole of a designed part; editions 3 and 4 have")];
        }
        let mut out = Vec::new();
        if let Some(bottom) = hole.bottom.filter(|_| !self.edition.states_hole_bottom()) {
            let bottom = match bottom {
                Bottom::Flat => "flat bottom".to_owned(),
                Bottom::Conical { tip_angle } => format!("{}° drill point", short(tip_angle.to_degrees())),
            };
            out.push(format!("written without its {bottom}: AP242 edition {edition} has no record for one; edition 4 has"));
        }
        let wide = match &hole.form {
            Form::Simple | Form::Drilled { .. } => None,
            Form::Counterbore { diameter, .. } | Form::Countersink { diameter, .. } => Some((*diameter, &hole.recess)),
        };
        out.extend([Some((hole.diameter, &hole.wall)), wide].into_iter().flatten().filter_map(|(d, faces)| self.tolerance(hole, d, faces).err()));
        out
    }
}

/// `value` for a message: up to four decimals, none that say nothing.
fn short(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// How a hole begins, its recess's diameter with what `tolerance` gives for it and its faces.
fn entry(hole: &FeatureHole, tolerance: &dyn Fn(f64, &[usize]) -> Option<HoleTolerance>) -> HoleEntry {
    let wide = |diameter: f64| HoleSize { value: diameter, tolerance: tolerance(diameter, &hole.recess) };
    match hole.form {
        Form::Simple | Form::Drilled { .. } => HoleEntry::Plain,
        Form::Counterbore { diameter, depth } => HoleEntry::Counterbore { diameter: wide(diameter), depth },
        Form::Countersink { diameter, angle } => HoleEntry::Countersink { diameter: wide(diameter), angle },
    }
}

fn depth(hole: &FeatureHole) -> Option<f64> {
    match hole.extent {
        Extent::Through => None,
        Extent::Blind { depth } => Some(depth),
    }
}

fn bottom(b: Bottom) -> HoleBottom {
    let (kind, tip_angle) = match b {
        Bottom::Flat => (BottomKind::Flat, None),
        Bottom::Conical { tip_angle } => (BottomKind::Conical, Some(tip_angle)),
    };
    HoleBottom { kind, radius: None, final_diameter: None, taper_angle: None, tip_angle, tip_radius: None }
}

/// The body of `local` each body of `world` places, and where it puts it, by the placed body's
/// name.
fn placed_bodies(doc: &Document, local: &ModelState, world: &ModelState) -> BTreeMap<String, (usize, Mat)> {
    // Without components the world is the model itself.
    if doc.occurrences.is_empty() {
        return local.bodies.iter().enumerate().map(|(i, b)| (b.name.clone(), (i, IDENTITY))).collect();
    }
    let mut own: HashMap<(u64, &str), usize> = HashMap::new();
    for (i, (b, owner)) in local.bodies.iter().zip(doc.model_body_components(local)).enumerate() {
        own.entry((owner, b.definition_name())).or_insert(i);
    }
    let place = |placed: &ModelBody| {
        let index = *own.get(&(placed.component, placed.definition_name()))?;
        let back = solidcraft_doc::mat_inverse(&local.bodies.get(index)?.source_transform)?;
        Some((placed.name.clone(), (index, solidcraft_doc::mat_mul(&placed.source_transform, &back))))
    };
    world.bodies.iter().filter_map(place).collect()
}

/// The ⌀ dimensions of `annotations` that have a tolerance, on the faces they measure, and a line
/// for each whose faces are not found.
fn sizes(world: &ModelState, placed: &BTreeMap<String, (usize, Mat)>, annotations: &Annotations) -> (Vec<Size>, Vec<String>) {
    let bodies: Vec<&ModelBody> = world.bodies.iter().filter(|b| !b.body.is_mesh()).collect();
    let (mut out, mut notes) = (Vec::new(), Vec::new());
    for plane in &annotations.planes {
        // A size in brackets is for information: its tolerance is another dimension's.
        for c in plane.sketch.constraints.iter().filter(|c| c.role != DimensionRole::Auxiliary) {
            let ConstraintKind::Diameter { value, .. } = c.kind else { continue };
            match size(&bodies, placed, plane, c, value) {
                Ok(size) => out.extend(size),
                Err(why) => notes.push(format!("dimension {} on {}: its tolerance is on no hole: {why}", c.id, plane.name)),
            }
        }
    }
    (out, notes)
}

/// The tolerance of the ⌀ dimension `c` and the faces it is on; none without a tolerance.
fn size(
    bodies: &[&ModelBody],
    placed: &BTreeMap<String, (usize, Mat)>,
    plane: &AnnotationPlane,
    c: &Constraint,
    value: f64,
) -> Result<Option<Size>, String> {
    let tolerance = match &c.tolerance {
        None => return Ok(None),
        Some(DimensionTolerance::PlusMinus { plus, minus }) => HoleTolerance::Deviations { lower: -*minus, upper: *plus },
        // The limits are lengths: what the subtraction leaves below a millionth of a micrometre is
        // rounding, so 8.1 on ⌀8 is the 0.1 it would be as a deviation.
        Some(DimensionTolerance::Limits { upper, lower }) => {
            let [lower, upper] = [lower, upper].map(|limit| ((limit - value) * 1e9).round() / 1e9);
            HoleTolerance::Deviations { lower, upper }
        }
        Some(DimensionTolerance::Fit { fit }) => {
            let class = fit_class(fit)?;
            let zone = if class.deviation.starts_with(|c: char| c.is_ascii_uppercase()) { "hole" } else { "shaft" };
            HoleTolerance::Fit { form: class.deviation, zone: zone.into(), grade: class.grade, source: String::new() }
        }
    };
    let mut on = size_faces(bodies, plane, &c.id)?;
    if let Some(n) = c.count.filter(|n| *n > 1) {
        let like = like_features(bodies, &on, n)?;
        on = like.into_iter().flatten().filter_map(|item| if let PmiItem::Face(face) = item { Some(face) } else { None }).collect();
    }
    let faces = on.iter().filter_map(|f| Some((placed.get(&bodies.get(f.body)?.name)?.0, f.face))).collect();
    Ok(Some(Size { value, tolerance, faces }))
}

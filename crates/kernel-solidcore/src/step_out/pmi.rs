//! AP242 semantic PMI (datum features, datums, geometric tolerances and dimensions) written after a
//! flat export's DATA section, on the `ADVANCED_FACE`s and `EDGE_CURVE`s the export wrote.
//!
//! This is the entity writing only. Which SolidCraft annotation becomes which record is decided
//! above the kernel (`solidcraft-io`'s `step_pmi`); here every record is written as given or the
//! whole export is refused, so a file never carries half an annotation.
//!
//! The entities follow the CAx-IF recommended practice for semantic PMI in AP242:
//! - a datum feature is a `DATUM_FEATURE` (a shape aspect of the part) with one
//!   `GEOMETRIC_ITEM_SPECIFIC_USAGE` per face, tied to its `DATUM` by a `SHAPE_ASPECT_RELATIONSHIP`;
//! - a tolerance's controlled feature is a `SHAPE_ASPECT` with one usage per face;
//! - a tolerance with datums names a `DATUM_SYSTEM` of `DATUM_REFERENCE_COMPARTMENT`s, primary first;
//! - a diameter or spherical zone is a `TOLERANCE_ZONE` with its `TOLERANCE_ZONE_FORM`;
//! - Ⓜ and Ⓛ are `GEOMETRIC_TOLERANCE_WITH_MODIFIERS` on the tolerance and simple datum
//!   reference modifiers on a compartment;
//! - a size is a `DIMENSIONAL_SIZE` on one shape aspect and a distance a `DIMENSIONAL_LOCATION`
//!   between two, each with its nominal value in a `SHAPE_DIMENSION_REPRESENTATION` and its
//!   deviations as a `PLUS_MINUS_TOLERANCE` of lower and upper limits.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use solidcore_record::brep::{Brep, Loop};
use solidcore_step::p21::{self, Exchange, Param};
use solidcore_step::write::{real, string};

use crate::{KernelError, Result};

/// A face the export wrote: input body index and the body's record face index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PmiFace {
    pub body: usize,
    pub face: usize,
}

/// An edge the export wrote: input body index and the body's record edge index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PmiEdge {
    pub body: usize,
    pub edge: usize,
}

/// A face or an edge a dimension measures to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PmiItem {
    Face(PmiFace),
    Edge(PmiEdge),
}

/// A material modifier, on a tolerance zone or a datum reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiMaterial {
    Maximum,
    Least,
}

impl PmiMaterial {
    fn word(self) -> &'static str {
        match self {
            PmiMaterial::Maximum => "MAXIMUM_MATERIAL_REQUIREMENT",
            PmiMaterial::Least => "LEAST_MATERIAL_REQUIREMENT",
        }
    }
}

/// A datum feature and the datum it establishes.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiDatum {
    /// The datum's letters (`A`, `AB`).
    pub label: String,
    /// The faces of its datum feature, at least one.
    pub faces: Vec<PmiFace>,
}

/// One compartment of a datum system, primary first.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiDatumRef {
    /// The letters of a [`PmiDatum`] written with the same export.
    pub label: String,
    pub material: Option<PmiMaterial>,
}

/// The geometric tolerance entity a tolerance is written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiToleranceKind {
    Straightness,
    Flatness,
    Roundness,
    Cylindricity,
    LineProfile,
    SurfaceProfile,
    Parallelism,
    Perpendicularity,
    Angularity,
    Position,
    Coaxiality,
    Concentricity,
    Symmetry,
    CircularRunout,
    TotalRunout,
}

impl PmiToleranceKind {
    fn entity(self) -> &'static str {
        match self {
            Self::Straightness => "STRAIGHTNESS_TOLERANCE",
            Self::Flatness => "FLATNESS_TOLERANCE",
            Self::Roundness => "ROUNDNESS_TOLERANCE",
            Self::Cylindricity => "CYLINDRICITY_TOLERANCE",
            Self::LineProfile => "LINE_PROFILE_TOLERANCE",
            Self::SurfaceProfile => "SURFACE_PROFILE_TOLERANCE",
            Self::Parallelism => "PARALLELISM_TOLERANCE",
            Self::Perpendicularity => "PERPENDICULARITY_TOLERANCE",
            Self::Angularity => "ANGULARITY_TOLERANCE",
            Self::Position => "POSITION_TOLERANCE",
            Self::Coaxiality => "COAXIALITY_TOLERANCE",
            Self::Concentricity => "CONCENTRICITY_TOLERANCE",
            Self::Symmetry => "SYMMETRY_TOLERANCE",
            Self::CircularRunout => "CIRCULAR_RUNOUT_TOLERANCE",
            Self::TotalRunout => "TOTAL_RUNOUT_TOLERANCE",
        }
    }

    /// Whether the entity is a subtype of `GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE`: it needs a
    /// datum system.
    fn needs_datums(self) -> bool {
        matches!(
            self,
            Self::Parallelism
                | Self::Perpendicularity
                | Self::Angularity
                | Self::Coaxiality
                | Self::Concentricity
                | Self::Symmetry
                | Self::CircularRunout
                | Self::TotalRunout
        )
    }

    /// Whether the form tolerance has no datum at all.
    fn takes_no_datums(self) -> bool {
        matches!(self, Self::Straightness | Self::Flatness | Self::Roundness | Self::Cylindricity)
    }

    /// The entity's own explicit attributes after the inherited ones: the circular runout's
    /// optional angle, left unset.
    fn own_params(self) -> &'static str {
        if self == Self::CircularRunout { "$" } else { "" }
    }
}

/// The shape of a tolerance zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiZone {
    /// Between two parallel lines or planes: no zone form is written.
    Width,
    /// Ø: a cylindrical or circular zone.
    Diameter,
    /// SØ: a spherical zone.
    SphericalDiameter,
}

/// A geometric tolerance on faces.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiTolerance {
    pub kind: PmiToleranceKind,
    /// The tolerance's name in the file (the frame's id, say); may be empty.
    pub name: String,
    /// The zone's size, mm.
    pub value_mm: f64,
    pub zone: PmiZone,
    pub material: Option<PmiMaterial>,
    /// Primary, secondary and tertiary, as many as it has (at most three).
    pub datums: Vec<PmiDatumRef>,
    /// The toleranced faces, at least one.
    pub faces: Vec<PmiFace>,
}

/// The size a `DIMENSIONAL_SIZE` gives, written as its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiSize {
    Diameter,
    Radius,
}

impl PmiSize {
    fn name(self) -> &'static str {
        match self {
            PmiSize::Diameter => "diameter",
            PmiSize::Radius => "radius",
        }
    }
}

/// What a dimension measures.
#[derive(Clone, Debug, PartialEq)]
pub enum PmiMeasured {
    /// A size of one feature (`DIMENSIONAL_SIZE`), on its faces or edges.
    Size { size: PmiSize, items: Vec<PmiItem> },
    /// A linear distance between two features (`DIMENSIONAL_LOCATION`, `linear distance`).
    Distance { from: Vec<PmiItem>, to: Vec<PmiItem> },
}

/// A dimension and its tolerance.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiDimension {
    pub measured: PmiMeasured,
    /// The nominal value, mm.
    pub value_mm: f64,
    /// The deviations from the nominal, mm, upper first (`+0.1 / -0.05` is `[0.1, -0.05]`);
    /// none for a dimension the general tolerance covers.
    pub deviations: Option<[f64; 2]>,
}

/// The semantic PMI to write with an export.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepPmi {
    pub datums: Vec<PmiDatum>,
    pub tolerances: Vec<PmiTolerance>,
    pub dimensions: Vec<PmiDimension>,
}

impl StepPmi {
    pub fn is_empty(&self) -> bool {
        self.datums.is_empty() && self.tolerances.is_empty() && self.dimensions.is_empty()
    }
}

fn invalid(why: impl Into<String>) -> KernelError {
    KernelError::Invalid(format!("STEP PMI: {}", why.into()))
}

/// New entity lines numbered after the export's last id.
struct Lines {
    next: u64,
    text: String,
}

impl Lines {
    fn add(&mut self, body: &str) -> u64 {
        let id = self.next;
        self.next += 1;
        let _ = writeln!(self.text, "#{id}={body};");
        id
    }
}

fn r(id: u64) -> String {
    format!("#{id}")
}

fn refs(ids: &[u64]) -> String {
    format!("({})", ids.iter().map(|id| r(*id)).collect::<Vec<_>>().join(","))
}

/// What the PMI points at in the export: the part's shape, its length unit, the representation
/// each face is an item of and each representation's context.
struct Anchors {
    pds: u64,
    mm: u64,
    rep_of_face: BTreeMap<u64, u64>,
    context_of_rep: BTreeMap<u64, u64>,
}

fn anchors(ex: &Exchange) -> Result<Anchors> {
    let mut pds = Vec::new();
    let mut mm = None;
    for (id, e) in &ex.entities {
        if e.name() == "PRODUCT_DEFINITION_SHAPE"
            && let Some(def) = e.params().get(2).and_then(Param::as_ref_id)
            && ex.get(def).is_some_and(|d| d.name() == "PRODUCT_DEFINITION")
        {
            pds.push(*id);
        }
        if mm.is_none() && e.has("LENGTH_UNIT") && e.has("SI_UNIT") {
            mm = Some(*id);
        }
    }
    let [pds] = pds.as_slice() else {
        return Err(invalid(format!("the export has {} parts; PMI is written for a single part", pds.len())));
    };
    let mm = mm.ok_or_else(|| invalid("the export has no length unit"))?;
    // The faces each B-rep representation holds, through its solids, shells and oriented faces.
    const WALK: &[&str] = &[
        "MANIFOLD_SOLID_BREP",
        "BREP_WITH_VOIDS",
        "CLOSED_SHELL",
        "OPEN_SHELL",
        "ORIENTED_CLOSED_SHELL",
        "ORIENTED_OPEN_SHELL",
        "SHELL_BASED_SURFACE_MODEL",
        "ORIENTED_FACE",
    ];
    let mut rep_of_face = BTreeMap::new();
    let mut context_of_rep = BTreeMap::new();
    for (id, e) in &ex.entities {
        if !matches!(e.name(), "ADVANCED_BREP_SHAPE_REPRESENTATION" | "MANIFOLD_SURFACE_SHAPE_REPRESENTATION") {
            continue;
        }
        if let Some(context) = e.params().get(2).and_then(Param::as_ref_id) {
            context_of_rep.insert(*id, context);
        }
        let mut todo: Vec<u64> = e.params().get(1).and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id).collect();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(item) = todo.pop() {
            if !seen.insert(item) {
                continue;
            }
            let Some(x) = ex.get(item) else { continue };
            if x.name() == "ADVANCED_FACE" {
                rep_of_face.entry(item).or_insert(*id);
            } else if WALK.contains(&x.name()) {
                collect_refs(x.params(), &mut todo);
            }
        }
    }
    Ok(Anchors { pds: *pds, mm, rep_of_face, context_of_rep })
}

fn collect_refs(params: &[Param], out: &mut Vec<u64>) {
    for p in params {
        match p {
            Param::Ref(id) => out.push(*id),
            Param::List(v) | Param::Typed(_, v) => collect_refs(v, out),
            _ => {}
        }
    }
}

/// The `EDGE_CURVE`s of each bound of a written `ADVANCED_FACE`, in the order the file lists them;
/// a `VERTEX_LOOP` has none.
fn face_bounds(ex: &Exchange, face: u64) -> Vec<Vec<u64>> {
    let param = |id: u64, at: usize| ex.get(id).and_then(|e| e.params().get(at));
    let bounds = param(face, 1).and_then(Param::as_list).unwrap_or(&[]);
    bounds
        .iter()
        .filter_map(Param::as_ref_id)
        .map(|bound| {
            let lp = param(bound, 1).and_then(Param::as_ref_id).unwrap_or(0);
            let oriented = param(lp, 1).and_then(Param::as_list).unwrap_or(&[]);
            oriented.iter().filter_map(|o| param(o.as_ref_id()?, 3)?.as_ref_id()).collect()
        })
        .collect()
}

/// Where an `EDGE_CURVE` starts and ends, from its `VERTEX_POINT`s' points.
pub(crate) fn edge_ends(ex: &Exchange, edge: u64) -> Option<[[f64; 3]; 2]> {
    let param = |id: u64, at: usize| ex.get(id).and_then(|e| e.params().get(at));
    let point = |at: usize| -> Option<[f64; 3]> {
        let vertex = param(edge, at)?.as_ref_id()?;
        let xyz = param(param(vertex, 1)?.as_ref_id()?, 1)?.as_list()?;
        Some([xyz.first()?.as_f64()?, xyz.get(1)?.as_f64()?, xyz.get(2)?.as_f64()?])
    };
    Some([point(1)?, point(2)?])
}

/// The `EDGE_CURVE` each record edge of each input body was written as, 0 for one the export did
/// not write or that can't be told. The writer writes a face's loops in record order and each
/// loop's oriented edges in record order, or reversed for a face written from its other side, so
/// a use at `position` of a loop of `n` edges is the `EDGE_CURVE` at `position` or at
/// `n - 1 - position`. The edge is the one every use agrees on and, if that leaves more than one,
/// the one that runs between the record's vertices.
pub(crate) fn edge_ids(ex: &Exchange, records: &[&Brep], face_ids: &[Vec<u64>]) -> Vec<Vec<u64>> {
    records
        .iter()
        .zip(face_ids)
        .map(|(b, faces)| {
            let mut bounds: BTreeMap<u32, Vec<Vec<u64>>> = BTreeMap::new();
            b.edges
                .iter()
                .map(|edge| {
                    let mut agreed: Option<Vec<u64>> = None;
                    for u in &edge.uses {
                        let Some(&face) = faces.get(u.face as usize).filter(|id| **id != 0) else { return 0 };
                        let loops = bounds.entry(u.face).or_insert_with(|| face_bounds(ex, face));
                        let (Some(written), Some(Loop::Edges { edges })) =
                            (loops.get(u.r#loop as usize), b.faces.get(u.face as usize).and_then(|f| f.loops.get(u.r#loop as usize)))
                        else {
                            return 0;
                        };
                        let k = u.position as usize;
                        if written.len() != edges.len() || k >= edges.len() {
                            return 0;
                        }
                        let here = [written[k], written[edges.len() - 1 - k]];
                        agreed = Some(match agreed {
                            None => here.to_vec(),
                            Some(was) => was.into_iter().filter(|id| here.contains(id)).collect(),
                        });
                    }
                    let mut candidates = agreed.unwrap_or_default();
                    candidates.sort_unstable();
                    candidates.dedup();
                    if candidates.len() > 1 {
                        let at = |v: u32| b.vertices.get(v as usize).map(|v| v.point);
                        let reach = edge.tolerance.max(1e-6);
                        let near = |p: [f64; 3], q: Option<[f64; 3]>| q.is_some_and(|q| (0..3).all(|i| (p[i] - q[i]).abs() <= reach));
                        candidates
                            .retain(|id| edge_ends(ex, *id).is_some_and(|[s, e]| near(s, at(edge.vertices[0])) && near(e, at(edge.vertices[1]))));
                    }
                    match candidates.as_slice() {
                        [id] => *id,
                        _ => 0,
                    }
                })
                .collect()
        })
        .collect()
}

/// The STEP text of a single-part export of `records` with `pmi` written into its DATA section,
/// and the `EDGE_CURVE` id of each record edge ([`edge_ids`]; none when `pmi` is empty, which
/// leaves the text as it is). `face_ids` are the export's own
/// (`StepExport::face_ids`). Refused, with nothing written, when a record names a face or edge the
/// export did not write, a datum letter no datum of `pmi` has, a value that is not a positive
/// length, deviations whose upper is below their lower, or a datum system its tolerance kind
/// cannot carry.
pub fn write_pmi(text: &str, records: &[&Brep], face_ids: &[Vec<u64>], pmi: &StepPmi) -> Result<(String, Vec<Vec<u64>>)> {
    if pmi.is_empty() {
        return Ok((text.to_owned(), Vec::new()));
    }
    let ex = p21::parse(text).map_err(|e| invalid(format!("the export does not read back: {e}")))?;
    let edge_ids = edge_ids(&ex, records, face_ids);
    let at = anchors(&ex)?;
    let end = text.rfind("ENDSEC;").ok_or_else(|| invalid("the export has no DATA section end"))?;
    let max = ex.entities.keys().next_back().copied().unwrap_or(0);
    let mut out = Lines { next: max + 1, text: String::new() };
    let pds = at.pds;

    // One GEOMETRIC_ITEM_SPECIFIC_USAGE per face of a shape aspect.
    let face_of = |f: &PmiFace| -> Result<(u64, u64)> {
        let id = face_ids.get(f.body).and_then(|b| b.get(f.face)).copied().unwrap_or(0);
        let rep = at.rep_of_face.get(&id).copied();
        match (id, rep) {
            (0, _) | (_, None) => Err(invalid(format!("face {} of body {} was not written", f.face, f.body))),
            (id, Some(rep)) => Ok((id, rep)),
        }
    };
    // An edge is held by the representation of the faces it bounds.
    let edge_of = |e: &PmiEdge| -> Result<(u64, u64)> {
        let id = edge_ids.get(e.body).and_then(|b| b.get(e.edge)).copied().unwrap_or(0);
        let rep = records
            .get(e.body)
            .and_then(|b| b.edges.get(e.edge))
            .and_then(|edge| edge.uses.iter().find_map(|u| face_ids.get(e.body)?.get(u.face as usize).and_then(|f| at.rep_of_face.get(f)).copied()));
        match (id, rep) {
            (0, _) | (_, None) => Err(invalid(format!("edge {} of body {} was not written", e.edge, e.body))),
            (id, Some(rep)) => Ok((id, rep)),
        }
    };
    let item_of = |item: &PmiItem| match item {
        PmiItem::Face(f) => face_of(f),
        PmiItem::Edge(e) => edge_of(e),
    };
    // One usage per face or edge; the representation of the last one.
    let usages = |out: &mut Lines, aspect: u64, items: &[PmiItem]| -> Result<u64> {
        let mut last = Err(invalid("a datum feature, toleranced feature or dimensioned feature needs at least one face or edge"));
        for item in items {
            let (id, rep) = item_of(item)?;
            out.add(&format!("GEOMETRIC_ITEM_SPECIFIC_USAGE('','',{},{},{})", r(aspect), r(rep), r(id)));
            last = Ok(rep);
        }
        last
    };
    let face_usages = |out: &mut Lines, aspect: u64, faces: &[PmiFace]| -> Result<u64> {
        usages(out, aspect, &faces.iter().copied().map(PmiItem::Face).collect::<Vec<_>>())
    };
    let length = |v: f64| -> Result<String> {
        if !(v.is_finite() && v > 0.0) {
            return Err(invalid(format!("{v} is not a positive length")));
        }
        Ok(format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),{})", real(v), r(at.mm)))
    };
    // A length as a representation item named `name` (a dimension's value or one of its limits).
    let length_item = |v: f64, name: &str| {
        format!(
            "(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE({}),{})REPRESENTATION_ITEM({}))",
            real(v),
            r(at.mm),
            string(name)
        )
    };

    let mut datums: BTreeMap<&str, u64> = BTreeMap::new();
    for d in &pmi.datums {
        if d.label.is_empty() || datums.contains_key(d.label.as_str()) {
            return Err(invalid(format!("datum `{}` is empty or repeated", d.label)));
        }
        let feature = out.add(&format!("DATUM_FEATURE({},'',{},.T.)", string(&d.label), r(pds)));
        face_usages(&mut out, feature, &d.faces)?;
        let datum = out.add(&format!("DATUM({},'',{},.F.,{})", string(&d.label), r(pds), string(&d.label)));
        out.add(&format!("SHAPE_ASPECT_RELATIONSHIP('','',{},{})", r(feature), r(datum)));
        datums.insert(&d.label, datum);
    }

    for t in &pmi.tolerances {
        if t.datums.len() > 3 {
            return Err(invalid(format!("tolerance `{}` names more than three datums", t.name)));
        }
        if t.kind.needs_datums() && t.datums.is_empty() {
            return Err(invalid(format!("tolerance `{}` ({}) needs a datum", t.name, t.kind.entity())));
        }
        if t.kind.takes_no_datums() && !t.datums.is_empty() {
            return Err(invalid(format!("tolerance `{}` ({}) takes no datum", t.name, t.kind.entity())));
        }
        let aspect = out.add(&format!("SHAPE_ASPECT('','',{},.T.)", r(pds)));
        face_usages(&mut out, aspect, &t.faces)?;
        let magnitude = out.add(&length(t.value_mm)?);
        let system = if t.datums.is_empty() {
            None
        } else {
            let mut compartments = Vec::new();
            for d in &t.datums {
                let datum = datums
                    .get(d.label.as_str())
                    .ok_or_else(|| invalid(format!("tolerance `{}` names datum `{}`, which is not written", t.name, d.label)))?;
                let modifiers = d.material.map_or("$".to_owned(), |m| format!("(SIMPLE_DATUM_REFERENCE_MODIFIER(.{}.))", m.word()));
                compartments.push(out.add(&format!("DATUM_REFERENCE_COMPARTMENT('','',{},.F.,{},{modifiers})", r(pds), r(*datum))));
            }
            Some(out.add(&format!("DATUM_SYSTEM('','',{},.F.,{})", r(pds), refs(&compartments))))
        };
        // A simple instance when its records are one supertype chain (the kind and its datum
        // reference supertype); otherwise a complex instance, records in alphabetical order.
        let base = format!("{},'',{},{}", string(&t.name), r(magnitude), r(aspect));
        let datum_ref = system.map(|system| refs(&[system]));
        let tolerance = if t.material.is_none() && (datum_ref.is_none() || t.kind.needs_datums()) {
            let params: Vec<&str> =
                [Some(base.as_str()), datum_ref.as_deref(), Some(t.kind.own_params())].into_iter().flatten().filter(|p| !p.is_empty()).collect();
            out.add(&format!("{}({})", t.kind.entity(), params.join(",")))
        } else {
            let mut records: Vec<(&str, String)> = vec![("GEOMETRIC_TOLERANCE", base), (t.kind.entity(), t.kind.own_params().to_owned())];
            if let Some(datum_ref) = datum_ref {
                records.push(("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE", datum_ref));
            }
            if let Some(m) = t.material {
                records.push(("GEOMETRIC_TOLERANCE_WITH_MODIFIERS", format!("(.{}.)", m.word())));
            }
            records.sort_by(|a, b| a.0.cmp(b.0));
            let body: String = records.iter().map(|(name, params)| format!("{name}({params})")).collect();
            out.add(&format!("({body})"))
        };
        let form = match t.zone {
            PmiZone::Width => None,
            PmiZone::Diameter => Some("cylindrical or circular"),
            PmiZone::SphericalDiameter => Some("spherical"),
        };
        if let Some(form) = form {
            let form = out.add(&format!("TOLERANCE_ZONE_FORM({})", string(form)));
            out.add(&format!("TOLERANCE_ZONE('','',{},.F.,({}),{})", r(pds), r(tolerance), r(form)));
        }
    }

    for d in &pmi.dimensions {
        let aspect = |out: &mut Lines, items: &[PmiItem]| -> Result<(u64, u64)> {
            let aspect = out.add(&format!("SHAPE_ASPECT('','',{},.T.)", r(pds)));
            Ok((aspect, usages(out, aspect, items)?))
        };
        let (dimension, rep) = match &d.measured {
            PmiMeasured::Size { size, items } => {
                let (aspect, rep) = aspect(&mut out, items)?;
                (out.add(&format!("DIMENSIONAL_SIZE({},{})", r(aspect), string(size.name()))), rep)
            }
            PmiMeasured::Distance { from, to } => {
                let (from, rep) = aspect(&mut out, from)?;
                let (to, _) = aspect(&mut out, to)?;
                (out.add(&format!("DIMENSIONAL_LOCATION('linear distance','',{},{})", r(from), r(to))), rep)
            }
        };
        length(d.value_mm)?;
        let context = at.context_of_rep.get(&rep).copied().ok_or_else(|| invalid("the representation of a dimensioned feature has no context"))?;
        let nominal = out.add(&length_item(d.value_mm, "nominal value"));
        let shape = out.add(&format!("SHAPE_DIMENSION_REPRESENTATION('',({}),{})", r(nominal), r(context)));
        out.add(&format!("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION({},{})", r(dimension), r(shape)));
        if let Some([upper, lower]) = d.deviations {
            if !(upper.is_finite() && lower.is_finite() && upper >= lower) {
                return Err(invalid(format!("deviations +{upper} / {lower} are not an upper and a lower deviation")));
            }
            let lower = out.add(&length_item(lower, "lower limit"));
            let upper = out.add(&length_item(upper, "upper limit"));
            let range = out.add(&format!("TOLERANCE_VALUE({},{})", r(lower), r(upper)));
            out.add(&format!("PLUS_MINUS_TOLERANCE({},{})", r(range), r(dimension)));
        }
    }

    let mut written = String::with_capacity(text.len() + out.text.len());
    written.push_str(&text[..end]);
    written.push_str(&out.text);
    written.push_str(&text[end..]);
    Ok((written, edge_ids))
}

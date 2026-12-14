//! AP242 semantic PMI (datum features, datums, geometric tolerances and dimensions) written after a
//! flat export's DATA section, on the `ADVANCED_FACE`s and `EDGE_CURVE`s the export wrote.
//!
//! This is the entity writing only. Which SolidCraft annotation becomes which record is decided
//! above the kernel (`solidcraft-io`'s `step_pmi`); here every record is written as given or the
//! whole export is refused, so a file never carries half an annotation.
//!
//! The entities follow the CAx-IF recommended practice for semantic PMI in AP242:
//! - a datum feature is a `DATUM_FEATURE` (a shape aspect of the part) with one
//!   `GEOMETRIC_ITEM_SPECIFIC_USAGE` per face or edge, tied to its `DATUM` by a
//!   `SHAPE_ASPECT_RELATIONSHIP`;
//! - a tolerance's controlled feature is a `SHAPE_ASPECT` with one usage per face or edge;
//! - a tolerance with datums names a `DATUM_SYSTEM` of `DATUM_REFERENCE_COMPARTMENT`s, primary first;
//! - a diameter or spherical zone is a `TOLERANCE_ZONE` with its `TOLERANCE_ZONE_FORM`;
//! - Ⓜ and Ⓛ are `GEOMETRIC_TOLERANCE_WITH_MODIFIERS` on the tolerance and simple datum
//!   reference modifiers on a compartment;
//! - a size is a `DIMENSIONAL_SIZE` on one shape aspect and a distance a `DIMENSIONAL_LOCATION`
//!   between two, each with its nominal value in a `SHAPE_DIMENSION_REPRESENTATION` and its
//!   deviations as a `PLUS_MINUS_TOLERANCE` of lower and upper limits, or its ISO 286 class as a
//!   `PLUS_MINUS_TOLERANCE` of a `LIMITS_AND_FITS`;
//! - an angle between two features is an `ANGULAR_LOCATION` with its value and limits as
//!   plane angles in the export's angle unit, `.SMALL.` for an angle under 180°, `.LARGE.` for a
//!   reflex one and `.EQUAL.` for a straight one;
//! - a size of several like features (`4X Ø6`) is a `DIMENSIONAL_SIZE` on a
//!   `COMPOSITE_GROUP_SHAPE_ASPECT` described as `pattern of features`, related by a
//!   `SHAPE_ASPECT_RELATIONSHIP` to one shape aspect per feature (RP 4.1, §6.4.1);
//! - a distance from a hole's or boss's centre ends on a `CENTRE_OF_SYMMETRY` derived by a
//!   `SHAPE_ASPECT_DERIVING_RELATIONSHIP` from a shape aspect of its cylinder face, identified with
//!   the cylinder's axis, an `AXIS1_PLACEMENT` in a `CONSTRUCTIVE_GEOMETRY_REPRESENTATION` of
//!   supplemental geometry related to the face's representation (RP 4.1, §5.1.4);
//! - a size whose feature is also a datum feature is one `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE`,
//!   with its `DATUM` as a datum feature has;
//! - a basic (theoretical) or reference (auxiliary) dimension has a `DESCRIPTIVE_REPRESENTATION_ITEM`
//!   named `dimensional note` with that word in its value's representation.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use solidcore_record::brep::Brep;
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

/// A vertex the export wrote: input body index and the body's record vertex index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PmiVertex {
    pub body: usize,
    pub vertex: usize,
}

/// A face, an edge or a vertex of a datum feature, a toleranced feature or a dimensioned feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PmiItem {
    Face(PmiFace),
    Edge(PmiEdge),
    Vertex(PmiVertex),
    /// The centre of symmetry of a cylinder face (a hole or boss seen end on): its axis, written
    /// as supplemental geometry derived from the face. Only a dimension's end is a centre, and
    /// only on its own.
    Centre(PmiFace),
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
    /// The faces or edges of its datum feature, at least one.
    pub items: Vec<PmiItem>,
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

/// A geometric tolerance on faces or edges.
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
    /// The toleranced faces or edges, at least one.
    pub items: Vec<PmiItem>,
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
    /// One size of two or more like features (`4X Ø6`): a `DIMENSIONAL_SIZE` on a pattern of
    /// features, each feature given by its faces or edges.
    PatternSize { size: PmiSize, features: Vec<Vec<PmiItem>> },
    /// A linear distance between two features (`DIMENSIONAL_LOCATION`, `linear distance`).
    Distance { from: Vec<PmiItem>, to: Vec<PmiItem> },
    /// An angle between two features (`ANGULAR_LOCATION`): the dimension's value and deviations
    /// are radians.
    Angle { from: Vec<PmiItem>, to: Vec<PmiItem> },
}

/// What kind of dimension it is, beside its plain toleranced value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiQualifier {
    /// Basic (ASME) or theoretically exact (ISO): no tolerance of its own.
    Theoretical,
    /// Reference (ASME) or auxiliary (ISO): for information only.
    Auxiliary,
}

impl PmiQualifier {
    fn word(self) -> &'static str {
        match self {
            PmiQualifier::Theoretical => "theoretical",
            PmiQualifier::Auxiliary => "auxiliary",
        }
    }
}

/// An ISO 286 tolerance class, `H7` as deviation `H` and grade `7`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PmiFit {
    /// The fundamental deviation's letters: upper case for a hole, lower case for a shaft.
    pub deviation: String,
    /// The tolerance grade (`01`, `0`, `1` to `18`).
    pub grade: String,
}

/// A dimension and its tolerance.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiDimension {
    pub measured: PmiMeasured,
    /// The nominal value: mm, or radians for an angle (more than π for a reflex angle).
    pub value: f64,
    /// The deviations from the nominal, in the value's unit, upper first (`+0.1 / -0.05` is `[0.1, -0.05]`);
    /// none for a dimension the general tolerance covers.
    pub deviations: Option<[f64; 2]>,
    /// Basic or reference; none for a plain dimension.
    pub qualifier: Option<PmiQualifier>,
    /// Its ISO 286 class, for a dimension toleranced by one in place of deviations.
    pub fit: Option<PmiFit>,
    /// The letters of the datum a size's feature also establishes: the size is then written as
    /// one `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` with its `DATUM`, and frames may name the letters.
    pub datum: Option<String>,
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

/// What the PMI points at in the export: the part's shape, its length and angle units, the
/// representation each face is an item of and each representation's context.
struct Anchors {
    pds: u64,
    mm: u64,
    angle: Option<u64>,
    rep_of_face: BTreeMap<u64, u64>,
    context_of_rep: BTreeMap<u64, u64>,
}

fn anchors(ex: &Exchange) -> Result<Anchors> {
    let mut pds = Vec::new();
    let mut mm = None;
    let mut angle = None;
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
        if angle.is_none() && e.has("PLANE_ANGLE_UNIT") {
            angle = Some(*id);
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
    Ok(Anchors { pds: *pds, mm, angle, rep_of_face, context_of_rep })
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

/// The STEP text of a single-part export of `records` with `pmi` written into its DATA section
/// (the text as it is when `pmi` is empty). `face_ids`, `edge_ids` and `vertex_ids` are the
/// export's own (`StepExport::face_ids`, `StepExport::edge_ids`, `StepExport::vertex_ids`). Refused, with nothing written, when a record names a face or edge the
/// export did not write, a datum letter no datum of `pmi` has, a value that is not a positive
/// length or an angle between 0 and 360°, deviations whose upper is below their lower, or a datum system its tolerance kind
/// cannot carry.
pub fn write_pmi(
    text: &str,
    records: &[&Brep],
    face_ids: &[Vec<u64>],
    edge_ids: &[Vec<u64>],
    vertex_ids: &[Vec<u64>],
    pmi: &StepPmi,
) -> Result<String> {
    if pmi.is_empty() {
        return Ok(text.to_owned());
    }
    let ex = p21::parse(text).map_err(|e| invalid(format!("the export does not read back: {e}")))?;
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
    // A vertex too, through the edges ending at it.
    let vertex_of = |v: &PmiVertex| -> Result<(u64, u64)> {
        let id = vertex_ids.get(v.body).and_then(|b| b.get(v.vertex)).copied().unwrap_or(0);
        let rep = records.get(v.body).and_then(|b| {
            b.edges
                .iter()
                .filter(|e| e.vertices.contains(&(v.vertex as u32)))
                .flat_map(|e| &e.uses)
                .find_map(|u| face_ids.get(v.body)?.get(u.face as usize).and_then(|f| at.rep_of_face.get(f)).copied())
        });
        match (id, rep) {
            (0, _) | (_, None) => Err(invalid(format!("vertex {} of body {} was not written", v.vertex, v.body))),
            (id, Some(rep)) => Ok((id, rep)),
        }
    };
    let item_of = |item: &PmiItem| match item {
        PmiItem::Face(f) => face_of(f),
        PmiItem::Edge(e) => edge_of(e),
        PmiItem::Vertex(v) => vertex_of(v),
        PmiItem::Centre(_) => Err(invalid("a centre is only a dimension's end on its own")),
    };
    // One usage per face, edge or vertex; the representation of the last one.
    let usages = |out: &mut Lines, aspect: u64, items: &[PmiItem]| -> Result<u64> {
        let mut last = Err(invalid("a datum feature, toleranced feature or dimensioned feature needs at least one face, edge or vertex"));
        for item in items {
            let (id, rep) = item_of(item)?;
            out.add(&format!("GEOMETRIC_ITEM_SPECIFIC_USAGE('','',{},{},{})", r(aspect), r(rep), r(id)));
            last = Ok(rep);
        }
        last
    };
    let length = |v: f64| -> Result<String> {
        if !(v.is_finite() && v > 0.0) {
            return Err(invalid(format!("{v} is not a positive length")));
        }
        Ok(format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),{})", real(v), r(at.mm)))
    };
    // A length, or with `angle` a plane angle, as a representation item named `name` (a
    // dimension's value or one of its limits). Records in alphabetical order.
    let measure_item = |v: f64, angle: Option<u64>, name: &str| match angle {
        None => format!(
            "(LENGTH_MEASURE_WITH_UNIT()MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(LENGTH_MEASURE({}),{})REPRESENTATION_ITEM({}))",
            real(v),
            r(at.mm),
            string(name)
        ),
        Some(unit) => format!(
            "(MEASURE_REPRESENTATION_ITEM()MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE({}),{})PLANE_ANGLE_MEASURE_WITH_UNIT()REPRESENTATION_ITEM({}))",
            real(v),
            r(unit),
            string(name)
        ),
    };

    let mut datums: BTreeMap<&str, u64> = BTreeMap::new();
    for d in &pmi.datums {
        if d.label.is_empty() || datums.contains_key(d.label.as_str()) {
            return Err(invalid(format!("datum `{}` is empty or repeated", d.label)));
        }
        let feature = out.add(&format!("DATUM_FEATURE({},'',{},.T.)", string(&d.label), r(pds)));
        usages(&mut out, feature, &d.items)?;
        let datum = out.add(&format!("DATUM({},'',{},.F.,{})", string(&d.label), r(pds), string(&d.label)));
        out.add(&format!("SHAPE_ASPECT_RELATIONSHIP('','',{},{})", r(feature), r(datum)));
        datums.insert(&d.label, datum);
    }

    // A cylinder face's centre of symmetry: a `CENTRE_OF_SYMMETRY` derived from a shape aspect of
    // the face, identified with the face's axis as supplemental geometry (RP 4.1, §5.1.4).
    let centre = |out: &mut Lines, f: &PmiFace| -> Result<(u64, u64)> {
        let record = records.get(f.body).ok_or_else(|| invalid(format!("body {} was not written", f.body)))?;
        let Some(crate::FaceSurface::Cylinder { origin, axis, .. }) = crate::surface_kind::surface_of(record, f.face) else {
            return Err(invalid(format!("face {} of body {} is not a cylinder, so it has no axis to measure from", f.face, f.body)));
        };
        let source = out.add(&format!("SHAPE_ASPECT('','',{},.T.)", r(pds)));
        let rep = usages(out, source, &[PmiItem::Face(*f)])?;
        let context = at.context_of_rep.get(&rep).copied().ok_or_else(|| invalid("the representation of a dimensioned feature has no context"))?;
        let derived = out.add(&format!("CENTRE_OF_SYMMETRY('','',{},.T.)", r(pds)));
        out.add(&format!("SHAPE_ASPECT_DERIVING_RELATIONSHIP('','',{},{})", r(derived), r(source)));
        let d = axis.vec();
        let point = out.add(&format!("CARTESIAN_POINT('',({},{},{}))", real(origin.x), real(origin.y), real(origin.z)));
        let direction = out.add(&format!("DIRECTION('',({},{},{}))", real(d.x), real(d.y), real(d.z)));
        let line = out.add(&format!("AXIS1_PLACEMENT('axis',{},{})", r(point), r(direction)));
        let supplemental = out.add(&format!("CONSTRUCTIVE_GEOMETRY_REPRESENTATION('supplemental geometry',{},{})", refs(&[line]), r(context)));
        out.add(&format!("CONSTRUCTIVE_GEOMETRY_REPRESENTATION_RELATIONSHIP('supplemental geometry','',{},{})", r(rep), r(supplemental)));
        out.add(&format!("GEOMETRIC_ITEM_SPECIFIC_USAGE('','',{},{},{})", r(derived), r(supplemental), r(line)));
        Ok((derived, rep))
    };

    // Dimensions before tolerances: a sized feature may establish a datum a frame names.
    for d in &pmi.dimensions {
        let aspect = |out: &mut Lines, items: &[PmiItem]| -> Result<(u64, u64)> {
            if let [PmiItem::Centre(f)] = items {
                return centre(out, f);
            }
            let aspect = out.add(&format!("SHAPE_ASPECT('','',{},.T.)", r(pds)));
            Ok((aspect, usages(out, aspect, items)?))
        };
        let (dimension, rep) = match &d.measured {
            PmiMeasured::Size { size, items } => match &d.datum {
                None => {
                    let (aspect, rep) = aspect(&mut out, items)?;
                    (out.add(&format!("DIMENSIONAL_SIZE({},{})", r(aspect), string(size.name()))), rep)
                }
                // One entity is both the datum feature and the size; its `applies_to` is derived
                // (itself).
                Some(label) => {
                    if label.is_empty() || datums.contains_key(label.as_str()) {
                        return Err(invalid(format!("datum `{label}` is empty or repeated")));
                    }
                    let feature =
                        out.add(&format!("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE({},'',{},.T.,*,{})", string(label), r(pds), string(size.name())));
                    let rep = usages(&mut out, feature, items)?;
                    let datum = out.add(&format!("DATUM({},'',{},.F.,{})", string(label), r(pds), string(label)));
                    out.add(&format!("SHAPE_ASPECT_RELATIONSHIP('','',{},{})", r(feature), r(datum)));
                    datums.insert(label, datum);
                    (feature, rep)
                }
            },
            PmiMeasured::PatternSize { size, features } => {
                if d.datum.is_some() {
                    return Err(invalid("a pattern of features establishing a datum is not written"));
                }
                if features.len() < 2 {
                    return Err(invalid("a pattern of features needs two features or more"));
                }
                let group = out.add(&format!("COMPOSITE_GROUP_SHAPE_ASPECT('','pattern of features',{},.T.)", r(pds)));
                let mut rep = 0;
                for items in features {
                    let (member, member_rep) = aspect(&mut out, items)?;
                    out.add(&format!("SHAPE_ASPECT_RELATIONSHIP('','',{},{})", r(group), r(member)));
                    rep = member_rep;
                }
                (out.add(&format!("DIMENSIONAL_SIZE({},{})", r(group), string(size.name()))), rep)
            }
            PmiMeasured::Distance { .. } | PmiMeasured::Angle { .. } if d.datum.is_some() => {
                return Err(invalid("only a size's feature can establish a datum"));
            }
            PmiMeasured::Distance { from, to } => {
                let (from, rep) = aspect(&mut out, from)?;
                let (to, _) = aspect(&mut out, to)?;
                (out.add(&format!("DIMENSIONAL_LOCATION('linear distance','',{},{})", r(from), r(to))), rep)
            }
            PmiMeasured::Angle { from, to } => {
                let v = d.value;
                if !(v.is_finite() && v > 0.0 && v < std::f64::consts::TAU) {
                    return Err(invalid(format!("{v} rad is not an angle between 0 and 360°")));
                }
                let selection = match v.total_cmp(&std::f64::consts::PI) {
                    std::cmp::Ordering::Less => "SMALL",
                    std::cmp::Ordering::Equal => "EQUAL",
                    std::cmp::Ordering::Greater => "LARGE",
                };
                let (from, rep) = aspect(&mut out, from)?;
                let (to, _) = aspect(&mut out, to)?;
                (out.add(&format!("ANGULAR_LOCATION('angular location','',{},{},.{selection}.)", r(from), r(to))), rep)
            }
        };
        let angle = match d.measured {
            PmiMeasured::Angle { .. } => Some(at.angle.ok_or_else(|| invalid("the export has no plane angle unit"))?),
            _ => {
                length(d.value)?;
                None
            }
        };
        let context = at.context_of_rep.get(&rep).copied().ok_or_else(|| invalid("the representation of a dimensioned feature has no context"))?;
        let has_tolerance = d.deviations.is_some() || d.fit.is_some();
        if d.qualifier == Some(PmiQualifier::Theoretical) && has_tolerance {
            return Err(invalid("a theoretical (basic) dimension has no tolerance"));
        }
        if d.deviations.is_some() && d.fit.is_some() {
            return Err(invalid("a dimension has deviations or a fit, not both"));
        }
        if angle.is_some() && d.fit.is_some() {
            return Err(invalid("an ISO 286 class is for a length, not an angle"));
        }
        let mut items = vec![out.add(&measure_item(d.value, angle, "nominal value"))];
        if let Some(q) = d.qualifier {
            items.push(out.add(&format!("DESCRIPTIVE_REPRESENTATION_ITEM('dimensional note',{})", string(q.word()))));
        }
        let shape = out.add(&format!("SHAPE_DIMENSION_REPRESENTATION('',{},{})", refs(&items), r(context)));
        out.add(&format!("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION({},{})", r(dimension), r(shape)));
        if let Some([upper, lower]) = d.deviations {
            if !(upper.is_finite() && lower.is_finite() && upper >= lower) {
                return Err(invalid(format!("deviations +{upper} / {lower} are not an upper and a lower deviation")));
            }
            let lower = out.add(&measure_item(lower, angle, "lower limit"));
            let upper = out.add(&measure_item(upper, angle, "upper limit"));
            let range = out.add(&format!("TOLERANCE_VALUE({},{})", r(lower), r(upper)));
            out.add(&format!("PLUS_MINUS_TOLERANCE({},{})", r(range), r(dimension)));
        }
        if let Some(fit) = &d.fit {
            let letters = !fit.deviation.is_empty() && fit.deviation.len() <= 2 && fit.deviation.chars().all(|c| c.is_ascii_alphabetic());
            let one_case = fit.deviation == fit.deviation.to_ascii_uppercase() || fit.deviation == fit.deviation.to_ascii_lowercase();
            // ISO 286-1 grades: IT01, IT0 and IT1 to IT18.
            let grade = fit.grade == "01" || fit.grade.parse::<u8>().is_ok_and(|g| g <= 18 && fit.grade == g.to_string());
            if !(letters && one_case && grade) {
                return Err(invalid(format!("`{}{}` is not an ISO 286 tolerance class", fit.deviation, fit.grade)));
            }
            let zone = if fit.deviation == fit.deviation.to_ascii_uppercase() { "hole" } else { "shaft" };
            let class = out.add(&format!("LIMITS_AND_FITS({},'{zone}',{},'')", string(&fit.deviation), string(&fit.grade)));
            out.add(&format!("PLUS_MINUS_TOLERANCE({},{})", r(class), r(dimension)));
        }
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
        usages(&mut out, aspect, &t.items)?;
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

    let mut written = String::with_capacity(text.len() + out.text.len());
    written.push_str(&text[..end]);
    written.push_str(&out.text);
    written.push_str(&text[end..]);
    Ok(written)
}

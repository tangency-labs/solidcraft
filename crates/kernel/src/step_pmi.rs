//! The AP242 semantic PMI records a STEP export may carry (datum features, datums, geometric
//! tolerances and dimensions), as `solidcraft-io`'s `step_pmi` decides them from annotations, and
//! the same records as scx's STEP writer takes them ([`scx_step::pmi`]), on the scx ids of the
//! bodies' faces, edges and vertices. scx checks and writes them: every record, or no file.
//! Reading them back is not wired up yet ([`crate::scx::gaps::Gap::StepPmi`]).

#![allow(missing_docs)]

use std::collections::BTreeSet;

use scx_step::pmi as sp;

use crate::body::Body;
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

fn refused(why: impl std::fmt::Display) -> KernelError {
    KernelError::Invalid(format!("STEP PMI: {why}"))
}

/// `pmi` as scx's writer takes it, on the ids of `bodies` (the export's, in its order). Refused
/// where an item is of a body, face, edge or vertex the export does not have; every rule of the
/// records themselves is the writer's.
pub(crate) fn written(pmi: &StepPmi, bodies: &[&Body]) -> Result<sp::Pmi<sp::On>> {
    let items = |items: &[PmiItem]| items.iter().map(|item| on(*item, bodies)).collect::<Result<Vec<_>>>();
    let mut out = sp::Pmi::default();
    for d in &pmi.datums {
        out.datums.push(sp::Datum { letters: d.label.clone(), items: items(&d.items)? });
    }
    for d in &pmi.dimensions {
        let measured = match &d.measured {
            PmiMeasured::Size { size, items: on } => sp::Measured::Size { size: size_of(*size), items: items(on)? },
            PmiMeasured::PatternSize { size, features } => {
                sp::Measured::Pattern { size: size_of(*size), features: features.iter().map(|f| items(f)).collect::<Result<_>>()? }
            }
            PmiMeasured::Distance { from, to } => sp::Measured::Distance { location: sp::Location::Linear, from: items(from)?, to: items(to)? },
            PmiMeasured::Angle { from, to } => sp::Measured::Angle { from: items(from)?, to: items(to)? },
        };
        let limits = match (d.deviations, &d.fit) {
            (None, None) => None,
            (Some([upper, lower]), None) => Some(sp::Limits::Deviations { upper, lower }),
            (None, Some(fit)) => Some(sp::Limits::Fit { deviation: fit.deviation.clone(), grade: fit.grade.clone() }),
            (Some(_), Some(_)) => return Err(refused("a dimension has deviations or a fit, not both")),
        };
        let qualifier = d.qualifier.map(|q| match q {
            PmiQualifier::Theoretical => sp::Qualifier::Theoretical,
            PmiQualifier::Auxiliary => sp::Qualifier::Auxiliary,
        });
        out.dimensions.push(sp::Dimension { limits, qualifier, datum: d.datum.clone(), ..sp::Dimension::new(measured, d.value) });
    }
    for t in &pmi.tolerances {
        out.tolerances.push(sp::Tolerance {
            name: t.name.clone(),
            zone: match t.zone {
                PmiZone::Width => sp::Zone::Width,
                PmiZone::Diameter => sp::Zone::Diameter,
                PmiZone::SphericalDiameter => sp::Zone::SphericalDiameter,
            },
            modifiers: t.material.map(on_tolerance).into_iter().collect(),
            datums: t
                .datums
                .iter()
                .map(|r| sp::DatumRef { modifiers: r.material.map(on_datum).into_iter().collect(), ..sp::DatumRef::new(r.label.clone()) }.into())
                .collect(),
            ..sp::Tolerance::new(kind_of(t.kind), t.value_mm, items(&t.items)?)
        });
    }
    Ok(out)
}

/// `item` on the scx ids of its body.
fn on(item: PmiItem, bodies: &[&Body]) -> Result<sp::On> {
    let of = |body: usize| bodies.get(body).copied().ok_or_else(|| refused(format!("body {body} is not in the export")));
    let (body, item) = match item {
        PmiItem::Face(f) => (f.body, sp::Item::Face(of(f.body)?.face_id(f.face)?)),
        PmiItem::Edge(e) => (e.body, sp::Item::Edge(of(e.body)?.edge_id(e.edge)?)),
        PmiItem::Vertex(v) => (v.body, sp::Item::Vertex(of(v.body)?.vertex_id(v.vertex)?)),
        PmiItem::Centre(f) => (f.body, sp::Item::Centre(of(f.body)?.face_id(f.face)?)),
    };
    Ok(sp::On { body, item })
}

fn on_tolerance(m: PmiMaterial) -> sp::ToleranceModifier {
    match m {
        PmiMaterial::Maximum => sp::ToleranceModifier::MaximumMaterial,
        PmiMaterial::Least => sp::ToleranceModifier::LeastMaterial,
    }
}

fn on_datum(m: PmiMaterial) -> sp::DatumModifier {
    match m {
        PmiMaterial::Maximum => sp::DatumModifier::MaximumMaterial,
        PmiMaterial::Least => sp::DatumModifier::LeastMaterial,
    }
}

fn size_of(s: PmiSize) -> sp::Size {
    match s {
        PmiSize::Diameter => sp::Size::Diameter,
        PmiSize::Radius => sp::Size::Radius,
    }
}

fn kind_of(k: PmiToleranceKind) -> sp::ToleranceKind {
    use sp::ToleranceKind as K;
    match k {
        PmiToleranceKind::Straightness => K::Straightness,
        PmiToleranceKind::Flatness => K::Flatness,
        PmiToleranceKind::Roundness => K::Roundness,
        PmiToleranceKind::Cylindricity => K::Cylindricity,
        PmiToleranceKind::LineProfile => K::LineProfile,
        PmiToleranceKind::SurfaceProfile => K::SurfaceProfile,
        PmiToleranceKind::Parallelism => K::Parallelism,
        PmiToleranceKind::Perpendicularity => K::Perpendicularity,
        PmiToleranceKind::Angularity => K::Angularity,
        PmiToleranceKind::Position => K::Position,
        PmiToleranceKind::Coaxiality => K::Coaxiality,
        PmiToleranceKind::Concentricity => K::Concentricity,
        PmiToleranceKind::Symmetry => K::Symmetry,
        PmiToleranceKind::CircularRunout => K::CircularRunout,
        PmiToleranceKind::TotalRunout => K::TotalRunout,
    }
}

/// The file's own `DATUM` (its entity id) behind each letter of a [`ReadPmi`]: two parts of an
/// assembly may each have a datum A, so the letters alone don't say which one a tolerance names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PmiDatumIds {
    /// The datum each of [`StepPmi::datums`] establishes, in their order; none when the file gives
    /// its datum feature letters but no `DATUM`.
    pub datums: Vec<Option<u64>>,
    /// The datum each of [`StepPmi::dimensions`] establishes, in their order; none for most.
    pub dimensions: Vec<Option<u64>>,
    /// The datums each of [`StepPmi::tolerances`] names, in their order and that of its `datums`.
    pub tolerances: Vec<Vec<u64>>,
    /// Every datum the file ties to a shape aspect of any kind, also one that was left out of
    /// [`StepPmi`]; a tolerance may name a datum that is not here, by its letters alone.
    pub established: BTreeSet<u64>,
}

/// The PMI a STEP file holds, on the imported bodies, and what of it was not read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadPmi {
    /// Items are indices into the bodies given to [`step_read_pmi`] and their records.
    pub pmi: StepPmi,
    /// Which of the file's datums the records of `pmi` establish and name.
    pub datum_ids: PmiDatumIds,
    /// One line for each record left out, saying which and why.
    pub not_read: Vec<String>,
}

/// The semantic PMI of `text`, the STEP file `bodies` were imported from. Refused: scx-step
/// reads them ([`scx_step::pmi::read`]), but an import keeps no edge or vertex of the file to put
/// them on yet ([`crate::scx::gaps::Gap::StepPmi`]).
///
/// # Errors
/// The unported refusal.
pub fn step_read_pmi(text: &str, bodies: &[crate::ImportedBody]) -> crate::Result<ReadPmi> {
    let _ = (text, bodies);
    Err(crate::scx::gaps::unported(
        crate::scx::gaps::Gap::StepPmi,
        "reading AP242 semantic PMI (datums, geometric tolerances, dimensions) from a STEP file",
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::step_out::{ExportBody, StepExport, StepHeader, step_export_bodies_with_pmi};
    use solidcraft_values::Vec3;

    /// A 40 × 30 × 10 block and a Ø10 × 10 pin standing beside it.
    fn bodies() -> [Body; 2] {
        [crate::box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap(), crate::cylinder(Vec3::new(60.0, 15.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap()]
    }

    fn export(bodies: &[Body; 2], pmi: &StepPmi) -> Result<StepExport> {
        let [block, pin] = bodies;
        let list = [ExportBody { name: "Block".into(), body: block, color: None }, ExportBody { name: "Pin".into(), body: pin, color: None }];
        step_export_bodies_with_pmi(&list, &StepHeader::default(), |_, _| String::new(), pmi)
    }

    /// The block's face on `axis` at its low or high end.
    fn end(block: &Body, axis: u8, high: bool) -> PmiFace {
        let sources = block.face_sources().unwrap();
        let is = |s: &Option<crate::FaceSource>| matches!(s, Some(crate::FaceSource::Box { axis: a, high: h, .. }) if *a == axis && *h == high);
        PmiFace { body: 0, face: sources.iter().position(is).unwrap() }
    }

    fn side(pin: &Body) -> PmiFace {
        let round = |f: &usize| matches!(crate::face_surface(pin, *f), Some(crate::FaceSurface::Cylinder { .. }));
        PmiFace { body: 1, face: (0..pin.face_count()).find(round).unwrap() }
    }

    fn dimension(measured: PmiMeasured, value: f64) -> PmiDimension {
        PmiDimension { measured, value, deviations: None, qualifier: None, fit: None, datum: None }
    }

    /// What the file holds, read by scx: one part's records, none left out.
    fn read(text: &str) -> sp::Pmi<sp::FileItem> {
        let mut read = sp::read(&crate::step_in::p21::parse(text).unwrap().exchange);
        assert!(read.skipped.is_empty(), "{:?}", read.skipped);
        assert_eq!(read.parts.len(), 1);
        read.parts.remove(0).pmi
    }

    /// Each field of each record reaches the file on the face it names: a datum, a size that is a
    /// datum too with an ISO 286 class, a basic distance, a reference angle, a pattern with
    /// deviations, a distance from the pin's axis, and a position Ⓜ of a Ø zone to both datums.
    #[test]
    fn every_field_of_a_record_is_written_on_the_items_it_names() {
        let bodies = bodies();
        let [block, pin] = &bodies;
        let (bottom, left, right) = (end(block, 2, false), end(block, 0, false), end(block, 0, true));
        let side = side(pin);
        let face = |f: PmiFace| vec![PmiItem::Face(f)];
        let pmi = StepPmi {
            datums: vec![PmiDatum { label: "A".into(), items: face(bottom) }],
            dimensions: vec![
                PmiDimension {
                    fit: Some(PmiFit { deviation: "h".into(), grade: "7".into() }),
                    datum: Some("B".into()),
                    ..dimension(PmiMeasured::Size { size: PmiSize::Diameter, items: face(side) }, 10.0)
                },
                PmiDimension {
                    qualifier: Some(PmiQualifier::Theoretical),
                    ..dimension(PmiMeasured::Distance { from: face(left), to: face(right) }, 40.0)
                },
                PmiDimension {
                    qualifier: Some(PmiQualifier::Auxiliary),
                    ..dimension(PmiMeasured::Angle { from: face(bottom), to: face(left) }, std::f64::consts::FRAC_PI_2)
                },
                PmiDimension {
                    deviations: Some([0.2, -0.1]),
                    ..dimension(PmiMeasured::PatternSize { size: PmiSize::Radius, features: vec![face(left), face(right)] }, 5.0)
                },
                dimension(PmiMeasured::Distance { from: vec![PmiItem::Centre(side)], to: face(right) }, 20.0),
            ],
            tolerances: vec![PmiTolerance {
                kind: PmiToleranceKind::Position,
                name: "F3".into(),
                value_mm: 0.2,
                zone: PmiZone::Diameter,
                material: Some(PmiMaterial::Maximum),
                datums: vec![
                    PmiDatumRef { label: "A".into(), material: None },
                    PmiDatumRef { label: "B".into(), material: Some(PmiMaterial::Least) },
                ],
                items: face(right),
            }],
        };
        let out = export(&bodies, &pmi).unwrap();
        let id = |f: PmiFace| out.face_ids[f.body][f.face];
        let on = |f: PmiFace| vec![sp::FileItem::Face(id(f))];
        let plain = sp::Dimension::new;
        let linear = |from, to| sp::Measured::Distance { location: sp::Location::Linear, from, to };
        let got = read(&out.text);
        assert_eq!(got.datums, [sp::Datum { letters: "A".into(), items: on(bottom) }]);
        assert_eq!(
            got.dimensions,
            [
                sp::Dimension {
                    limits: Some(sp::Limits::Fit { deviation: "h".into(), grade: "7".into() }),
                    datum: Some("B".into()),
                    ..plain(sp::Measured::Size { size: sp::Size::Diameter, items: on(side) }, 10.0)
                },
                sp::Dimension { qualifier: Some(sp::Qualifier::Theoretical), ..plain(linear(on(left), on(right)), 40.0) },
                sp::Dimension {
                    qualifier: Some(sp::Qualifier::Auxiliary),
                    ..plain(sp::Measured::Angle { from: on(bottom), to: on(left) }, std::f64::consts::FRAC_PI_2)
                },
                sp::Dimension {
                    limits: Some(sp::Limits::Deviations { upper: 0.2, lower: -0.1 }),
                    ..plain(sp::Measured::Pattern { size: sp::Size::Radius, features: vec![on(left), on(right)] }, 5.0)
                },
                plain(linear(vec![sp::FileItem::Centre(id(side))], on(right)), 20.0),
            ]
        );
        assert_eq!(
            got.tolerances,
            [sp::Tolerance {
                name: "F3".into(),
                zone: sp::Zone::Diameter,
                modifiers: vec![sp::ToleranceModifier::MaximumMaterial],
                datums: vec![
                    sp::DatumRef::new("A").into(),
                    sp::DatumRef { modifiers: vec![sp::DatumModifier::LeastMaterial], ..sp::DatumRef::new("B") }.into(),
                ],
                ..sp::Tolerance::new(sp::ToleranceKind::Position, 0.2, on(right))
            }]
        );
        assert_eq!(crate::step_import(&out.text).unwrap().bodies.len(), 2);
    }

    /// Each kind of frame is written as its own entity, with a datum where its kind needs one.
    #[test]
    fn every_kind_of_tolerance_is_written_as_its_entity() {
        use PmiToleranceKind as K;
        let kinds = [
            (K::Straightness, false, "STRAIGHTNESS_TOLERANCE"),
            (K::Flatness, false, "FLATNESS_TOLERANCE"),
            (K::Roundness, false, "ROUNDNESS_TOLERANCE"),
            (K::Cylindricity, false, "CYLINDRICITY_TOLERANCE"),
            (K::LineProfile, false, "LINE_PROFILE_TOLERANCE"),
            (K::SurfaceProfile, false, "SURFACE_PROFILE_TOLERANCE"),
            (K::Position, false, "POSITION_TOLERANCE"),
            (K::Parallelism, true, "PARALLELISM_TOLERANCE"),
            (K::Perpendicularity, true, "PERPENDICULARITY_TOLERANCE"),
            (K::Angularity, true, "ANGULARITY_TOLERANCE"),
            (K::Coaxiality, true, "COAXIALITY_TOLERANCE"),
            (K::Concentricity, true, "CONCENTRICITY_TOLERANCE"),
            (K::Symmetry, true, "SYMMETRY_TOLERANCE"),
            (K::CircularRunout, true, "CIRCULAR_RUNOUT_TOLERANCE"),
            (K::TotalRunout, true, "TOTAL_RUNOUT_TOLERANCE"),
        ];
        let bodies = bodies();
        let [block, _] = &bodies;
        let on = |high| vec![PmiItem::Face(end(block, 2, high))];
        let tolerance = |(kind, needs, entity): (K, bool, &str)| PmiTolerance {
            kind,
            name: entity.into(),
            value_mm: 0.1,
            zone: PmiZone::Width,
            material: None,
            datums: if needs { vec![PmiDatumRef { label: "A".into(), material: None }] } else { Vec::new() },
            items: on(true),
        };
        let pmi = StepPmi {
            datums: vec![PmiDatum { label: "A".into(), items: on(false) }],
            tolerances: kinds.into_iter().map(tolerance).collect(),
            dimensions: Vec::new(),
        };
        let got = read(&export(&bodies, &pmi).unwrap().text);
        // Each is named by the entity it should be.
        assert_eq!(got.tolerances.iter().map(|t| t.kind.entity()).collect::<Vec<_>>(), kinds.map(|k| k.2));
        assert_eq!(got.tolerances.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), kinds.map(|k| k.2));
    }

    /// The file reads back the same whichever AP242 edition it declares, its bodies and its PMI
    /// (#36562; main's `bodies_and_pmi_read_back_the_same_from_every_edition`, the PMI read by scx).
    #[test]
    fn bodies_and_pmi_read_back_the_same_from_every_edition() {
        let bodies = bodies();
        let [block, pin] = &bodies;
        let pmi = StepPmi {
            datums: vec![PmiDatum { label: "A".into(), items: vec![PmiItem::Face(end(block, 2, false))] }],
            tolerances: vec![PmiTolerance {
                kind: PmiToleranceKind::Perpendicularity,
                name: "F1".into(),
                value_mm: 0.1,
                zone: PmiZone::Width,
                material: None,
                datums: vec![PmiDatumRef { label: "A".into(), material: None }],
                items: vec![PmiItem::Face(side(pin))],
            }],
            dimensions: Vec::new(),
        };
        let list = [ExportBody { name: "Block".into(), body: block, color: None }, ExportBody { name: "Pin".into(), body: pin, color: None }];
        let read_as = |edition| {
            let header = StepHeader { edition, ..Default::default() };
            let text = step_export_bodies_with_pmi(&list, &header, |_, _| String::new(), &pmi).unwrap().text;
            let imported = crate::step_import(&text).unwrap();
            assert!(imported.warnings.is_empty(), "{edition:?}: {:?}", imported.warnings);
            let volumes: Vec<f64> = imported.bodies.iter().map(|b| crate::measure(&b.body).unwrap().volume).collect();
            (read(&text), volumes, text)
        };
        let (first, volumes, one) = read_as(crate::Ap242Edition::First);
        assert_eq!((first.datums.len(), first.tolerances.len(), volumes.len()), (1, 1, 2));
        for edition in [crate::Ap242Edition::Third, crate::Ap242Edition::Fourth] {
            let (annotations, sizes, text) = read_as(edition);
            assert_ne!(text, one, "{edition:?} is declared");
            assert_eq!((annotations, sizes), (first.clone(), volumes.clone()), "{edition:?}");
        }
    }

    /// Datums and distances on edges and vertices name the `EDGE_CURVE`s and `VERTEX_POINT`s; a
    /// record scx's writer refuses, or an item no body has, refuses the whole export.
    #[test]
    fn edges_and_vertices_are_named_and_a_record_that_does_not_write_refuses_the_export() {
        let bodies = bodies();
        let edge = |edge| vec![PmiItem::Edge(PmiEdge { body: 0, edge })];
        let vertex = |vertex| vec![PmiItem::Vertex(PmiVertex { body: 0, vertex })];
        let good = StepPmi {
            datums: vec![PmiDatum { label: "A".into(), items: edge(0) }],
            tolerances: Vec::new(),
            dimensions: vec![dimension(PmiMeasured::Distance { from: vertex(0), to: vertex(1) }, 10.0)],
        };
        let got = read(&export(&bodies, &good).unwrap().text);
        assert!(matches!(got.datums[0].items[..], [sp::FileItem::Edge(_)]), "{got:?}");
        assert!(
            matches!(&got.dimensions[0].measured, sp::Measured::Distance { from, to, .. }
                if matches!((&from[..], &to[..]), ([sp::FileItem::Vertex(a)], [sp::FileItem::Vertex(b)]) if a != b)),
            "{got:?}"
        );
        let refused: [(&str, &dyn Fn(&mut StepPmi)); 5] = [
            ("an edge the body does not have", &|p| p.datums[0].items = edge(99)),
            ("a body the export does not have", &|p| p.datums[0].items = vec![PmiItem::Face(PmiFace { body: 2, face: 0 })]),
            ("the letters of another datum", &|p| p.datums.push(p.datums[0].clone())),
            ("a basic dimension with a tolerance", &|p| {
                p.dimensions[0].qualifier = Some(PmiQualifier::Theoretical);
                p.dimensions[0].deviations = Some([0.1, -0.1]);
            }),
            ("deviations and a fit", &|p| {
                p.dimensions[0].fit = Some(PmiFit { deviation: "H".into(), grade: "7".into() });
                p.dimensions[0].deviations = Some([0.1, -0.1]);
            }),
        ];
        for (what, edit) in refused {
            let mut pmi = good.clone();
            edit(&mut pmi);
            assert!(matches!(export(&bodies, &pmi), Err(KernelError::Invalid(_))), "{what}");
        }
    }
}

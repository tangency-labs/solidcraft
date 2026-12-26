//! Holes written as holes: the records of the published AP242 schema that hold a hole's sizes as
//! attributes, the form [`crate::holes`] calls "by attributes".
//!
//! Each [`ExportHole`] becomes a definition with its sizes and its place (`BASIC_ROUND_HOLE`,
//! `COUNTERBORE_HOLE_DEFINITION` with its counterbore as an `EXPLICIT_ROUND_HOLE`, or
//! `COUNTERSINK_HOLE_DEFINITION`), the occurrence of it on the part's shape, and one
//! `ITEM_IDENTIFIED_REPRESENTATION_USAGE` with the set of its faces: later editions allow one for a
//! hole in a representation, so not one for each face. A tolerance is a `TOLERANCE_VALUE` or, for a
//! diameter, a `LIMITS_AND_FITS`; the bottom is a `ROUND_HOLE_BOTTOM_CONDITION`.
//!
//! Two holes never share a definition: the definition has the place, so each hole has its own.
//!
//! A hole is written as it is given, or the whole export is refused ([`ExportError::Hole`]). What
//! an edition has no record for is the caller's to leave out first ([`Ap242Edition::states_hole`],
//! [`Ap242Edition::states_hole_bottom`]).

use std::collections::BTreeMap;

use solidcore_record::step::holes::{BottomKind, ExportHole, HoleBottom, HoleEntry, HoleSize, HoleTolerance};
use solidcore_record::step::protocol::Ap242Edition;

use super::product::ExportError;
use super::{GeomWriter, Writer};
use crate::p21::Param;
use crate::read::any_perpendicular;

/// A face of a part as the file has it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct FaceAt {
    /// Its `ADVANCED_FACE`; 0 when the file has none.
    pub face: u64,
    /// The shape representation it is in, and that one's context.
    pub representation: u64,
    pub context: u64,
}

/// The part whose holes are written.
pub(super) struct Part<'a> {
    /// Its `PRODUCT_DEFINITION_SHAPE`.
    pub shape: u64,
    /// The file's millimetre and its radian.
    pub mm: u64,
    pub rad: u64,
    pub edition: Ap242Edition,
    /// Its faces, by body and record face.
    pub faces: &'a [Vec<FaceAt>],
}

/// Writes `hole` on `part`.
pub(super) fn write(w: &mut Writer, part: &Part, hole: &ExportHole) -> Result<(), ExportError> {
    let refused = |reason: String| ExportError::Hole { name: hole.name.clone(), reason };
    check(part.edition, hole).map_err(refused)?;
    // Its faces, by the representation they are in: a set for each, each face once.
    let mut faces: BTreeMap<(u64, u64), Vec<u64>> = BTreeMap::new();
    for (body, face) in &hole.faces {
        let Some(at) = part.faces.get(*body).and_then(|b| b.get(*face)).filter(|at| at.face != 0 && at.representation != 0) else {
            return Err(refused(format!("face {face} of body {body} is not in the file")));
        };
        let list = faces.entry((at.representation, at.context)).or_default();
        if !list.contains(&at.face) {
            list.push(at.face);
        }
    }
    let Some(&(_, context)) = faces.keys().next() else { return Err(refused("it has no face".into())) };

    let name = || Param::Str(hole.name.clone());
    let none = || Param::Str(String::new());
    let (point, axis) = (hole.placement.point, hole.placement.axis);
    let mut g = GeomWriter::new(w);
    let (origin, z, x) = (g.point(point), g.direction(axis), g.direction(any_perpendicular(axis)));
    // An entity of its own: it is an item of the hole's representation.
    let axes = w.add_distinct("AXIS2_PLACEMENT_3D", &[none(), Param::Ref(origin), Param::Ref(z), Param::Ref(x)]);
    let place = w.add_distinct("SHAPE_REPRESENTATION", &[none(), Param::List(vec![Param::Ref(axes)]), Param::Ref(context)]);

    let [diameter, diameter_tolerance] = size(w, part, &hole.diameter);
    let depth = hole.depth.map_or(Param::Null, |d| length(w, part.mm, d));
    let through = || Param::Enum(if hole.depth.is_none() { "T" } else { "F" }.into());
    let (definition, occurrence) = match &hole.entry {
        HoleEntry::Plain => {
            let p = [name(), none(), depth, Param::Null, diameter, diameter_tolerance, Param::Ref(place), through()];
            (w.add_distinct("BASIC_ROUND_HOLE", &p), "BASIC_ROUND_HOLE_OCCURRENCE")
        }
        HoleEntry::Counterbore { diameter: wide, depth: deep } => {
            let [wide, wide_tolerance] = size(w, part, wide);
            let deep = length(w, part.mm, *deep);
            let step = w.add_distinct("EXPLICIT_ROUND_HOLE", &[name(), none(), deep, Param::Null, wide, wide_tolerance, Param::Ref(place)]);
            let steps = Param::List(vec![Param::Ref(step)]);
            let p = [name(), none(), Param::Ref(place), steps, depth, Param::Null, diameter, diameter_tolerance, through()];
            (w.add_distinct("COUNTERBORE_HOLE_DEFINITION", &p), "COUNTERBORE_HOLE_OCCURRENCE")
        }
        HoleEntry::Countersink { diameter: wide, angle: sides } => {
            let sides = angle(w, part.rad, *sides);
            let [wide, wide_tolerance] = size(w, part, wide);
            let sink = [name(), none(), Param::Ref(place), sides, Param::Null, wide, wide_tolerance];
            let drilled = [depth, Param::Null, diameter, diameter_tolerance, through()];
            let p: Vec<Param> = sink.into_iter().chain(drilled).collect();
            (w.add_distinct("COUNTERSINK_HOLE_DEFINITION", &p), "COUNTERSINK_HOLE_OCCURRENCE")
        }
    };
    if let Some(b) = &hole.bottom {
        let kind = match b.kind {
            BottomKind::Flat => "FLAT",
            BottomKind::FlatWithRadius => "FLAT_WITH_RADIUS",
            BottomKind::FlatWithTaper => "FLAT_WITH_TAPER",
            BottomKind::Spherical => "SPHERICAL",
            BottomKind::Conical => "CONICAL",
        };
        let mm = |w: &mut Writer, v: Option<f64>| v.map_or(Param::Null, |v| length(w, part.mm, v));
        let rad = |w: &mut Writer, v: Option<f64>| v.map_or(Param::Null, |v| angle(w, part.rad, v));
        let (radius, last) = (mm(w, b.radius), mm(w, b.final_diameter));
        let (taper, tip, tip_radius) = (rad(w, b.taper_angle), rad(w, b.tip_angle), mm(w, b.tip_radius));
        w.add_distinct("ROUND_HOLE_BOTTOM_CONDITION", &[Param::Ref(definition), Param::Enum(kind.into()), radius, last, taper, tip, tip_radius]);
    }
    let on_part = w.add_distinct(occurrence, &[name(), none(), Param::Ref(part.shape), Param::Enum("T".into()), Param::Ref(definition)]);
    for ((representation, _), faces) in faces {
        let set = Param::Typed("SET_REPRESENTATION_ITEM".into(), vec![Param::List(faces.into_iter().map(Param::Ref).collect())]);
        w.add_distinct("ITEM_IDENTIFIED_REPRESENTATION_USAGE", &[none(), none(), Param::Ref(on_part), Param::Ref(representation), set]);
    }
    Ok(())
}

/// Whether the edition has the records of `hole` and the schema's rules allow its values.
fn check(edition: Ap242Edition, hole: &ExportHole) -> Result<(), String> {
    if !edition.states_hole(hole.entry.kind()) {
        return Err(format!("AP242 edition {} has no record for it on a design's part", edition.number()));
    }
    let positive = |v: f64, what: &str| if v.is_finite() && v > 0.0 { Ok(()) } else { Err(format!("its {what} is not a size above 0")) };
    let sized = |size: &HoleSize, what: &str| {
        positive(size.value, what)?;
        match size.tolerance {
            Some(HoleTolerance::Deviations { lower, upper }) if !(lower.is_finite() && upper.is_finite() && lower < upper) => {
                Err(format!("the upper deviation of its {what} is not above the lower one"))
            }
            _ => Ok(()),
        }
    };
    sized(&hole.diameter, "diameter")?;
    if let Some(depth) = hole.depth {
        positive(depth, "depth")?;
    }
    match &hole.entry {
        HoleEntry::Plain => {}
        HoleEntry::Counterbore { diameter, depth } => {
            sized(diameter, "counterbore diameter")?;
            positive(*depth, "counterbore depth")?;
        }
        HoleEntry::Countersink { diameter, angle } => {
            sized(diameter, "countersink diameter")?;
            positive(*angle, "countersink angle")?;
        }
    }
    if let HoleEntry::Counterbore { diameter: wide, .. } | HoleEntry::Countersink { diameter: wide, .. } = &hole.entry
        && wide.value <= hole.diameter.value
    {
        return Err("its entry is not wider than the hole".into());
    }
    if let Some(bottom) = &hole.bottom {
        if hole.depth.is_none() {
            return Err("a hole that goes through has no bottom".into());
        }
        if !edition.states_hole_bottom() {
            return Err(format!("AP242 edition {} has no record for its bottom", edition.number()));
        }
        complete(bottom)?;
        for v in [bottom.radius, bottom.final_diameter, bottom.taper_angle, bottom.tip_angle, bottom.tip_radius].into_iter().flatten() {
            positive(v, "bottom")?;
        }
    }
    let axis = hole.placement.axis;
    let length2: f64 = axis.iter().map(|x| x * x).sum();
    if !(hole.placement.point.iter().all(|x| x.is_finite()) && (length2 - 1.0).abs() < 1e-6) {
        return Err("its place is not a point and a unit direction".into());
    }
    Ok(())
}

/// Whether a bottom has the sizes the schema asks of its kind.
fn complete(b: &HoleBottom) -> Result<(), String> {
    let sizes = [b.radius, b.final_diameter, b.taper_angle, b.tip_angle, b.tip_radius];
    let whole = match b.kind {
        BottomKind::Flat => sizes.iter().all(Option::is_none),
        BottomKind::FlatWithRadius | BottomKind::Spherical => b.radius.is_some(),
        BottomKind::FlatWithTaper => b.final_diameter.is_some() && b.taper_angle.is_some(),
        BottomKind::Conical => b.tip_angle.is_some(),
    };
    if whole { Ok(()) } else { Err("its bottom has not the sizes of its kind".into()) }
}

/// A diameter and its tolerance.
fn size(w: &mut Writer, part: &Part, size: &HoleSize) -> [Param; 2] {
    let value = length(w, part.mm, size.value);
    let tolerance = match &size.tolerance {
        None => Param::Null,
        Some(HoleTolerance::Deviations { lower, upper }) => {
            let [lower, upper] =
                [lower, upper].map(|v| w.add("LENGTH_MEASURE_WITH_UNIT", &[measure("LENGTH_MEASURE", *v), Param::Ref(part.mm)])).map(Param::Ref);
            Param::Ref(w.add("TOLERANCE_VALUE", &[lower, upper]))
        }
        Some(HoleTolerance::Fit { form, zone, grade, source }) => {
            let texts = [form, zone, grade, source].map(|t| Param::Str(t.clone()));
            Param::Ref(w.add("LIMITS_AND_FITS", &texts))
        }
    };
    [value, tolerance]
}

fn length(w: &mut Writer, mm: u64, v: f64) -> Param {
    Param::Ref(w.add("POSITIVE_LENGTH_MEASURE_WITH_UNIT", &[measure("POSITIVE_LENGTH_MEASURE", v), Param::Ref(mm)]))
}

fn angle(w: &mut Writer, rad: u64, v: f64) -> Param {
    Param::Ref(w.add("POSITIVE_PLANE_ANGLE_MEASURE_WITH_UNIT", &[measure("POSITIVE_PLANE_ANGLE_MEASURE", v), Param::Ref(rad)]))
}

fn measure(kind: &str, v: f64) -> Param {
    Param::Typed(kind.into(), vec![Param::Real(v)])
}

#[cfg(test)]
mod tests {
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_record::brep::{Brep, Surface};
    use solidcore_record::step::holes::{HoleKind, HolePlacement, StatedHole};

    use super::*;
    use crate::holes::FileHoles;
    use crate::p21::{self, Exchange};
    use crate::write::product::{ExportBody, ExportProduct, Header, bodies_with_holes, products, products_with_holes};

    /// The record of a plate of 40 × 30 × 10 with a hole at `at` from its top (z = 10): a cylinder
    /// of each radius down to each level.
    fn plate(at: [f64; 2], steps: &[(f64, f64)]) -> Brep {
        let mut plate = solidcore_ops::make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap();
        for (radius, bottom) in steps {
            let tool = solidcore_ops::make_cylinder([at[0], at[1], *bottom], *radius, 20.0).unwrap();
            plate = boolean(plate, tool, BooleanOp::Subtract).unwrap().unwrap();
        }
        plate.to_record().unwrap().0
    }

    fn cylinders(record: &Brep) -> Vec<(usize, usize)> {
        record.faces.iter().enumerate().filter(|(_, f)| matches!(f.surface, Surface::Cylinder { .. })).map(|(i, _)| (0, i)).collect()
    }

    fn sized(value: f64, tolerance: Option<HoleTolerance>) -> HoleSize {
        HoleSize { value, tolerance }
    }

    fn h7() -> HoleTolerance {
        HoleTolerance::Fit { form: "H".into(), zone: "hole".into(), grade: "7".into(), source: String::new() }
    }

    fn through(faces: Vec<(usize, usize)>) -> ExportHole {
        ExportHole {
            name: "Hole1".into(),
            entry: HoleEntry::Plain,
            diameter: sized(8.0, Some(h7())),
            depth: None,
            bottom: None,
            placement: HolePlacement { point: [20.0, 15.0, 10.0], axis: [0.0, 0.0, -1.0] },
            faces,
        }
    }

    fn body(record: &Brep) -> ExportBody<'_> {
        ExportBody { name: "Plate".into(), record, color: None, faces: Vec::new(), layer: String::new(), material: None }
    }

    fn header(edition: Ap242Edition) -> Header {
        Header { file_name: "plate.step".into(), edition, ..Header::default() }
    }

    fn written(record: &Brep, edition: Ap242Edition, holes: &[ExportHole]) -> Result<String, ExportError> {
        bodies_with_holes(vec![body(record)], &header(edition), |_, _| String::new(), |_, _| false, holes.to_vec()).map(|w| w.text)
    }

    /// What the reader reads of a written file: each hole, with no complaint of the reader's.
    fn read(text: &str) -> (Exchange, Vec<StatedHole>) {
        let ex = p21::parse(text).unwrap();
        let contexts: Vec<u64> = ex.entities.iter().filter(|(_, e)| e.has("GEOMETRIC_REPRESENTATION_CONTEXT")).map(|(id, _)| *id).collect();
        let FileHoles { holes, not_read } = crate::holes::read(&ex, &mut |_| contexts.clone());
        assert_eq!(not_read, Vec::<String>::new());
        let holes: Vec<StatedHole> = holes.into_iter().map(|(_, h)| h).collect();
        for hole in &holes {
            assert_eq!(hole.findings, vec![], "{}", hole.name);
        }
        (ex, holes)
    }

    /// Each kind of hole reads back as it was given: its sizes, tolerances, bottom, place and faces.
    /// Edition 4 states all of it.
    #[test]
    fn a_hole_reads_back_as_it_was_written() {
        let bore = plate([20.0, 15.0], &[(4.0, -5.0)]);
        let (ex, holes) = read(&written(&bore, Ap242Edition::Fourth, &[through(cylinders(&bore))]).unwrap());
        let [hole] = &holes[..] else { panic!("{holes:?}") };
        assert_eq!((hole.name.as_str(), hole.record.as_str(), hole.kind), ("Hole1", "BASIC_ROUND_HOLE", HoleKind::Simple));
        assert_eq!((hole.diameter.clone(), hole.depth.clone(), hole.through), (Some(sized(8.0, Some(h7()))), None, Some(true)));
        assert_eq!(hole.placement, Some(HolePlacement { point: [20.0, 15.0, 10.0], axis: [0.0, 0.0, -1.0] }));
        assert_eq!(hole.faces.len(), cylinders(&bore).len());
        assert!(hole.faces.iter().all(|f| ex.get(*f).is_some_and(|e| e.name() == "ADVANCED_FACE")));

        // A counterbore ⌀16 × 3 over ⌀8 × 7 deep, conical bottom left to the statement.
        let stepped = plate([20.0, 15.0], &[(4.0, 3.0), (8.0, 7.0)]);
        let tip = HoleBottom {
            kind: BottomKind::Conical,
            radius: None,
            final_diameter: None,
            taper_angle: None,
            tip_angle: Some(118f64.to_radians()),
            tip_radius: None,
        };
        let given = ExportHole {
            entry: HoleEntry::Counterbore { diameter: sized(16.0, Some(HoleTolerance::Deviations { lower: 0.0, upper: 0.2 })), depth: 3.0 },
            diameter: sized(8.0, None),
            depth: Some(7.0),
            bottom: Some(tip.clone()),
            ..through(cylinders(&stepped))
        };
        let (_, holes) = read(&written(&stepped, Ap242Edition::Fourth, std::slice::from_ref(&given)).unwrap());
        let [hole] = &holes[..] else { panic!("{holes:?}") };
        assert_eq!((hole.kind, hole.through, hole.bottom.clone()), (HoleKind::Counterbore, Some(false), Some(tip)));
        assert_eq!((hole.diameter.clone(), hole.depth.clone()), (Some(sized(8.0, None)), Some(sized(7.0, None))));
        let [step] = &hole.steps[..] else { panic!("{hole:?}") };
        assert_eq!(step.diameter, Some(sized(16.0, Some(HoleTolerance::Deviations { lower: 0.0, upper: 0.2 }))));
        assert_eq!(step.depth, Some(sized(3.0, None)));

        // A countersink: the reader compares cylinders alone, so the plain bore stands for it.
        let sink =
            ExportHole { entry: HoleEntry::Countersink { diameter: sized(12.0, None), angle: 90f64.to_radians() }, ..through(cylinders(&bore)) };
        let (_, holes) = read(&written(&bore, Ap242Edition::Fourth, &[sink]).unwrap());
        let [hole] = &holes[..] else { panic!("{holes:?}") };
        let cone = hole.cone.clone().unwrap();
        assert_eq!((hole.kind, cone.diameter, cone.angle), (HoleKind::Countersink, Some(sized(12.0, None)), Some(sized(90f64.to_radians(), None))));
        assert_eq!((hole.diameter.clone(), hole.through), (Some(sized(8.0, Some(h7()))), Some(true)));
    }

    /// Two alike holes keep a definition, a tolerance and faces each, and each part of an assembly
    /// its own holes, written once however often the part is placed.
    #[test]
    fn each_hole_keeps_its_own_tolerance_and_its_part() {
        let record = plate([20.0, 15.0], &[(4.0, -5.0)]);
        // A flat side stands for the second hole's wall: the writer takes the faces it is given.
        let side = record.faces.iter().position(|f| !matches!(f.surface, Surface::Cylinder { .. })).unwrap();
        let wide = HoleTolerance::Deviations { lower: -0.1, upper: 0.1 };
        let other = ExportHole { name: "Hole2".into(), diameter: sized(8.0, Some(wide.clone())), ..through(vec![(0, side)]) };
        let holes = [through(cylinders(&record)), other];
        let product = |name: &str, bodies, children: Vec<(usize, [[f64; 4]; 4], String)>| ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: name.into(),
            bodies,
            children,
        };
        let at = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
        let list = [
            product("Root", vec![], vec![(1, at(0.0), "Plate:1".into()), (1, at(60.0), "Plate:2".into())]),
            product("Plate", vec![body(&record)], vec![]),
        ];
        let edition = header(Ap242Edition::Third);
        let text = products_with_holes(&list, 0, &edition, &[Vec::new(), holes.to_vec()]).unwrap();
        let (_, read) = read(&text);
        let tolerances: Vec<_> = read.iter().map(|h| (h.name.as_str(), h.diameter.clone().unwrap().tolerance)).collect();
        assert_eq!(tolerances, [("Hole1", Some(h7())), ("Hole2", Some(wide))]);
        assert_eq!((text.matches("=BASIC_ROUND_HOLE(").count(), text.matches("=NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count()), (2, 2));
        // Without holes the file is the one written without them, to the byte.
        assert_eq!(products_with_holes(&list, 0, &edition, &[]).unwrap(), products(&list, 0, &edition).unwrap());
    }

    /// What an edition has no record for, and what its rules forbid, is refused with the reason and
    /// never left out or written wrongly.
    #[test]
    fn a_hole_the_edition_cannot_state_is_refused() {
        let record = plate([20.0, 15.0], &[(4.0, -5.0)]);
        let good = through(cylinders(&record));
        let why = |edition, edit: &dyn Fn(&mut ExportHole)| {
            let mut hole = good.clone();
            edit(&mut hole);
            match written(&record, edition, &[hole]) {
                Err(ExportError::Hole { name, reason }) => {
                    assert_eq!(name, "Hole1");
                    reason
                }
                other => panic!("{other:?}"),
            }
        };
        for (edition, says) in [(Ap242Edition::First, "edition 1"), (Ap242Edition::Second, "edition 2")] {
            assert!(why(edition, &|_| ()).contains(says));
        }
        let flat = HoleBottom { kind: BottomKind::Flat, radius: None, final_diameter: None, taper_angle: None, tip_angle: None, tip_radius: None };
        let edits: [(&str, &dyn Fn(&mut ExportHole)); 8] = [
            ("no record for its bottom", &|h| (h.depth, h.bottom) = (Some(4.0), Some(flat.clone()))),
            ("has no bottom", &|h| h.bottom = Some(flat.clone())),
            ("diameter is not a size", &|h| h.diameter.value = f64::NAN),
            ("depth is not a size", &|h| h.depth = Some(0.0)),
            ("not above the lower", &|h| h.diameter.tolerance = Some(HoleTolerance::Deviations { lower: 0.1, upper: 0.1 })),
            ("not wider", &|h| h.entry = HoleEntry::Counterbore { diameter: sized(8.0, None), depth: 2.0 }),
            ("no face", &|h| h.faces.clear()),
            ("is not in the file", &|h| h.faces.push((0, 99))),
        ];
        for (says, edit) in edits {
            let reason = why(Ap242Edition::Third, edit);
            assert!(reason.contains(says), "{says}: {reason}");
        }
        assert!(why(Ap242Edition::Fourth, &|h| h.placement.axis = [0.0, 0.0, 2.0]).contains("unit direction"));
        assert!(
            why(Ap242Edition::Fourth, &|h| (h.depth, h.bottom) = (Some(4.0), Some(HoleBottom { kind: BottomKind::Conical, ..flat.clone() })))
                .contains("sizes of its kind")
        );
    }
}

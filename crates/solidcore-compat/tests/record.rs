// Written for solidcorex. Apache-2.0.
//! The body record mapped from its value tree: the pin's real saved body maps fully (writing
//! the record back gives its tree, bit for bit), every record variant round-trips, every
//! refusal names its field's path, and the record-level half of each of the pin's ten
//! `native.rs` tests (research 81's inventory rows; the value-level halves are in `native.rs`).

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod common;

use common::record_samples::*;
use common::record_writer as w;
use common::{file, same};
use solidcraft_solidcore_compat::record::blend::*;
use solidcraft_solidcore_compat::record::{
    Contact, Curve, Curve2, FaceSource, History, MAX_NEST, Metadata, Paint, RegionContact, Saved,
    Segment, Step, Surface,
};
use solidcraft_solidcore_compat::{Limits, ReadError, RecordCause, RecordError, Value, decode_value, read};
use scx_num::error::ErrorKind;

const ISSUE_17016: &[u8] = include_bytes!("data/issue_17016_six_section_loft_boss.brep");

fn map(v: &Value) -> Result<Saved, RecordError> {
    Saved::from_value(v)
}

fn refused(v: &Value) -> (String, RecordCause) {
    match map(v) {
        Ok(_) => panic!("the tree mapped"),
        Err(e) => (e.path_text(), e.cause),
    }
}

// ---- the real file ------------------------------------------------------------------------

/// The pin's real saved body maps fully: every field of its 16 faces' tree is read into the
/// record (writing the record back gives the tree, bit for bit), and the counts agree.
#[test]
fn the_real_body_maps_and_writes_back_to_its_tree() {
    let tree = decode_value(ISSUE_17016, &Limits::FORMAT).unwrap();
    let saved = read(ISSUE_17016, &Limits::FORMAT).unwrap();
    assert!(same(&w::saved(&saved), &tree));
    let n = |p: &[&str]| get(&tree, p).as_array().unwrap().len();
    assert_eq!(saved.solid.faces.len(), n(&["solid", "faces"]));
    assert_eq!(saved.solid.faces.len(), 16);
    assert_eq!(saved.solid.edges.len(), n(&["solid", "edges"]));
    assert_eq!(saved.solid.vertices.len(), n(&["solid", "vertices"]));
    assert_eq!(saved.solid.shells.len(), n(&["solid", "shells"]));
    assert_eq!(saved.solid.regions.len(), n(&["solid", "regions"]));
    assert!(!saved.solid.regions[0].void);
    let h = saved.metadata.history.as_ref().unwrap();
    assert_eq!(h.faces.len(), 16);
    assert_eq!(h.edges.len(), saved.solid.edges.len());
    // Its face sources are one entry per face, null where there is none.
    let sources = saved.metadata.face_sources.as_ref().unwrap();
    let in_tree = get(&tree, &["metadata", "face_sources"])
        .as_array()
        .unwrap();
    assert_eq!(sources.len(), 16);
    assert_eq!(
        sources.iter().filter(|s| s.is_some()).count(),
        in_tree.iter().filter(|v| !v.is_null()).count()
    );
    assert_eq!(
        saved.runtime.size,
        get(&tree, &["runtime", "size"]).as_f64().unwrap()
    );
}

/// `a_file_is_its_record_number_for_number`: a record written and read back is itself, on the
/// file's bytes too, every variant of every enum in it.
#[test]
fn a_record_is_itself_number_for_number() {
    for s in [point(), saved()] {
        let tree = w::saved(&s);
        assert_eq!(map(&tree).unwrap(), s);
        let bytes = file(&tree);
        assert_eq!(read(&bytes, &Limits::FORMAT).unwrap(), s);
        // And again: the record's tree is the one tree.
        assert!(same(&w::saved(&map(&tree).unwrap()), &tree));
    }
}

/// Each part of the record on its own: the parts the body holds map without the whole.
#[test]
fn each_part_maps_on_its_own() {
    for s in surfaces() {
        assert_eq!(Surface::from_value(&w::surface(&s)).unwrap(), s);
    }
    for c in curves() {
        assert_eq!(Curve::from_value(&w::curve(&c)).unwrap(), c);
    }
    for c in pcurves() {
        assert_eq!(Curve2::from_value(&w::curve2(&c)).unwrap(), c);
    }
    for s in sources() {
        assert_eq!(FaceSource::from_value(&w::face_source(&s)).unwrap(), s);
    }
    for s in segments() {
        assert_eq!(Segment::from_value(&w::segment(&s)).unwrap(), s);
    }
    let rc = RegionContact {
        regions: [1, 4],
        contact: Contact::Edge,
    };
    assert_eq!(
        RegionContact::from_value(&w::region_contact(&rc)).unwrap(),
        rc
    );
    for c in [Contact::Vertex, Contact::Edge, Contact::Face] {
        let v = Value::Text(format!("{c:?}").to_lowercase());
        assert_eq!(Contact::from_value(&v).unwrap(), c);
    }
    let h = metadata(3, 2).history.unwrap();
    assert_eq!(History::from_value(&w::history(&h)).unwrap(), h);
    let m = metadata(3, 2);
    assert_eq!(
        Metadata::from_value(&w::metadata(&m)).unwrap().color,
        m.color
    );
}

// ---- documented optional fields -----------------------------------------------------------

/// The optional fields read as absent when missing or null, and the two with a default say so:
/// `tube_start` is 0 and a chamfer's kind is offsets.
#[test]
fn optional_fields_are_absent_or_null_and_two_default_by_name() {
    let tree = w::saved(&saved());
    // A face's `nurbs` missing or null: absent either way.
    let faces = ["solid", "faces", "1"];
    let a = map(&set(
        &tree,
        &[faces[0], faces[1], faces[2], "nurbs"],
        Value::Null,
    ))
    .unwrap();
    assert!(a.solid.faces[1].nurbs.is_none());
    // Face 6 is the torus written with tube_start 0.5; absent it reads 0.0.
    let no_start = remove(&tree, &["solid", "faces", "6", "surface", "tube_start"]);
    let Surface::Torus { tube_start, .. } = map(&no_start).unwrap().solid.faces[6].surface else {
        panic!()
    };
    assert_eq!(tube_start, 0.0);
    // The chamfer kind: absent is offsets, present reads as written.
    let surf = w::surface(&surfaces()[11]);
    let blend = |v: &Value| Surface::from_value(v).unwrap();
    let path = ["definition", "procedural", "chamfer", "kind"];
    let Surface::Blend { definition } = blend(&remove(&surf, &path)) else {
        panic!()
    };
    let BlendDefinition::Procedural(d) = *definition else {
        panic!()
    };
    assert_eq!(d.chamfer.unwrap().kind, ChamferKindRecord::Offsets);
}

// ---- refusals, with paths -----------------------------------------------------------------

#[test]
fn a_missing_field_is_refused_at_its_object() {
    let tree = w::saved(&saved());
    let t = remove(&tree, &["solid", "faces", "3", "domain"]);
    assert_eq!(
        refused(&t),
        (
            "solid.faces[3]".to_owned(),
            RecordCause::Missing { field: "domain" }
        )
    );
    let t = remove(&tree, &["runtime", "size"]);
    assert_eq!(
        refused(&t),
        ("runtime".to_owned(), RecordCause::Missing { field: "size" })
    );
    let t = remove(&tree, &["solid", "faces", "3", "loops", "0", "kind"]);
    assert_eq!(
        refused(&t),
        (
            "solid.faces[3].loops[0]".to_owned(),
            RecordCause::Missing { field: "kind" }
        )
    );
    // A required field the pin writes as null is still required: `preserve_boundaries`.
    let t = remove(&tree, &["metadata", "preserve_boundaries"]);
    assert!(matches!(refused(&t).1, RecordCause::Missing { .. }));
}

#[test]
fn an_unknown_field_is_refused_at_its_object() {
    let tree = w::saved(&saved());
    for (path, at) in [
        (vec!["zzz"], "<root>"),
        (vec!["solid", "zzz"], "solid"),
        (vec!["solid", "vertices", "1", "zzz"], "solid.vertices[1]"),
        (
            vec![
                "solid",
                "faces",
                "11",
                "surface",
                "definition",
                "procedural",
                "zzz",
            ],
            "solid.faces[11].surface.definition.procedural",
        ),
        (
            vec![
                "solid",
                "faces",
                "12",
                "surface",
                "definition",
                "exact_round",
                "inputs",
                "zzz",
            ],
            "solid.faces[12].surface.definition.exact_round.inputs",
        ),
        (vec!["metadata", "history", "zzz"], "metadata.history"),
    ] {
        let t = set(&tree, &path, Value::Null);
        assert_eq!(
            refused(&t),
            (
                at.to_owned(),
                RecordCause::Unknown {
                    field: "zzz".to_owned()
                }
            ),
            "{path:?}"
        );
    }
}

#[test]
fn a_wrong_kind_of_value_is_refused_at_its_field() {
    use solidcraft_solidcore_compat::record::{Shape, Want};
    let tree = w::saved(&saved());
    let wrong = |p: &[&str], v: Value, want: Want, found: Shape, at: &str| {
        assert_eq!(
            refused(&set(&tree, p, v)),
            (
                at.to_owned(),
                RecordCause::WrongType {
                    expected: want,
                    found
                }
            ),
            "{p:?}"
        );
    };
    // An integer is not a float: solidcore writes every float field as a float.
    wrong(
        &["solid", "tolerance"],
        Value::Unsigned(1),
        Want::Float,
        Shape::Unsigned,
        "solid.tolerance",
    );
    wrong(
        &["solid", "vertices", "0", "point", "2"],
        Value::Negative(-1),
        Want::Float,
        Shape::Negative,
        "solid.vertices[0].point[2]",
    );
    wrong(
        &["solid", "regions", "1", "void"],
        Value::Null,
        Want::Bool,
        Shape::Null,
        "solid.regions[1].void",
    );
    wrong(
        &["solid", "edges", "2", "uses"],
        Value::Text("x".into()),
        Want::Array,
        Shape::Text,
        "solid.edges[2].uses",
    );
    wrong(
        &["solid", "shells", "0", "faces", "0", "face"],
        Value::Float(1.0),
        Want::Unsigned,
        Shape::Float,
        "solid.shells[0].faces[0].face",
    );
    wrong(
        &["solid", "faces", "2", "loops", "0", "edges", "0", "pcurve"],
        Value::Array(vec![]),
        Want::Object,
        Shape::Array,
        "solid.faces[2].loops[0].edges[0].pcurve",
    );
    wrong(
        &["metadata", "color"],
        Value::Text("red".into()),
        Want::Array,
        Shape::Text,
        "metadata.color",
    );
    wrong(
        &["solid", "faces", "3", "loops", "0", "kind"],
        Value::Unsigned(0),
        Want::Text,
        Shape::Unsigned,
        "solid.faces[3].loops[0].kind",
    );
}

#[test]
fn a_fixed_array_of_the_wrong_length_is_refused() {
    let tree = w::saved(&saved());
    for (p, at, found) in [
        (
            &["solid", "vertices", "0", "point"][..],
            "solid.vertices[0].point",
            2,
        ),
        (
            &["solid", "faces", "0", "domain"],
            "solid.faces[0].domain",
            1,
        ),
        (
            &["solid", "edges", "0", "vertices"],
            "solid.edges[0].vertices",
            3,
        ),
        (
            &["solid", "edges", "6", "curve", "surfaces"],
            "solid.edges[6].curve.surfaces",
            1,
        ),
        (
            &["solid", "faces", "10", "surface", "matrix", "3"],
            "solid.faces[10].surface.matrix[3]",
            3,
        ),
        (&["metadata", "color"], "metadata.color", 4),
        (&["runtime", "coarse_missing"], "runtime.coarse_missing", 3),
    ] {
        let old = get(&tree, p).as_array().unwrap().to_vec();
        let mut new = old.clone();
        new.truncate(found.min(old.len()));
        while new.len() < found {
            new.push(old[0].clone());
        }
        let (path, cause) = refused(&set(&tree, p, Value::Array(new)));
        assert_eq!(path, at);
        assert!(
            matches!(cause, RecordCause::Length { found: n, .. } if n == found),
            "{p:?}: {cause:?}"
        );
    }
}

#[test]
fn integers_and_f32s_that_do_not_fit_are_refused() {
    let tree = w::saved(&saved());
    let (path, cause) = refused(&set(
        &tree,
        &["solid", "edges", "0", "vertices", "1"],
        Value::Unsigned(1 << 32),
    ));
    assert_eq!(path, "solid.edges[0].vertices[1]");
    assert_eq!(cause, RecordCause::OutOfRange { what: "u32" });
    // u32::MAX fits.
    assert!(
        map(&set(
            &tree,
            &["solid", "regions", "1", "shells", "0"],
            Value::Unsigned(u64::from(u32::MAX))
        ))
        .is_ok()
    );
    let boxes = sources()
        .iter()
        .position(|s| matches!(s, FaceSource::BoxFace { .. }))
        .unwrap();
    let (path, cause) = refused(&set(
        &tree,
        &["metadata", "face_sources", &boxes.to_string(), "axis"],
        Value::Unsigned(256),
    ));
    assert_eq!(path, format!("metadata.face_sources[{boxes}].axis"));
    assert_eq!(cause, RecordCause::OutOfRange { what: "u8" });
    // 0.1 is not an f32; the f32 nearest it, widened, is.
    let (path, cause) = refused(&set(&tree, &["metadata", "color", "1"], Value::Float(0.1)));
    assert_eq!(path, "metadata.color[1]");
    assert_eq!(cause, RecordCause::OutOfRange { what: "f32" });
    let ok = set(
        &tree,
        &["metadata", "color", "1"],
        Value::Float(f64::from(0.1f32)),
    );
    assert_eq!(map(&ok).unwrap().metadata.color.unwrap()[1], 0.1f32);
}

#[test]
fn an_unknown_variant_is_refused_at_its_name() {
    let tree = w::saved(&saved());
    let kind = |p: &[&str], name: &str, at: &str| {
        assert_eq!(
            refused(&set(&tree, p, Value::Text(name.into()))),
            (
                at.to_owned(),
                RecordCause::UnknownVariant {
                    found: name.to_owned()
                }
            ),
            "{p:?}"
        );
    };
    kind(
        &["solid", "faces", "0", "surface", "kind"],
        "wedge",
        "solid.faces[0].surface.kind",
    );
    kind(
        &["solid", "edges", "0", "curve", "kind"],
        "Line",
        "solid.edges[0].curve.kind",
    );
    kind(
        &["solid", "shells", "1", "kind"],
        "vertex2",
        "solid.shells[1].kind",
    );
    kind(
        &["metadata", "face_sources", "0", "kind"],
        "box",
        "metadata.face_sources[0].kind",
    );
    kind(
        &["metadata", "history", "faces", "0", "change"],
        "Kept",
        "metadata.history.faces[0].change",
    );
    // The enums of a blend are spelled as serde spells them, so `procedural` and `Nurbs` differ
    // in case; a variant in the other's case is refused.
    kind(
        &[
            "solid",
            "faces",
            "11",
            "surface",
            "definition",
            "procedural",
            "supports",
            "0",
            "Nurbs",
            "kind",
        ],
        "free",
        "solid.faces[11].surface.definition.procedural.supports[0].Nurbs.kind",
    );
    // An externally tagged variant of two entries, or none, is not a variant.
    let two = Value::Object(
        solidcraft_solidcore_compat::Object::new(vec![
            ("exact_round".to_owned(), Value::Null),
            ("procedural".to_owned(), Value::Null),
        ])
        .unwrap(),
    );
    let (path, cause) = refused(&set(
        &tree,
        &["solid", "faces", "11", "surface", "definition"],
        two,
    ));
    assert_eq!(path, "solid.faces[11].surface.definition");
    assert_eq!(cause, RecordCause::VariantShape { entries: 2 });
}

#[test]
fn versions_other_than_those_read_are_unsupported() {
    let tree = w::saved(&saved());
    for found in [3, 6] {
        let e = map(&set(&tree, &["solid", "version"], Value::Unsigned(found))).unwrap_err();
        assert_eq!(e.path_text(), "solid.version");
        assert_eq!(
            e.cause,
            RecordCause::Version {
                what: "solid",
                found,
                oldest: 4,
                newest: 5
            }
        );
        assert_eq!(e.kind(), ErrorKind::Unsupported);
    }
    let e = map(&set(&tree, &["metadata", "version"], Value::Unsigned(2))).unwrap_err();
    assert_eq!(e.path_text(), "metadata.version");
    assert_eq!(e.name(), "version");
}

#[test]
fn geometry_nested_past_the_cap_is_refused_not_followed() {
    // A planar shell's source chain, `MAX_NEST + 5` deep.
    let seg = w::segment(&segments().remove(0));
    let leaf = w::obj(vec![
        ("kind", w::t("extrusion_side")),
        ("segment", seg),
        ("plane", Value::Null),
        ("coalesced", w::b(false)),
    ]);
    let chain = |n: usize| {
        (0..n).fold(leaf.clone(), |inner, _| {
            w::obj(vec![
                ("kind", w::t("planar_shell")),
                ("producer", Value::Null),
                ("source", inner),
                ("inner", w::b(false)),
                ("plane", w::frame(&frame())),
            ])
        })
    };
    assert!(FaceSource::from_value(&chain(MAX_NEST - 1)).is_ok());
    let e = FaceSource::from_value(&chain(MAX_NEST + 5)).unwrap_err();
    assert_eq!(e.cause, RecordCause::TooDeep { limit: MAX_NEST });
    assert_eq!(e.kind(), ErrorKind::Exhausted);
    assert!(e.path.len() > MAX_NEST);
}

#[test]
fn a_float_built_past_the_value_reader_is_still_refused() {
    let tree = w::saved(&saved());
    for x in [f64::NAN, f64::INFINITY, 2e12] {
        let (path, cause) = refused(&set(&tree, &["solid", "tolerance"], Value::Float(x)));
        assert_eq!(path, "solid.tolerance");
        assert_eq!(cause, RecordCause::NonFinite);
    }
}

// ---- the record-level halves of the pin's ten tests ---------------------------------------

/// `existing_errors_precede_nonfinite_metadata`: the record is read in schema order (solid,
/// then metadata, then runtime), so a fault in the body is reported before one in the
/// metadata.
#[test]
fn the_body_is_refused_before_the_metadata() {
    let tree = w::saved(&saved());
    let both = set(
        &set(
            &tree,
            &["metadata", "boundaries"],
            Value::Array(vec![Value::Array(vec![Value::Array(vec![
                Value::Float(
                    f64::NAN
                );
                3
            ])])]),
        ),
        &["solid", "tolerance"],
        Value::Null,
    );
    assert_eq!(refused(&both).0, "solid.tolerance");
    // Fields are read first, in schema order; the rules that tie the metadata to the body run
    // after, so a field that does not read is reported before a rule that is broken.
    let read_then_rule = set(
        &set(&tree, &["metadata", "color"], w::fs(&[2.0, 0.0, 0.0])),
        &["runtime", "size"],
        Value::Null,
    );
    assert_eq!(refused(&read_then_rule).0, "runtime.size");
}

/// `finite_writer_limits_and_empty_metadata`: a body with no metadata at all (every option
/// null, nothing listed) maps; empty lists map.
#[test]
fn empty_metadata_and_empty_lists_map() {
    let s = point();
    let tree = w::saved(&s);
    assert_eq!(map(&tree).unwrap(), s);
    let mut v = s;
    v.solid.faces = vec![];
    v.metadata.boundaries = Some(vec![]);
    v.metadata.face_sources = Some(vec![]);
    v.metadata.history = Some(History {
        operands: 0,
        faces: vec![],
        edges: vec![],
    });
    v.metadata.paint = Some(Paint {
        opacity: 1.0,
        faces: vec![],
    });
    assert_eq!(map(&w::saved(&v)).unwrap(), v);
}

/// `metadata_that_disagrees_with_its_record_is_refused`: the counts that tie the metadata to
/// the body.
#[test]
fn metadata_that_disagrees_with_its_body_is_refused() {
    let s = saved();
    let (faces, edges) = (s.solid.faces.len(), s.solid.edges.len());
    let inconsistent = |s: &Saved, at: &str| {
        let e = map(&w::saved(s)).unwrap_err();
        assert_eq!(e.path_text(), at);
        assert!(matches!(e.cause, RecordCause::Inconsistent { .. }), "{e:?}");
        assert_eq!(e.kind(), ErrorKind::Refused);
    };
    let mut t = s.clone();
    t.metadata.face_sources.as_mut().unwrap().pop();
    inconsistent(&t, "metadata.face_sources");
    let mut t = s.clone();
    t.metadata.history.as_mut().unwrap().faces.pop();
    inconsistent(&t, "metadata.history.faces");
    let mut t = s.clone();
    t.metadata.history.as_mut().unwrap().edges.pop();
    inconsistent(&t, "metadata.history.edges");
    let mut t = s.clone();
    t.metadata.history.as_mut().unwrap().operands = 1_000_001;
    inconsistent(&t, "metadata.history.operands");
    let mut t = s.clone();
    t.metadata.history.as_mut().unwrap().edges[1].faces[1] = faces as u32;
    inconsistent(&t, "metadata.history.edges[1].faces[1]");
    let mut t = s.clone();
    t.metadata.paint.as_mut().unwrap().faces[0].face = faces as u32;
    inconsistent(&t, "metadata.paint.faces[0].face");
    let mut t = s.clone();
    t.metadata.paint.as_mut().unwrap().opacity = 1.5;
    inconsistent(&t, "metadata.paint.opacity");
    let mut t = s.clone();
    t.metadata.paint.as_mut().unwrap().faces[0].color[2] = -0.5;
    inconsistent(&t, "metadata.paint.faces[0].color");
    let mut t = s.clone();
    t.metadata.paint.as_mut().unwrap().faces[0].opacity = 2.0;
    inconsistent(&t, "metadata.paint.faces[0].opacity");
    let mut t = s.clone();
    t.metadata.color = Some([0.0, 1.5, 0.0]);
    inconsistent(&t, "metadata.color");
    // The limits themselves are within the rules.
    let mut t = s;
    t.metadata.history.as_mut().unwrap().operands = 1_000_000;
    t.metadata.paint.as_mut().unwrap().faces[0].face = faces as u32 - 1;
    t.metadata.history.as_mut().unwrap().edges[0].faces = vec![faces as u32 - 1];
    t.metadata.color = Some([0.0, 1.0, 0.0]);
    assert!(map(&w::saved(&t)).is_ok());
    let _ = edges;
}

/// `nonfinite_boundary_is_refused` and `nonfinite_metadata_fields_are_refused`: a number that
/// is not finite is refused in a boundary, a paint, a sketch segment and a coarse count, each at
/// its own path.
#[test]
fn nonfinite_metadata_is_refused_at_its_field() {
    let tree = w::saved(&saved());
    let nan = || Value::Float(f64::NAN);
    let seg = sources()
        .iter()
        .position(|s| matches!(s, FaceSource::ExtrusionCap { .. }))
        .unwrap()
        .to_string();
    for (p, at) in [
        (
            vec!["metadata", "boundaries", "0", "1", "2"],
            "metadata.boundaries[0][1][2]",
        ),
        (
            vec!["metadata", "paint", "opacity"],
            "metadata.paint.opacity",
        ),
        (
            vec!["metadata", "paint", "faces", "0", "color", "0"],
            "metadata.paint.faces[0].color[0]",
        ),
        (
            vec![
                "metadata",
                "face_sources",
                &seg,
                "region",
                "outer",
                "1",
                "radius",
            ],
            &format!("metadata.face_sources[{seg}].region.outer[1].radius"),
        ),
        (
            vec!["metadata", "face_sources", &seg, "plane", "origin", "0"],
            &format!("metadata.face_sources[{seg}].plane.origin[0]"),
        ),
        (
            vec!["runtime", "coarse_missing", "0"],
            "runtime.coarse_missing[0]",
        ),
        (vec!["runtime", "size"], "runtime.size"),
    ] {
        let (path, cause) = refused(&set(&tree, &p, nan()));
        assert_eq!(path, at);
        assert_eq!(cause, RecordCause::NonFinite, "{p:?}");
    }
}

/// `runtime_size_negative_file_refused`: a negative size is refused, zero is not.
#[test]
fn a_negative_size_is_refused() {
    let mut s = point();
    s.runtime.size = -1.0;
    let e = map(&w::saved(&s)).unwrap_err();
    assert_eq!(e.path_text(), "runtime.size");
    assert!(matches!(e.cause, RecordCause::Inconsistent { .. }));
    s.runtime.size = -0.0;
    assert!(map(&w::saved(&s)).is_ok());
}

/// `runtime_size_valid_bits_and_bytes_roundtrip`: a size's bits come back through a file, for
/// zero, the smallest subnormal, an ordinary size and the largest the format holds.
#[test]
fn a_size_keeps_its_bits_through_a_file() {
    for size in [0.0, f64::from_bits(1), 2.5, 1.0 / 3.0, 1e12] {
        let mut s = point();
        s.runtime.size = size;
        s.runtime.coarse_missing = Some((-size, u64::MAX));
        let back = read(&file(&w::saved(&s)), &Limits::FORMAT).unwrap();
        assert_eq!(back.runtime.size.to_bits(), size.to_bits());
        assert_eq!(back, s);
    }
}

/// `source_variants_and_finite_bytes`: every kind of face source round-trips through a file's
/// bytes, and a NaN in each variant's own numbers is refused where it sits.
#[test]
fn every_face_source_round_trips_and_refuses_a_nan() {
    let all = sources();
    let mut s = saved();
    s.metadata.face_sources = Some(
        all.iter()
            .cloned()
            .map(Some)
            .chain(std::iter::repeat(None))
            .take(s.solid.faces.len())
            .collect(),
    );
    let tree = w::saved(&s);
    assert_eq!(read(&file(&tree), &Limits::FORMAT).unwrap(), s);
    for (i, src) in all.iter().enumerate() {
        let leaf = |p: &[&str]| {
            let mut path = vec![
                "metadata".to_owned(),
                "face_sources".to_owned(),
                i.to_string(),
            ];
            path.extend(p.iter().map(|x| (*x).to_owned()));
            path
        };
        let nan_path: Vec<&str> = match src {
            FaceSource::ExtrusionSide { .. } => vec!["segment", "end", "1"],
            FaceSource::CertifiedExtrusionSide { .. } | FaceSource::Imported { .. } => continue,
            FaceSource::ExtrusionCap { .. } => vec!["plane", "x_axis", "2"],
            FaceSource::CertifiedExtrusionCap { .. } => vec!["plane", "y_axis", "0"],
            FaceSource::CylinderCap { .. } => vec!["plane", "origin", "1"],
            FaceSource::BoxFace { .. } => vec!["plane", "origin", "2"],
            FaceSource::PlanarShell { .. } => vec!["plane", "origin", "0"],
        };
        let full = leaf(&nan_path);
        let full: Vec<&str> = full.iter().map(String::as_str).collect();
        let (path, cause) = refused(&set(&tree, &full, Value::Float(f64::INFINITY)));
        assert_eq!(
            path,
            full.join(".")
                .replace(".0", "[0]")
                .replace(".1", "[1]")
                .replace(".2", "[2]")
                .replace(&format!(".{i}"), &format!("[{i}]"))
        );
        assert_eq!(cause, RecordCause::NonFinite);
    }
}

/// A body file whose bytes are not a value tree is a decode error with a byte offset; one
/// whose tree is not a record is a record error with a path.
#[test]
fn open_reports_bytes_or_path() {
    let e = read(b"SCBREP04xxxx", &Limits::FORMAT).unwrap_err();
    assert!(matches!(e, ReadError::Decode(_)));
    assert_eq!(e.kind(), ErrorKind::Unsupported);
    let e = read(&file(&Value::Array(vec![])), &Limits::FORMAT).unwrap_err();
    let ReadError::Record(r) = &e else { panic!() };
    assert_eq!(r.path_text(), "<root>");
    assert_eq!(e.name(), "wrong_type");
    assert_eq!(r.to_string(), "body record refused at <root>");
    let _ = Step::Item(0);
}

/// Schema 5 adds only the offset definitions (pin record `VERSION` 5): a schema-5 body without
/// them reads as the same body at schema 4. Both offsets are read (the samples' round trip); one
/// that is not an object, is missing a field or has one the schema does not name is refused
/// there.
#[test]
fn schema_5_reads_as_4_and_names_its_offset_definitions() {
    let tree = w::saved(&saved());
    // Without its offsets the sample reads alike at either schema.
    let mut plain = saved();
    for f in &mut plain.solid.faces {
        if matches!(&f.surface, Surface::Blend { definition }
            if matches!(definition.as_ref(), BlendDefinition::Offset(_) | BlendDefinition::BlendOffset(_)))
        {
            f.surface = Surface::Plane {
                origin: [0.0; 3],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            };
        }
    }
    assert!(!w::has_offset(&plain.solid));
    let plain = w::saved(&plain);
    let four = map(&set(&plain, &["solid", "version"], Value::Unsigned(4))).unwrap();
    let five = map(&set(&plain, &["solid", "version"], Value::Unsigned(5))).unwrap();
    assert_eq!(four, five);
    // With them, schema 4 is refused by name at the first offset's face (the pin's gate).
    let first = |offset: fn(&BlendDefinition) -> bool| {
        saved()
            .solid
            .faces
            .iter()
            .position(|f| matches!(&f.surface, Surface::Blend { definition } if offset(definition)))
            .unwrap()
    };
    let offset = first(|d| matches!(d, BlendDefinition::Offset(_)));
    let blend_offset = first(|d| matches!(d, BlendDefinition::BlendOffset(_)));
    assert!(offset < blend_offset);
    let e = map(&set(&tree, &["solid", "version"], Value::Unsigned(4))).unwrap_err();
    assert_eq!(e.path_text(), format!("solid.faces[{offset}].surface"));
    assert_eq!(e.cause.to_string(), "an offset needs record version 5");
    assert_eq!(e.kind(), ErrorKind::Refused);
    let mut only_blend = saved();
    only_blend.solid.faces[offset].surface = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let e = map(&set(
        &w::saved(&only_blend),
        &["solid", "version"],
        Value::Unsigned(4),
    ))
    .unwrap_err();
    assert_eq!(
        e.path_text(),
        format!("solid.faces[{blend_offset}].surface")
    );
    assert_eq!(
        e.cause.to_string(),
        "an offset of a blend by its definition needs record version 5"
    );
    map(&tree).unwrap();
    let five = set(&tree, &["solid", "version"], Value::Unsigned(5));
    let refused = |what: &str, v: Value| {
        let def = Value::Object(solidcraft_solidcore_compat::Object::new(vec![(what.to_owned(), v)]).unwrap());
        map(&set(
            &five,
            &["solid", "faces", "11", "surface", "definition"],
            def,
        ))
        .unwrap_err()
    };
    let e = refused("blend_offset", Value::Null);
    assert_eq!(
        e.path_text(),
        "solid.faces[11].surface.definition.blend_offset"
    );
    assert_eq!(e.kind(), ErrorKind::Refused);

    let e = refused("offset", Value::Null);
    assert_eq!(e.path_text(), "solid.faces[11].surface.definition.offset");
    assert_eq!(e.kind(), ErrorKind::Refused);
    let unknown = solidcraft_solidcore_compat::Object::new(vec![("way".to_owned(), Value::Null)]).unwrap();
    let e = refused("offset", Value::Object(unknown));
    assert_eq!(e.kind(), ErrorKind::Refused);
}

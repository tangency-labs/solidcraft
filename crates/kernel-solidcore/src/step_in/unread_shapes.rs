//! Shapes a STEP file holds in a way the reader does not know: solids given by how they are made
//! (a block, a swept profile, a Boolean tree) instead of by their faces, volumes for analysis, and
//! surfaces of the kinds it refuses that no face lies on. The import names them, so a missing solid
//! does not go unnoticed.
//!
//! A tree counts as one solid, whatever it is made of. Only references are followed, each record
//! once and without recursion, so a deep tree and one that contains itself both come to an end.

use std::collections::{BTreeMap, HashSet};

use super::NotUsedKind;
use super::p21::{Entity, Exchange, Param};

/// How a shape is given, in the order a message lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Shape {
    /// Solids joined, cut or intersected.
    Boolean,
    /// A profile or a disk moved along a line, round an axis or along a curve.
    Swept,
    /// A block, a cylinder and the like, by their dimensions.
    Basic,
    /// A copy of another solid.
    Copy,
    /// All that lies on one side of a surface.
    HalfSpace,
    /// A volume with parameters of its own, for analysis.
    Volume,
    /// A surface bounded by curves on it.
    BoundedSurface,
    /// A surface put together from patches.
    CompositeSurface,
    /// A spline surface refined in places.
    RefinedSurface,
}

/// The records of each. In a complex instance the first of its records that is here counts.
const SHAPES: &[(Shape, &[&str])] = &[
    (Shape::Boolean, &["BOOLEAN_RESULT", CSG_SOLID]),
    (
        Shape::Swept,
        &[
            "EXTRUDED_AREA_SOLID",
            "EXTRUDED_FACE_SOLID",
            "EXTRUDED_FACE_SOLID_WITH_DRAFT_ANGLE",
            "EXTRUDED_FACE_SOLID_WITH_MULTIPLE_DRAFT_ANGLES",
            "EXTRUDED_FACE_SOLID_WITH_TRIM_CONDITIONS",
            "REVOLVED_AREA_SOLID",
            "REVOLVED_FACE_SOLID",
            "REVOLVED_FACE_SOLID_WITH_TRIM_CONDITIONS",
            "RULED_SURFACE_SWEPT_AREA_SOLID",
            "SURFACE_CURVE_SWEPT_AREA_SOLID",
            "SWEPT_AREA_SOLID",
            "SWEPT_DISK_SOLID",
            "SWEPT_FACE_SOLID",
        ],
    ),
    (
        Shape::Basic,
        &[
            "BLOCK",
            "CONVEX_HEXAHEDRON",
            "CYCLIDE_SEGMENT_SOLID",
            "ECCENTRIC_CONE",
            "ELLIPSOID",
            "FACETED_PRIMITIVE",
            "RECTANGULAR_PYRAMID",
            "RIGHT_ANGULAR_WEDGE",
            "RIGHT_CIRCULAR_CONE",
            "RIGHT_CIRCULAR_CYLINDER",
            "SPHERE",
            "TETRAHEDRON",
            "TORUS",
        ],
    ),
    (Shape::Copy, &["SOLID_REPLICA"]),
    (Shape::HalfSpace, &["BOXED_HALF_SPACE", "HALF_SPACE_SOLID"]),
    (
        Shape::Volume,
        &[
            "BEZIER_VOLUME",
            "BLOCK_VOLUME",
            "B_SPLINE_VOLUME",
            "B_SPLINE_VOLUME_WITH_KNOTS",
            "CYLINDRICAL_VOLUME",
            "ECCENTRIC_CONICAL_VOLUME",
            "ELLIPSOID_VOLUME",
            "HEXAHEDRON_VOLUME",
            "LOCALLY_REFINED_SPLINE_VOLUME",
            "PYRAMID_VOLUME",
            "QUASI_UNIFORM_VOLUME",
            "RATIONAL_B_SPLINE_VOLUME",
            "RATIONAL_LOCALLY_REFINED_SPLINE_VOLUME",
            "SPHERICAL_VOLUME",
            "TETRAHEDRON_VOLUME",
            "TOROIDAL_VOLUME",
            "UNIFORM_VOLUME",
            "VOLUME",
            "WEDGE_VOLUME",
        ],
    ),
    (Shape::BoundedSurface, &["CURVE_BOUNDED_SURFACE"]),
    (Shape::CompositeSurface, &["RECTANGULAR_COMPOSITE_SURFACE"]),
    (Shape::RefinedSurface, &["LOCALLY_REFINED_SPLINE_SURFACE", "RATIONAL_LOCALLY_REFINED_SPLINE_SURFACE"]),
];

/// The record that makes a solid of a Boolean tree or of a basic shape.
const CSG_SOLID: &str = "CSG_SOLID";

/// Records that stand between a shape and what it is made of: a patch of a composite surface, and
/// a surface that is another one trimmed, offset or copied.
const BETWEEN: &[&str] = &["OFFSET_SURFACE", "RECTANGULAR_TRIMMED_SURFACE", "SURFACE_PATCH", "SURFACE_REPLICA"];

/// Faces: one on a surface that can't be read has a warning of its own.
const FACES: &[&str] = &["ADVANCED_FACE", "FACE_SURFACE"];

/// Construction histories: their steps made a result that the file has too.
const HISTORIES: &[&str] = &["PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE", "PROCEDURAL_SOLID_REPRESENTATION_SEQUENCE"];

impl Shape {
    /// The kind of information it is listed as.
    pub(super) fn kind(self) -> NotUsedKind {
        match self {
            Shape::Boolean | Shape::Swept | Shape::Basic | Shape::Copy | Shape::HalfSpace => NotUsedKind::ConstructedSolid,
            Shape::Volume => NotUsedKind::AnalysisVolume,
            Shape::BoundedSurface | Shape::CompositeSurface | Shape::RefinedSurface => NotUsedKind::UnsupportedSurface,
        }
    }

    /// `count` of them in words.
    fn said(self, count: usize) -> String {
        let (one, more) = match self {
            Shape::Boolean => ("solid given as a Boolean tree", "solids given as Boolean trees"),
            Shape::Swept => ("solid given as a swept profile", "solids given as swept profiles"),
            Shape::Basic => ("solid given as a basic shape", "solids given as basic shapes"),
            Shape::Copy => ("solid given as a copy", "solids given as copies"),
            Shape::HalfSpace => ("half space", "half spaces"),
            Shape::Volume => ("volume for analysis", "volumes for analysis"),
            Shape::BoundedSurface => ("surface bounded by curves", "surfaces bounded by curves"),
            Shape::CompositeSurface => ("surface put together from patches", "surfaces put together from patches"),
            Shape::RefinedSurface => ("locally refined spline surface", "locally refined spline surfaces"),
        };
        format!("{count} {}", if count == 1 { one } else { more })
    }
}

/// How a record called `name` gives a shape, when it does.
pub(super) fn shape_of(name: &str) -> Option<Shape> {
    SHAPES.iter().find(|(_, names)| names.contains(&name)).map(|(shape, _)| *shape)
}

/// The shape `e` gives, and the record that says so.
fn given(e: &Entity) -> Option<(Shape, &str)> {
    e.records.iter().find_map(|r| Some((shape_of(&r.name)?, r.name.as_str())))
}

/// Calls `found` with every entity that `e` refers to.
fn refers_to(e: &Entity, mut found: impl FnMut(u64)) {
    let mut left: Vec<&Param> = e.records.iter().flat_map(|r| &r.params).collect();
    while let Some(param) = left.pop() {
        match param {
            Param::Ref(id) => found(*id),
            Param::List(items) | Param::Typed(_, items) => left.extend(items),
            _ => {}
        }
    }
}

/// Whether `e` is one of `names`.
fn is_one_of(e: &Entity, names: &[&str]) -> bool {
    e.records.iter().any(|r| names.contains(&r.name.as_str()))
}

/// Follows `left` through the shapes they are made of, and adds each to `seen`.
fn follow(ex: &Exchange, mut left: Vec<u64>, seen: &mut HashSet<u64>) {
    while let Some(e) = left.pop().and_then(|id| ex.get(id)) {
        refers_to(e, |id| {
            if ex.get(id).is_some_and(|made_of| given(made_of).is_some() || is_one_of(made_of, BETWEEN)) && seen.insert(id) {
                left.push(id);
            }
        });
    }
}

/// Each shape of `ex` that the reader can't read, with the record that says most about it. What a
/// solid or a surface is made of is part of it and not listed again.
pub(super) fn find(ex: &Exchange) -> Vec<(Shape, &str)> {
    let mut shapes: BTreeMap<u64, (Shape, &str)> = BTreeMap::new();
    let (mut faces, mut histories, mut listed) = (Vec::new(), Vec::new(), HashSet::new());
    for (&id, e) in &ex.entities {
        if let Some(shape) = given(e) {
            shapes.insert(id, shape);
        } else if is_one_of(e, FACES) {
            faces.push(id);
        } else if is_one_of(e, HISTORIES) {
            histories.push(id);
        } else if e.name().ends_with("REPRESENTATION") {
            let items = e.record("REPRESENTATION").unwrap_or(e.params()).get(1);
            listed.extend(items.and_then(Param::as_list).into_iter().flatten().filter_map(Param::as_ref_id));
        }
    }
    let mut seen = HashSet::new();
    follow(ex, faces, &mut seen);
    // One that a representation lists counts, also when a copy or a later step is made of it. A
    // basic shape and a Boolean result are solids only by the solid made of them.
    let mut found: Vec<u64> = shapes
        .iter()
        .filter(|(id, (shape, name))| listed.contains(id) && !matches!(shape, Shape::Basic | Shape::HalfSpace) && *name != "BOOLEAN_RESULT")
        .map(|(id, _)| *id)
        .filter(|id| !seen.contains(id))
        .collect();
    seen.extend(&found);
    follow(ex, found.iter().copied().chain(histories).collect(), &mut seen);
    // Of the rest, each that no other one is made of, and one of each ring. Walking from every shape
    // not reached yet starts at all of these, and also at shapes met before what they are part of.
    // Those starts come first, so from the last one back they are reached and not counted.
    let (mut starts, mut walked) = (Vec::new(), HashSet::new());
    for &id in shapes.keys() {
        if walked.insert(id) {
            starts.push(id);
            follow(ex, vec![id], &mut walked);
        }
    }
    for id in starts.into_iter().rev() {
        if seen.insert(id) {
            found.push(id);
            follow(ex, vec![id], &mut seen);
        }
    }
    found.iter().filter_map(|id| shapes.get(id).map(|shape| tree_root(ex, *id).unwrap_or(*shape))).collect()
}

/// For the `CSG_SOLID` `id`, what it makes a solid of: a file with only blocks has no tree.
fn tree_root(ex: &Exchange, id: u64) -> Option<(Shape, &str)> {
    let e = ex.get(id)?;
    let params = if e.is_complex() { e.record(CSG_SOLID)? } else { e.params() };
    let root = params.last().filter(|_| e.has(CSG_SOLID))?.as_ref_id()?;
    given(ex.get(root)?)
}

/// What [`find`] finds in words, each kind of shape with its count.
pub(super) fn said(ex: &Exchange) -> Vec<String> {
    let mut counts: BTreeMap<Shape, usize> = BTreeMap::new();
    for (shape, _) in find(ex) {
        *counts.entry(shape).or_default() += 1;
    }
    counts.into_iter().map(|(shape, count)| shape.said(count)).collect()
}

/// Every record name [`shape_of`] knows.
#[cfg(test)]
pub(super) fn names() -> impl Iterator<Item = &'static str> {
    SHAPES.iter().flat_map(|(_, names)| *names).copied()
}

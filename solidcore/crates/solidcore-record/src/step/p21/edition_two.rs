//! AP242 Edition 2, the Part 21 records emitted by the product and PMI writers.
//!
//! Origin: new in solidcore. The independent reference for the field checks is the
//! MBx-IF AP242 Edition 2 MIM long form, DIS2 v1.101 (WG12 N10517).
//!
//! Scope: a closed writer profile. Simple records carry inherited fields, partial
//! records in a complex instance carry only their own. Check each link against
//! the actual population, including forward references. No traversal of reference
//! chains, even for the intentional cycle of a size establishing a datum.
//! This is neither an import restriction nor a general EXPRESS rule evaluator.

use super::{Entity, Exchange, Param, Record, parse};
use crate::step::protocol::Ap242Edition;

/// Check the DATA records of an export requested as Edition 2. A new writer
/// construct needs an explicit check before it can leave as Edition 2.
pub fn check_edition_two(text: &str) -> Result<(), String> {
    let file =
        parse(text).map_err(|e| format!("AP242 edition 2 records could not be checked: {e}"))?;
    check_edition_two_records(&file, None)
}

/// Check a parsed export without reading it a second time. The adapter passes
/// its existing size- and memory-bounded exchange and cancellation watch here.
pub fn check_edition_two_records(
    file: &Exchange,
    watch: Option<&dyn super::Progress>,
) -> Result<(), String> {
    if file.schemas != [Ap242Edition::Second.schema()] {
        return Err("AP242 edition 2: expected the 2020 FILE_SCHEMA (442 edition 3)".into());
    }
    if let Some(id) = file.duplicates.first() {
        return Err(format!("AP242 edition 2: duplicate instance #{id}"));
    }
    let mut protocol = false;
    for (i, (&id, entity)) in file.entities.iter().enumerate() {
        if i.is_multiple_of(1024) && watch.is_some_and(|w| w.cancelled()) {
            return Err("AP242 edition 2 record check cancelled".into());
        }
        if entity.is_complex() && !supported_complex(entity) {
            let names = entity
                .records
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>();
            return Err(format!(
                "AP242 edition 2: #{id} unsupported complex instance ({})",
                names.join(", ")
            ));
        }
        for record in &entity.records {
            check_record(file, id, entity, record)
                .map_err(|why| format!("AP242 edition 2: #{id} {} {why}", record.name))?;
            if record.name == "APPLICATION_PROTOCOL_DEFINITION" {
                if protocol {
                    return Err(format!(
                        "AP242 edition 2: #{id} repeats APPLICATION_PROTOCOL_DEFINITION"
                    ));
                }
                protocol = true;
            }
        }
    }
    if !protocol {
        return Err("AP242 edition 2: missing APPLICATION_PROTOCOL_DEFINITION".into());
    }
    Ok(())
}

fn check_record(file: &Exchange, id: u64, entity: &Entity, record: &Record) -> Result<(), String> {
    let name = record.name.as_str();
    let fields = if entity.is_complex() {
        partial(name, entity)
    } else {
        simple(name)
    }
    .ok_or_else(|| "is outside the supported writer records".to_string())?;
    if fields.len() != record.params.len() {
        return Err(format!(
            "has {} attributes, expected {}",
            record.params.len(),
            fields.len()
        ));
    }
    for (i, (field, value)) in fields.iter().zip(&record.params).enumerate() {
        field.check(value, file).map_err(|why| {
            let attribute = match (name, i) {
                ("DIMENSIONAL_SIZE", 0) | ("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE", 4) => {
                    "applies_to".to_string()
                }
                ("PROPERTY_DEFINITION", 2) => "definition".to_string(),
                _ => format!("attribute {}", i + 1),
            };
            format!("{attribute}: {why}")
        })?;
    }
    match (name, record.params.as_slice()) {
        ("APPLICATION_PROTOCOL_DEFINITION", [_, Param::Str(ap), Param::Int(year), _])
            if ap != "ap242_managed_model_based_3d_engineering" || *year != 2020 =>
        {
            Err("expected AP242 and protocol year 2020".into())
        }
        ("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE", [_, _, _, _, Param::Ref(other), _])
            if id != *other =>
        {
            Err(format!(
                "applies_to: WR1 requires itself (#{id}), got #{other}"
            ))
        }
        ("DIMENSIONAL_SIZE", [Param::Ref(target), _])
        | ("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE", [_, _, _, _, Param::Ref(target), _])
            if file
                .get(*target)
                .and_then(|e| e.params().get(3))
                .and_then(Param::as_bool)
                != Some(true) =>
        {
            Err(format!(
                "applies_to: WR1 requires product_definitional .T. on #{target}"
            ))
        }
        _ => Ok(()),
    }
}

// Lists and wrappers are nested only to the fixed depth of the field definitions.
#[derive(Clone, Copy, Debug)]
enum Field {
    Text,
    Integer,
    Real,
    Positive,
    Absent,
    Derived,
    Symbol(&'static str),
    Link(&'static str),
    List(&'static Self, usize, usize),
    Typed(&'static str, &'static Self),
    Trim,
    Modifiers,
}

use Field::{Absent, Derived, Integer, Link, List, Positive, Real, Symbol, Text, Trim, Typed};

impl Field {
    fn check(self, value: &Param, file: &Exchange) -> Result<(), String> {
        match (self, value) {
            (Text, Param::Str(_))
            | (Integer, Param::Int(_))
            | (Absent, Param::Null)
            | (Derived, Param::Derived) => Ok(()),
            (Real, Param::Real(x)) if x.is_finite() => Ok(()),
            (Positive, Param::Real(x)) if x.is_finite() && *x > 0.0 => Ok(()),
            (Symbol(choices), Param::Enum(word))
                if choices.split_whitespace().any(|w| word == w) =>
            {
                Ok(())
            }
            (Link(kind), Param::Ref(id)) => {
                let target = file
                    .get(*id)
                    .ok_or_else(|| format!("missing #{id}, expected {kind}"))?;
                if accepts(kind, target) {
                    Ok(())
                } else {
                    Err(format!("#{id} is {}, expected {kind}", target.name()))
                }
            }
            (List(item, min, max), Param::List(items)) if (min..=max).contains(&items.len()) => {
                for (i, v) in items.iter().enumerate() {
                    item.check(v, file)
                        .map_err(|why| format!("item {}: {why}", i + 1))?;
                }
                Ok(())
            }
            (Typed(kind, inner), Param::Typed(tag, values)) if tag == kind && values.len() == 1 => {
                values
                    .first()
                    .ok_or_else(|| format!("empty {kind}"))
                    .and_then(|v| inner.check(v, file))
            }
            (Self::Modifiers, Param::Null) => Ok(()),
            (Self::Modifiers, _) => List(
                &Typed("SIMPLE_DATUM_REFERENCE_MODIFIER", &MATERIAL),
                1,
                MANY,
            )
            .check(value, file),
            (Trim, Param::Ref(_)) => Link("CARTESIAN_POINT").check(value, file),
            (Trim, _) => Typed("PARAMETER_VALUE", &Real).check(value, file),
            _ => Err(format!("expected {self:?}")),
        }
    }
}

fn curve(name: &str) -> bool {
    matches!(
        name,
        "LINE"
            | "CIRCLE"
            | "ELLIPSE"
            | "HYPERBOLA"
            | "PARABOLA"
            | "POLYLINE"
            | "B_SPLINE_CURVE_WITH_KNOTS"
            | "TRIMMED_CURVE"
            | "CURVE_REPLICA"
            | "OFFSET_CURVE_3D"
            | "SURFACE_CURVE"
            | "SEAM_CURVE"
            | "INTERSECTION_CURVE"
            | "BOUNDED_SURFACE_CURVE"
            | "PCURVE"
    )
}

fn surface(name: &str) -> bool {
    matches!(
        name,
        "PLANE"
            | "CYLINDRICAL_SURFACE"
            | "CONICAL_SURFACE"
            | "SPHERICAL_SURFACE"
            | "TOROIDAL_SURFACE"
            | "DEGENERATE_TOROIDAL_SURFACE"
            | "B_SPLINE_SURFACE_WITH_KNOTS"
            | "SURFACE_OF_REVOLUTION"
            | "SURFACE_OF_LINEAR_EXTRUSION"
            | "OFFSET_SURFACE"
            | "RECTANGULAR_TRIMMED_SURFACE"
    )
}

fn tolerance(name: &str) -> bool {
    matches!(
        name,
        "STRAIGHTNESS_TOLERANCE"
            | "FLATNESS_TOLERANCE"
            | "ROUNDNESS_TOLERANCE"
            | "CYLINDRICITY_TOLERANCE"
            | "LINE_PROFILE_TOLERANCE"
            | "SURFACE_PROFILE_TOLERANCE"
            | "POSITION_TOLERANCE"
    )
}

fn with_datum(name: &str) -> bool {
    matches!(
        name,
        "ANGULARITY_TOLERANCE"
            | "CIRCULAR_RUNOUT_TOLERANCE"
            | "COAXIALITY_TOLERANCE"
            | "CONCENTRICITY_TOLERANCE"
            | "PARALLELISM_TOLERANCE"
            | "PERPENDICULARITY_TOLERANCE"
            | "SYMMETRY_TOLERANCE"
            | "TOTAL_RUNOUT_TOLERANCE"
    )
}

// Only alternatives the writer uses. A complex instance can supply its type
// on a partial record other than the first one.
fn accepts(kind: &str, e: &Entity) -> bool {
    let name = e.name();
    let size = matches!(
        name,
        "DIMENSIONAL_SIZE" | "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE"
    );
    let aspect = matches!(
        name,
        "SHAPE_ASPECT"
            | "CENTRE_OF_SYMMETRY"
            | "COMPOSITE_GROUP_SHAPE_ASPECT"
            | "DATUM_FEATURE"
            | "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE"
            | "DATUM"
    );
    let shape = matches!(
        name,
        "SHAPE_REPRESENTATION"
            | "ADVANCED_BREP_SHAPE_REPRESENTATION"
            | "MANIFOLD_SURFACE_SHAPE_REPRESENTATION"
            | "GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION"
    );
    let body = matches!(
        name,
        "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" | "SHELL_BASED_SURFACE_MODEL"
    );
    match kind {
        "CURVE" => curve(name) || e.has("B_SPLINE_CURVE"),
        "SURFACE" => surface(name) || e.has("B_SPLINE_SURFACE"),
        "pcurve or surface" => name == "PCURVE" || surface(name) || e.has("B_SPLINE_SURFACE"),
        "axis placement" => matches!(name, "AXIS2_PLACEMENT_2D" | "AXIS2_PLACEMENT_3D"),
        "loop" => matches!(name, "VERTEX_LOOP" | "EDGE_LOOP"),
        "face bound" => matches!(name, "FACE_BOUND" | "FACE_OUTER_BOUND"),
        "face" => matches!(name, "ADVANCED_FACE" | "ORIENTED_FACE"),
        "shell" => matches!(name, "OPEN_SHELL" | "CLOSED_SHELL"),
        "body" => body,
        "painted item" => body || name == "ADVANCED_FACE",
        "shape item" => body || name == "AXIS2_PLACEMENT_3D",
        "wireframe item" => matches!(name, "GEOMETRIC_CURVE_SET" | "AXIS2_PLACEMENT_3D"),
        "surface style" => matches!(
            name,
            "SURFACE_STYLE_FILL_AREA" | "SURFACE_STYLE_RENDERING_WITH_PROPERTIES"
        ),
        "shape definition" => matches!(
            name,
            "PRODUCT_DEFINITION" | "NEXT_ASSEMBLY_USAGE_OCCURRENCE"
        ),
        "property owner" => name == "PRODUCT_DEFINITION" || aspect || size,
        "property" => matches!(name, "PROPERTY_DEFINITION" | "PRODUCT_DEFINITION_SHAPE"),
        "property item" => matches!(
            name,
            "DESCRIPTIVE_REPRESENTATION_ITEM" | "MEASURE_REPRESENTATION_ITEM"
        ),
        "shape representation" => shape,
        "shape model" => shape || name == "CONSTRUCTIVE_GEOMETRY_REPRESENTATION",
        "identified item" => matches!(
            name,
            "ADVANCED_FACE" | "EDGE_CURVE" | "VERTEX_POINT" | "AXIS1_PLACEMENT"
        ),
        "SHAPE_ASPECT" => aspect,
        "dimension" => size || matches!(name, "DIMENSIONAL_LOCATION" | "ANGULAR_LOCATION"),
        "dimension value" => {
            name == "DESCRIPTIVE_REPRESENTATION_ITEM" || e.has("MEASURE_REPRESENTATION_ITEM")
        }
        "tolerance" => tolerance(name) || with_datum(name) || e.has("GEOMETRIC_TOLERANCE"),
        "limits" => matches!(name, "TOLERANCE_VALUE" | "LIMITS_AND_FITS"),
        _ => e.has(kind),
    }
}

const MANY: usize = usize::MAX;
const BOOL: Field = Symbol("T F");
const LOGICAL: Field = Symbol("T F U");
const MATERIAL: Field = Symbol("MAXIMUM_MATERIAL_REQUIREMENT LEAST_MATERIAL_REQUIREMENT");
const POINT: Field = Link("CARTESIAN_POINT");
const DIRECTION: Field = Link("DIRECTION");
const POSITION: Field = Link("AXIS2_PLACEMENT_3D");
const ASPECT: Field = Link("SHAPE_ASPECT");
const PDS: Field = Link("PRODUCT_DEFINITION_SHAPE");
const CONTEXT: Field = Link("REPRESENTATION_CONTEXT");
const SHAPE: Field = Link("shape representation");
const DATUMS: Field = List(&Link("DATUM_SYSTEM"), 1, MANY);
const MAGNITUDE: Field = Link("LENGTH_MEASURE_WITH_UNIT");
const LENGTH: Field = Typed("LENGTH_MEASURE", &Real);
const POINTS: Field = List(&POINT, 2, MANY);
const MULTIPLICITIES: Field = List(&Integer, 2, MANY);
const NUMBERS: Field = List(&Real, 2, MANY);
const KNOTS: Field = Symbol("UNIFORM_KNOTS QUASI_UNIFORM_KNOTS PIECEWISE_BEZIER_KNOTS UNSPECIFIED");
const CURVE_FORM: Field =
    Symbol("POLYLINE_FORM CIRCULAR_ARC ELLIPTIC_ARC PARABOLIC_ARC HYPERBOLIC_ARC UNSPECIFIED");
const SURFACE_FORM: Field = Symbol(
    "PLANE_SURF CYLINDRICAL_SURF CONICAL_SURF SPHERICAL_SURF TOROIDAL_SURF SURF_OF_REVOLUTION RULED_SURF GENERALISED_CONE QUADRIC_SURF SURF_OF_LINEAR_EXTRUSION UNSPECIFIED",
);

// Use the alternatives emitted by the writer, including its choices for optional
// fields. Adding another entity must not silently permit it in every position.
fn simple(name: &str) -> Option<&'static [Field]> {
    Some(match name {
        "APPLICATION_CONTEXT" | "TOLERANCE_ZONE_FORM" => &[Text],
        "APPLICATION_PROTOCOL_DEFINITION" => &[Text, Text, Integer, Link("APPLICATION_CONTEXT")],
        "PRODUCT_CONTEXT" | "PRODUCT_DEFINITION_CONTEXT" => {
            &[Text, Link("APPLICATION_CONTEXT"), Text]
        }
        "PRODUCT" => &[Text, Text, Text, List(&Link("PRODUCT_CONTEXT"), 1, MANY)],
        "PRODUCT_RELATED_PRODUCT_CATEGORY" => &[Text, Text, List(&Link("PRODUCT"), 1, MANY)],
        "PRODUCT_DEFINITION_FORMATION" => &[Text, Text, Link("PRODUCT")],
        "PRODUCT_DEFINITION" => &[
            Text,
            Text,
            Link("PRODUCT_DEFINITION_FORMATION"),
            Link("PRODUCT_DEFINITION_CONTEXT"),
        ],
        "PRODUCT_DEFINITION_SHAPE" => &[Text, Text, Link("shape definition")],
        "NEXT_ASSEMBLY_USAGE_OCCURRENCE" => &[
            Text,
            Text,
            Text,
            Link("PRODUCT_DEFINITION"),
            Link("PRODUCT_DEFINITION"),
            Absent,
        ],
        "ITEM_DEFINED_TRANSFORMATION" => &[Text, Text, POSITION, POSITION],
        "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" => {
            &[Link("SHAPE_REPRESENTATION_RELATIONSHIP"), PDS]
        }
        "SHAPE_REPRESENTATION_RELATIONSHIP" => &[Text, Text, SHAPE, SHAPE],
        "PROPERTY_DEFINITION" => &[Text, Text, Link("property owner")],
        "PROPERTY_DEFINITION_REPRESENTATION" => &[Link("property"), Link("REPRESENTATION")],
        "SHAPE_DEFINITION_REPRESENTATION" => &[Link("property"), SHAPE],
        "REPRESENTATION" => &[Text, List(&Link("property item"), 1, MANY), CONTEXT],
        "SHAPE_REPRESENTATION"
        | "ADVANCED_BREP_SHAPE_REPRESENTATION"
        | "MANIFOLD_SURFACE_SHAPE_REPRESENTATION" => {
            &[Text, List(&Link("shape item"), 1, MANY), CONTEXT]
        }
        "GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION" => {
            &[Text, List(&Link("wireframe item"), 1, MANY), CONTEXT]
        }
        "GEOMETRIC_CURVE_SET" => &[Text, List(&Link("CURVE"), 1, MANY)],
        "UNCERTAINTY_MEASURE_WITH_UNIT" => &[LENGTH, Link("LENGTH_UNIT"), Text, Text],
        "DERIVED_UNIT_ELEMENT" => &[Link("NAMED_UNIT"), Real],
        "DERIVED_UNIT" => &[List(&Link("DERIVED_UNIT_ELEMENT"), 1, MANY)],
        "MEASURE_REPRESENTATION_ITEM" => &[
            Text,
            Typed("POSITIVE_RATIO_MEASURE", &Positive),
            Link("DERIVED_UNIT"),
        ],

        "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION" => {
            &[Text, List(&Link("STYLED_ITEM"), 1, MANY), CONTEXT]
        }
        "PRESENTATION_LAYER_ASSIGNMENT" => &[Text, Text, List(&Link("body"), 1, MANY)],
        "STYLED_ITEM" => &[
            Text,
            List(&Link("PRESENTATION_STYLE_ASSIGNMENT"), 1, MANY),
            Link("painted item"),
        ],
        "PRESENTATION_STYLE_ASSIGNMENT" => &[List(&Link("SURFACE_STYLE_USAGE"), 1, MANY)],
        "SURFACE_STYLE_USAGE" => &[Symbol("BOTH"), Link("SURFACE_SIDE_STYLE")],
        "SURFACE_SIDE_STYLE" => &[Text, List(&Link("surface style"), 1, 7)],
        "SURFACE_STYLE_FILL_AREA" => &[Link("FILL_AREA_STYLE")],
        "FILL_AREA_STYLE" => &[Text, List(&Link("FILL_AREA_STYLE_COLOUR"), 1, MANY)],
        "FILL_AREA_STYLE_COLOUR" => &[Text, Link("COLOUR_RGB")],
        "SURFACE_STYLE_RENDERING_WITH_PROPERTIES" => &[
            Symbol("NORMAL_SHADING"),
            Link("COLOUR_RGB"),
            List(&Link("SURFACE_STYLE_TRANSPARENT"), 1, 2),
        ],
        "SURFACE_STYLE_TRANSPARENT" => &[Real],
        "COLOUR_RGB" => &[Text, Real, Real, Real],

        "MANIFOLD_SOLID_BREP" => &[Text, Link("CLOSED_SHELL")],
        "BREP_WITH_VOIDS" => &[
            Text,
            Link("CLOSED_SHELL"),
            List(&Link("ORIENTED_CLOSED_SHELL"), 1, MANY),
        ],
        "SHELL_BASED_SURFACE_MODEL" => &[Text, List(&Link("shell"), 1, MANY)],
        "ORIENTED_CLOSED_SHELL" => &[Text, Derived, Link("CLOSED_SHELL"), BOOL],
        "CLOSED_SHELL" | "OPEN_SHELL" => &[Text, List(&Link("face"), 1, MANY)],
        "ORIENTED_FACE" => &[Text, Derived, Link("ADVANCED_FACE"), BOOL],
        "ADVANCED_FACE" => &[
            Text,
            List(&Link("face bound"), 1, MANY),
            Link("SURFACE"),
            BOOL,
        ],
        "FACE_BOUND" | "FACE_OUTER_BOUND" => &[Text, Link("loop"), BOOL],
        "VERTEX_LOOP" => &[Text, Link("VERTEX_POINT")],
        "EDGE_LOOP" => &[Text, List(&Link("ORIENTED_EDGE"), 1, MANY)],
        "ORIENTED_EDGE" => &[Text, Derived, Derived, Link("EDGE_CURVE"), BOOL],
        "EDGE_CURVE" => &[
            Text,
            Link("VERTEX_POINT"),
            Link("VERTEX_POINT"),
            Link("CURVE"),
            BOOL,
        ],
        "VERTEX_POINT" => &[Text, POINT],
        "CARTESIAN_POINT" | "DIRECTION" => &[Text, List(&Real, 2, 3)],
        "VECTOR" => &[Text, DIRECTION, Real],
        "AXIS1_PLACEMENT" | "AXIS2_PLACEMENT_2D" => &[Text, POINT, DIRECTION],
        "AXIS2_PLACEMENT_3D" => &[Text, POINT, DIRECTION, DIRECTION],
        "CARTESIAN_TRANSFORMATION_OPERATOR_3D" => &[
            Text, Text, Absent, DIRECTION, DIRECTION, POINT, Positive, DIRECTION,
        ],
        "LINE" => &[Text, POINT, Link("VECTOR")],
        "CIRCLE" | "PARABOLA" => &[Text, Link("axis placement"), Positive],
        "ELLIPSE" | "HYPERBOLA" => &[Text, Link("axis placement"), Positive, Positive],
        "POLYLINE" => &[Text, POINTS],
        "CURVE_REPLICA" => &[
            Text,
            Link("CURVE"),
            Link("CARTESIAN_TRANSFORMATION_OPERATOR_3D"),
        ],
        "OFFSET_CURVE_3D" => &[Text, Link("CURVE"), Real, LOGICAL, DIRECTION],
        "TRIMMED_CURVE" => &[
            Text,
            Link("CURVE"),
            List(&Trim, 1, 2),
            List(&Trim, 1, 2),
            BOOL,
            Symbol("CARTESIAN PARAMETER UNSPECIFIED"),
        ],
        "PCURVE" => &[Text, Link("SURFACE"), Link("DEFINITIONAL_REPRESENTATION")],
        "DEFINITIONAL_REPRESENTATION" => &[Text, List(&Link("CURVE"), 1, MANY), CONTEXT],
        "SEAM_CURVE" | "INTERSECTION_CURVE" | "SURFACE_CURVE" | "BOUNDED_SURFACE_CURVE" => &[
            Text,
            Link("CURVE"),
            List(&Link("pcurve or surface"), 1, 2),
            Symbol("CURVE_3D PCURVE_S1 PCURVE_S2"),
        ],
        "PLANE" => &[Text, POSITION],
        "CYLINDRICAL_SURFACE" | "SPHERICAL_SURFACE" => &[Text, POSITION, Positive],
        "CONICAL_SURFACE" => &[Text, POSITION, Real, Real],
        "TOROIDAL_SURFACE" => &[Text, POSITION, Positive, Positive],
        "DEGENERATE_TOROIDAL_SURFACE" => &[Text, POSITION, Positive, Positive, BOOL],
        "SURFACE_OF_REVOLUTION" => &[Text, Link("CURVE"), Link("AXIS1_PLACEMENT")],
        "SURFACE_OF_LINEAR_EXTRUSION" => &[Text, Link("CURVE"), Link("VECTOR")],
        "OFFSET_SURFACE" => &[Text, Link("SURFACE"), Real, LOGICAL],
        "RECTANGULAR_TRIMMED_SURFACE" => {
            &[Text, Link("SURFACE"), Real, Real, Real, Real, BOOL, BOOL]
        }
        "B_SPLINE_CURVE_WITH_KNOTS" => &[
            Text,
            Integer,
            POINTS,
            CURVE_FORM,
            LOGICAL,
            LOGICAL,
            MULTIPLICITIES,
            NUMBERS,
            KNOTS,
        ],
        "B_SPLINE_SURFACE_WITH_KNOTS" => &[
            Text,
            Integer,
            Integer,
            List(&POINTS, 2, MANY),
            SURFACE_FORM,
            LOGICAL,
            LOGICAL,
            LOGICAL,
            MULTIPLICITIES,
            MULTIPLICITIES,
            NUMBERS,
            NUMBERS,
            KNOTS,
        ],

        "SHAPE_ASPECT"
        | "DATUM_FEATURE"
        | "CENTRE_OF_SYMMETRY"
        | "COMPOSITE_GROUP_SHAPE_ASPECT" => &[Text, Text, PDS, LOGICAL],
        "SHAPE_ASPECT_RELATIONSHIP" | "DIMENSIONAL_LOCATION" => &[Text, Text, ASPECT, ASPECT],
        "SHAPE_ASPECT_DERIVING_RELATIONSHIP" => &[Text, Text, Link("CENTRE_OF_SYMMETRY"), ASPECT],
        "CONSTRUCTIVE_GEOMETRY_REPRESENTATION" => {
            &[Text, List(&Link("AXIS1_PLACEMENT"), 1, MANY), CONTEXT]
        }
        "CONSTRUCTIVE_GEOMETRY_REPRESENTATION_RELATIONSHIP" => &[
            Text,
            Text,
            SHAPE,
            Link("CONSTRUCTIVE_GEOMETRY_REPRESENTATION"),
        ],
        "GEOMETRIC_ITEM_SPECIFIC_USAGE" => &[
            Text,
            Text,
            ASPECT,
            Link("shape model"),
            Link("identified item"),
        ],
        "DIMENSIONAL_SIZE" => &[ASPECT, Text],
        "DIMENSIONAL_SIZE_WITH_DATUM_FEATURE" => &[Text, Text, PDS, LOGICAL, ASPECT, Text],
        "ANGULAR_LOCATION" => &[Text, Text, ASPECT, ASPECT, Symbol("SMALL LARGE EQUAL")],
        "DESCRIPTIVE_REPRESENTATION_ITEM" => &[Text, Text],
        "SHAPE_DIMENSION_REPRESENTATION" => {
            &[Text, List(&Link("dimension value"), 1, MANY), CONTEXT]
        }
        "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION" => {
            &[Link("dimension"), Link("SHAPE_DIMENSION_REPRESENTATION")]
        }
        "TOLERANCE_VALUE" => &[Link("MEASURE_WITH_UNIT"), Link("MEASURE_WITH_UNIT")],
        "LIMITS_AND_FITS" => &[Text, Text, Text, Text],
        "PLUS_MINUS_TOLERANCE" => &[Link("limits"), Link("dimension")],
        "LENGTH_MEASURE_WITH_UNIT" => &[LENGTH, Link("LENGTH_UNIT")],
        "DATUM" => &[Text, Text, PDS, LOGICAL, Text],
        "DATUM_REFERENCE_COMPARTMENT" => {
            &[Text, Text, PDS, LOGICAL, Link("DATUM"), Field::Modifiers]
        }
        "DATUM_SYSTEM" => &[
            Text,
            Text,
            PDS,
            LOGICAL,
            List(&Link("DATUM_REFERENCE_COMPARTMENT"), 1, 3),
        ],
        "TOLERANCE_ZONE" => &[
            Text,
            Text,
            PDS,
            LOGICAL,
            List(&Link("tolerance"), 1, MANY),
            Link("TOLERANCE_ZONE_FORM"),
        ],
        n if tolerance(n) => &[Text, Text, MAGNITUDE, ASPECT],
        n if with_datum(n) => &[Text, Text, MAGNITUDE, ASPECT, DATUMS],
        _ => return None,
    })
}

// The writer orders partial record names alphabetically. Check whole
// combinations as well as fields: a SI_UNIT alone cannot supply LENGTH_UNIT.
fn supported_complex(e: &Entity) -> bool {
    let names = e
        .records
        .iter()
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>();
    match names.as_slice() {
        ["LENGTH_UNIT" | "MASS_UNIT", "NAMED_UNIT", "SI_UNIT"]
        | ["NAMED_UNIT", "PLANE_ANGLE_UNIT", "SI_UNIT"]
        | ["NAMED_UNIT", "SI_UNIT", "SOLID_ANGLE_UNIT"]
        | [
            "GEOMETRIC_REPRESENTATION_CONTEXT",
            "PARAMETRIC_REPRESENTATION_CONTEXT",
            "REPRESENTATION_CONTEXT",
        ]
        | [
            "GEOMETRIC_REPRESENTATION_CONTEXT",
            "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT",
            "GLOBAL_UNIT_ASSIGNED_CONTEXT",
            "REPRESENTATION_CONTEXT",
        ]
        | [
            "REPRESENTATION_RELATIONSHIP",
            "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
            "SHAPE_REPRESENTATION_RELATIONSHIP",
        ]
        | [
            "LENGTH_MEASURE_WITH_UNIT",
            "MEASURE_REPRESENTATION_ITEM",
            "MEASURE_WITH_UNIT",
            "REPRESENTATION_ITEM",
        ]
        | [
            "MEASURE_REPRESENTATION_ITEM",
            "MEASURE_WITH_UNIT",
            "PLANE_ANGLE_MEASURE_WITH_UNIT",
            "REPRESENTATION_ITEM",
        ]
        | [
            "BOUNDED_CURVE",
            "B_SPLINE_CURVE",
            "B_SPLINE_CURVE_WITH_KNOTS",
            "CURVE",
            "GEOMETRIC_REPRESENTATION_ITEM",
            "RATIONAL_B_SPLINE_CURVE",
            "REPRESENTATION_ITEM",
        ]
        | [
            "BOUNDED_SURFACE",
            "B_SPLINE_SURFACE",
            "B_SPLINE_SURFACE_WITH_KNOTS",
            "GEOMETRIC_REPRESENTATION_ITEM",
            "RATIONAL_B_SPLINE_SURFACE",
            "REPRESENTATION_ITEM",
            "SURFACE",
        ] => true,
        _ => {
            let Some(kind) = names.iter().find(|n| tolerance(n) || with_datum(n)) else {
                return false;
            };
            let datum = e.has("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE");
            let modifiers = e.has("GEOMETRIC_TOLERANCE_WITH_MODIFIERS");
            e.has("GEOMETRIC_TOLERANCE")
                && (datum || modifiers)
                && (!with_datum(kind) || datum)
                && (!datum
                    || with_datum(kind)
                    || matches!(
                        *kind,
                        "LINE_PROFILE_TOLERANCE"
                            | "SURFACE_PROFILE_TOLERANCE"
                            | "POSITION_TOLERANCE"
                    ))
                && names.len() == 2 + usize::from(datum) + usize::from(modifiers)
                && names.windows(2).all(|pair| matches!(pair,[a,b] if a < b))
        }
    }
}

fn partial(name: &str, e: &Entity) -> Option<&'static [Field]> {
    Some(match name {
        "NAMED_UNIT" => &[Derived],
        "SI_UNIT" if e.has("LENGTH_UNIT") => &[Symbol("MILLI CENTI"), Symbol("METRE")],
        "SI_UNIT" if e.has("MASS_UNIT") => &[Absent, Symbol("GRAM")],
        "SI_UNIT" if e.has("PLANE_ANGLE_UNIT") => &[Absent, Symbol("RADIAN")],
        "SI_UNIT" => &[Absent, Symbol("STERADIAN")],
        "GEOMETRIC_REPRESENTATION_CONTEXT" => &[Integer],
        "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT" => {
            &[List(&Link("UNCERTAINTY_MEASURE_WITH_UNIT"), 1, MANY)]
        }
        "GLOBAL_UNIT_ASSIGNED_CONTEXT" => &[List(&Link("NAMED_UNIT"), 1, MANY)],
        "REPRESENTATION_CONTEXT" => &[Text, Text],
        "REPRESENTATION_RELATIONSHIP" => &[Text, Text, SHAPE, SHAPE],
        "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION" => &[Link("ITEM_DEFINED_TRANSFORMATION")],
        "REPRESENTATION_ITEM" => &[Text],
        "B_SPLINE_CURVE" => &[Integer, POINTS, CURVE_FORM, LOGICAL, LOGICAL],
        "B_SPLINE_CURVE_WITH_KNOTS" => &[MULTIPLICITIES, NUMBERS, KNOTS],
        "RATIONAL_B_SPLINE_CURVE" => &[NUMBERS],
        "B_SPLINE_SURFACE" => &[
            Integer,
            Integer,
            List(&POINTS, 2, MANY),
            SURFACE_FORM,
            LOGICAL,
            LOGICAL,
            LOGICAL,
        ],
        "B_SPLINE_SURFACE_WITH_KNOTS" => &[MULTIPLICITIES, MULTIPLICITIES, NUMBERS, NUMBERS, KNOTS],
        "RATIONAL_B_SPLINE_SURFACE" => &[List(&NUMBERS, 2, MANY)],
        "MEASURE_WITH_UNIT" if e.has("LENGTH_MEASURE_WITH_UNIT") => &[LENGTH, Link("LENGTH_UNIT")],
        "MEASURE_WITH_UNIT" => &[
            Typed("PLANE_ANGLE_MEASURE", &Real),
            Link("PLANE_ANGLE_UNIT"),
        ],
        "GEOMETRIC_TOLERANCE" => &[Text, Text, MAGNITUDE, ASPECT],
        "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE" => &[DATUMS],
        "GEOMETRIC_TOLERANCE_WITH_MODIFIERS" => &[List(&MATERIAL, 1, MANY)],
        "LENGTH_UNIT"
        | "MASS_UNIT"
        | "PLANE_ANGLE_UNIT"
        | "SOLID_ANGLE_UNIT"
        | "PARAMETRIC_REPRESENTATION_CONTEXT"
        | "SHAPE_REPRESENTATION_RELATIONSHIP"
        | "MEASURE_REPRESENTATION_ITEM"
        | "LENGTH_MEASURE_WITH_UNIT"
        | "PLANE_ANGLE_MEASURE_WITH_UNIT"
        | "BOUNDED_CURVE"
        | "BOUNDED_SURFACE"
        | "CURVE"
        | "SURFACE"
        | "GEOMETRIC_REPRESENTATION_ITEM" => &[],
        n if tolerance(n) || with_datum(n) => &[],
        _ => return None,
    })
}

//! What a STEP file holds that the import has no use for: joints, wire harnesses, hole features
//! and the like, counted by kind. The import takes the shape, its names, colours, layers and
//! materials, so a file with more looks as if all of it came in, unless the import says what did
//! not.
//!
//! Only records with a meaning of their own are counted. A record that carries geometry, helps
//! another one (a unit, a context, a role) or keeps the file's papers (an approval, a person, a
//! date) is not: every plain part has some. Neither is one with a warning of its own, such as a
//! free curve or a property without a text.
//!
//! When the import learns to read a kind, that kind leaves [`KINDS`]. The PMI is counted by its
//! own reader ([`pmi::is_item`], [`pmi::notes_and_drawn`]), so what that one learns is counted
//! the same here.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::p21::{Entity, Exchange, Param, listed_names};
use super::{NotUsed, NotUsedKind, pmi};

/// How many record names an entry gives, and how many characters of each: ISO's longest has 85.
const NAMES: usize = 3;
const NAME_CHARS: usize = 85;

/// How one kind is written.
struct Written {
    kind: NotUsedKind,
    /// The records that stand for one of it each, those that say the most first. One of a later
    /// list counts unless one of an earlier list is the same thing, which the file says by a
    /// reference ([`Same`]): a hole placed twice is two holes, and its definition is no third one,
    /// while a hole that is only defined counts too.
    main: &'static [&'static [&'static str]],
    /// Records that belong to one of it. In a file with none of the main records they count as
    /// [`NotUsedKind::Other`], so they are not passed over in silence.
    parts: &'static [&'static str],
    /// The same, by how the names start.
    part_starts: &'static [&'static str],
}

const KINDS: &[Written] = &[
    Written {
        kind: NotUsedKind::Joint,
        main: &[
            &[
                "ACTUATED_KINEMATIC_PAIR",
                "CYLINDRICAL_PAIR",
                "CYLINDRICAL_PAIR_WITH_RANGE",
                "FULLY_CONSTRAINED_PAIR",
                "GEAR_PAIR",
                "GEAR_PAIR_WITH_RANGE",
                "HIGH_ORDER_KINEMATIC_PAIR",
                "HOMOKINETIC_PAIR",
                "KINEMATIC_PAIR",
                "LINEAR_FLEXIBLE_AND_PINION_PAIR",
                "LINEAR_FLEXIBLE_AND_PLANAR_CURVE_PAIR",
                "LOW_ORDER_KINEMATIC_PAIR",
                "LOW_ORDER_KINEMATIC_PAIR_WITH_MOTION_COUPLING",
                "LOW_ORDER_KINEMATIC_PAIR_WITH_RANGE",
                "PLANAR_CURVE_PAIR",
                "PLANAR_CURVE_PAIR_RANGE",
                "PLANAR_PAIR",
                "PLANAR_PAIR_WITH_RANGE",
                "POINT_ON_PLANAR_CURVE_PAIR",
                "POINT_ON_PLANAR_CURVE_PAIR_WITH_RANGE",
                "POINT_ON_SURFACE_PAIR",
                "POINT_ON_SURFACE_PAIR_WITH_RANGE",
                "PRISMATIC_PAIR",
                "PRISMATIC_PAIR_WITH_RANGE",
                "RACK_AND_PINION_PAIR",
                "RACK_AND_PINION_PAIR_WITH_RANGE",
                "REVOLUTE_PAIR",
                "REVOLUTE_PAIR_WITH_RANGE",
                "ROLLING_CURVE_PAIR",
                "ROLLING_SURFACE_PAIR",
                "SCREW_PAIR",
                "SCREW_PAIR_WITH_RANGE",
                "SLIDING_CURVE_PAIR",
                "SLIDING_SURFACE_PAIR",
                "SPHERICAL_PAIR",
                "SPHERICAL_PAIR_WITH_PIN",
                "SPHERICAL_PAIR_WITH_PIN_AND_RANGE",
                "SPHERICAL_PAIR_WITH_RANGE",
                "SURFACE_PAIR",
                "SURFACE_PAIR_WITH_RANGE",
                "UNCONSTRAINED_PAIR",
                "UNIVERSAL_PAIR",
                "UNIVERSAL_PAIR_WITH_RANGE",
            ],
            &["KINEMATIC_JOINT"],
        ],
        parts: &[
            // The range and the value of a pair are records of their own in older editions.
            "CYLINDRICAL_PAIR_RANGE",
            "CYLINDRICAL_PAIR_VALUE",
            "GEAR_PAIR_RANGE",
            "GEAR_PAIR_VALUE",
            "INITIAL_STATE",
            "LOW_ORDER_KINEMATIC_PAIR_VALUE",
            "MECHANISM",
            "MECHANISM_BASE_PLACEMENT",
            "MECHANISM_REPRESENTATION",
            "MECHANISM_STATE_REPRESENTATION",
            "PAIR_ACTUATOR",
            "PAIR_REPRESENTATION_RELATIONSHIP",
            "PAIR_VALUE",
            "PLANAR_PAIR_RANGE",
            "PLANAR_PAIR_VALUE",
            "POINT_ON_PLANAR_CURVE_PAIR_RANGE",
            "POINT_ON_PLANAR_CURVE_PAIR_VALUE",
            "POINT_ON_SURFACE_PAIR_RANGE",
            "POINT_ON_SURFACE_PAIR_VALUE",
            "PRISMATIC_PAIR_RANGE",
            "PRISMATIC_PAIR_VALUE",
            "PRODUCT_DEFINITION_KINEMATICS",
            "PRODUCT_DEFINITION_RELATIONSHIP_KINEMATICS",
            "RACK_AND_PINION_PAIR_RANGE",
            "RACK_AND_PINION_PAIR_VALUE",
            "REVOLUTE_PAIR_RANGE",
            "REVOLUTE_PAIR_VALUE",
            "RIGID_LINK_REPRESENTATION",
            "ROLLING_CURVE_PAIR_VALUE",
            "ROLLING_SURFACE_PAIR_VALUE",
            "SCREW_PAIR_RANGE",
            "SCREW_PAIR_VALUE",
            "SIMPLE_PAIR_RANGE",
            "SLIDING_CURVE_PAIR_VALUE",
            "SLIDING_SURFACE_PAIR_VALUE",
            "SPHERICAL_PAIR_RANGE",
            "SPHERICAL_PAIR_VALUE",
            "SURFACE_PAIR_RANGE",
            "UNCONSTRAINED_PAIR_VALUE",
            "UNIVERSAL_PAIR_RANGE",
            "UNIVERSAL_PAIR_VALUE",
        ],
        part_starts: &["KINEMATIC_"],
    },
    Written {
        kind: NotUsedKind::HoleFeature,
        main: &[
            &[
                "BASIC_ROUND_HOLE_OCCURRENCE",
                "COUNTERBORE_HOLE_OCCURRENCE",
                "COUNTERDRILL_HOLE_OCCURRENCE",
                "COUNTERSINK_HOLE_OCCURRENCE",
                "SPOTFACE_OCCURRENCE",
                // Made in the assembly, through the parts it names: none of the parts' own holes.
                "BASIC_ROUND_HOLE_OCCURRENCE_IN_ASSEMBLY",
                "COUNTERBORE_HOLE_OCCURRENCE_IN_ASSEMBLY",
                "COUNTERDRILL_HOLE_OCCURRENCE_IN_ASSEMBLY",
                "COUNTERSINK_HOLE_OCCURRENCE_IN_ASSEMBLY",
                "SPOTFACE_OCCURRENCE_IN_ASSEMBLY",
            ],
            &[
                "BARRING_HOLE",
                "BASIC_ROUND_HOLE",
                "COMPOSITE_HOLE",
                "COUNTERBORE_HOLE_DEFINITION",
                "COUNTERDRILL_HOLE_DEFINITION",
                "COUNTERSINK_HOLE_DEFINITION",
                "EXPLICIT_COMPOSITE_HOLE",
                "HOLE_IN_PANEL",
                "ROUND_HOLE",
                "SIMPLIFIED_COUNTERBORE_HOLE_DEFINITION",
                "SIMPLIFIED_COUNTERDRILL_HOLE_DEFINITION",
                "SIMPLIFIED_COUNTERSINK_HOLE_DEFINITION",
                "SIMPLIFIED_SPOTFACE_HOLE_DEFINITION",
                "SPOTFACE_DEFINITION",
                "SPOTFACE_HOLE_DEFINITION",
            ],
            // A counterbore names its bores as these.
            &["EXPLICIT_ROUND_HOLE"],
        ],
        parts: &["CONICAL_STEPPED_HOLE_TRANSITION", "HOLE_BOTTOM", "ROUND_HOLE_BOTTOM_CONDITION"],
        part_starts: &[],
    },
    Written {
        kind: NotUsedKind::FormFeature,
        main: &[
            &[
                "BEAD",
                "BOSS",
                "CHAMFER",
                "CIRCULAR_PATTERN",
                "COMPOUND_FEATURE",
                "EDGE_ROUND",
                "EXTERNALLY_DEFINED_FEATURE_DEFINITION",
                "FEATURE_IN_PANEL",
                "FEATURE_PATTERN",
                "FILLET",
                "FLAT_FACE",
                "GEAR",
                "GENERAL_FEATURE",
                "JOGGLE",
                "LOCATOR",
                "MARKING",
                "OUTER_ROUND",
                "OUTSIDE_PROFILE",
                "POCKET",
                "PROTRUSION",
                "RECTANGULAR_PATTERN",
                "REMOVAL_VOLUME",
                "REPLICATE_FEATURE",
                "REVOLVED_PROFILE",
                "RIB",
                "RIB_TOP",
                "ROUNDED_END",
                "SLOT",
                "SPHERICAL_CAP",
                "STEP",
                "THREAD",
                "TURNED_KNURL",
            ],
            &["INSTANCED_FEATURE", "SHAPE_FEATURE_DEFINITION"],
        ],
        parts: &[
            "BEAD_END",
            "BOSS_TOP",
            "CHAMFER_OFFSET",
            "CIRCULAR_CLOSED_PROFILE",
            "CLOSED_PATH_PROFILE",
            "FEATURE_COMPONENT_DEFINITION",
            "FEATURE_COMPONENT_RELATIONSHIP",
            "FEATURE_DEFINITION",
            "FEATURE_DEFINITION_WITH_CONNECTION_AREA",
            "JOGGLE_TERMINATION",
            "LINEAR_PROFILE",
            "MODIFIED_PATTERN",
            "NGON_CLOSED_PROFILE",
            "OPEN_PATH_PROFILE",
            "PARTIAL_CIRCULAR_PROFILE",
            "PATH_FEATURE_COMPONENT",
            "PATTERN_OFFSET_MEMBERSHIP",
            "PATTERN_OMIT_MEMBERSHIP",
            "PLACED_FEATURE",
            "POCKET_BOTTOM",
            "PROFILE_FLOOR",
            "RECTANGULAR_CLOSED_PROFILE",
            "RIB_TOP_FLOOR",
            "ROUNDED_U_PROFILE",
            "SLOT_END",
            "SQUARE_U_PROFILE",
            "TAPER",
            "TEE_PROFILE",
            "THREAD_RUNOUT",
            "TRANSITION_FEATURE",
            "VEE_PROFILE",
        ],
        part_starts: &[],
    },
    Written {
        kind: NotUsedKind::WireHarness,
        main: &[&["HARNESS_SEGMENT"]],
        parts: &["HARNESS_NODE", "TWISTED_CROSS_SECTIONAL_GROUP_SHAPE_ELEMENT"],
        part_starts: &["CROSS_SECTIONAL_"],
    },
    Written {
        kind: NotUsedKind::PlyTable,
        main: &[&[
            "COMPOSITE_ASSEMBLY_DEFINITION",
            "COMPOSITE_ASSEMBLY_TABLE",
            "LAMINATE_TABLE",
            "PART_LAMINATE_TABLE",
            "PERCENTAGE_LAMINATE_DEFINITION",
            "PERCENTAGE_LAMINATE_TABLE",
            "PLY_LAMINATE_DEFINITION",
            "PLY_LAMINATE_TABLE",
            "SMEARED_MATERIAL_DEFINITION",
            "THICKNESS_LAMINATE_DEFINITION",
            "THICKNESS_LAMINATE_TABLE",
            "ZONE_STRUCTURAL_MAKEUP",
        ]],
        parts: &[
            "BEVELED_SHEET_REPRESENTATION",
            "COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION",
            "COMPOSITE_SHEET_REPRESENTATION",
            "DRAPED_DEFINED_TRANSFORMATION",
            "DRAPED_ORIENTATION_ANGLE",
            "FLAT_PATTERN_PLY_REPRESENTATION_RELATIONSHIP",
            "LAID_DEFINED_TRANSFORMATION",
            "LAID_ORIENTATION_ANGLE",
            "MIN_AND_MAJOR_PLY_ORIENTATION_BASIS",
            "PERCENTAGE_PLY_DEFINITION",
            "REINFORCEMENT_ORIENTATION_BASIS",
        ],
        part_starts: &["PLY_"],
    },
    Written { kind: NotUsedKind::AdditiveSetup, main: &[&["ADDITIVE_MANUFACTURING_SETUP"]], parts: &[], part_starts: &["ADDITIVE_"] },
    Written {
        kind: NotUsedKind::ProcessPlan,
        main: &[&["PROCESS_PLAN", "PRODUCT_PROCESS_PLAN"], &["MACHINING_WORKPLAN"]],
        parts: &[
            "BACK_BORING_OPERATION",
            "BORING_OPERATION",
            "BOTTOM_AND_SIDE_MILLING_OPERATION",
            "CONTOURING_TURNING_OPERATION",
            "DRILLING_OPERATION",
            "DRILLING_TYPE_OPERATION",
            "DRILLING_TYPE_STRATEGY",
            "EXTENDED_TYPE_OPERATION",
            "FACING_TURNING_OPERATION",
            "FREEFORM_MILLING_OPERATION",
            "FREEFORM_MILLING_STRATEGY",
            "FREEFORM_MILLING_TOLERANCE_REPRESENTATION",
            "GROOVING_TURNING_OPERATION",
            "KNURLING_TURNING_OPERATION",
            "MILLING_TYPE_OPERATION",
            "MILLING_TYPE_STRATEGY",
            "PLANE_MILLING_OPERATION",
            "PROCESS_OPERATION",
            "PROCESS_PLAN_SPECIFICATION",
            "PROCESS_PRODUCT_ASSOCIATION",
            "PROCESS_PROPERTY_ASSOCIATION",
            "PRODUCT_DEFINITION_PROCESS",
            "PROPERTY_PROCESS",
            "SIDE_MILLING_OPERATION",
            "TAPPING_OPERATION",
            "THREADING_TURNING_OPERATION",
            "TURNING_TYPE_OPERATION",
            "TURNING_TYPE_STRATEGY",
        ],
        part_starts: &["MACHINING_"],
    },
    Written {
        kind: NotUsedKind::Requirement,
        // The requirement itself is a product of the category `requirement` ([`REQUIREMENT`]).
        main: &[&[], &["REQUIREMENT_ASSIGNMENT"]],
        parts: &[
            "ASSIGNED_REQUIREMENT",
            "REQUIREMENT_ASSIGNED_OBJECT",
            "REQUIREMENT_SOURCE",
            "REQUIREMENT_VIEW_DEFINITION_RELATIONSHIP",
            "SATISFIED_REQUIREMENT",
            "SATISFIES_REQUIREMENT",
            "SATISFYING_ITEM",
            "SOURCED_REQUIREMENT",
            "SOURCE_FOR_REQUIREMENT",
        ],
        part_starts: &[],
    },
    Written {
        kind: NotUsedKind::PointCloud,
        main: &[&[
            "POINT_CLOUD_DATASET",
            "POINT_CLOUD_DATASET_WITH_COLOURS",
            "POINT_CLOUD_DATASET_WITH_INTENSITIES",
            "POINT_CLOUD_DATASET_WITH_NORMALS",
            "TRIANGULATED_POINT_CLOUD_DATASET",
        ]],
        parts: &["POINT_CLOUD_SUPERDATASET", "SCAN_3D_MODEL"],
        part_starts: &["SCANNED_", "SCANNER_", "SCAN_DATA_"],
    },
    Written {
        kind: NotUsedKind::AnalysisModel,
        main: &[&["FEA_MODEL", "FEA_MODEL_2D", "FEA_MODEL_3D"], &["ANALYSIS_MODEL"]],
        parts: &[
            "CALCULATED_STATE",
            "DUMMY_NODE",
            "GEOMETRIC_NODE",
            "OUTPUT_REQUEST_STATE",
            "SPECIFIED_STATE",
            "STATE",
            "STATE_DEFINITION",
            "SYSTEM_AND_FREEDOM",
        ],
        part_starts: &[
            "AXISYMMETRIC_",
            "CONTROL_",
            "CURVE_2D_",
            "CURVE_3D_",
            "CURVE_ELEMENT_",
            "ELEMENT_",
            "FEA_",
            "FREEDOM",
            "LINEAR_CONSTRAINT_EQUATION_",
            "NODAL_",
            "NODE",
            "PLANE_CURVE_2D_",
            "PLANE_SURFACE_2D_",
            "PLANE_VOLUME_2D_",
            "POINT_ELEMENT_",
            "RESULT",
            "SINGLE_POINT_CONSTRAINT_ELEMENT",
            "STRUCTURAL_RESPONSE_PROPERTY",
            "SURFACE_2D_",
            "SURFACE_3D_",
            "SURFACE_ELEMENT_",
            "SURFACE_SECTION",
            "VOLUME_2D_",
            "VOLUME_3D_",
        ],
    },
    Written { kind: NotUsedKind::Document, main: &[&["DOCUMENT_FILE"], &["DOCUMENT", "DOCUMENT_WITH_CLASS"]], parts: &[], part_starts: &[] },
];

/// The category of the products that are requirements, and the record that names it.
const REQUIREMENT: &str = "requirement";
const CATEGORY: &str = "PRODUCT_RELATED_PRODUCT_CATEGORY";

/// The cameras a saved view is kept as. One without a name is only how the writer's window stood.
const CAMERAS: &[&str] = &["CAMERA_MODEL_D3", "CAMERA_MODEL_D3_MULTI_CLIPPING", "CAMERA_MODEL_D3_WITH_HLHSR"];

/// Records of ISO's list with a meaning of their own and no kind in plain words: assembly
/// connections, construction history, configurations and effectivities, changes, checks, risks and
/// drawings.
const MEANT: &[&str] = &[
    "ALTERNATE_PRODUCT_RELATIONSHIP",
    "ASSEMBLY_BOND_DEFINITION",
    "ASSEMBLY_COMPONENT_USAGE_SUBSTITUTE",
    "ASSEMBLY_JOINT",
    "ASSEMBLY_SHAPE_CONSTRAINT",
    "ASSEMBLY_SHAPE_JOINT",
    "ATTACHMENT_SLOT_DESIGN",
    "BREAKDOWN_OF",
    "CHANGE",
    "CHANGE_REQUEST",
    "COAXIAL_ASSEMBLY_CONSTRAINT",
    "CONFIGURATION_EFFECTIVITY",
    "CONFIGURATION_ITEM",
    "CONNECTION_ZONE_BASED_ASSEMBLY_JOINT",
    "DATA_EQUIVALENCE_DEFINITION",
    "DATA_QUALITY_DEFINITION",
    "DATED_EFFECTIVITY",
    "DRAWING_REVISION",
    "DRAWING_SHEET_REVISION",
    "FIXED_CONSTITUENT_ASSEMBLY_CONSTRAINT",
    "HARDNESS_REPRESENTATION",
    "INCIDENCE_ASSEMBLY_CONSTRAINT",
    "INTERFACE_CONNECTOR_DESIGN",
    "LOT_EFFECTIVITY",
    "MAKE_FROM_USAGE_OPTION",
    "OBSERVATION",
    "PARALLEL_ASSEMBLY_CONSTRAINT",
    "PARALLEL_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
    "PERPENDICULAR_ASSEMBLY_CONSTRAINT",
    "PHYSICAL_COMPONENT",
    "POSITIONED_SKETCH",
    "PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE",
    "PROCEDURAL_SOLID_REPRESENTATION_SEQUENCE",
    "PRODUCT_CONCEPT_FEATURE",
    "PRODUCT_DEFINITION_EFFECTIVITY",
    "PRODUCT_DEFINITION_SUBSTITUTE",
    "PRODUCT_GROUP",
    "RISK",
    "RISK_EVENT",
    "RULE_DEFINITION",
    "RULE_SET",
    "SERIAL_NUMBERED_EFFECTIVITY",
    "SURFACE_DISTANCE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
    "SURFACE_TEXTURE_REPRESENTATION",
    "TANGENT_ASSEMBLY_CONSTRAINT",
    "TIME_INTERVAL_BASED_EFFECTIVITY",
    "VALIDATION",
    "VERIFICATION",
];

/// Records without a meaning of their own that ISO's list of today ([`listed_names`]) does not
/// name: those only earlier editions have, and a placement with a scale for each axis, which some
/// writers use and the import reads.
const UNLISTED: &[&str] = &[
    "APPLICATION_CONTEXT_RELATIONSHIP",
    "APPLIED_EFFECTIVITY_CONTEXT_ASSIGNMENT",
    "APPROXIMATION_TOLERANCE",
    "APPROXIMATION_TOLERANCE_DEVIATION",
    "APPROXIMATION_TOLERANCE_PARAMETER",
    "AREA_DEPENDENT_ANNOTATION_REPRESENTATION",
    "BLOCK_SHAPE_REPRESENTATION",
    "CARTESIAN_TRANSFORMATION_OPERATOR_3D_NON_UNIFORM",
    "CONNECTED_EDGE_WITH_LENGTH_SET_REPRESENTATION",
    "CONNECTED_VOLUME_SET",
    "CONNECTED_VOLUME_SUB_SET",
    "CYLINDRICAL_SHAPE_REPRESENTATION",
    "DERIVED_UNIT_VARIABLE",
    "DRAUGHTING_APPROVAL_ASSIGNMENT",
    "EDGE_WITH_LENGTH",
    "EVENT_OCCURRENCE_CONTEXT_ASSIGNMENT",
    "EVENT_OCCURRENCE_CONTEXT_ROLE",
    "EXPRESSION_ITEM_REPRESENTATION_ITEM",
    "EXPRESSION_REPRESENTATION_ITEM",
    "EXTERNALLY_DEFINED_PLANAR_BOX",
    "EXTERNALLY_DEFINED_REPRESENTATION_WITH_PARAMETERS",
    "EXTERNALLY_DEFINED_SYMBOL_AND_PLACEMENT",
    "LANGUAGE_ASSIGNMENT",
    "LIBRARY_CLASS_VERSION_ASSIGNMENT",
    "LIBRARY_CONTEXT",
    "LIBRARY_PROPERTY_VERSION_ASSIGNMENT",
    "MAKE_FROM_USAGE_OPTION_WITH_REFERENCE_DESIGNATOR",
    "NAMED_UNIT_VARIABLE",
    "NGON_SHAPE_REPRESENTATION",
    "POLAR_COMPLEX_NUMBER_LITERAL",
    "PRE_DEFINED_PRESENTATION_STYLE",
    "RIGHT_TO_USAGE_ASSOCIATION",
    "SEAM_EDGE",
    "SHAPE_ASPECT_TRANSITION",
    "VERTEX_ON_EDGE",
    "VOLUME_WITH_FACES",
    "VOLUME_WITH_PARAMETRIC_BOUNDARY",
    "VOLUME_WITH_SHELL",
];

/// What a record is to this count. In a complex instance the first of these that one of its
/// records is counts, and the instance counts once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// One of a kind, by which of [`Written::main`]'s lists names it.
    Main(NotUsedKind, usize),
    /// A camera: a saved view when it has a name.
    Camera,
    /// It names the category of some products.
    Category,
    /// Part of one of a kind.
    Part(NotUsedKind),
    /// It means something, and no kind covers it.
    Other,
    /// It is used, or says nothing on its own.
    Quiet,
}

impl Class {
    /// The kind it is one of.
    fn main_kind(self) -> Option<NotUsedKind> {
        match self {
            Class::Main(kind, _) => Some(kind),
            Class::Camera | Class::Category | Class::Part(_) | Class::Other | Class::Quiet => None,
        }
    }
}

/// What a record called `name` is, but for the PMI ([`pmi::is_item`]). `listed` are ISO's names
/// ([`listed_names`]).
fn class_of(name: &str, listed: &HashSet<&str>) -> Class {
    for written in KINDS {
        if let Some(at) = written.main.iter().position(|names| names.contains(&name)) {
            return Class::Main(written.kind, at);
        }
    }
    if CAMERAS.contains(&name) {
        return Class::Camera;
    }
    if name == CATEGORY {
        return Class::Category;
    }
    let part_of = |w: &&Written| w.parts.contains(&name) || w.part_starts.iter().any(|start| name.starts_with(start));
    if let Some(written) = KINDS.iter().find(part_of) {
        return Class::Part(written.kind);
    }
    if MEANT.contains(&name) {
        return Class::Other;
    }
    if name.is_empty() || UNLISTED.contains(&name) || listed.contains(name) { Class::Quiet } else { Class::Other }
}

/// How many instances were counted, and under which record names.
#[derive(Default)]
struct Tally<'a> {
    count: usize,
    names: HashMap<&'a str, usize>,
}

impl<'a> Tally<'a> {
    fn add(&mut self, name: &'a str) {
        self.count += 1;
        *self.names.entry(name).or_default() += 1;
    }

    fn entry(self, kind: NotUsedKind) -> NotUsed {
        let mut names: Vec<_> = self.names.into_iter().map(|(name, count)| (Reverse(count), name)).collect();
        let more_records = names.len().saturating_sub(NAMES);
        if more_records > 0 {
            // The first ones alone, put in order: a hostile file can have a name for each record.
            names.select_nth_unstable(NAMES);
            names.truncate(NAMES);
        }
        names.sort_unstable();
        NotUsed { kind, count: self.count, records: names.into_iter().map(|(_, name)| short(name)).collect(), more_records }
    }
}

/// `name`, cut when it is longer than any of ISO's.
fn short(name: &str) -> String {
    match name.char_indices().nth(NAME_CHARS) {
        Some((end, _)) => format!("{}…", name.get(..end).unwrap_or(name)),
        None => name.to_string(),
    }
}

/// One of the things that count, by the record that stands for it.
pub(super) struct Counted<'a> {
    kind: NotUsedKind,
    name: &'a str,
    pub(super) id: u64,
}

/// What the import had no use for in `ex`, by kind, in the kinds' order: at most one entry for
/// each. One look at every record; empty for a file with nothing but parts.
pub(super) fn find(ex: &Exchange) -> Vec<NotUsed> {
    list(&counted(ex), pmi::notes_and_drawn(ex))
}

/// `counted` by kind, with `drawn` notes and drawings among the PMI.
pub(super) fn list<'a>(counted: impl IntoIterator<Item = &'a Counted<'a>>, drawn: usize) -> Vec<NotUsed> {
    let mut kinds: BTreeMap<NotUsedKind, Tally> = BTreeMap::new();
    for one in counted {
        kinds.entry(one.kind).or_default().add(one.name);
    }
    if drawn > 0 {
        // Several records make up a note or a drawing, so it gives no name of one.
        kinds.entry(NotUsedKind::Pmi).or_default().count += drawn;
    }
    kinds.into_iter().map(|(kind, tally)| tally.entry(kind)).collect()
}

/// The records of `ex` that count, each once, but for the notes and drawings of the PMI
/// ([`pmi::notes_and_drawn`]).
pub(super) fn counted(ex: &Exchange) -> Vec<Counted<'_>> {
    let mut found: Vec<(Class, &str, u64)> = Vec::new();
    // Products the file calls requirements, once each.
    let mut requirements: BTreeSet<u64> = BTreeSet::new();
    let listed = listed_names();
    let mut classes: HashMap<&str, Class> = HashMap::new();
    // The plain instances' own: only they can be PMI by one name alone.
    let mut plain: HashMap<&str, Class> = HashMap::new();
    for (&id, e) in &ex.entities {
        let (class, name) = if e.is_complex() {
            let classed = e.records.iter().map(|r| {
                let name = r.name.as_str();
                (*classes.entry(name).or_insert_with(|| class_of(name, &listed)), name)
            });
            match classed.min_by_key(|(class, _)| *class) {
                Some((Class::Main(kind, at), name)) => (Class::Main(kind, at), name),
                Some(_) if pmi::is_item(e) => (Class::Main(NotUsedKind::Pmi, 0), pmi_name(e)),
                Some(classed) => classed,
                None => continue,
            }
        } else {
            let class = || if pmi::is_item(e) { Class::Main(NotUsedKind::Pmi, 0) } else { class_of(e.name(), &listed) };
            (*plain.entry(e.name()).or_insert_with(class), e.name())
        };
        match class {
            Class::Quiet => {}
            Class::Category => requirements.extend(required(e)),
            Class::Camera if !is_named(e) => {}
            _ => found.push((class, name, id)),
        }
    }
    found.extend(requirements.into_iter().map(|id| (Class::Main(NotUsedKind::Requirement, 0), CATEGORY, id)));
    let same = Same::new(ex, &found);
    let kinds: BTreeSet<NotUsedKind> = found.iter().filter_map(|(class, ..)| class.main_kind()).collect();
    let kind_of = |class: Class, id: u64| match class {
        Class::Main(kind, at) => (at == 0 || !same.holds(kind, at, id)).then_some(kind),
        Class::Camera => Some(NotUsedKind::SavedView),
        Class::Part(kind) => (!kinds.contains(&kind)).then_some(NotUsedKind::Other),
        Class::Other => Some(NotUsedKind::Other),
        Class::Category | Class::Quiet => None,
    };
    found.into_iter().filter_map(|(class, name, id)| Some(Counted { kind: kind_of(class, id)?, name, id })).collect()
}

/// The records of a kind that a record which says more stands for: a joint its pair refers to, the
/// definition of a placed hole, the bores of a counterbore, the assignment of a requirement and
/// the document a file is of.
struct Same {
    /// Kind and record, with the first of [`Written::main`]'s lists that has a record for it.
    first: HashMap<(NotUsedKind, u64), usize>,
}

impl Same {
    /// The records of `ex` that stand for the same thing as another one of `found`.
    fn new(ex: &Exchange, found: &[(Class, &str, u64)]) -> Self {
        // Only a kind with records of several lists can say a thing twice.
        let mut lists: BTreeMap<NotUsedKind, (usize, usize)> = BTreeMap::new();
        for (class, ..) in found {
            if let Class::Main(kind, at) = *class {
                let (first, last) = lists.entry(kind).or_insert((at, at));
                (*first, *last) = ((*first).min(at), (*last).max(at));
            }
        }
        let twice = |kind: NotUsedKind| lists.get(&kind).is_some_and(|(first, last)| first < last);
        let followed = |kind: NotUsedKind, at: usize| lists.get(&kind).is_some_and(|(_, last)| at < *last);
        let mut same = Same { first: HashMap::new() };
        for (class, _, id) in found {
            let Class::Main(kind, at) = *class else { continue };
            if followed(kind, at)
                && let Some(e) = ex.get(*id)
            {
                e.records.iter().flat_map(|r| &r.params).for_each(|p| same.refer(kind, at, p));
            }
        }
        if twice(NotUsedKind::Requirement) {
            same.assignments(ex, found);
        }
        if twice(NotUsedKind::Document) {
            same.documents(ex, found);
        }
        same
    }

    /// Whether a record of a list before `at` stands for `id`.
    fn holds(&self, kind: NotUsedKind, at: usize, id: u64) -> bool {
        self.first.get(&(kind, id)).is_some_and(|first| *first < at)
    }

    /// A record of the list `at` stands for `id`.
    fn note(&mut self, kind: NotUsedKind, at: usize, id: u64) {
        let first = self.first.entry((kind, id)).or_insert(at);
        *first = (*first).min(at);
    }

    /// It stands for what its value `p` refers to.
    fn refer(&mut self, kind: NotUsedKind, at: usize, p: &Param) {
        match p {
            Param::Ref(id) => self.note(kind, at, *id),
            // The parser limits how deep these go.
            Param::List(items) | Param::Typed(_, items) => items.iter().for_each(|p| self.refer(kind, at, p)),
            _ => {}
        }
    }

    /// A requirement stands for the assignments that assign it, by a version of its product.
    fn assignments(&mut self, ex: &Exchange, found: &[(Class, &str, u64)]) {
        let kind = NotUsedKind::Requirement;
        let products: HashSet<u64> = found.iter().filter(|(class, ..)| *class == Class::Main(kind, 0)).map(|(.., id)| *id).collect();
        for e in ex.entities.values() {
            if let Some((assignment, assigned)) = assigned_requirement(e)
                && assigned.iter().filter_map(Param::as_ref_id).flat_map(|id| versions(ex, id)).any(|id| products.contains(&id))
            {
                self.note(kind, 0, assignment);
            }
        }
    }

    /// A file stands for the document it is a file of. A document can be said to be a product
    /// (`DOCUMENT_PRODUCT_EQUIVALENCE`), and a definition of that product lists its files.
    fn documents(&mut self, ex: &Exchange, found: &[(Class, &str, u64)]) {
        let kind = NotUsedKind::Document;
        let files: HashSet<u64> = found.iter().filter(|(class, ..)| *class == Class::Main(kind, 0)).map(|(.., id)| *id).collect();
        let mut with_file: HashSet<u64> = HashSet::new();
        for (&id, e) in &ex.entities {
            let Some(documents) = e.record("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS").and_then(<[Param]>::last).and_then(Param::as_list) else {
                continue;
            };
            if documents.iter().filter_map(Param::as_ref_id).any(|id| files.contains(&id)) {
                with_file.extend(versions(ex, id));
            }
        }
        for e in ex.entities.values() {
            // An instance written in parts has the values in its supertype's record.
            let record = e.record("DOCUMENT_PRODUCT_ASSOCIATION").or_else(|| e.record("DOCUMENT_PRODUCT_EQUIVALENCE"));
            if e.has("DOCUMENT_PRODUCT_EQUIVALENCE")
                && let Some([_, _, document, product, ..]) = record
                && let (Some(document), Some(product)) = (document.as_ref_id(), product.as_ref_id())
                && with_file.contains(&product)
            {
                self.note(kind, 0, document);
            }
        }
    }
}

/// The assignment `e` is one of and the requirements it assigns by it, when `e` assigns some.
pub(super) fn assigned_requirement(e: &Entity) -> Option<(u64, &[Param])> {
    let own = e.record("ASSIGNED_REQUIREMENT")?;
    // An instance written in parts has the assignment in its supertype's record.
    let assignment = e.record("GROUP_ASSIGNMENT").unwrap_or(own).first()?.as_ref_id()?;
    Some((assignment, own.last()?.as_list()?))
}

/// Whether `e` stands for one of a kind, counted or not: a document whose file counts is one too.
pub(super) fn is_of_a_kind(e: &Entity) -> bool {
    e.records.iter().any(|r| KINDS.iter().any(|written| written.main.iter().any(|names| names.contains(&r.name.as_str()))))
}

/// `id`, a product, a version of one or a definition of a version, with the version and the
/// product it is of.
fn versions(ex: &Exchange, id: u64) -> impl Iterator<Item = u64> + '_ {
    let of = |id: u64| {
        let e = ex.get(id)?;
        let record = ["PRODUCT_DEFINITION", "PRODUCT_DEFINITION_FORMATION"].iter().find_map(|name| e.record(name)).unwrap_or(e.params());
        if e.has("PRODUCT") { None } else { record.get(2)?.as_ref_id() }
    };
    let version = of(id);
    [Some(id), version, version.and_then(of)].into_iter().flatten()
}

/// The record of a complex PMI instance that says the most: not the general one of every
/// tolerance or shape aspect.
fn pmi_name(e: &Entity) -> &str {
    let general = |name: &str| name == "SHAPE_ASPECT" || name.starts_with("GEOMETRIC_TOLERANCE");
    e.records.iter().map(|r| r.name.as_str()).find(|name| !general(name)).unwrap_or(e.name())
}

/// Whether the camera `e` has a name.
fn is_named(e: &Entity) -> bool {
    let params = e.record("REPRESENTATION_ITEM").unwrap_or(e.params());
    params.first().and_then(Param::as_str).is_some_and(|name| !name.trim().is_empty())
}

/// The products that the category `e` calls requirements.
fn required(e: &Entity) -> impl Iterator<Item = u64> + '_ {
    // A complex instance has the name in its supertype's record.
    let (name, products) = match e.record("PRODUCT_CATEGORY") {
        Some(category) => (category.first(), e.record(CATEGORY).and_then(<[Param]>::first)),
        None => (e.params().first(), e.params().get(2)),
    };
    let is_requirement = name.and_then(Param::as_str).is_some_and(|name| name.trim().eq_ignore_ascii_case(REQUIREMENT));
    products.filter(|_| is_requirement).and_then(Param::as_list).into_iter().flatten().filter_map(Param::as_ref_id)
}

#[cfg(test)]
#[path = "not_used_tests.rs"]
mod tests;

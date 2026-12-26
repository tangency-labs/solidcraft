//! The layups a STEP file describes for its composite parts (the composite records of
//! ISO 10303-242), as plain values: which ply lies where, of what material, how thick and at what
//! angle to which direction, and the areas with a rule of their own. In millimetres and radians,
//! as the file states them. `solidcore-step`'s `layups` reads them.

/// The layup a file describes for one part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatedLayup {
    /// The part's `PRODUCT_DEFINITION` (entity id); `None` when the file ties the layup to none.
    pub part: Option<u64>,
    /// The part's name.
    pub name: String,
    /// Its tables, in the order of their ids.
    pub tables: Vec<LayupTable>,
    /// Its areas, lines and points with a rule of their own, in the order of their ids.
    pub areas: Vec<LayupArea>,
    /// The counts the file states for the part.
    pub counts: Vec<StatedCount>,
    /// What is wrong with the description as a whole.
    pub findings: Vec<LayupFinding>,
}

/// What a table lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayupTableKind {
    /// The part's plies, layer by layer (`PLY_LAMINATE_TABLE`).
    Plies,
    /// The plies found in one zone of the part (`THICKNESS_LAMINATE_TABLE`).
    Zone,
    /// The share of each angle in one zone (`PERCENTAGE_LAMINATE_TABLE`). Not read.
    Percentage,
    /// Plies, cores and other laminates on one another (`COMPOSITE_ASSEMBLY_TABLE`). Not read.
    Assembly,
    /// One material that stands for all plies (`SMEARED_MATERIAL_DEFINITION`). Not read.
    Smeared,
    /// A table the file does not say the kind of.
    Unstated,
}

impl LayupTableKind {
    /// The kind in one word.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            LayupTableKind::Plies => "plies",
            LayupTableKind::Zone => "zone",
            LayupTableKind::Percentage => "percentage",
            LayupTableKind::Assembly => "assembly",
            LayupTableKind::Smeared => "smeared",
            LayupTableKind::Unstated => "unstated",
        }
    }

    /// Whether the rows of such a table are read.
    #[must_use]
    pub fn is_read(self) -> bool {
        matches!(self, LayupTableKind::Plies | LayupTableKind::Zone)
    }
}

/// One table of a layup.
#[derive(Clone, Debug, PartialEq)]
pub struct LayupTable {
    /// Its entity id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Its description, which files name a zone by; empty when it has none.
    pub description: String,
    /// What it lists.
    pub kind: LayupTableKind,
    /// The record it is, such as `PLY_LAMINATE_TABLE`.
    pub record: String,
    /// How many layers its chain has.
    pub layers: usize,
    /// Its rows, from the layer on the base surface outwards.
    pub plies: Vec<LayupPly>,
    /// The counts the file states for it.
    pub counts: Vec<StatedCount>,
    /// What is wrong with it as a whole.
    pub findings: Vec<LayupFinding>,
}

/// Two thicknesses are the same to within this (mm).
const SAME_THICKNESS_MM: f64 = 1e-6;

impl LayupTable {
    /// The thickness of all its layers on one another, in mm. `None` when a layer states none, when
    /// the plies of one layer state different ones, or when the chain of layers has a break.
    #[must_use]
    pub fn thickness(&self) -> Option<f64> {
        let broken = |f: &LayupFinding| {
            matches!(
                f.kind,
                LayupFindingKind::BrokenChain
                    | LayupFindingKind::TooMany
                    | LayupFindingKind::EmptyLayer
            )
        };
        if self.plies.is_empty() || self.findings.iter().any(broken) {
            return None;
        }
        let mut sum = 0.0;
        let mut last: Option<(usize, f64)> = None;
        for ply in &self.plies {
            let t = ply.thickness?;
            match last {
                // Plies of one layer lie beside one another.
                Some((layer, of_layer)) if layer == ply.layer => {
                    if (of_layer - t).abs() > SAME_THICKNESS_MM {
                        return None;
                    }
                }
                _ => {
                    sum += t;
                    last = Some((ply.layer, t));
                }
            }
        }
        sum.is_finite().then_some(sum)
    }
}

/// What a row of a table is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConstituentKind {
    /// A ply.
    Ply,
    /// A core, such as honeycomb. Only its name and material are read.
    Core,
    /// A wound laminate. Only its name and material are read.
    FilamentLaminate,
    /// A laminate or an assembly of its own. Only its name is read.
    Laminate,
}

impl ConstituentKind {
    /// The kind in one word.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            ConstituentKind::Ply => "ply",
            ConstituentKind::Core => "core",
            ConstituentKind::FilamentLaminate => "filament_laminate",
            ConstituentKind::Laminate => "laminate",
        }
    }
}

/// One row of a table.
#[derive(Clone, Debug, PartialEq)]
pub struct LayupPly {
    /// The `PRODUCT_DEFINITION` of the ply (entity id).
    pub id: u64,
    /// Its name.
    pub name: String,
    /// What it is.
    pub kind: ConstituentKind,
    /// The layer it is in, counted from 1 at the base surface.
    pub layer: usize,
    /// The name of that layer; empty where the table chains the plies themselves.
    pub layer_name: String,
    /// What it is made of.
    pub material: Option<LayupMaterial>,
    /// Its thickness, in mm.
    pub thickness: Option<f64>,
    /// The angle of its fibres to the direction `reference` gives, in radians, as written.
    pub angle: Option<f64>,
    /// The direction the angle starts from.
    pub reference: Option<AngleReference>,
    /// What is wrong with it.
    pub findings: Vec<LayupFinding>,
}

/// The material of a ply.
#[derive(Clone, Debug, PartialEq)]
pub struct LayupMaterial {
    /// Its `PRODUCT_DEFINITION` (entity id).
    pub id: u64,
    /// Its name; empty when the file gives it none.
    pub name: String,
    /// Its number; empty when the file gives it none.
    pub number: String,
    /// What sort of material the file says it is, such as `filament_assembly`; empty when it does
    /// not.
    pub category: String,
    /// The numbers of the documents that specify it, the first few.
    pub specifications: Vec<String>,
}

/// How a file gives the direction angles start from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReferenceKind {
    /// The x axis of a coordinate frame (`CARTESIAN_11`).
    Frame,
    /// The tangent of a guide curve (`CURVE_11`).
    Curve,
    /// Along a cylinder (`CYLINDRICAL_11`).
    Cylinder,
    /// Outwards from a pole (`POLAR_11`).
    Pole,
    /// Directions at single points (`POINT_ARRAY`).
    Points,
    /// A rule the file only names (`USER_DEFINED_11`).
    UserDefined,
}

impl ReferenceKind {
    /// The kind in one word.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            ReferenceKind::Frame => "frame",
            ReferenceKind::Curve => "curve",
            ReferenceKind::Cylinder => "cylinder",
            ReferenceKind::Pole => "pole",
            ReferenceKind::Points => "points",
            ReferenceKind::UserDefined => "user_defined",
        }
    }
}

/// The direction an angle starts from.
#[derive(Clone, Debug, PartialEq)]
pub struct AngleReference {
    /// The `REINFORCEMENT_ORIENTATION_BASIS` (entity id).
    pub id: u64,
    /// Its name; empty when it has none.
    pub name: String,
    /// How the direction is given.
    pub kind: ReferenceKind,
    /// The origin of the frame or the pole, in mm in the part's coordinates.
    pub origin: Option<[f64; 3]>,
    /// The direction of 0°, a unit vector: a frame's only, as the others turn from place to place.
    pub direction: Option<[f64; 3]>,
    /// The axis angles turn about by the right-hand rule, a unit vector: a frame's only.
    pub normal: Option<[f64; 3]>,
    /// An angle a guide curve adds to every angle, in radians.
    pub offset: Option<f64>,
    /// Whether the guide curve counts backwards.
    pub reversed: Option<bool>,
}

/// Where a rule applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AreaExtent {
    /// In an area.
    Area,
    /// Along a line.
    Line,
    /// At a point.
    Point,
}

impl AreaExtent {
    /// The extent in one word.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            AreaExtent::Area => "area",
            AreaExtent::Line => "line",
            AreaExtent::Point => "point",
        }
    }
}

/// An area, line or point of a layup with a rule of its own (a "limited length or area
/// indicator"), such as an area where no ply may be spliced.
#[derive(Clone, Debug, PartialEq)]
pub struct LayupArea {
    /// Its entity id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// The rule: its record's name in lower case, such as `no_splice_area`; `user_defined` when the
    /// file says it is one of its own; `other` for a record this reader does not know.
    pub kind: String,
    /// The record it is, such as `NO_SPLICE_AREA`.
    pub record: String,
    /// What a `user_defined` rule is, in the file's words; empty for the others.
    pub user_type: String,
    /// Whether it is an area, a line or a point; `None` when its record does not say.
    pub extent: Option<AreaExtent>,
    /// The table it belongs to (entity id).
    pub table: Option<u64>,
    /// The layer of that table it belongs to, counted from 1.
    pub layer: Option<usize>,
    /// The ply it belongs to (entity id).
    pub ply: Option<u64>,
    /// Where it is.
    pub places: Vec<AreaPlace>,
    /// The documents that specify it.
    pub documents: Vec<LayupDocument>,
    /// What is wrong with it.
    pub findings: Vec<LayupFinding>,
}

/// Where a rule applies on the part.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaPlace {
    /// The `SHAPE_ASPECT` (entity id).
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Its description.
    pub description: String,
    /// The records of its geometry, such as `CARTESIAN_POINT`, in the file's order, each once,
    /// the first few.
    pub geometry: Vec<String>,
    /// The point it is, in mm in the part's coordinates; `None` unless its geometry is one point.
    pub point: Option<[f64; 3]>,
}

/// A document a file refers to. Nothing opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayupDocument {
    /// Its number.
    pub number: String,
    /// Its name; empty when it has none.
    pub name: String,
}

/// A count a file states so that a reader can check what it read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatedCount {
    /// What is counted: `tables`, `sequences`, `plies`, `cores`, `materials`, `orientations` or
    /// `rosettes`.
    pub what: String,
    /// How many the file says there are.
    pub stated: i64,
    /// How many were read; `None` when that is not known.
    pub read: Option<usize>,
}

/// What is wrong with a layup, a table, a ply or an area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LayupFindingKind {
    /// The chain of layers has a break, a loop or a fork.
    BrokenChain,
    /// A layer without a ply.
    EmptyLayer,
    /// More rows than are read.
    TooMany,
    /// A kind of table that is not read yet.
    TableNotRead,
    /// A row that is no ply, of which only some is read.
    NotAPly,
    /// No material.
    NoMaterial,
    /// A material without a name.
    MaterialWithoutName,
    /// No thickness.
    NoThickness,
    /// No angle.
    NoAngle,
    /// An angle, and nothing that says from which direction it counts.
    AngleWithoutReference,
    /// An angle from a direction that is not one of the table's.
    ReferenceNotOfTable,
    /// The file has something there that cannot be read.
    NotRead,
    /// The file says several things and not which one holds.
    Ambiguous,
    /// A stated count is not what was read.
    CountDiffers,
    /// The file does not say where it is.
    NoPlace,
    /// The file does not say what it belongs to.
    NotTied,
    /// The part is placed mirrored, so its layup is not given.
    MirroredPart,
    /// The part is placed scaled, and the sizes are the part's before that.
    ScaledPart,
}

impl LayupFindingKind {
    /// The kind in one word.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            LayupFindingKind::BrokenChain => "broken_chain",
            LayupFindingKind::EmptyLayer => "empty_layer",
            LayupFindingKind::TooMany => "too_many",
            LayupFindingKind::TableNotRead => "table_not_read",
            LayupFindingKind::NotAPly => "not_a_ply",
            LayupFindingKind::NoMaterial => "no_material",
            LayupFindingKind::MaterialWithoutName => "material_without_name",
            LayupFindingKind::NoThickness => "no_thickness",
            LayupFindingKind::NoAngle => "no_angle",
            LayupFindingKind::AngleWithoutReference => "angle_without_reference",
            LayupFindingKind::ReferenceNotOfTable => "reference_not_of_table",
            LayupFindingKind::NotRead => "not_read",
            LayupFindingKind::Ambiguous => "ambiguous",
            LayupFindingKind::CountDiffers => "count_differs",
            LayupFindingKind::NoPlace => "no_place",
            LayupFindingKind::NotTied => "not_tied",
            LayupFindingKind::MirroredPart => "mirrored_part",
            LayupFindingKind::ScaledPart => "scaled_part",
        }
    }
}

/// One thing that is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayupFinding {
    /// What sort of thing.
    pub kind: LayupFindingKind,
    /// One sentence on it.
    pub detail: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn table(plies: &[(usize, Option<f64>)]) -> LayupTable {
        let ply = |(layer, thickness): &(usize, Option<f64>)| LayupPly {
            id: 1,
            name: String::new(),
            kind: ConstituentKind::Ply,
            layer: *layer,
            layer_name: String::new(),
            material: None,
            thickness: *thickness,
            angle: None,
            reference: None,
            findings: Vec::new(),
        };
        LayupTable {
            id: 1,
            name: String::new(),
            description: String::new(),
            kind: LayupTableKind::Plies,
            record: String::new(),
            layers: 0,
            plies: plies.iter().map(ply).collect(),
            counts: Vec::new(),
            findings: Vec::new(),
        }
    }

    /// Four layers of 0.125 mm are 0.5 mm, and two plies side by side in one layer count once.
    #[test]
    fn layers_add_up_and_plies_beside_one_another_do_not() {
        let t = Some(0.125);
        assert_eq!(
            table(&[(1, t), (2, t), (3, t), (4, t)]).thickness(),
            Some(0.5)
        );
        assert_eq!(
            table(&[(1, t), (2, t), (2, t), (3, t)]).thickness(),
            Some(0.375)
        );
    }

    /// No sum is given where it would be wrong: a layer without a thickness, one with two, an
    /// empty table, and a chain that breaks off.
    #[test]
    fn an_incomplete_table_has_no_thickness() {
        let t = Some(0.125);
        assert_eq!(table(&[]).thickness(), None);
        assert_eq!(table(&[(1, t), (2, None)]).thickness(), None);
        assert_eq!(table(&[(1, t), (1, Some(0.25))]).thickness(), None);
        let mut broken = table(&[(1, t), (2, t)]);
        broken.findings.push(LayupFinding {
            kind: LayupFindingKind::BrokenChain,
            detail: String::new(),
        });
        assert_eq!(broken.thickness(), None);
    }
}

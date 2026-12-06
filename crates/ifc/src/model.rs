//! The building model an IFC file holds: project structure, classified
//! elements, openings, materials and layers.
//!
//! An [`Element`] references geometry only by the names of the bodies that
//! show it, so this crate never depends on a modelling kernel. The document
//! resolves those names against its bodies.

use serde::{Deserialize, Serialize};

use crate::georef::Georeference;
use crate::ids::GlobalId;
use crate::pset::PropertySet;
use crate::quantities::ElementQuantities;

/// The whole model of one project: Project → Site → Building → Storey
/// → Element → Opening.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcModel {
    pub project: ProjectInfo,
    #[serde(default)]
    pub site: Site,
    /// The buildings on the site; a model without any is written with one.
    #[serde(default)]
    pub buildings: Vec<Building>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub georef: Option<Georeference>,
    #[serde(default)]
    pub storeys: Vec<Storey>,
    #[serde(default)]
    pub materials: Vec<Material>,
    /// Layered build-ups (a wall's sheathing, studs and lining) that
    /// elements refer to by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_sets: Vec<LayerSet>,
    #[serde(default)]
    pub elements: Vec<Element>,
}

impl IfcModel {
    pub fn element_by_source(&self, source: &str) -> Option<&Element> {
        self.elements.iter().find(|e| e.source == source)
    }

    pub fn element_by_source_mut(&mut self, source: &str) -> Option<&mut Element> {
        self.elements.iter_mut().find(|e| e.source == source)
    }

    pub fn element_by_id(&self, id: &GlobalId) -> Option<&Element> {
        self.elements.iter().find(|e| &e.global_id == id)
    }

    /// Insert or replace the element bound to the given body name.
    pub fn upsert_element(&mut self, element: Element) {
        if let Some(e) = self.elements.iter_mut().find(|e| e.source == element.source) {
            *e = element;
        } else {
            self.elements.push(element);
        }
    }

    pub fn storey_named(&self, name: &str) -> Option<&Storey> {
        self.storeys.iter().find(|s| s.name == name)
    }

    pub fn material_named(&self, name: &str) -> Option<&Material> {
        self.materials.iter().find(|m| m.name == name)
    }

    pub fn layer_set_named(&self, name: &str) -> Option<&LayerSet> {
        self.layer_sets.iter().find(|l| l.name == name)
    }

    /// The look an element has from what it is made of: its material's,
    /// or that of the first layer of its build-up that has one.
    pub fn material_look(&self, element: &Element) -> Option<&Look> {
        let of = |name: &str| self.material_named(name).and_then(|m| m.look.as_ref());
        match (&element.layer_set, &element.material) {
            (Some(layers), _) if self.layer_set_named(layers).is_some() => {
                self.layer_set_named(layers)?.layers.iter().find_map(|layer| of(&layer.material))
            }
            (_, Some(material)) => of(material),
            _ => None,
        }
    }

    /// The look each body of an element is shown in: its own, or else
    /// the one its material gives it.
    pub fn body_looks<'a>(&'a self, element: &'a Element) -> Vec<(&'a str, Option<&'a Look>)> {
        let fallback = self.material_look(element);
        element.geometry_refs().into_iter().enumerate().map(|(at, body)| (body, element.look_of_body(at).or(fallback))).collect()
    }

    /// The elements that are parts of the given one.
    pub fn parts_of<'a>(&'a self, whole: &'a GlobalId) -> impl Iterator<Item = &'a Element> + 'a {
        self.elements.iter().filter(move |e| e.parent.as_ref() == Some(whole))
    }

    /// The model as an indented tree, a line for each object: what a
    /// model browser shows.
    pub fn tree(&self) -> String {
        let mut out = format!("Project: {}\n", self.project.name);
        out += &format!("  Site: {}\n", self.site.name);
        let default_building = [Building::default()];
        let buildings = if self.buildings.is_empty() { &default_building[..] } else { &self.buildings[..] };
        let line = |element: &Element, indent: usize| {
            let mut text = format!("{}{}: {}", " ".repeat(indent), element.class.as_snake(), element.name);
            if !element.openings.is_empty() {
                text += &format!("  [{} openings]", element.openings.len());
            }
            text + "\n"
        };
        for (index, building) in buildings.iter().enumerate() {
            out += &format!("    Building: {}\n", building.name);
            let whole = |e: &&Element| e.parent.is_none();
            for storey in self.storeys.iter().filter(|s| s.building == index) {
                out += &format!("      Storey: {} ({} mm)\n", storey.name, storey.elevation_mm);
                for element in self.elements.iter().filter(whole).filter(|e| e.storey.as_deref() == Some(&storey.name)) {
                    out += &line(element, 8);
                    for part in self.parts_of(&element.global_id) {
                        out += &line(part, 10);
                    }
                }
            }
            if index == 0 {
                let placed = |e: &&Element| e.storey.as_deref().is_some_and(|name| self.storey_named(name).is_some());
                for element in self.elements.iter().filter(whole).filter(|e| !placed(e)) {
                    out += &line(element, 6);
                    for part in self.parts_of(&element.global_id) {
                        out += &line(part, 8);
                    }
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectInfo {
    /// Kept across exports, so that another tool sees the same project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_id: Option<GlobalId>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
}

impl Default for ProjectInfo {
    fn default() -> Self {
        ProjectInfo { global_id: None, name: "Project".into(), description: None, author: None, organization: None }
    }
}

/// The site the buildings stand on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Site {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_id: Option<GlobalId>,
    pub name: String,
}

impl Default for Site {
    fn default() -> Self {
        Site { global_id: None, name: "Site".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Building {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_id: Option<GlobalId>,
    pub name: String,
}

impl Default for Building {
    fn default() -> Self {
        Building { global_id: None, name: "Building".into() }
    }
}

/// A building storey; elements refer to it by name, so names are unique
/// across the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Storey {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_id: Option<GlobalId>,
    pub name: String,
    /// Elevation of the storey datum above the building datum.
    pub elevation_mm: f64,
    /// The building it is a storey of: an index into [`IfcModel::buildings`].
    #[serde(default)]
    pub building: usize,
}

impl Storey {
    /// A storey of the first building.
    pub fn new(name: impl Into<String>, elevation_mm: f64) -> Self {
        Storey { global_id: None, name: name.into(), elevation_mm, building: 0 }
    }
}

/// A layered build-up, outside to inside or bottom to top.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerSet {
    pub name: String,
    pub layers: Vec<Layer>,
}

impl LayerSet {
    pub fn thickness_mm(&self) -> f64 {
        self.layers.iter().map(|l| l.thickness_mm).sum()
    }
}

/// One layer of a build-up: a material at a thickness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    /// Name of a material of the model.
    pub material: String,
    pub thickness_mm: f64,
}

/// An opening in an element: a doorway or a window hole in a wall, a shaft
/// in a slab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    pub global_id: GlobalId,
    pub name: String,
    /// The element standing in the opening (a door, a window), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filled_by: Option<GlobalId>,
}

/// Classification an element maps to: the IFC building element classes,
/// without their names in a schema version, which the reader and the
/// writer map per version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementClass {
    Wall,
    Column,
    Beam,
    /// Generic framing member: studs, tracks, noggings, bracing.
    Member,
    Plate,
    Slab,
    Roof,
    Footing,
    Covering,
    /// Screws, bolts, rivets.
    Fastener,
    Railing,
    Stair,
    Window,
    Door,
    CurtainWall,
    Furniture,
    /// Reinforcing bars and meshes.
    Reinforcement,
    /// Building services: ducts, pipes, cables, fittings, terminals, devices.
    Distribution,
    /// A group of elements that acts as one (a frame, a truss).
    Assembly,
    /// A piece of another element (a panel of a framed wall).
    Part,
    /// Anything that has no better class.
    Proxy,
}

impl ElementClass {
    pub const ALL: &[ElementClass] = &[
        ElementClass::Wall,
        ElementClass::Column,
        ElementClass::Beam,
        ElementClass::Member,
        ElementClass::Plate,
        ElementClass::Slab,
        ElementClass::Roof,
        ElementClass::Footing,
        ElementClass::Covering,
        ElementClass::Fastener,
        ElementClass::Railing,
        ElementClass::Stair,
        ElementClass::Window,
        ElementClass::Door,
        ElementClass::CurtainWall,
        ElementClass::Furniture,
        ElementClass::Reinforcement,
        ElementClass::Distribution,
        ElementClass::Assembly,
        ElementClass::Part,
        ElementClass::Proxy,
    ];

    pub fn as_snake(&self) -> &'static str {
        match self {
            ElementClass::Wall => "wall",
            ElementClass::Column => "column",
            ElementClass::Beam => "beam",
            ElementClass::Member => "member",
            ElementClass::Plate => "plate",
            ElementClass::Slab => "slab",
            ElementClass::Roof => "roof",
            ElementClass::Footing => "footing",
            ElementClass::Covering => "covering",
            ElementClass::Fastener => "fastener",
            ElementClass::Railing => "railing",
            ElementClass::Stair => "stair",
            ElementClass::Window => "window",
            ElementClass::Door => "door",
            ElementClass::CurtainWall => "curtain_wall",
            ElementClass::Furniture => "furniture",
            ElementClass::Reinforcement => "reinforcement",
            ElementClass::Distribution => "distribution",
            ElementClass::Assembly => "assembly",
            ElementClass::Part => "part",
            ElementClass::Proxy => "proxy",
        }
    }

    pub fn from_snake(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_snake() == s)
    }
}

/// Cold-formed profile families used in light steel framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    C,
    U,
    Z,
    Sigma,
    Hat,
    L,
    Custom,
}

/// A cold-formed steel profile. Dimensions follow the usual naming:
/// web depth × flange width × lip, at a sheet thickness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColdFormedProfile {
    /// Designation, e.g. "C150/1.5".
    pub name: String,
    pub kind: ProfileKind,
    pub web_depth_mm: f64,
    pub flange_width_mm: f64,
    #[serde(default)]
    pub lip_mm: f64,
    pub thickness_mm: f64,
}

/// How a surface looks: its colour and how much of what lies behind
/// shows through. What IFC calls a surface style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// What the look is called where it came from ("Glass - clear").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Red, green and blue, 0 to 255.
    pub rgb: [u8; 3],
    /// From 0 (clear) to 1 (opaque).
    #[serde(default = "opaque", skip_serializing_if = "is_opaque")]
    pub opacity: f64,
}

fn opaque() -> f64 {
    1.0
}

fn is_opaque(opacity: &f64) -> bool {
    *opacity >= 1.0
}

impl Look {
    /// A look from parts of one (0 to 1) as files give them; opacity is
    /// kept to hundredths, which is finer than anyone tells apart.
    pub fn from_parts(name: impl Into<String>, rgb: [f64; 3], opacity: f64) -> Look {
        let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        Look { name: name.into(), rgb: rgb.map(byte), opacity: (opacity.clamp(0.0, 1.0) * 100.0).round() / 100.0 }
    }

    /// `#rrggbb`.
    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.rgb[0], self.rgb[1], self.rgb[2])
    }

    /// Whether two looks show the same, whatever they are called.
    pub fn same_as(&self, other: &Look) -> bool {
        self.rgb == other.rgb && (self.opacity - other.opacity).abs() < 0.005
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density_kg_m3: Option<f64>,
    /// How things made of it look, unless they have a look of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
}

impl Material {
    /// A material known by its name only.
    pub fn named(name: impl Into<String>) -> Material {
        Material { name: name.into(), category: None, density_kg_m3: None, look: None }
    }
}

/// What holds an element that stands on no storey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Holder {
    /// The site itself: the ground, a tree, a fence.
    Site,
    /// A building, by its place among the model's.
    Building(usize),
}

/// One element of the model: a wall, a stud, a slab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub global_id: GlobalId,
    /// The body this element is bound to, by its name.
    pub source: String,
    /// The bodies that make up this element, when it is not the single
    /// body named `source` (a window's frame and its glass are two).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<String>,
    /// Mesh bodies whose source item explicitly owns its void shells. Inward-facing
    /// shells of other items in a same-style assembly are not subtraction tools.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cavity_bodies: Vec<String>,
    pub name: String,
    pub class: ElementClass,
    /// Exact occurrence classification. Older designs only carry the family and predefined type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<crate::catalog::Classification>,
    /// IFC-style predefined type, e.g. "STUD", "TRACK", "BRACE" for members.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predefined_type: Option<String>,
    /// Storey name this element belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<String>,
    /// What holds it when it is on no storey; `None` leaves it to the
    /// first building.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<Holder>,
    /// The element this one is a part of (a stud of a framed wall).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<GlobalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    /// Name of the layered build-up the element is made of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_set: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ColdFormedProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub openings: Vec<Opening>,
    #[serde(default)]
    pub psets: Vec<PropertySet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantities: Option<ElementQuantities>,
    /// Imported named quantities in canonical units; the legacy summary above is only a view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quantity_sets: Vec<crate::quantities::QuantitySet>,
    /// The looks of its bodies, in the order of [`Element::geometry_refs`]
    /// (a window's frame and its glass are two bodies of two looks). A
    /// body past the end has the last one's; `None`, or no entry at all,
    /// leaves a body to the look of the element's material.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<Option<Look>>,
}

impl Element {
    pub fn new(global_id: GlobalId, source: impl Into<String>, class: ElementClass) -> Self {
        let source = source.into();
        Element {
            global_id,
            name: source.clone(),
            source,
            bodies: Vec::new(),
            cavity_bodies: Vec::new(),
            class,
            classification: None,
            predefined_type: None,
            storey: None,
            holder: None,
            parent: None,
            material: None,
            layer_set: None,
            profile: None,
            openings: Vec::new(),
            psets: Vec::new(),
            quantities: None,
            quantity_sets: Vec::new(),
            looks: Vec::new(),
        }
    }

    /// The look of its own that the body at this place of
    /// [`Element::geometry_refs`] has.
    pub fn look_of_body(&self, at: usize) -> Option<&Look> {
        self.looks.get(at).or(self.looks.last()).and_then(Option::as_ref)
    }

    /// The link from the element to its geometry: the names of the
    /// bodies that show it.
    pub fn geometry_refs(&self) -> Vec<&str> {
        match (self.bodies.is_empty(), self.source.is_empty()) {
            (false, _) => self.bodies.iter().map(String::as_str).collect(),
            // An element without a shape is shown by nothing.
            (true, true) => Vec::new(),
            (true, false) => vec![self.source.as_str()],
        }
    }

    pub fn pset_mut(&mut self, name: &str) -> &mut PropertySet {
        let at = self.psets.iter().position(|p| p.name == name).unwrap_or_else(|| {
            self.psets.push(PropertySet::new(name));
            self.psets.len() - 1
        });
        &mut self.psets[at]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::IdGen;
    use crate::pset::PValue;

    #[test]
    fn model_round_trips_through_json() {
        let mut ids = IdGen::new(7);
        let mut model = IfcModel::default();
        model.storeys.push(Storey::new("1NP", 0.0));
        let mut e = Element::new(ids.next_id(), "Stud-01", ElementClass::Member);
        e.predefined_type = Some("STUD".into());
        e.profile = Some(ColdFormedProfile {
            name: "C150/1.5".into(),
            kind: ProfileKind::C,
            web_depth_mm: 150.0,
            flange_width_mm: 50.0,
            lip_mm: 15.0,
            thickness_mm: 1.5,
        });
        e.pset_mut("Pset_MemberCommon").set("IsExternal", PValue::Bool(false));
        model.upsert_element(e);

        let json = serde_json::to_string(&model).unwrap();
        let back: IfcModel = serde_json::from_str(&json).unwrap();
        let e = back.element_by_source("Stud-01").unwrap();
        assert_eq!(e.class, ElementClass::Member);
        assert_eq!(e.profile.as_ref().unwrap().kind, ProfileKind::C);
        assert_eq!(e.psets[0].name, "Pset_MemberCommon");
    }

    #[test]
    fn upsert_replaces_the_same_source() {
        let mut ids = IdGen::new(1);
        let mut model = IfcModel::default();
        model.upsert_element(Element::new(ids.next_id(), "W1", ElementClass::Wall));
        let mut replacement = Element::new(ids.next_id(), "W1", ElementClass::Column);
        replacement.name = "Column W1".into();
        model.upsert_element(replacement);
        assert_eq!(model.elements.len(), 1);
        assert_eq!(model.elements[0].class, ElementClass::Column);
    }

    #[test]
    fn the_tree_shows_the_structure_down_to_parts_and_openings() {
        let mut ids = IdGen::new(3);
        let mut model = IfcModel::default();
        model.project.name = "House".into();
        model.buildings = vec![Building { global_id: Some(ids.next_id()), name: "A".into() }];
        model.storeys.push(Storey::new("1NP", 0.0));
        let mut wall = Element::new(ids.next_id(), "W1", ElementClass::Wall);
        wall.storey = Some("1NP".into());
        wall.openings.push(Opening { global_id: ids.next_id(), name: "Door hole".into(), filled_by: None });
        let mut stud = Element::new(ids.next_id(), "S1", ElementClass::Member);
        stud.parent = Some(wall.global_id.clone());
        let loose = Element::new(ids.next_id(), "Crane", ElementClass::Proxy);
        model.elements = vec![wall, stud, loose];

        assert_eq!(
            model.tree(),
            "Project: House\n  Site: Site\n    Building: A\n      Storey: 1NP (0 mm)\n        wall: W1  [1 openings]\n          member: S1\n      proxy: Crane\n"
        );
        // What a stored model leaves out is filled in.
        let short: IfcModel = serde_json::from_str(r#"{"project":{"name":"P"},"storeys":[{"name":"1NP","elevation_mm":0.0}]}"#).unwrap();
        assert_eq!((short.storeys[0].building, short.site.name.as_str()), (0, "Site"));
    }
}

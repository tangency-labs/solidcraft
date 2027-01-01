//! Appearances: how bodies, faces and components look (colour and opacity, with a name), kept
//! in the design. A face's appearance wins over its body's, a body's over its component's, and
//! a component's over the physical material's look; a body with none of these keeps the colour
//! it was imported with.

mod transfer;
pub use transfer::HandLooks;

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

use crate::Document;
use crate::document::BodyCreators;

/// A look: a name (a library entry's, or "Custom"), sRGB colour and opacity (1 = opaque).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "LookWire")]
pub struct Look {
    pub name: String,
    pub color: [u8; 3],
    #[serde(default = "opaque")]
    pub opacity: f64,
    /// The library entry it was copied from (`appearance.assign` with `entry`): a look with a receipt
    /// equals only a look with the same receipt, so `library.entry.update` replaces exactly its copies.
    #[serde(default, skip_serializing_if = "crate::library_origin::unsaved")]
    pub origin: Option<crate::library_origin::LibraryOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pbr: Option<crate::pbr_appearance::PbrParameters>,
    /// The glow it gives off by itself, as a lit LED does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emissive: Option<crate::emissive::Emissive>,
}

#[derive(Deserialize)]
struct LookWire {
    name: String,
    color: [u8; 3],
    #[serde(default = "opaque")]
    opacity: f64,
    #[serde(default, deserialize_with = "crate::library_origin::read")]
    origin: Option<crate::library_origin::LibraryOrigin>,
    #[serde(default)]
    pbr: Option<crate::pbr_appearance::PbrParameters>,
    #[serde(default)]
    emissive: Option<crate::emissive::Emissive>,
}

impl TryFrom<LookWire> for Look {
    type Error = String;
    fn try_from(value: LookWire) -> std::result::Result<Self, Self::Error> {
        if value.pbr.is_some() && value.opacity != 1.0 {
            return Err("opaque PBR requires opacity 1; refraction/transmission is not supported".into());
        }
        Ok(Self { name: value.name, color: value.color, opacity: value.opacity, pbr: value.pbr, emissive: value.emissive, origin: value.origin })
    }
}

fn opaque() -> f64 {
    1.0
}

/// The name a colour picked or typed in gets: no library entry's, no file's.
pub const CUSTOM: &str = "Custom";

/// The name of a colour a file gave without a name: `Custom(R,G,B)` when it is opaque, else
/// `Custom(R,G,B,opacity)`, the opacity to two decimals with at least one shown
/// (`Custom(196,199,204)`, `Custom(210,226,240,0.35)`), so the same colour always reads the same.
pub fn unnamed_colour(color: [u8; 3], opacity: f64) -> String {
    let hundredths = (if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 } * 100.0).round() as u32;
    let [r, g, b] = color;
    if hundredths == 100 {
        return format!("{CUSTOM}({r},{g},{b})");
    }
    let mut fraction = format!("{:02}", hundredths % 100);
    if fraction.ends_with('0') {
        fraction.pop();
    }
    format!("{CUSTOM}({r},{g},{b},{}.{fraction})", hundredths / 100)
}

impl Look {
    pub fn custom(color: [u8; 3], opacity: f64) -> Look {
        Look { name: CUSTOM.into(), color, opacity: opacity.clamp(0.0, 1.0), pbr: None, emissive: None, origin: None }
    }

    /// A colour read from a file: called what the file calls it, else [`unnamed_colour`].
    pub fn imported(color: [u8; 3], opacity: f64, name: Option<&str>) -> Look {
        let opacity = opacity.clamp(0.0, 1.0);
        let name = name.map_or_else(|| unnamed_colour(color, opacity), str::to_string);
        Look { name, color, opacity, pbr: None, emissive: None, origin: None }
    }

    /// The name to write with this look's colour in a file (a STEP `COLOUR_RGB` name): its own,
    /// unless it is the plain [`CUSTOM`], which says nothing.
    pub fn file_name(&self) -> Option<String> {
        (self.name != CUSTOM).then(|| self.name.clone()).and_then(|n| solidcraft_kernel::colour_name(&n))
    }
    pub fn opaque_surface(&self) -> crate::Result<Option<solidcraft_viewport::surface::OpaqueSurface>> {
        if self.pbr.is_some() && self.opacity != 1.0 {
            return Err(crate::DocError::Invalid("opaque PBR requires opacity 1".into()));
        }
        self.pbr.map(|p| p.surface(self.color).map_err(|e| crate::DocError::Invalid(e.to_string()))).transpose()
    }
    /// Whether this look is the one `wanted` describes: equal to it, or equal but for a library receipt
    /// `wanted` doesn't name. So a look given by its values finds the copies of a library entry too,
    /// and a look given with its receipt finds only that entry's copies.
    pub fn matches(&self, wanted: &Look) -> bool {
        self == wanted || (wanted.origin.is_none() && self.origin.is_some() && Look { origin: None, ..self.clone() } == *wanted)
    }
    /// Colour as 0–1 fractions.
    pub fn rgb(&self) -> [f32; 3] {
        self.color.map(|x| x as f32 / 255.0)
    }
    pub fn hex(&self) -> String {
        solidcraft_color::hex::format(self.color)
    }
}

/// A face's appearance: the face of `body` through `point` (world, on the face).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceLook {
    pub body: String,
    pub point: Vec3,
    pub look: Look,
    /// The face's persistent name (found first).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Strict semantic assignments never transfer to a nearby replacement face.
    #[serde(default, skip_serializing_if = "is_false")]
    pub strict_name: bool,
    /// A look a feature carried over from another face stays with the face's name. While no face
    /// has that name the look waits, and never goes to another face near its point.
    #[serde(default, skip_serializing_if = "is_false")]
    pub name_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate: Option<crate::config::FaceCertificate>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The look a body was imported with, carried through later features (which build new kernel
/// bodies without it): its colour and opacity, and its faces' colours by persistent face name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportedLook {
    pub color: Option<[f32; 3]>,
    pub opacity: Option<f32>,
    pub faces: BTreeMap<String, ([f32; 3], f32)>,
    /// The body colour's name in the file, if it had one.
    pub name: Option<String>,
    /// The names the file gives the faces' colours, by the same face names as `faces`.
    pub face_names: BTreeMap<String, String>,
}

impl ImportedLook {
    /// A body's imported look: its own kernel paint, else what it carries.
    pub fn of(b: &crate::ModelBody) -> Option<std::sync::Arc<ImportedLook>> {
        if b.body.paint().is_none() && b.body.color().is_none() {
            return b.imported.clone();
        }
        let names = crate::naming::face_names(b);
        let named = |f: &solidcraft_kernel::FacePaint| names.get(f.face).map(|n| crate::naming::strip_piece(n).to_string());
        let painted = b.body.paint().map_or(&[][..], |p| p.faces.as_slice());
        let faces = painted.iter().filter_map(|f| named(f).map(|n| (n, (f.color, f.opacity)))).collect();
        let face_names = painted.iter().filter_map(|f| Some((named(f)?, f.name.clone()?))).collect();
        Some(std::sync::Arc::new(ImportedLook {
            color: b.body.color(),
            opacity: b.body.paint().map(|p| p.opacity),
            faces,
            name: b.body.paint().and_then(|p| p.name.clone()),
            face_names,
        }))
    }

    /// `copy`, a copy of `source` with its faces in the same order, painted with this look.
    pub(crate) fn painted_on(&self, source: &crate::ModelBody, copy: solidcraft_kernel::Body) -> solidcraft_kernel::Body {
        let painted = |(face, name): (usize, &String)| {
            let name = crate::naming::strip_piece(name);
            let (color, opacity) = *self.faces.get(name)?;
            Some(solidcraft_kernel::FacePaint { face, color, opacity, name: self.face_names.get(name).cloned() })
        };
        let faces: Vec<_> =
            if self.faces.is_empty() { Vec::new() } else { crate::naming::face_names(source).iter().enumerate().filter_map(painted).collect() };
        let paint = solidcraft_kernel::Paint { opacity: self.opacity.unwrap_or(1.0), faces, name: self.name.clone(), layer: None };
        copy.with_color(self.color).with_paint(Some(paint))
    }
}

/// The design's appearances.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Appearances {
    /// By body name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bodies: BTreeMap<String, Look>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<FaceLook>,
    /// By component id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub components: BTreeMap<u64, Look>,
    /// By the id of the feature that made the faces, wherever they are now.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<u64, Look>,
}

impl Appearances {
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.faces.is_empty() && self.components.is_empty() && self.features.is_empty()
    }

    /// Bound bulk appearance operations, including designs read from untrusted files.
    pub fn check_budget(&self) -> crate::Result<()> {
        let maps = self.bodies.len().saturating_add(self.components.len()).saturating_add(self.features.len());
        if maps.saturating_add(self.faces.len()) > 100_000 {
            return Err(crate::DocError::Invalid("at most 100000 appearance overrides can be processed".into()));
        }
        Ok(())
    }

    /// Build a replacement without changing the source. Equality includes the label and
    /// every optical value, and the library receipt when `from` has one ([`Look::matches`]).
    /// Physical-material defaults are deliberately outside this scope.
    /// `None` means no change, allowing callers to preserve history and revision.
    pub fn replacing(&self, from: &Look, to: &Look, scope: Option<&AppearanceScope>) -> crate::Result<Option<(Self, usize)>> {
        self.check_budget()?;
        for look in [from, to] {
            if !look.opacity.is_finite() || !(0.0..=1.0).contains(&look.opacity) {
                return Err(crate::DocError::Invalid("opacity must be finite and in 0..1".into()));
            }
            look.opaque_surface()?;
        }
        if from == to {
            return Ok(None);
        }
        let body_in_scope = |body: &str| scope.is_none_or(|s| s.bodies.contains(body));
        let component_in_scope = |id: &u64| scope.is_none_or(|s| s.components.contains(id));
        let feature_in_scope = |id: &u64| scope.is_none_or(|s| s.features.contains(id));
        let count = self.bodies.iter().filter(|(body, look)| body_in_scope(body) && look.matches(from)).count()
            + self.faces.iter().filter(|face| body_in_scope(&face.body) && face.look.matches(from)).count()
            + self.components.iter().filter(|(id, look)| component_in_scope(id) && look.matches(from)).count()
            + self.features.iter().filter(|(id, look)| feature_in_scope(id) && look.matches(from)).count();
        if count == 0 {
            return Ok(None);
        }
        let mut replaced = self.clone();
        for (body, look) in &mut replaced.bodies {
            if body_in_scope(body) && look.matches(from) {
                *look = to.clone();
            }
        }
        for face in &mut replaced.faces {
            if body_in_scope(&face.body) && face.look.matches(from) {
                face.look = to.clone();
            }
        }
        for (id, look) in &mut replaced.components {
            if component_in_scope(id) && look.matches(from) {
                *look = to.clone();
            }
        }
        for (id, look) in &mut replaced.features {
            if feature_in_scope(id) && look.matches(from) {
                *look = to.clone();
            }
        }
        Ok(Some((replaced, count)))
    }
}

/// Exact override containers for replacement. A body includes its face overrides;
/// a component selects its own override, independently of the bodies it owns, and a
/// feature its own, wherever its faces are.
#[derive(Clone, Debug, Default)]
pub struct AppearanceScope {
    pub bodies: BTreeSet<String>,
    pub components: BTreeSet<u64>,
    pub features: BTreeSet<u64>,
}

/// A target in an evaluated model. Face indices are those of `model.faces`.
#[derive(Clone, Copy, Debug)]
pub enum AppearanceTarget<'a> {
    Body(&'a str),
    Face { body: &'a str, face: usize },
    Component(u64),
}

/// The override steps, in descending precedence. Imported paint is a display
/// fallback, not an override or physical material, and is not a step. A body's own
/// file colour does hide the look of a material from the same file, though: see
/// [`Document::appearance_chain`].
#[derive(Clone, Debug, PartialEq)]
pub struct AppearanceChain {
    /// Given to the face by hand.
    pub face: Option<Look>,
    /// Given to the feature that made the face.
    pub feature: Option<Look>,
    /// Carried over to the face by a feature with Transfer Appearance ([`FaceLook::name_only`]).
    pub transferred: Option<Look>,
    pub body: Option<Look>,
    pub component: Option<Look>,
    pub material: Option<Look>,
}

impl AppearanceChain {
    /// The four levels every target has, and the two that only a face can have where it has them.
    pub fn steps(&self) -> Vec<(&'static str, Option<&Look>)> {
        let mut steps = vec![("face", self.face.as_ref())];
        steps.extend(self.feature.as_ref().map(|look| ("feature", Some(look))));
        steps.extend(self.transferred.as_ref().map(|look| ("transferred", Some(look))));
        steps.extend([("body", self.body.as_ref()), ("component", self.component.as_ref()), ("material", self.material.as_ref())]);
        steps
    }

    pub fn active(&self) -> Option<&'static str> {
        self.steps().into_iter().find_map(|(step, look)| look.map(|_| step))
    }

    pub fn resolved(&self) -> Option<&Look> {
        self.steps().into_iter().find_map(|(_, look)| look)
    }
}

/// Where a look a body shows comes from, when no one assigned it in this design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookSource {
    /// The body's physical material.
    Material,
    /// The file the body was imported from.
    Imported,
}

/// A look shown on a body, or on one face of it (`face`, a B-rep face index), that no one
/// assigned in this design: [`Document::shown_unassigned_looks`].
#[derive(Clone, Debug, PartialEq)]
pub struct ShownLook {
    pub look: Look,
    pub source: LookSource,
    /// The body's definition name (the name appearances are assigned by).
    pub body: String,
    pub face: Option<usize>,
}

/// The built-in appearance library: (name, colour, opacity).
#[path = "../embedded/assets/appearances/library.rs"]
mod defaults;
pub use defaults::LIBRARY;
#[path = "../embedded/assets/appearances/opaque_finishes.rs"]
mod finishes;
pub use finishes::OPAQUE_FINISHES;

/// A library appearance by name (case-insensitive).
pub fn library(name: &str) -> Option<Look> {
    LIBRARY
        .iter()
        .find(|(n, _, _)| n.eq_ignore_ascii_case(name.trim()))
        .map(|(n, c, o)| Look { name: n.to_string(), color: *c, opacity: *o, pbr: None, emissive: None, origin: None })
        .or_else(|| {
            let (name, color, metallic, roughness) = OPAQUE_FINISHES.iter().find(|(n, ..)| n.eq_ignore_ascii_case(name.trim()))?;
            let pbr = crate::pbr_appearance::PbrParameters::new(*metallic, *roughness, 1.5).ok()?;
            Some(Look { name: (*name).to_string(), color: *color, opacity: 1.0, pbr: Some(pbr), emissive: None, origin: None })
        })
        .or_else(|| crate::appearance_pack::find(name)?.opaque_look().ok())
}

/// The look a built-in physical material gives a body that has no appearance of its own: its row's
/// look in [`crate::MATERIALS`]. The name is found as the material's density is (case-insensitive,
/// spaces trimmed), so a body stored as `steel` looks like the Steel it weighs as.
pub fn material_look(material: &str) -> Option<Look> {
    let (name, _, look) = crate::MATERIALS.iter().find(|(n, ..)| n.eq_ignore_ascii_case(material.trim()))?;
    let (color, opacity) = (*look)?;
    Some(Look { name: name.to_string(), color, opacity, pbr: None, emissive: None, origin: None })
}

/// Whether a model body has a colour of its own from the file it came from: its kernel paint
/// (an imported or painted body colour), or the imported colour later features carry. Built
/// bodies have neither. Face colours alone do not count: the faces show them anyway.
fn has_file_colour(body: &crate::ModelBody) -> bool {
    body.body.color().is_some() || body.imported.as_ref().is_some_and(|look| look.color.is_some())
}

impl Document {
    /// Read the same precedence used by body and face display resolution. Components
    /// have no material assignment of their own: the material step is present only
    /// when their directly owned bodies all have the same material look. Empty or
    /// mixed components have no material step. Root is not an assignable component.
    /// A body (or face) target whose body has a colour of its own from its file, and still the
    /// material that file gave it, has no material step either, as [`Self::model_body_look`]
    /// shows it (#25169).
    pub fn appearance_chain(&self, state: &crate::ModelState, target: AppearanceTarget<'_>) -> crate::Result<AppearanceChain> {
        self.appearances.check_budget()?;
        match target {
            AppearanceTarget::Body(name) | AppearanceTarget::Face { body: name, .. } => {
                let body = state.body(name).ok_or_else(|| crate::DocError::Invalid(format!("no body `{name}`")))?;
                let mut chain = self.body_appearance_chain(
                    body.definition_name(),
                    self.model_body_component(body),
                    &BodyCreators::search(self),
                    has_file_colour(body),
                );
                if let AppearanceTarget::Face { face, .. } = target {
                    if face >= body.body.face_count() {
                        return Err(crate::DocError::Invalid("unknown face index".into()));
                    }
                    let on_face = |looks: Vec<(usize, Look)>| looks.into_iter().find_map(|(index, look)| (index == face).then_some(look));
                    chain.face = on_face(self.hand_face_colors(body));
                    chain.feature = on_face(self.feature_face_colors(body));
                    chain.transferred = on_face(self.transferred_looks(body));
                }
                Ok(chain)
            }
            AppearanceTarget::Component(id) => {
                if id == 0 || !self.components.iter().any(|c| c.id == id) {
                    return Err(crate::DocError::Invalid("unknown or root component".into()));
                }
                if state.bodies.len() > 100_000 {
                    return Err(crate::DocError::Invalid("too many bodies to read a component appearance chain".into()));
                }
                // Legacy ownership can refer to a feature. Index it once, rather
                // than scanning the timeline for each body of a large component.
                let features: BTreeMap<_, _> = self.features.iter().rev().map(|f| (f.id, f.component)).collect();
                let owner = |b: &&crate::ModelBody| {
                    if b.transferred || b.source_name.is_some() {
                        b.component
                    } else {
                        self.body_components.get(&b.name).copied().or_else(|| features.get(&b.feature).copied()).unwrap_or(0)
                    }
                };
                let creators = BodyCreators::indexed(self);
                let mut materials = state
                    .bodies
                    .iter()
                    .filter(|b| owner(b) == id)
                    .map(|b| self.resolved_body_material_with(b.definition_name(), &creators).and_then(|m| self.material_look(m)));
                let material = materials.next().flatten().filter(|first| materials.all(|look| look.as_ref() == Some(first)));
                Ok(AppearanceChain {
                    face: None,
                    feature: None,
                    transferred: None,
                    body: None,
                    component: self.appearances.components.get(&id).cloned(),
                    material,
                })
            }
        }
    }

    /// A body's chain. `creators` finds the features that made the body and its seeds, for its
    /// material ([`BodyCreators::indexed`] when building the chains of many bodies).
    /// `file_colour`: the body has a colour of its own from its file (see [`has_file_colour`]).
    /// While its material is still the one that same file gave it ([`Self::material_from_file`]),
    /// the file states both, and its colour is what the part looks like there: the material step
    /// is left out and the body shows the file colour through [`Self::display_look_with_look`], as
    /// it did before imports brought materials. A material assigned since the import shows its
    /// look over the file colour, as it always has. Assigned face, body and component looks rank
    /// above both (#25169).
    fn body_appearance_chain<'a>(&'a self, name: &str, component: u64, creators: &BodyCreators<'a>, file_colour: bool) -> AppearanceChain {
        let file_wins = file_colour && self.material_from_file_with(name, creators);
        AppearanceChain {
            face: None,
            feature: None,
            transferred: None,
            body: self.appearances.bodies.get(name).cloned(),
            component: (component != 0).then(|| self.appearances.components.get(&component).cloned()).flatten(),
            material: if file_wins {
                None
            } else {
                self.resolved_body_material_with(name, creators).and_then(|material| self.material_look(material))
            },
        }
    }

    /// Resolve a picked face through the same appearance chain used by the viewport.
    pub fn model_face_look(&self, body: &crate::ModelBody, face: usize) -> Option<Look> {
        self.face_colors(body).into_iter().find(|(index, _)| *index == face).map(|(_, look)| look).or_else(|| self.model_display_look(body))
    }

    /// Body appearance including the imported fallback, given an already-resolved [`Self::model_body_look`].
    pub(crate) fn display_look_with_look(body: &crate::ModelBody, look: Option<Look>) -> Option<Look> {
        look.or_else(|| {
            let color = body.body.color().or_else(|| body.imported.as_ref().and_then(|p| p.color))?;
            let name = match body.body.color() {
                Some(_) => body.body.paint().and_then(|p| p.name.as_deref()),
                None => body.imported.as_ref().and_then(|p| p.name.as_deref()),
            };
            Some(Look::imported(color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8), Self::body_opacity_with_look(body, None), name))
        })
    }

    /// Body appearance including the imported fallback used by `body_color`.
    pub fn model_display_look(&self, body: &crate::ModelBody) -> Option<Look> {
        Self::display_look_with_look(body, self.model_body_look(body))
    }

    /// Distinct appearances used by an object, including its face overrides. `None` is
    /// the unassigned/imported body appearance. Repeated faces count as one object user.
    pub fn model_used_looks(&self, body: &crate::ModelBody) -> Vec<Option<Look>> {
        let faces = self.face_colors(body);
        let mut looks = Vec::new();
        if faces.len() < body.body.face_count() || faces.is_empty() {
            looks.push(self.model_display_look(body));
        }
        for (_, look) in faces {
            let look = Some(look);
            if !looks.contains(&look) {
                looks.push(look);
            }
        }
        looks
    }

    /// The looks bodies show that no one assigned in this design (#14856): imported face colours
    /// that no face look of the design covers, and on a body with no body or component look, its
    /// physical material's look, else the colour it was imported with. A body look counts only
    /// where some face has no look of its own. A body is listed by its definition name, once
    /// however often it is placed; a body with no colour of its own gives nothing.
    pub fn shown_unassigned_looks(&self, state: &crate::ModelState) -> Vec<ShownLook> {
        let owners = self.model_body_components(state);
        let overrides = self.face_overrides_by_body();
        let creators = BodyCreators::indexed(self);
        let mut faces_done = std::collections::HashSet::new();
        let mut body_done = std::collections::HashSet::new();
        let mut out = Vec::new();
        for (b, owner) in state.bodies.iter().zip(owners) {
            let name = b.definition_name();
            if body_done.contains(name) {
                continue;
            }
            // Face looks belong to the definition; a placement's component can only change
            // whether the body look shows.
            let mut covered = BTreeSet::new();
            let mut authored = Vec::new();
            self.apply_face_overrides_ranked(b, overrides.get(name).map_or(&[][..], Vec::as_slice), &mut authored);
            covered.extend(authored.iter().map(|(face, _)| *face));
            for (face, look) in self.imported_face_colors(b) {
                if covered.insert(face) && !faces_done.contains(name) {
                    out.push(ShownLook { look, source: LookSource::Imported, body: name.to_string(), face: Some(face) });
                }
            }
            faces_done.insert(name.to_string());
            let chain = self.body_appearance_chain(name, owner, &creators, has_file_colour(b));
            if chain.body.is_some() || chain.component.is_some() || covered.range(..b.body.face_count()).count() >= b.body.face_count().max(1) {
                continue;
            }
            body_done.insert(name.to_string());
            let shown = match chain.material {
                Some(look) => Some((look, LookSource::Material)),
                None => Self::display_look_with_look(b, None).map(|look| (look, LookSource::Imported)),
            };
            if let Some((look, source)) = shown {
                out.push(ShownLook { look, source, body: name.to_string(), face: None });
            }
        }
        out
    }

    /// Shared definition appearance for a computed occurrence body whose owning component is
    /// already known, its material found through `creators` (see [`Self::body_appearance_chain`]).
    pub(crate) fn model_body_look_in<'a>(&'a self, body: &crate::ModelBody, component: u64, creators: &BodyCreators<'a>) -> Option<Look> {
        self.body_appearance_chain(body.definition_name(), component, creators, has_file_colour(body)).resolved().cloned()
    }

    /// Shared definition appearance for a computed occurrence body.
    pub fn model_body_look(&self, body: &crate::ModelBody) -> Option<Look> {
        self.model_body_look_in(body, self.model_body_component(body), &BodyCreators::search(self))
    }

    /// Effective body opacity given an already-resolved [`Self::model_body_look`].
    pub(crate) fn body_opacity_with_look(body: &crate::ModelBody, look: Option<&Look>) -> f64 {
        look.map(|look| look.opacity)
            .or_else(|| body.body.paint().map(|paint| paint.opacity as f64))
            .or_else(|| body.imported.as_ref().and_then(|paint| paint.opacity.map(f64::from)))
            .unwrap_or(1.0)
    }

    /// Effective body opacity, including paint carried from an imported body.
    pub fn model_body_opacity(&self, body: &crate::ModelBody) -> f64 {
        Self::body_opacity_with_look(body, self.model_body_look(body).as_ref())
    }
    /// A body's look (without face appearances): its own, else its component's, else its
    /// material's. This reads the design alone, by name, so it cannot see a colour the body has
    /// from its file; for a model body use [`Self::model_body_look`], which can.
    pub fn body_look(&self, name: &str, feature: u64) -> Option<Look> {
        self.body_appearance_chain(name, self.body_component(name, feature), &BodyCreators::search(self), false).resolved().cloned()
    }

    /// Face appearances on a body: (point on the face, look).
    pub fn face_looks(&self, body: &str) -> Vec<(Vec3, Look)> {
        self.appearances.faces.iter().filter(|f| f.body == body).map(|f| (f.point, f.look.clone())).collect()
    }

    /// The faces of a body with appearances of their own: (B-rep face index, look). An
    /// appearance given to a face by hand wins over that of the feature that made the face, which
    /// wins over one another feature carried to it. Of two of a kind, the later one wins.
    pub fn face_colors(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        self.face_colors_with_overrides(b, &self.face_overrides(b))
    }

    /// [`Self::face_colors`] without what the features that made the faces give them.
    pub fn face_colors_besides_features(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        let mut out = self.imported_face_colors(b);
        self.apply_own_face_overrides(b, &self.face_overrides(b), &mut out);
        out
    }

    /// Imported paint alone, after applying body-appearance precedence.
    pub(crate) fn imported_face_colors(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        // An assigned body appearance replaces imported paint; design face appearances still win.
        let to8 = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.appearances.bodies.contains_key(b.definition_name()) {
            Vec::new()
        } else {
            match b.body.paint() {
                Some(p) => p.faces.iter().map(|f| (f.face, Look::imported(f.color.map(to8), f.opacity as f64, f.name.as_deref()))).collect(),
                // Carried from an earlier version of the body: by face name (worked out only here:
                // the viewport asks every body for its face colours on every change).
                None => match &b.imported {
                    Some(imp) => crate::naming::face_names(b)
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| {
                            let n = crate::naming::strip_piece(n);
                            imp.faces.get(n).map(|(c, o)| (i, Look::imported(c.map(to8), *o as f64, imp.face_names.get(n).map(String::as_str))))
                        })
                        .collect(),
                    None => Vec::new(),
                },
            }
        }
    }

    /// Design-authored face looks, without imported STEP paint. Linked designs carry
    /// these independently so an inherited body look does not hide their face overrides.
    pub fn authored_face_colors(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        let mut out = Vec::new();
        self.apply_face_overrides_ranked(b, &self.face_overrides(b), &mut out);
        out
    }

    /// [`Self::authored_face_colors`] without what the features that made the faces give them: the
    /// looks saved for the faces themselves. A copy of these must not take in a feature's look,
    /// which reaches the copied faces by itself and would stay behind when it changes.
    pub fn own_face_colors(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        let mut out = Vec::new();
        self.apply_own_face_overrides(b, &self.face_overrides(b), &mut out);
        out
    }

    /// The faces of `b` that show a look someone gave them.
    pub fn hand_face_colors(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        let mut out = Vec::new();
        self.apply_face_overrides_from(b, self.face_overrides(b).into_iter().filter(|f| !f.name_only), &mut out);
        out
    }

    /// The faces of `b` a feature carried a look to, shown or not.
    fn transferred_looks(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        let mut out = Vec::new();
        self.apply_face_overrides_from(b, self.face_overrides(b).into_iter().filter(|f| f.name_only), &mut out);
        out
    }

    /// The faces of `b` made by a feature with a look of its own, in face order, whether they show
    /// it or one given to the face covers it.
    pub fn feature_face_colors(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        self.feature_look_faces(b).faces.into_iter().map(|(face, look)| (face, look.clone())).collect()
    }

    /// [`Self::feature_face_colors`], with the faces left out because their maker is not certain.
    pub fn feature_look_faces(&self, b: &crate::ModelBody) -> crate::feature_faces::FeatureFaces<&Look> {
        let looks = &self.appearances.features;
        if looks.is_empty() { Default::default() } else { crate::feature_faces::feature_faces(b, |id| looks.get(&id)) }
    }

    /// The faces of `b` that show the look of the feature that made them.
    pub fn shown_feature_faces(&self, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        let mut faces = self.feature_face_colors(b);
        if !faces.is_empty() {
            let by_hand: std::collections::HashSet<usize> = self.hand_face_colors(b).into_iter().map(|(face, _)| face).collect();
            faces.retain(|(face, _)| !by_hand.contains(face));
        }
        faces
    }

    /// The faces of `b` that show the look of a feature `of` takes, each with a point on it, where
    /// `b` is: what a face needs as a look of its own to look the same without that feature.
    pub fn feature_looks_on_faces(&self, b: &crate::ModelBody, of: impl Fn(u64) -> bool) -> Vec<(usize, Vec3, Look)> {
        let looks = &self.appearances.features;
        if looks.is_empty() {
            return Vec::new();
        }
        let mut faces = self.feature_look_faces(b).faces;
        // A face two features made and only one of them keeps would lose the look they share.
        let left: std::collections::HashSet<usize> = crate::feature_faces::feature_faces(b, |id| looks.contains_key(&id).then(|| of(id)))
            .faces
            .into_iter()
            .filter_map(|(face, taken)| (!taken).then_some(face))
            .collect();
        faces.retain(|(face, _)| !left.contains(face));
        if faces.is_empty() {
            return Vec::new();
        }
        let by_hand: std::collections::HashSet<usize> = self.hand_face_colors(b).into_iter().map(|(face, _)| face).collect();
        let spots = crate::naming::face_spots(b);
        faces
            .into_iter()
            .filter(|(face, _)| !by_hand.contains(face))
            .filter_map(|(face, look)| Some((face, spots.get(face).copied().flatten()?.point, look.clone())))
            .collect()
    }

    /// Group design-authored face overrides by definition body name once, for `O(B + F)` lookups.
    pub(crate) fn face_overrides_by_body(&self) -> std::collections::HashMap<&str, Vec<&FaceLook>> {
        let mut by_body: std::collections::HashMap<&str, Vec<&FaceLook>> = std::collections::HashMap::new();
        for f in &self.appearances.faces {
            by_body.entry(f.body.as_str()).or_default().push(f);
        }
        by_body
    }

    /// [`Self::face_colors`] using a pre-grouped slice of authored overrides for `b.definition_name()`.
    pub(crate) fn face_colors_with_overrides(&self, b: &crate::ModelBody, overrides: &[&FaceLook]) -> Vec<(usize, Look)> {
        let mut out = self.imported_face_colors(b);
        self.apply_face_overrides_ranked(b, overrides, &mut out);
        out
    }

    /// How many faces of `b` show an appearance given to a face or its feature, each counted once.
    pub fn painted_faces_found(&self, b: &crate::ModelBody) -> usize {
        self.authored_face_colors(b).len()
    }

    /// For each of the design's face appearances, in their order, the faces of `b` that show it, by
    /// index in ascending order: every piece of a face cut since it was painted. A face shows the
    /// last appearance given to it, one given by hand over one carried to it, so each is named
    /// once. Each comes with a point on it, where `b` is: the appearance's own while that lies on
    /// it ([`crate::naming::FaceHit::exact_pick`]). A strict appearance names one certified face, and
    /// one of another body none of these: both have no faces here.
    pub fn face_look_pieces(&self, b: &crate::ModelBody) -> Vec<Vec<(usize, Vec3)>> {
        let mut shown = BTreeSet::new();
        let mut pieces = vec![Vec::new(); self.appearances.faces.len()];
        for carried in [false, true] {
            for (face, piece) in self.appearances.faces.iter().zip(&mut pieces).rev().filter(|(face, _)| face.name_only == carried) {
                if face.strict_name || face.body != b.definition_name() {
                    continue;
                }
                let mut found = Vec::new();
                self.apply_face_overrides_from(b, std::iter::once(face), &mut found);
                found.sort_unstable_by_key(|(index, _)| *index);
                let at = crate::apply_point(&b.source_transform, face.point);
                let point = |index| crate::name_lookup::exact_pick_on(b, index, at).unwrap_or(at);
                *piece = found.iter().filter(|(index, _)| shown.insert(*index)).map(|&(index, _)| (index, point(index))).collect();
            }
        }
        pieces
    }

    /// The saved looks of the faces of `b`.
    fn face_overrides(&self, b: &crate::ModelBody) -> Vec<&FaceLook> {
        self.appearances.faces.iter().filter(|f| f.body == b.definition_name()).collect()
    }

    /// Everything the design says of the faces of `b`, the highest rank last: what features
    /// carried over, then what the features that made the faces have, then what was given by hand.
    fn apply_face_overrides_ranked(&self, b: &crate::ModelBody, overrides: &[&FaceLook], out: &mut Vec<(usize, Look)>) {
        let made = self.feature_look_faces(b).faces;
        if made.is_empty() {
            return self.apply_own_face_overrides(b, overrides, out);
        }
        self.apply_face_overrides_from(b, overrides.iter().copied().filter(|f| f.name_only), out);
        let mut table = FaceColorSlots::from_initial(std::mem::take(out));
        for (face, look) in made {
            table.set(face, look.clone());
        }
        *out = table.into_vec();
        self.apply_face_overrides_from(b, overrides.iter().copied().filter(|f| !f.name_only), out);
    }

    /// [`Self::apply_face_overrides_ranked`] without the features' looks.
    fn apply_own_face_overrides(&self, b: &crate::ModelBody, overrides: &[&FaceLook], out: &mut Vec<(usize, Look)>) {
        self.apply_face_overrides_from(b, overrides.iter().copied().filter(|f| f.name_only), out);
        self.apply_face_overrides_from(b, overrides.iter().copied().filter(|f| !f.name_only), out);
    }

    fn apply_face_overrides_from<'a>(&self, b: &crate::ModelBody, overrides: impl IntoIterator<Item = &'a FaceLook>, out: &mut Vec<(usize, Look)>) {
        let overrides: Vec<&FaceLook> = overrides.into_iter().collect();
        if overrides.is_empty() {
            return;
        }
        let face_count = b.body.face_count();
        let names_cell: std::cell::OnceCell<std::sync::Arc<crate::history_names::Names>> = std::cell::OnceCell::new();
        let mut lookup: Option<crate::name_lookup::FaceNameLookup<'_>> = None;
        let seam_adj_cell: std::cell::OnceCell<HashMap<usize, Vec<usize>>> = std::cell::OnceCell::new();
        let mut slots: Option<FaceColorSlots> = None;

        for f in &overrides {
            let (p, look) = (crate::apply_point(&b.source_transform, f.point), f.look.clone());
            if f.strict_name {
                let Some(name) = f.name.as_ref() else { continue };
                let Some(origin_feature) = crate::persistent_name::made_by(name) else {
                    continue;
                };
                let target = crate::config::ConfigFaceTarget {
                    body: f.body.clone(),
                    origin_feature,
                    // A Split Face piece by its own name is that piece; any other name, the face.
                    name: if crate::history_names::names_split_piece(name) { name.clone() } else { crate::naming::strip_piece(name).into() },
                    point: f.point,
                    certificate: f.certificate.clone(),
                };
                let Ok(indices) = self.configuration_face_indices(b, &target) else { continue };
                if !indices.is_empty() {
                    let table = slots.get_or_insert_with(|| FaceColorSlots::from_initial(std::mem::take(out)));
                    for index in indices {
                        table.set(index, look.clone());
                    }
                }
                continue;
            }
            // By name: the named face, every piece a later feature cut it into and the same-named
            // pieces joined to them. A Split Face piece shares its colour across an unsplit
            // curved-surface seam, where the last colour given to either side wins, and never
            // across a split line (#34786), one that lies on a seam and cut nothing included
            // (#39630). The cap of one profile of an extrude is named by its own sides, so the
            // other profiles' caps are not it. Else by the point.
            if let Some(n) = &f.name {
                let lookup = lookup.get_or_insert_with(|| {
                    let names = names_cell.get_or_init(|| crate::naming::names(b));
                    crate::name_lookup::FaceNameLookup::new(names)
                });
                let named = lookup.look_faces(n, face_count);
                let hits = if lookup.is_split_piece_match(n, &named) {
                    let seam_adj = seam_adj_cell.get_or_init(|| seam_adjacency(b));
                    let candidates = lookup.faces_with_stem_slice(n);
                    seam_joined(seam_adj, candidates, named)
                } else if named.is_empty() {
                    let candidates = lookup.faces_with_stem_slice(n);
                    if crate::history_names::names_split_piece(n) {
                        let seam_adj = seam_adj_cell.get_or_init(|| seam_adjacency(b));
                        near_seam_pieces(b, seam_adj, candidates, p)
                    } else {
                        near_pieces(b, candidates.to_vec(), p)
                    }
                } else {
                    let candidates = lookup.faces_with_stem_slice(n);
                    if isolated_named_face(b, candidates, &named) { named } else { joined(b, candidates, named) }
                };
                if !hits.is_empty() {
                    let table = slots.get_or_insert_with(|| FaceColorSlots::from_initial(std::mem::take(out)));
                    for i in hits {
                        table.set(i, look.clone());
                    }
                    continue;
                }
                // The feature that made the face is deleted, suppressed or rolled back: the face is
                // gone, so the look waits unattached instead of moving to whatever face is near its
                // point (#23861). A carried look waits whenever its face is gone, such as the floor
                // of a pocket above a part that has become too low for it.
                if f.name_only || self.face_maker_out_of_effect(n) {
                    continue;
                }
            }
            if !f.strict_name
                && let Some(i) = face_index_at(b, p)
            {
                slots.get_or_insert_with(|| FaceColorSlots::from_initial(std::mem::take(out))).set(i, look);
            }
        }

        if let Some(table) = slots {
            *out = table.into_vec();
        }
    }

    /// Whether the feature named by a face name's `F<n>:` is deleted, suppressed or after the
    /// rollback marker, so none of its faces can be on a body now.
    fn face_maker_out_of_effect(&self, face_name: &str) -> bool {
        let Some(id) = crate::persistent_name::made_by(face_name) else { return false };
        !self.feature_in_effect(id)
    }
}

/// Many disjoint caps of one extrude share a stem. If the single face named by the paint
/// has no edge in common with another candidate, no chain of joined pieces can start there.
/// Only walk that face's edges. FaceNameLookup indexes each stem in increasing face order.
fn isolated_named_face(b: &crate::ModelBody, candidates: &[usize], named: &[usize]) -> bool {
    let [seed] = named else { return false };
    if candidates.is_empty() || candidates == named {
        return true;
    }
    let topology = b.body.topology();
    let Some(loops) = topology.face_edge_loops(*seed) else { return false };
    for (edge, _) in loops.into_iter().flatten() {
        let Some(mut uses) = topology.edge_uses(edge as usize) else { return false };
        if uses.any(|u| u.face as usize != *seed && candidates.binary_search(&(u.face as usize)).is_ok()) {
            return false;
        }
    }
    true
}

/// Compact slot table maintaining last-writer order for `(face_index, Look)` pairs in `O(1)`
/// amortized per write instead of `Vec::retain`'s `O(K)` scan.
struct FaceColorSlots {
    entries: Vec<Option<(usize, Look)>>,
    slots: HashMap<usize, usize>,
    /// Additional initial slots when imported paint listed the same face index more than once.
    dup_slots: HashMap<usize, Vec<usize>>,
}

impl FaceColorSlots {
    fn from_initial(initial: Vec<(usize, Look)>) -> Self {
        let mut entries = Vec::with_capacity(initial.len());
        let mut slots = HashMap::with_capacity(initial.len());
        let mut dup_slots: HashMap<usize, Vec<usize>> = HashMap::new();
        for (face, look) in initial {
            let pos = entries.len();
            entries.push(Some((face, look)));
            if let Some(prev) = slots.insert(face, pos) {
                dup_slots.entry(face).or_default().push(prev);
            }
        }
        Self { entries, slots, dup_slots }
    }

    fn set(&mut self, face: usize, look: Look) {
        let pos = self.entries.len();
        if let Some(prev) = self.slots.insert(face, pos) {
            if let Some(slot) = self.entries.get_mut(prev) {
                *slot = None;
            }
            if !self.dup_slots.is_empty()
                && let Some(dups) = self.dup_slots.remove(&face)
            {
                for dup in dups {
                    if let Some(slot) = self.entries.get_mut(dup) {
                        *slot = None;
                    }
                }
            }
        }
        self.entries.push(Some((face, look)));
    }

    fn into_vec(self) -> Vec<(usize, Look)> {
        self.entries.into_iter().flatten().collect()
    }
}

/// Adjacency map of faces meeting along an unsplit curved-surface seam (never across an authored
/// Split Face line). A split line drawn exactly on the seam cuts no new edge, so the kernel does
/// not know it: there the names tell the sides apart (`#[F3:split:left]`, `#[F3:split:right]`).
fn seam_adjacency(b: &crate::ModelBody) -> HashMap<usize, Vec<usize>> {
    let names = crate::naming::names(b);
    let sides = |face: usize| -> BTreeSet<&str> {
        let (core, _) = names.faces.get(face).map_or(("", ""), |n| crate::history_names::instance_suffix(n));
        let around = crate::piece_names::piece_parts(core).map(|(_, around)| around).unwrap_or_default();
        around.into_iter().filter(|q| crate::history_names::is_piece_role(q)).collect()
    };
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::new();
    for (x, y) in solidcraft_kernel::seam_face_pairs(&b.body).into_iter().filter(|&(x, y)| sides(x) == sides(y)) {
        adj.entry(x).or_default().push(y);
        adj.entry(y).or_default().push(x);
    }
    adj
}

/// `group` with every face of `candidates` reachable from it solely through unsplit curved-surface
/// seams (`seam_adj`).
fn seam_joined(seam_adj: &HashMap<usize, Vec<usize>>, candidates: &[usize], mut group: Vec<usize>) -> Vec<usize> {
    if group.is_empty() || seam_adj.is_empty() {
        group.sort_unstable();
        return group;
    }
    let wanted: std::collections::HashSet<usize> = candidates.iter().copied().collect();
    let mut seen: std::collections::HashSet<usize> = group.iter().copied().collect();
    let mut queue = group.clone();
    while let Some(g) = queue.pop() {
        let Some(neighbours) = seam_adj.get(&g) else { continue };
        for &h in neighbours {
            if wanted.contains(&h) && seen.insert(h) {
                group.push(h);
                queue.push(h);
            }
        }
    }
    group.sort_unstable();
    group
}

/// Point-fallback for a split-piece name whose numbered piece is gone: stays on the piece holding
/// `p` and any sibling connected to it across an unsplit curved-surface seam, never crossing an
/// authored split line.
fn near_seam_pieces(b: &crate::ModelBody, seam_adj: &HashMap<usize, Vec<usize>>, hits: &[usize], p: Vec3) -> Vec<usize> {
    if hits.is_empty() {
        return Vec::new();
    }
    let face_count = b.body.face_count();
    let mut candidates: Vec<usize> = hits.iter().copied().filter(|&face| face < face_count).collect();
    candidates.sort_unstable();
    candidates.dedup();
    let hit_within = |tolerance: f64| candidates.iter().copied().find(|&face| b.body.point_lies_on_face(face, p, tolerance).ok().flatten().is_some());
    let size = b.body.size();
    let seed = [1e-6, 1e-4, 1e-2].into_iter().find_map(|k| hit_within(size * k + 1e-9)).or_else(|| hit_within(pick_tolerance(b)));
    let Some(seed) = seed else { return Vec::new() };
    seam_joined(seam_adj, &candidates, vec![seed])
}

/// `named` together with any sibling pieces sharing `face_name`'s stem across an unsplit
/// curved-surface seam (never across a split line). Used by linked-component inheritance when a
/// locally removed split-piece override blocks re-inheriting the same logical half.
pub fn seam_connected_split_pieces(b: &crate::ModelBody, face_name: &str, named: &[usize]) -> Vec<usize> {
    let seam_adj = seam_adjacency(b);
    let candidates = crate::naming::faces_with_stem(b, face_name);
    seam_joined(&seam_adj, &candidates, named.to_vec())
}

/// Of faces sharing one name stem, those joined (by shared B-rep edges) to the one that holds `p`:
/// when the stored name no longer names any face, the same-named caps of separate profiles of one
/// extrude are still left out.
fn near_pieces(b: &crate::ModelBody, hits: Vec<usize>, p: Vec3) -> Vec<usize> {
    if hits.len() < 2 {
        return hits;
    }
    let face_count = b.body.face_count();
    let mut candidates: Vec<usize> = hits.iter().copied().filter(|&face| face < face_count).collect();
    candidates.sort_unstable();
    candidates.dedup();
    let hit_within = |tolerance: f64| candidates.iter().copied().find(|&face| b.body.point_lies_on_face(face, p, tolerance).ok().flatten().is_some());
    // Tightest tolerance first: on a thin body the face behind the picked one is also within the pick tolerance.
    let size = b.body.size();
    let seed = [1e-6, 1e-4, 1e-2].into_iter().find_map(|k| hit_within(size * k + 1e-9)).or_else(|| hit_within(pick_tolerance(b)));
    let Some(seed) = seed else { return hits };
    joined(b, &hits, vec![seed])
}

/// `group` with every face of `hits` joined to it through shared B-rep edges, sorted.
fn joined(b: &crate::ModelBody, hits: &[usize], mut group: Vec<usize>) -> Vec<usize> {
    if group.is_empty() || hits.iter().all(|h| group.contains(h)) {
        group.sort_unstable();
        return group;
    }
    let relevant: std::collections::HashSet<usize> = hits.iter().chain(&group).copied().collect();
    let mut adj: HashMap<usize, Vec<usize>> = HashMap::with_capacity(relevant.len());
    let topology = b.body.topology();
    for e in 0..topology.edge_count() {
        let faces = topology.edge_faces(e);
        for (idx, &x) in faces.iter().enumerate().filter(|(_, f)| relevant.contains(f)) {
            for &y in faces.iter().skip(idx + 1).filter(|f| relevant.contains(f)) {
                if x != y {
                    adj.entry(x).or_default().push(y);
                    adj.entry(y).or_default().push(x);
                }
            }
        }
    }
    let wanted: std::collections::HashSet<usize> = hits.iter().copied().collect();
    let mut seen: std::collections::HashSet<usize> = group.iter().copied().collect();
    let mut queue = group.clone();
    while let Some(g) = queue.pop() {
        let Some(neighbours) = adj.get(&g) else { continue };
        for &h in neighbours {
            if wanted.contains(&h) && seen.insert(h) {
                group.push(h);
                queue.push(h);
            }
        }
    }
    group.sort_unstable();
    group
}

/// The B-rep face of a body nearest a point (within 5% of the body's size).
pub fn face_index_at(b: &crate::ModelBody, p: Vec3) -> Option<usize> {
    let (d, f) = nearest_face(b, p)?;
    (d <= pick_tolerance(b)).then_some(f)
}

/// The one face of `b` a pick names where it must name exactly one (a face edited in place):
/// `Ok` the face that holds `p` exactly on its surface and trim ([`faces_within`] at the body's
/// tolerance), or, where no face holds it, the face it snaps to: the one whose exact surface
/// and trim come nearest it within [`pick_tolerance`] (the kernel's minimum-distance solve, each
/// face as trimmed), when no other face comes as near (within the body's tolerance). `Err` the
/// faces that hold it, or are as near it, where there are several (a point on or off an edge or
/// a corner names none of them), and no faces where it snaps to none. The display mesh never
/// chooses between faces.
pub fn one_face_at(b: &crate::ModelBody, p: Vec3) -> Result<usize, Vec<usize>> {
    let tolerance = b.body.tolerance();
    match faces_within(b, p, tolerance).as_slice() {
        [] => {}
        &[face] => return Ok(face),
        several => return Err(several.to_vec()),
    }
    let reach = pick_tolerance(b);
    let at = [p.x, p.y, p.z];
    let mut near: Vec<(f64, usize)> = (0..b.body.face_count())
        .filter_map(|face| b.body.closest_to_point(&[face], &[], at).ok().flatten().map(|c| (c.distance, face)))
        .filter(|&(d, _)| d <= reach)
        .collect();
    near.sort_by(|x, y| x.0.total_cmp(&y.0));
    let Some(&(nearest, face)) = near.first() else { return Err(Vec::new()) };
    let mut tied: Vec<usize> = near.iter().take_while(|(d, _)| *d - nearest <= tolerance).map(|&(_, f)| f).collect();
    if tied.len() == 1 {
        return Ok(face);
    }
    tied.sort_unstable();
    Err(tied)
}

/// Why a pick at `at` on body `body` names no one face ([`one_face_at`]): `held` the faces that
/// hold it (several: an edge or a corner), or none.
pub fn one_face_problem(body: &str, at: Vec3, held: &[usize]) -> String {
    if held.is_empty() {
        format!("no face of `{body}` at [{}, {}, {}]", at.x, at.y, at.z)
    } else {
        format!(
            "the pick at [{}, {}, {}] is on or as near {} faces of `{body}` (an edge or a corner): pick inside one face",
            at.x,
            at.y,
            at.z,
            held.len()
        )
    }
}

/// The faces of `b` that hold `p` within `tolerance`, in ascending order: one when `p` lies on a
/// face, several when it lies on an edge or a vertex they share, none when it floats. Each face is
/// decided exactly on its surface and trim, not on the display mesh.
pub fn faces_within(b: &crate::ModelBody, p: Vec3, tolerance: f64) -> Vec<usize> {
    (0..b.body.face_count()).filter(|&face| b.body.point_lies_on_face(face, p, tolerance).ok().flatten().is_some()).collect()
}

/// The face of `b` nearest `p` and how far it is, however far. A click's point lies on a display
/// triangle, inside a convex wall by the triangle's sag, so the exact far side of a thin wall can
/// be nearer it or even hold it: the triangle under the point comes first and names its face, at
/// no less than the body's tolerance. Any other point names the nearest exact face.
pub fn nearest_face(b: &crate::ModelBody, p: Vec3) -> Option<(f64, usize)> {
    let on_triangles = || {
        let m = b.mesh();
        let mut best: Option<(f64, usize)> = None;
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            let Some([a, bb, c]) = m.tri(t) else { continue };
            let d = cad_geom::simplify::closest_on_triangle(p, a, bb, c).dist(p);
            if best.is_none_or(|(x, _)| d < x) {
                best = Some((d, *f as usize));
            }
        }
        best
    };
    if b.body.is_mesh() {
        return on_triangles();
    }
    let exact = b.body.nearest_face(p);
    let tolerance = b.body.tolerance();
    // No triangle lies as far off its face as a pick may, so a point further off is no click.
    if exact.is_some_and(|(d, _)| d > pick_tolerance(b)) {
        return exact;
    }
    let rounding = 1e-9 * (b.body.size() + p.length());
    // How far: as the exact faces say where one holds the point, else no less than the tolerance.
    let held = exact.map(|(d, _)| d).filter(|&d| d <= tolerance);
    on_triangles().filter(|&(d, _)| d <= rounding).map(|(d, face)| (held.unwrap_or(d.max(tolerance)), face)).or(exact)
}

/// How far from a face of `b` a picked point may lie and still pick it (`face_index_at`).
pub fn pick_tolerance(b: &crate::ModelBody) -> f64 {
    b.body.size() * 0.05 + 1e-6
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// Only an appearance change is appearance-only: with any other field changed too, or with
    /// nothing changed, the model must be evaluated as usual.
    #[test]
    fn appearance_only_changes_are_proved_on_the_whole_document() {
        let before = crate::Document::default();
        let mut painted = before.clone();
        painted.appearances.bodies.insert("Body1".into(), Look::custom([255, 0, 0], 0.5));
        assert!(painted.differs_only_in_appearance(&before));
        assert!(before.differs_only_in_appearance(&painted), "clearing it too");
        assert!(!before.differs_only_in_appearance(&before.clone()), "nothing changed");
        let mut mixed = painted.clone();
        mixed.materials.insert("Body1".into(), "Steel".into());
        assert!(!mixed.differs_only_in_appearance(&before), "a material change is not appearance-only");
    }

    /// BUG-32 regression: on a thin body (a letter) the picked cap and the cap behind it are both
    /// "on" the picked point within the pick tolerance; the picked one must be the one kept.
    #[test]
    fn near_pieces_keeps_the_picked_cap_of_a_thin_body() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 0.1)).unwrap();
        let faces = body.faces(0.01).unwrap();
        let at_z = |z: f64| faces.iter().find(|f| (f.centroid.z - z).abs() < 1e-6 && f.plane_normal.is_some_and(|n| n.z.abs() > 0.99)).unwrap().index;
        let (bottom, top) = (at_z(0.), at_z(0.1));
        let b = crate::ModelBody::new("Thin".into(), body, 1);
        for (pick, other) in [(top, bottom), (bottom, top)] {
            let z = if pick == top { 0.1 } else { 0. };
            assert_eq!(near_pieces(&b, vec![pick, other], Vec3::new(5., 5., z)), vec![pick]);
        }
    }

    #[test]
    fn disjoint_caps_need_only_the_named_faces_edges() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
        let b = crate::ModelBody::new("Box".into(), body, 1);
        let at = |c: Vec3| one_face_at(&b, c).unwrap();
        let (top, bottom, side) = (at(Vec3::new(5., 5., 10.)), at(Vec3::new(5., 5., 0.)), at(Vec3::new(10., 5., 5.)));
        let mut caps = vec![top, bottom];
        caps.sort_unstable();
        assert!(isolated_named_face(&b, &caps, &[top]));
        assert!(!isolated_named_face(&b, &caps, &caps));
        assert!(!isolated_named_face(&b, &caps, &[side]), "a former name may match outside the stem");
        caps.push(side);
        caps.sort_unstable();
        assert!(!isolated_named_face(&b, &caps, &[top]), "the side joins the caps");
    }

    /// `near_pieces` tests only the candidate faces sharing the stem, so another face of the body
    /// at the picked point (such as a side wall meeting the picked cap) cannot hide the seed, and
    /// a point off every candidate leaves `hits` intact.
    #[test]
    fn near_pieces_ignores_other_faces_at_the_point_and_keeps_hits_when_off() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 0.1)).unwrap();
        let faces = body.faces(0.01).unwrap();
        let at_z = |z: f64| faces.iter().find(|f| (f.centroid.z - z).abs() < 1e-6 && f.plane_normal.is_some_and(|n| n.z.abs() > 0.99)).unwrap().index;
        let (bottom, top) = (at_z(0.), at_z(0.1));
        let b = crate::ModelBody::new("Thin".into(), body, 1);
        assert_eq!(near_pieces(&b, vec![top, bottom], Vec3::new(0., 5., 0.1)), vec![top]);
        assert_eq!(near_pieces(&b, vec![bottom, top], Vec3::new(5., 5., 50.)), vec![bottom, top]);
    }

    /// A face found by its name brings the same-named pieces joined to it through edges (as the
    /// stem lookup did), and not those it does not touch (the cap of another profile).
    #[test]
    fn joined_adds_the_touching_pieces_only() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
        let faces = body.faces(0.01).unwrap();
        let at = |c: Vec3| faces.iter().find(|f| f.centroid.dist(c) < 1e-6).unwrap().index;
        let (top, bottom, side) = (at(Vec3::new(5., 5., 10.)), at(Vec3::new(5., 5., 0.)), at(Vec3::new(10., 5., 5.)));
        let b = crate::ModelBody::new("Box".into(), body, 1);
        assert_eq!(joined(&b, &[top, bottom], vec![top]), vec![top], "the bottom does not touch the top");
        let mut want = vec![top, bottom, side];
        want.sort_unstable();
        assert_eq!(joined(&b, &[top, bottom, side], vec![top]), want, "the side joins both");
    }

    /// solidcraft#32569's review: a pick inside a face names it, one off the body near a face
    /// snaps to it, and one on an edge, which two faces hold, or off it, as near both, names
    /// neither, whatever order the display mesh lists them in.
    #[test]
    fn one_face_at_names_a_face_and_refuses_an_edge() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
        let faces = body.faces(0.01).unwrap();
        let at = |c: Vec3| faces.iter().find(|f| f.centroid.dist(c) < 1e-6).unwrap().index;
        let (top, side) = (at(Vec3::new(5., 5., 10.)), at(Vec3::new(10., 5., 5.)));
        let b = crate::ModelBody::new("Box".into(), body, 1);
        assert_eq!(one_face_at(&b, Vec3::new(5., 5., 10.)), Ok(top));
        assert_eq!(one_face_at(&b, Vec3::new(5., 5., 10.05)), Ok(top), "snapped from just above");
        let mut both = vec![top, side];
        both.sort_unstable();
        assert_eq!(one_face_at(&b, Vec3::new(10., 5., 10.)), Err(both.clone()));
        // off the edge, as near the top as the side (both nearest at the edge point (10, 5, 10)):
        // neither, though the display mesh lists one first
        assert_eq!(one_face_at(&b, Vec3::new(10.05, 5., 10.05)), Err(both), "off an edge");
        assert_eq!(one_face_at(&b, Vec3::new(10.05, 5., 5.)), Ok(side), "snapped from just beside");
        assert_eq!(one_face_at(&b, Vec3::new(50., 50., 50.)), Err(Vec::new()), "far from the body");
    }

    fn imported_box() -> crate::ModelBody {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
        let faces = body
            .faces(0.01)
            .unwrap()
            .iter()
            .map(|face| solidcraft_kernel::FacePaint { face: face.index, color: [1., 0., 0.], opacity: 0.5, name: None })
            .collect();
        crate::ModelBody::new("Imported".into(), body.with_paint(Some(solidcraft_kernel::Paint { opacity: 1., faces, name: None, layer: None })), 1)
    }

    fn check_imported_appearance_precedence(body: &crate::ModelBody) {
        let mut doc = Document::default();
        let face_count = body.body.faces(0.01).unwrap().len();
        let imported = doc.face_colors(body);
        assert_eq!(imported.len(), face_count);
        assert!(imported.iter().all(|(_, look)| *look == Look::imported([255, 0, 0], 0.5, None)));

        let body_look = Look::custom([0, 0, 255], 0.8);
        doc.appearances.bodies.insert(body.definition_name().into(), body_look.clone());
        assert_eq!(doc.model_body_look(body), Some(body_look.clone()));
        assert_eq!(doc.model_body_opacity(body), body_look.opacity);
        assert!(doc.face_colors(body).is_empty(), "all faces must inherit the assigned body appearance");

        let face_look = Look::custom([0, 255, 0], 1.);
        let name = crate::naming::face_names(body)[0].clone();
        doc.appearances.faces.push(FaceLook {
            body: body.definition_name().into(),
            point: Vec3::ZERO,
            look: face_look.clone(),
            name: Some(name),
            strict_name: false,
            name_only: false,
            certificate: None,
        });
        assert_eq!(doc.face_colors(body), vec![(0, face_look.clone())]);

        doc.appearances.bodies.clear();
        let restored = doc.face_colors(body);
        assert_eq!(restored.len(), face_count);
        assert!(restored.iter().all(|(face, look)| *look == if *face == 0 { face_look.clone() } else { Look::imported([255, 0, 0], 0.5, None) }));
    }

    #[test]
    fn linked_paint_retains_imported_faces_without_baking_authored_overrides() {
        let mut state = crate::ModelState::default();
        state.bodies.push(imported_box());
        let body = &state.bodies[0];
        let mut doc = Document::default();
        doc.appearances.faces.push(FaceLook {
            body: body.name.clone(),
            point: Vec3::ZERO,
            look: Look::custom([0, 255, 0], 1.0),
            name: Some(crate::naming::face_names(body)[0].clone()),
            strict_name: false,
            name_only: false,
            certificate: None,
        });
        let exported = doc.painted(&state);
        assert!(exported.bodies[0].body.paint().unwrap().faces.iter().any(|face| face.color == [0., 1., 0.]));
        let linked = doc.painted_for_link(&state);
        let faces = &linked.bodies[0].body.paint().unwrap().faces;
        assert_eq!(faces.len(), body.body.faces(0.01).unwrap().len());
        assert!(faces.iter().all(|face| face.color == [1., 0., 0.] && face.opacity == 0.5));
    }

    /// A colour a file names is called by that name; one it leaves unnamed by its values, the
    /// opacity to two decimals with at least one shown. A picked colour's plain name is not written
    /// to a file.
    #[test]
    fn imported_colours_are_called_by_their_file_name_or_their_values() {
        assert_eq!(unnamed_colour([196, 199, 204], 1.0), "Custom(196,199,204)");
        assert_eq!(unnamed_colour([210, 226, 240], 0.35), "Custom(210,226,240,0.35)");
        assert_eq!(unnamed_colour([90, 96, 104], 0.5), "Custom(90,96,104,0.5)");
        assert_eq!(unnamed_colour([0, 0, 0], 0.0), "Custom(0,0,0,0.0)");
        // A 32-bit file opacity reads as the number it was written as.
        assert_eq!(unnamed_colour([1, 2, 3], f64::from(0.35_f32)), "Custom(1,2,3,0.35)");
        assert_eq!(unnamed_colour([1, 2, 3], 0.995), "Custom(1,2,3)", "rounds to opaque");
        assert_eq!(unnamed_colour([1, 2, 3], 0.004), "Custom(1,2,3,0.0)");
        for hostile in [f64::NAN, f64::INFINITY, 7.0] {
            assert_eq!(unnamed_colour([1, 2, 3], hostile), "Custom(1,2,3)", "{hostile}");
        }
        assert_eq!(unnamed_colour([1, 2, 3], -3.0), "Custom(1,2,3,0.0)");
        let named = Look::imported([160, 160, 160], 1.0, Some("Steel - Satin"));
        assert_eq!((named.name.as_str(), named.color, named.opacity), ("Steel - Satin", [160, 160, 160], 1.0));
        assert_eq!(Look::imported([1, 2, 3], 2.0, None).opacity, 1.0);
        assert_eq!(named.file_name().as_deref(), Some("Steel - Satin"));
        assert_eq!(Look::imported([1, 2, 3], 1.0, None).file_name().as_deref(), Some("Custom(1,2,3)"));
        assert_eq!(Look::custom([1, 2, 3], 1.0).file_name(), None, "a picked colour's plain name says nothing");
    }

    /// The names a file gives a body's colour and its faces' colours name the looks the body
    /// shows, still after a later feature rebuilds the body without its paint, and they are
    /// exported with the colours.
    #[test]
    fn imported_colour_names_name_the_looks_and_outlive_later_features() {
        let mut body = imported_box();
        let mut paint = body.body.paint().unwrap().clone();
        paint.name = Some("Body grey".into());
        paint.faces[0].name = Some("Accent".into());
        body.body = body.body.clone().with_color(Some([0.5, 0.5, 0.5])).with_paint(Some(paint));
        let doc = Document::default();
        let check = |body: &crate::ModelBody| {
            assert_eq!(doc.model_display_look(body).map(|l| l.name), Some("Body grey".into()));
            let faces = doc.face_colors(body);
            assert_eq!(faces.iter().find(|(face, _)| *face == 0).map(|(_, l)| l.name.as_str()), Some("Accent"));
            assert!(faces.iter().filter(|(face, _)| *face != 0).all(|(_, l)| l.name == "Custom(255,0,0,0.5)"), "{faces:?}");
        };
        check(&body);
        // A later feature's body carries the look by face name.
        let mut later = body.clone();
        later.imported = ImportedLook::of(&body);
        later.body = later.body.clone().with_color(None).with_paint(None);
        assert_eq!(later.imported.as_ref().and_then(|l| l.name.as_deref()), Some("Body grey"));
        check(&later);
        // Exported, the colours carry their names.
        let mut state = crate::ModelState::default();
        state.bodies.push(body);
        let painted = doc.painted(&state);
        let paint = painted.bodies[0].body.paint().unwrap();
        assert_eq!(paint.name.as_deref(), Some("Body grey"));
        assert_eq!(paint.faces.iter().find(|f| f.face == 0).and_then(|f| f.name.as_deref()), Some("Accent"));
    }

    #[test]
    fn body_appearance_overrides_imported_face_paint() {
        check_imported_appearance_precedence(&imported_box());
    }

    #[test]
    fn body_appearance_overrides_carried_imported_face_paint() {
        let mut body = imported_box();
        body.imported = ImportedLook::of(&body);
        body.body = body.body.clone().with_paint(None);
        body.source_name = Some(body.name.clone());
        body.name = "Occurrence".into();
        check_imported_appearance_precedence(&body);
    }

    fn chain_fixture() -> (Document, crate::ModelState) {
        let mut doc = Document::new("Appearance chain");
        doc.components.push(crate::Component { id: 1, name: "Part".into(), ..Default::default() });
        doc.body_components.insert("B".into(), 1);
        let mut state = crate::ModelState::default();
        state.bodies.push(crate::ModelBody::new("B".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap(), 1));
        (doc, state)
    }

    #[test]
    fn appearance_chain_agrees_with_display_and_definition_identity() {
        let (mut doc, mut state) = chain_fixture();
        let body_look = library("ABS - Red").unwrap();
        let face_look = library("Steel - Satin PBR").unwrap();
        doc.appearances.bodies.insert("B".into(), body_look.clone());
        doc.appearances.components.insert(1, library("ABS - Blue").unwrap());
        doc.materials.insert("B".into(), "Brass".into());
        let body = &state.bodies[0];
        let spot = crate::naming::face_spots(body)[0].unwrap().point;
        let face_name = crate::naming::face_names(body)[0].clone();
        doc.appearances.faces.push(FaceLook {
            body: "B".into(),
            point: spot,
            look: face_look.clone(),
            name: Some(face_name),
            strict_name: false,
            name_only: false,
            certificate: None,
        });
        let chain = doc.appearance_chain(&state, AppearanceTarget::Face { body: "B", face: 0 }).unwrap();
        assert_eq!(chain.active(), Some("face"));
        assert_eq!(chain.resolved(), Some(&face_look));
        assert_eq!(doc.model_face_look(body, 0).as_ref(), chain.resolved());
        let chain = doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap();
        assert_eq!(chain.active(), Some("body"));
        assert_eq!(doc.model_body_look(body).as_ref(), chain.resolved());
        assert_eq!(doc.body_look("B", 1).as_ref(), chain.resolved());
        assert_eq!(chain.component.as_ref().unwrap().name, "ABS - Blue");
        assert_eq!(chain.material.as_ref().unwrap().name, "Brass");
        // A computed placement resolves the definition's assignments, not its label.
        state.bodies[0].name = "Occurrence/B".into();
        state.bodies[0].source_name = Some("B".into());
        state.bodies[0].component = 1;
        let chain = doc.appearance_chain(&state, AppearanceTarget::Body("Occurrence/B")).unwrap();
        assert_eq!(chain.body, Some(body_look));
        assert_eq!(chain.material.as_ref().unwrap().name, "Brass");
        assert!(doc.appearance_chain(&state, AppearanceTarget::Face { body: "Occurrence/B", face: usize::MAX }).is_err());
        assert!(doc.appearance_chain(&state, AppearanceTarget::Body("missing")).is_err());
    }

    /// A body whose faces have names of the shapes the history gives: a plate (F1), a pocket (F2)
    /// a later cut (F3) divided and also trimmed the plate by, a pattern (F4) that copied a wall,
    /// and a face merged from the plate's and the pocket's.
    fn machined() -> (Document, crate::ModelBody) {
        let mut doc = Document::new("Machined");
        for id in 1..=4 {
            let sphere =
                crate::FeatureKind::Sphere { center: crate::point_expr(Vec3::ZERO), radius: "5".into(), operation: crate::Operation::NewBody };
            let added = doc.add_feature(sphere, None).unwrap();
            assert_eq!(added, id);
        }
        let mut body = crate::ModelBody::new("B".into(), prism_solid(6, 10., 10.), 1);
        let names = ["F1:top", "F2:wall#[F3:left]", "F2:wall#[F3:right]", "F3:side#[F2:floor]", "F2:floor@F4.1", "F1:end", "F2:floor", "F1:base"];
        assert_eq!(body.body.face_count(), names.len());
        body.names = crate::naming::NameCell::known(names.map(String::from).to_vec().into());
        (doc, body)
    }

    fn on_faces(looks: Vec<(usize, Look)>) -> BTreeMap<usize, [u8; 3]> {
        looks.into_iter().map(|(face, look)| (face, look.color)).collect()
    }

    /// Hand, feature, carried, body: the order in which the looks of a face win, and clearing one
    /// shows the next (#45714).
    #[test]
    fn a_features_look_is_under_a_face_given_by_hand_and_over_a_carried_one() {
        let (mut doc, body) = machined();
        let look = |color| Look::custom(color, 1.);
        let (hand, feature, carried, whole) = ([200, 0, 0], [0, 0, 200], [0, 200, 0], [90, 90, 90]);
        let spots = crate::naming::face_spots(&body);
        let on = |face: usize, color, name_only| FaceLook {
            body: "B".into(),
            point: spots[face].unwrap().point,
            look: look(color),
            name: Some(crate::naming::face_names(&body)[face].clone()),
            strict_name: false,
            name_only,
            certificate: None,
        };
        doc.appearances.bodies.insert("B".into(), look(whole));
        // The carried one is saved last: its rank decides, not its place in the list.
        doc.appearances.faces = vec![on(6, hand, false), on(6, carried, true), on(4, carried, true), on(3, carried, true)];
        assert_eq!(on_faces(doc.face_colors(&body)), BTreeMap::from([(6, hand), (4, carried), (3, carried)]));
        doc.appearances.features.insert(2, look(feature));
        let shown = BTreeMap::from([(1, feature), (2, feature), (3, carried), (4, feature), (6, hand)]);
        assert_eq!(on_faces(doc.face_colors(&body)), shown, "only faces the pocket made, both pieces of its wall and its copy");
        assert_eq!(on_faces(doc.authored_face_colors(&body)), shown);
        assert_eq!(on_faces(doc.face_colors_with_overrides(&body, doc.face_overrides_by_body()["B"].as_slice())), shown);
        assert_eq!(on_faces(doc.shown_feature_faces(&body)), BTreeMap::from([(1, feature), (2, feature), (4, feature)]));
        assert_eq!(on_faces(doc.own_face_colors(&body)), BTreeMap::from([(6, hand), (4, carried), (3, carried)]));

        let mut state = crate::ModelState::default();
        state.bodies.push(body.clone());
        let chain = |doc: &Document, face| doc.appearance_chain(&state, AppearanceTarget::Face { body: "B", face }).unwrap();
        let steps = |chain: &AppearanceChain| chain.steps().into_iter().filter_map(|(step, look)| Some((step, look?.color))).collect::<Vec<_>>();
        assert_eq!(steps(&chain(&doc, 6)), [("face", hand), ("feature", feature), ("transferred", carried), ("body", whole)]);
        assert_eq!(steps(&chain(&doc, 4)), [("feature", feature), ("transferred", carried), ("body", whole)]);
        assert_eq!(chain(&doc, 4).active(), Some("feature"));
        for face in 0..body.body.face_count() {
            assert_eq!(chain(&doc, face).resolved(), doc.model_face_look(&body, face).as_ref(), "face {face}");
        }
        // Clearing the highest shows the next.
        doc.appearances.faces.remove(0);
        assert_eq!(on_faces(doc.face_colors(&body))[&6], feature);
        doc.appearances.features.clear();
        assert_eq!(on_faces(doc.face_colors(&body))[&6], carried);
        doc.appearances.faces.clear();
        assert_eq!(doc.model_face_look(&body, 6).unwrap().color, whole);
    }

    /// A copy a pattern makes takes the pattern's own look first, a face merged from two features'
    /// takes none, and neither does one whose maker is not certain: they are named, not coloured.
    #[test]
    fn a_features_look_leaves_out_faces_whose_maker_is_not_certain() {
        let (mut doc, mut body) = machined();
        let look = |color| Look::custom(color, 1.);
        doc.appearances.features = BTreeMap::from([(2, look([0, 0, 200])), (4, look([0, 200, 0]))]);
        assert_eq!(
            on_faces(doc.feature_face_colors(&body)),
            BTreeMap::from([(1, [0, 0, 200]), (2, [0, 0, 200]), (4, [0, 200, 0]), (6, [0, 0, 200])])
        );
        assert!(doc.feature_look_faces(&body).unsure.is_empty());
        let mut names = crate::history_names::Names::given(crate::naming::names(&body).faces.clone());
        names.info[6].aliases.push("F1:base".into());
        names.info[0].aliases.push("F2:floor".into());
        names.info[2].aliases.push("F2:end".into());
        body.names = crate::naming::NameCell::saved(std::sync::Arc::new(names), Some(1));
        let faces = doc.feature_look_faces(&body);
        assert_eq!(faces.faces.iter().map(|(face, _)| *face).collect::<Vec<_>>(), [1, 2, 4], "a merge of the pocket's own faces is the pocket's");
        assert_eq!(faces.unsure.iter().map(|(face, _)| *face).collect::<Vec<_>>(), [0, 6]);
        // What a command or the window tells of a feature: the faces that show its look, those that
        // keep one given to them by hand, and those that are left out. A look given to a piece of a
        // wall is on every piece of it.
        let mut state = crate::ModelState::default();
        state.bodies.push(body.clone());
        let on = |faces: &[(String, usize)]| faces.iter().map(|(_, face)| *face).collect::<Vec<_>>();
        let told = |doc: &Document, id: u64| {
            let made = &doc.faces_made_by(&state, &[id])[&id];
            [on(&made.faces), on(&made.covered), on(&made.unsure)]
        };
        assert_eq!(told(&doc, 2), [vec![1, 2], vec![], vec![0, 6]]);
        assert_eq!(told(&doc, 4), [vec![4], vec![], vec![]]);
        // A face left out is told of for each feature that may have made it, asked for together too.
        let both = doc.faces_made_by(&state, &[1, 2]);
        assert_eq!([on(&both[&1].unsure), on(&both[&2].unsure)], [vec![0, 6], vec![0, 6]]);
        assert_eq!([on(&both[&1].faces), on(&both[&2].faces)], [vec![5, 7], vec![1, 2]]);
        doc.appearances.faces = vec![FaceLook {
            body: "B".into(),
            point: crate::naming::face_spots(&body)[1].unwrap().point,
            look: look([200, 0, 0]),
            name: Some("F2:wall#[F3:left]".into()),
            strict_name: false,
            name_only: false,
            certificate: None,
        }];
        assert_eq!(told(&doc, 2), [vec![], vec![1, 2], vec![0, 6]]);
        assert_eq!(told(&doc, 3), [vec![3], vec![], vec![]]);
        assert_eq!([1, 3, 6].map(|face| crate::feature_faces::feature_of_face(&body, face)), [Some(2), Some(3), None]);
        doc.identification.features = BTreeMap::from([(2, [1, 2, 3])]);
        assert_eq!(doc.identification_faces(&body).into_iter().map(|(face, _)| face).collect::<Vec<_>>(), [1, 2, 4], "the same faces");
    }

    /// A face two features made shows a look when both have the same one. What is told of the
    /// features, and what is told of them before they are given a look, is what is drawn (#45714).
    #[test]
    fn a_face_two_features_made_is_told_of_as_it_is_drawn() {
        let (mut doc, mut body) = machined();
        let mut names = crate::history_names::Names::given(crate::naming::names(&body).faces.clone());
        names.info[6].aliases.push("F1:base".into());
        body.names = crate::naming::NameCell::saved(std::sync::Arc::new(names), Some(1));
        let mut state = crate::ModelState::default();
        state.bodies.push(body.clone());
        let (blue, green) = (Look::custom([0, 0, 200], 1.), Look::custom([0, 200, 0], 1.));
        let has = |made: &BTreeMap<u64, crate::feature_faces::MadeFaces>, id: u64| {
            let made = &made[&id];
            let six = |faces: &[(String, usize)]| faces.iter().any(|(_, face)| *face == 6);
            (six(&made.faces), six(&made.unsure))
        };
        let (shown, left_out) = ((true, false), (false, true));
        // (looks of the two features, is the face drawn in one, told of each, before one look is
        // given to the first alone and to both)
        for (first, second, drawn, told, alone, together) in [
            (None, None, false, left_out, left_out, shown),
            (Some(&blue), None, false, left_out, left_out, shown),
            (Some(&blue), Some(&green), false, left_out, left_out, shown),
            (Some(&blue), Some(&blue), true, shown, shown, shown),
        ] {
            doc.appearances.features = [(1, first), (2, second)].into_iter().filter_map(|(id, look)| Some((id, look?.clone()))).collect();
            assert_eq!(doc.feature_face_colors(&body).iter().any(|(face, _)| *face == 6), drawn, "{first:?} {second:?}");
            let made = doc.faces_made_by(&state, &[1, 2]);
            assert_eq!([has(&made, 1), has(&made, 2)], [told; 2], "{first:?} {second:?}");
            assert_eq!(has(&doc.faces_made_by(&state, &[1]), 1), told);
            assert_eq!(has(&doc.faces_taking_one_look(&state, &[1]), 1), alone);
            let made = doc.faces_taking_one_look(&state, &[1, 2]);
            assert_eq!([has(&made, 1), has(&made, 2)], [together; 2]);
        }
        // The look both have stays on the face when only one of them does.
        for kept in [1, 2] {
            assert!(doc.feature_looks_on_faces(&body, |id| id != kept).iter().any(|(face, _, _)| *face == 6));
        }
        assert!(doc.feature_looks_on_faces(&body, |_| false).is_empty());
    }

    /// A look on a face given by hand is one by hand on the copies of the face and on its pieces.
    #[test]
    fn a_look_given_by_hand_stays_one_on_the_copies_of_its_face() {
        let (mut doc, body) = machined();
        let red = Look::custom([200, 0, 0], 1.);
        let spot = |face: usize| crate::naming::face_spots(&body)[face].unwrap().point;
        let on = |face: usize, name: &str, name_only| FaceLook {
            body: "B".into(),
            point: spot(face),
            look: red.clone(),
            name: Some(name.into()),
            strict_name: false,
            name_only,
            certificate: None,
        };
        doc.appearances.faces = vec![on(6, "F2:floor", false), on(5, "F1:end", true)];
        let mut state = crate::ModelState::default();
        state.bodies.push(body.clone());
        let held = HandLooks::of(&doc, &state);
        for (name, by_hand) in [
            ("F2:floor", true),
            ("F2:floor#[F9:left]", true),
            ("F2:floor@F9.3", true),
            ("F1:end@F9.3", false),
            ("F9:round:1", false),
            ("F1:top", false),
        ] {
            assert_eq!(held.gave(name, &red), by_hand, "{name}");
        }
        assert!(!held.gave("F2:floor", &Look::custom([1, 2, 3], 1.)));
    }

    #[test]
    fn appearance_chain_component_material_is_common_or_absent_and_imports_stay_fallbacks() {
        let (mut doc, mut state) = chain_fixture();
        state.bodies[0].imported = Some(std::sync::Arc::new(ImportedLook { color: Some([0.2, 0.4, 0.6]), ..Default::default() }));
        let body = doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap();
        assert_eq!(body.active(), None);
        assert!(doc.model_display_look(&state.bodies[0]).is_some());
        doc.materials.insert("B".into(), "Brass".into());
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Component(1)).unwrap().active(), Some("material"));
        let mut second = state.bodies[0].clone();
        second.name = "C".into();
        doc.body_components.insert("C".into(), 1);
        state.bodies.push(second);
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Component(1)).unwrap().active(), None);
        doc.materials.insert("C".into(), "Brass".into());
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Component(1)).unwrap().active(), Some("material"));
        doc.materials.insert("C".into(), "Steel".into());
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Component(1)).unwrap().material, None);
        doc.appearances.components.insert(1, library("ABS - Blue").unwrap());
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Component(1)).unwrap().active(), Some("component"));
        state.bodies.clear();
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Component(1)).unwrap().material, None);
        assert!(doc.appearance_chain(&state, AppearanceTarget::Component(0)).is_err());
        assert!(doc.appearance_chain(&state, AppearanceTarget::Component(99)).is_err());
    }

    /// A colour the file gives a body shows over the look of the physical material the same file
    /// gave it; assigned looks still rank above both; a body with no colour of its own shows its
    /// material's look (#25169).
    #[test]
    fn a_bodys_file_colour_shows_over_its_materials_look() {
        let (mut doc, mut state) = chain_fixture();
        doc.materials.insert("B".into(), "Brass".into());
        doc.file_materials.insert("B".into(), "Brass".into());
        let brass = Look { name: "Brass".into(), color: [208, 172, 88], opacity: 1.0, pbr: None, emissive: None, origin: None };
        // No colour of its own: the material's look.
        assert_eq!(doc.model_body_look(&state.bodies[0]), Some(brass.clone()));
        assert_eq!(doc.model_display_look(&state.bodies[0]), Some(brass.clone()));
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap().active(), Some("material"));
        // The colour an imported body carries through later features: 0.2, 0.4, 0.6 is 51, 102, 153.
        state.bodies[0].imported = Some(std::sync::Arc::new(ImportedLook { color: Some([0.2, 0.4, 0.6]), ..Default::default() }));
        let carried = Look::imported([51, 102, 153], 1.0, None);
        let body = &state.bodies[0];
        assert_eq!(doc.model_body_look(body), None);
        assert_eq!(doc.model_display_look(body), Some(carried.clone()));
        assert_eq!(doc.model_face_look(body, 0), Some(carried));
        assert_eq!(doc.body_color(body), Some([0.2, 0.4, 0.6]));
        assert_eq!(doc.painted(&state).bodies[0].body.color(), Some([0.2, 0.4, 0.6]));
        let chain = doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap();
        assert_eq!((chain.material.as_ref(), chain.active()), (None, None));
        // The colour of the kernel body itself, as a STEP import reads it, with its name.
        let painted = state.bodies[0].body.clone().with_color(Some([1.0, 0.0, 0.0])).with_paint(Some(solidcraft_kernel::Paint {
            opacity: 1.,
            faces: Vec::new(),
            name: Some("Signal red".into()),
            layer: None,
        }));
        state.bodies[0].body = painted;
        state.bodies[0].imported = None;
        assert_eq!(doc.model_display_look(&state.bodies[0]), Some(Look::imported([255, 0, 0], 1.0, Some("Signal red"))));
        assert_eq!(doc.body_color(&state.bodies[0]), Some([1.0, 0.0, 0.0]));
        // An assigned component look, then a body look, still beats both.
        doc.appearances.components.insert(1, library("ABS - Blue").unwrap());
        assert_eq!(doc.model_display_look(&state.bodies[0]).unwrap().name, "ABS - Blue");
        doc.appearances.bodies.insert("B".into(), library("ABS - Red").unwrap());
        assert_eq!(doc.model_display_look(&state.bodies[0]), library("ABS - Red"));
        assert_eq!(doc.body_color(&state.bodies[0]), Some([196. / 255., 40. / 255., 40. / 255.]));
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap().active(), Some("body"));
    }

    /// The file colour shows over a material only while that material is the one the same file
    /// gave the body (#25169 review, raised by CodeRabbit). A material assigned since the import,
    /// or one a design gave a coloured body before imports brought materials (no `file_materials`
    /// entry), shows its look, as on `main`. A rename keeps where the material came from.
    #[test]
    fn a_material_assigned_after_import_shows_over_the_file_colour() {
        let (mut doc, mut state) = chain_fixture();
        let brass = Look { name: "Brass".into(), color: [208, 172, 88], opacity: 1.0, pbr: None, emissive: None, origin: None };
        let carried = Look::imported([51, 102, 153], 1.0, None);
        state.bodies[0].imported = Some(std::sync::Arc::new(ImportedLook { color: Some([0.2, 0.4, 0.6]), ..Default::default() }));
        let shown = |doc: &Document, state: &crate::ModelState| doc.model_display_look(&state.bodies[0]);
        // A design from before imports brought materials: the user's Brass shows.
        doc.materials.insert("B".into(), "Brass".into());
        assert_eq!(shown(&doc, &state), Some(brass.clone()));
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap().active(), Some("material"));
        // The import gave it Brass: the file's colour shows.
        doc.file_materials.insert("B".into(), "brass".into());
        assert!(doc.material_from_file("B"));
        assert_eq!(shown(&doc, &state), Some(carried.clone()));
        // The user picks Steel since: Steel's look shows.
        doc.materials.insert("B".into(), "Steel".into());
        assert!(!doc.material_from_file("B"));
        assert_eq!(shown(&doc, &state), crate::appearance::material_look("Steel"));
        assert_eq!(doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap().active(), Some("material"));
        // Renamed, it keeps where its material came from.
        doc.materials.insert("B".into(), "Brass".into());
        doc.rename_body_keys("B", "B2");
        assert!(doc.material_from_file("B2") && !doc.material_from_file("B"));
    }

    #[test]
    fn appearance_replacement_validates_values_and_design_budget_without_mutation() {
        let from = library("ABS - Red").unwrap();
        let to = library("ABS - Blue").unwrap();
        let mut appearances = Appearances::default();
        appearances.bodies.insert("B".into(), from.clone());
        for opacity in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1., 2.] {
            let mut invalid = to.clone();
            invalid.opacity = opacity;
            assert!(appearances.replacing(&from, &invalid, None).is_err());
            assert!(appearances.replacing(&invalid, &to, None).is_err());
            assert_eq!(appearances.bodies["B"], from);
        }
        let mut invalid = library("Steel - Satin PBR").unwrap();
        invalid.opacity = 0.5;
        assert!(appearances.replacing(&from, &invalid, None).is_err());
        let (changed, count) = appearances.replacing(&from, &to, None).unwrap().unwrap();
        assert_eq!(count, 1);
        assert_eq!(changed.bodies["B"], to);
        assert_eq!(appearances.bodies["B"], from);
        assert!(appearances.replacing(&from, &from, None).unwrap().is_none());
        for i in 0..100_000 {
            appearances.components.insert(i, from.clone());
        }
        assert!(appearances.replacing(&from, &to, None).is_err());
        let (mut doc, state) = chain_fixture();
        doc.appearances = appearances;
        assert!(doc.appearance_chain(&state, AppearanceTarget::Body("B")).is_err());
    }

    /// An export states each body's physical material (#25169): a placed copy of a component's body
    /// (a world state's body, named for its placement) the material of the body it places, a body
    /// with an assignment under its own name that one, and a body of the default material none.
    #[test]
    fn painted_bodies_carry_their_definitions_material() {
        let (mut doc, mut state) = chain_fixture();
        let mut placed = state.bodies[0].clone();
        placed.source_name = Some("B".into());
        placed.name = "B (2)".into();
        let mut own = placed.clone();
        own.name = "Moved".into();
        let mut plain = state.bodies[0].clone();
        plain.name = "Plain".into();
        state.bodies.extend([placed, own, plain]);
        doc.materials.insert("B".into(), "Brass".into());
        doc.materials.insert("Moved".into(), "Steel".into());
        let painted = doc.painted(&state);
        let material = |k: usize| painted.bodies[k].body.material().map(|m| (m.name.clone(), m.density));
        let brass = Some(("Brass".to_string(), crate::material_density("Brass").unwrap()));
        assert_eq!([material(0), material(1)], [brass.clone(), brass]);
        assert_eq!(material(2), Some(("Steel".to_string(), crate::material_density("Steel").unwrap())));
        assert_eq!(material(3), None);
    }

    #[test]
    fn appearance_chain_of_ten_thousand_body_component_has_four_steps() {
        let (mut doc, mut state) = chain_fixture();
        let mut body = state.bodies[0].clone();
        body.source_name = Some("B".into());
        body.component = 1;
        state.bodies = (0..10_000)
            .map(|i| {
                let mut b = body.clone();
                b.name = format!("Placed {i}");
                b
            })
            .collect();
        doc.materials.insert("B".into(), "Brass".into());
        let chain = doc.appearance_chain(&state, AppearanceTarget::Component(1)).unwrap();
        assert_eq!(chain.steps().len(), 4);
        assert_eq!(chain.active(), Some("material"));
    }

    #[test]
    fn library_and_materials() {
        assert_eq!(library("abs - red").map(|l| l.color), Some([196, 40, 40]));
        assert!(library("Glass - Clear").is_some_and(|l| l.opacity < 0.5));
        assert!(library("nope").is_none());
        assert_eq!(material_look("Brass").map(|l| l.color), Some([208, 172, 88]));
        assert!(material_look("Glass").is_some_and(|l| l.opacity < 1.0));
        assert_eq!(Look::custom([1, 2, 3], 7.0).opacity, 1.0);
        assert_eq!(Look::custom([255, 0, 16], 1.0).hex(), "#ff0010");
    }

    /// A body's built-in material is found whatever its case, as its mass finds it (#4783): a
    /// body stored as `steel` shows the Steel look it weighs as, and ` GLASS ` is see-through.
    #[test]
    fn a_miscased_material_shows_the_look_of_the_material_it_weighs_as() {
        let (mut doc, state) = chain_fixture();
        let body = &state.bodies[0];
        for (stored, material) in [("steel", "Steel"), (" GLASS ", "Glass"), ("Brass", "Brass")] {
            doc.materials.insert("B".into(), stored.into());
            assert_eq!(doc.body_material("B"), material, "{stored}");
            let want = material_look(material).unwrap();
            let chain = doc.appearance_chain(&state, AppearanceTarget::Body("B")).unwrap();
            assert_eq!(chain.material.as_ref(), Some(&want), "{stored}");
            assert_eq!(doc.body_color(body), Some(want.rgb()), "{stored}");
            assert_eq!(doc.model_body_opacity(body), want.opacity, "{stored}");
        }
    }

    fn prism_solid(sides: usize, radius: f64, height: f64) -> solidcraft_kernel::Body {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2};
        let pts: Vec<Vec2> = (0..sides)
            .map(|i| {
                let angle = std::f64::consts::TAU * (i as f64) / (sides as f64);
                Vec2::new(radius * angle.det_cos(), radius * angle.det_sin())
            })
            .collect();
        let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
        solidcraft_kernel::extrude(&Plane::XY, &[region], 0.0, height).unwrap().pop().unwrap()
    }

    fn reference_apply_overrides(doc: &Document, b: &crate::ModelBody, out: &mut Vec<(usize, Look)>) {
        let overrides: Vec<&FaceLook> = doc.appearances.faces.iter().filter(|f| f.body == b.definition_name()).collect();
        let seam_adj = seam_adjacency(b);
        for f in overrides {
            let (p, look) = (crate::apply_point(&b.source_transform, f.point), f.look.clone());
            if f.strict_name {
                let Some(name) = f.name.as_ref() else { continue };
                let Some(origin_feature) = crate::persistent_name::made_by(name) else {
                    continue;
                };
                let target = crate::config::ConfigFaceTarget {
                    body: f.body.clone(),
                    origin_feature,
                    name: if crate::history_names::names_split_piece(name) { name.clone() } else { crate::naming::strip_piece(name).into() },
                    point: f.point,
                    certificate: f.certificate.clone(),
                };
                let Ok(indices) = doc.configuration_face_indices(b, &target) else { continue };
                for index in indices {
                    out.retain(|(old, _)| *old != index);
                    out.push((index, look.clone()));
                }
                continue;
            }
            if let Some(n) = &f.name {
                let named: Vec<usize> = (0..b.body.face_count()).filter(|i| crate::name_lookup::face_has_look(b, *i, n)).collect();
                let hits = if crate::name_lookup::is_split_piece_match(b, n, &named) {
                    seam_joined(&seam_adj, &crate::naming::faces_with_stem(b, n), named)
                } else if named.is_empty() {
                    let candidates = crate::naming::faces_with_stem(b, n);
                    if crate::history_names::names_split_piece(n) {
                        near_seam_pieces(b, &seam_adj, &candidates, p)
                    } else {
                        near_pieces(b, candidates, p)
                    }
                } else {
                    joined(b, &crate::naming::faces_with_stem(b, n), named)
                };
                if !hits.is_empty() {
                    for i in hits {
                        out.retain(|(j, _)| *j != i);
                        out.push((i, look.clone()));
                    }
                    continue;
                }
                if f.name_only || doc.face_maker_out_of_effect(n) {
                    continue;
                }
            }
            if !f.strict_name
                && let Some(i) = face_index_at(b, p)
            {
                out.retain(|(j, _)| *j != i);
                out.push((i, look));
            }
        }
    }

    fn reference_face_colors(doc: &Document, b: &crate::ModelBody) -> Vec<(usize, Look)> {
        let mut out = doc.imported_face_colors(b);
        let mut authored = Vec::new();
        reference_apply_overrides(doc, b, &mut authored);
        for (index, look) in authored {
            out.retain(|(old, _)| *old != index);
            out.push((index, look));
        }
        out
    }

    #[test]
    fn face_colors_indexed_matches_reference_across_all_name_forms_and_order() {
        use crate::history_names::{FaceInfo, Names};
        use std::sync::Arc;

        let solid = prism_solid(20, 20.0, 10.0);
        let face_count = solid.face_count();
        assert_eq!(face_count, 22);
        let measured = solid.faces(0.01).unwrap();
        let centroid_of = |fi: usize| measured.iter().find(|f| f.index == fi).unwrap().centroid;
        let edges = &solid.try_record().unwrap().edges;
        let touches = |a: usize, b: usize| {
            a != b && edges.iter().any(|e| e.uses.iter().any(|u| u.face as usize == a) && e.uses.iter().any(|u| u.face as usize == b))
        };

        // Side faces (planar walls) each share edges only with their two adjacent walls (not caps).
        let side_faces: Vec<usize> = measured.iter().filter(|f| f.plane_normal.is_some_and(|n| n.z.abs() < 0.1)).map(|f| f.index).collect();
        assert_eq!(side_faces.len(), 20);

        let f_piece_a = side_faces[0];
        let f_piece_b = side_faces.iter().copied().find(|&f| touches(f_piece_a, f)).unwrap();
        let f_piece_far =
            side_faces.iter().copied().find(|&f| f != f_piece_a && f != f_piece_b && !touches(f_piece_a, f) && !touches(f_piece_b, f)).unwrap();
        let used = |f: usize| f == f_piece_a || f == f_piece_b || f == f_piece_far;
        let (f_split_in, f_split_out) = side_faces
            .iter()
            .copied()
            .filter(|&a| !used(a))
            .find_map(|a| side_faces.iter().copied().find(|&b| !used(b) && touches(a, b)).map(|b| (a, b)))
            .unwrap();
        let mut remaining: Vec<usize> = (0..face_count).filter(|&f| !used(f) && f != f_split_in && f != f_split_out).collect();
        let mut take_face = || remaining.remove(0);

        let f_exact = take_face();
        let f_former = take_face();
        let f_syn = take_face();
        let f_alias = take_face();
        let f_resuffixed = take_face();
        let f_blend = take_face();
        let f_blend_piece = take_face();
        let f_copy1 = take_face();
        let f_copy2 = take_face();
        let f_index_name = take_face();
        let f_point_only = take_face();
        let f_legacy_point = take_face();
        let f_untouched_imp = take_face();
        let f_dup_untouched_imp = take_face();
        let f_dup_overwritten_imp = take_face();

        let mut face_names: Vec<String> = (0..face_count).map(|i| format!("F1:side:other{i}")).collect();
        let mut info: Vec<FaceInfo> = vec![FaceInfo { verified: true, ..FaceInfo::default() }; face_count];

        face_names[f_exact] = "F1:side:exact".into();
        face_names[f_former] = "F1:side:former#[F7:split:in]".into();
        info[f_former].former = Some("F1:side:former#1".into());
        face_names[f_syn] = "F1:side:syn_live".into();
        info[f_syn].synonyms = vec!["F1:side:syn_old".into()];
        face_names[f_alias] = "F1:side:alias_live".into();
        info[f_alias].aliases = vec!["F1:side:alias_old".into()];
        face_names[f_piece_a] = "F1:side:stem4#[F1:side:n1]".into();
        face_names[f_piece_b] = "F1:side:stem4#[F1:side:n2]".into();
        face_names[f_piece_far] = "F1:side:stem4#[F1:side:n3]".into();
        face_names[f_resuffixed] = "F1:side:resuf#[F1:side:b1,F1:side:b3]".into();
        info[f_resuffixed].bounds.insert("F1:side:b1".into());
        face_names[f_blend] = "F4:blend(F1:side:exact|F1:side:syn_live#[F2:top])".into();
        face_names[f_blend_piece] = "F4:blend(F1:side:ba|F1:side:bb)".into();
        info[f_blend_piece].bounds.insert("F2:top".into());
        face_names[f_copy1] = "F1:top@F9.1".into();
        face_names[f_copy2] = "F1:top@F9.2".into();
        face_names[f_split_in] = "F1:side:split#[F7:split:in]".into();
        face_names[f_split_out] = "F1:side:split#[F7:split:out]".into();
        face_names[f_index_name] = format!("TestBody:face:{f_index_name}");
        face_names[f_dup_overwritten_imp] = "F1:side:dup_over".into();

        // Include imported paint on untouched, duplicate-untouched, duplicate-overwritten, and overridden faces.
        let imported_faces = vec![
            solidcraft_kernel::FacePaint { face: f_untouched_imp, color: [0.2, 0.2, 0.2], opacity: 1.0, name: Some("ImpA".into()) },
            solidcraft_kernel::FacePaint { face: f_dup_untouched_imp, color: [0.3, 0.3, 0.3], opacity: 1.0, name: Some("ImpDup1".into()) },
            solidcraft_kernel::FacePaint { face: f_dup_overwritten_imp, color: [0.4, 0.4, 0.4], opacity: 1.0, name: Some("ImpOver1".into()) },
            solidcraft_kernel::FacePaint { face: f_exact, color: [0.5, 0.5, 0.5], opacity: 1.0, name: Some("ImpExact".into()) },
            solidcraft_kernel::FacePaint { face: f_dup_untouched_imp, color: [0.35, 0.35, 0.35], opacity: 1.0, name: Some("ImpDup2".into()) },
            solidcraft_kernel::FacePaint { face: f_dup_overwritten_imp, color: [0.45, 0.45, 0.45], opacity: 1.0, name: Some("ImpOver2".into()) },
        ];
        let painted_solid = solid.with_paint(Some(solidcraft_kernel::Paint { opacity: 1.0, faces: imported_faces, name: None, layer: None }));
        let mut body = crate::ModelBody::new("TestBody".into(), painted_solid, 1);
        body.names = crate::naming::NameCell::saved(Arc::new(Names::new(face_names, info)), Some(1));

        let mut doc = Document::default();
        let make = |name: Option<&str>, point: Vec3, rgb: [u8; 3]| FaceLook {
            body: "TestBody".into(),
            point,
            look: Look::custom(rgb, 1.0),
            name: name.map(str::to_string),
            strict_name: false,
            name_only: false,
            certificate: None,
        };

        let look_exact_1 = Look::custom([10, 0, 0], 1.0);
        let look_exact_2 = Look::custom([11, 0, 0], 1.0);
        let look_former = Look::custom([20, 0, 0], 1.0);
        let look_syn = Look::custom([30, 0, 0], 1.0);
        let look_alias = Look::custom([40, 0, 0], 1.0);
        let look_piece_joined = Look::custom([50, 0, 0], 1.0);
        let look_piece_far = Look::custom([51, 0, 0], 1.0);
        let look_resuf = Look::custom([60, 0, 0], 1.0);
        let look_blend_new = Look::custom([70, 0, 0], 1.0);
        let look_blend_old = Look::custom([71, 0, 0], 1.0);
        let look_blend_piece = Look::custom([72, 0, 0], 1.0);
        let look_copy2 = Look::custom([80, 0, 0], 1.0);
        let look_split_in = Look::custom([90, 0, 0], 1.0);
        let look_index = Look::custom([100, 0, 0], 1.0);
        let look_point = Look::custom([110, 0, 0], 1.0);
        let look_legacy = Look::custom([120, 0, 0], 1.0);
        let look_dup_over = Look::custom([130, 0, 0], 1.0);

        doc.appearances.faces = vec![
            make(Some("F1:side:exact"), Vec3::ZERO, look_exact_1.color),
            make(Some("F1:side:former#1"), Vec3::ZERO, look_former.color),
            make(Some("F1:side:syn_old"), Vec3::ZERO, look_syn.color),
            make(Some("F1:side:alias_old"), centroid_of(f_alias), look_alias.color),
            // Named piece brings its joined sibling `f_piece_b`, not `f_piece_far`.
            make(Some("F1:side:stem4#[F1:side:n1]"), Vec3::ZERO, look_piece_joined.color),
            // Missing piece of same stem falls back to `near_pieces` around `f_piece_far`.
            make(Some("F1:side:stem4#[F1:side:missing]"), centroid_of(f_piece_far), look_piece_far.color),
            // Resuffixed piece via `Match::Stem` + `unique_resuffixed_on_body`.
            make(Some("F1:side:resuf#[F1:side:b1,F1:side:b2]"), Vec3::ZERO, look_resuf.color),
            // Blend stem match in new form, then overwritten in old colon form.
            make(Some("F4:blend(F1:side:exact|F1:side:syn_live)"), Vec3::ZERO, look_blend_new.color),
            make(Some("F4:blend:F1:side:exact|F1:side:syn_live"), Vec3::ZERO, look_blend_old.color),
            // Blend piece match via inner qualifier + bounds.
            make(Some("F4:blend(F1:side:ba#[F2:top]|F1:side:bb)"), Vec3::ZERO, look_blend_piece.color),
            // Pattern copy suffix isolates `@F9.2` from `@F9.1`.
            make(Some("F1:top@F9.2"), Vec3::ZERO, look_copy2.color),
            // Split-piece match isolates `f_split_in` from adjacent `f_split_out`.
            make(Some("F1:side:split#[F7:split:in]"), Vec3::ZERO, look_split_in.color),
            // Index-based face name override.
            make(Some(&format!("TestBody:face:{f_index_name}")), Vec3::ZERO, look_index.color),
            // Point-only override (unnamed).
            make(None, centroid_of(f_point_only), look_point.color),
            // Legacy `?` name falls back to point.
            make(Some("?F1:side:exact"), centroid_of(f_legacy_point), look_legacy.color),
            // Missing face whose maker feature F99 is out of effect: must NOT fall back to point.
            make(Some("F99:missing"), centroid_of(f_copy1), [250, 250, 250]),
            // Overwrite duplicate imported paint entries for `f_dup_overwritten_imp`.
            make(Some("F1:side:dup_over"), Vec3::ZERO, look_dup_over.color),
            // Repeated overwrite of `f_exact`: must move `f_exact` to the very end!
            make(Some("F1:side:exact"), Vec3::ZERO, look_exact_2.color),
            // Override on another body: must be ignored.
            FaceLook {
                body: "OtherBody".into(),
                point: Vec3::ZERO,
                look: Look::custom([1, 2, 3], 1.0),
                name: Some("F1:side:exact".into()),
                strict_name: false,
                name_only: false,
                certificate: None,
            },
        ];

        let got = doc.face_colors(&body);
        let want = reference_face_colors(&doc, &body);
        assert_eq!(got, want, "indexed face_colors must match reference bit-for-bit including order");

        let mut want_authored = Vec::new();
        reference_apply_overrides(&doc, &body, &mut want_authored);
        assert_eq!(doc.authored_face_colors(&body), want_authored, "indexed authored_face_colors must match reference bit-for-bit");

        // Verify key ordering and semantic invariants explicitly.
        assert_eq!(got[0].0, f_untouched_imp);
        assert_eq!(got[1].0, f_dup_untouched_imp);
        assert_eq!(got[2].0, f_dup_untouched_imp);
        assert_eq!(got.last(), Some(&(f_exact, look_exact_2)), "last writer on f_exact moves it to the end");
        assert!(got.iter().any(|(f, l)| *f == f_former && *l == look_former));
        assert!(got.iter().any(|(f, l)| *f == f_syn && *l == look_syn));
        assert!(got.iter().any(|(f, l)| *f == f_alias && *l == look_alias));
        assert!(got.iter().any(|(f, l)| *f == f_piece_a && *l == look_piece_joined));
        assert!(got.iter().any(|(f, l)| *f == f_piece_b && *l == look_piece_joined));
        assert!(got.iter().any(|(f, l)| *f == f_piece_far && *l == look_piece_far));
        assert!(got.iter().any(|(f, l)| *f == f_resuffixed && *l == look_resuf));
        assert!(got.iter().any(|(f, l)| *f == f_blend && *l == look_blend_old));
        assert!(got.iter().any(|(f, l)| *f == f_blend_piece && *l == look_blend_piece));
        assert!(got.iter().any(|(f, l)| *f == f_copy2 && *l == look_copy2));
        assert!(got.iter().any(|(f, l)| *f == f_split_in && *l == look_split_in));
        assert!(got.iter().any(|(f, l)| *f == f_index_name && *l == look_index));
        assert!(got.iter().any(|(f, l)| *f == f_point_only && *l == look_point));
        assert!(got.iter().any(|(f, l)| *f == f_legacy_point && *l == look_legacy));
        assert_eq!(got.iter().filter(|(f, _)| *f == f_dup_overwritten_imp).count(), 1);
        assert!(got.iter().any(|(f, l)| *f == f_dup_overwritten_imp && *l == look_dup_over));
        assert!(!got.iter().any(|(f, _)| *f == f_copy1), "F99:missing and @F9.2 must not touch f_copy1");
        assert!(!got.iter().any(|(f, _)| *f == f_split_out), "split piece must not touch sibling f_split_out");
    }

    #[test]
    #[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
    fn bench_face_colors_overrides_scaling() {
        use crate::history_names::{FaceInfo, Names};
        use std::sync::Arc;

        let solid = prism_solid(800, 100.0, 10.0);
        let face_count = solid.face_count();
        assert!(face_count >= 800, "expected >= 800 faces, got {face_count}");

        let mut face_names: Vec<String> = Vec::with_capacity(face_count);
        let mut info: Vec<FaceInfo> = Vec::with_capacity(face_count);
        for i in 0..face_count {
            let mut fi = FaceInfo { verified: true, ..FaceInfo::default() };
            let name = if i.is_multiple_of(13) {
                format!("F4:blend(F1:side:a{i}|F1:side:b{i}#[F2:top])")
            } else if i.is_multiple_of(10) {
                fi.former = Some(format!("F1:side:l{i}#1"));
                format!("F1:side:l{i}#[F7:split:in]")
            } else if i.is_multiple_of(11) {
                fi.synonyms.push(format!("F1:side:syn{i}"));
                format!("F1:side:l{i}")
            } else {
                format!("F1:side:l{i}")
            };
            face_names.push(name);
            info.push(fi);
        }
        let mut body = crate::ModelBody::new("BenchBody".into(), solid, 1);
        body.names = crate::naming::NameCell::saved(Arc::new(Names::new(face_names, info)), Some(1));

        let mut doc = Document::default();
        for k in 0..500usize {
            let idx = (k * 7) % 400;
            let name = if idx.is_multiple_of(13) {
                format!("F4:blend(F1:side:a{idx}|F1:side:b{idx})")
            } else if idx.is_multiple_of(10) {
                format!("F1:side:l{idx}#1")
            } else if idx.is_multiple_of(11) {
                format!("F1:side:syn{idx}")
            } else {
                format!("F1:side:l{idx}")
            };
            doc.appearances.faces.push(FaceLook {
                body: "BenchBody".into(),
                point: Vec3::ZERO,
                look: Look::custom([(k % 251) as u8, ((k * 3) % 251) as u8, ((k * 7) % 251) as u8], 1.0),
                name: Some(name),
                strict_name: false,
                name_only: false,
                certificate: None,
            });
        }

        let start = std::time::Instant::now();
        let mut last_len = 0usize;
        let mut checksum = 0u64;
        for _ in 0..20 {
            let colors = std::hint::black_box(doc.face_colors(std::hint::black_box(&body)));
            last_len = colors.len();
            for (idx, look) in &colors {
                checksum = checksum
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add((*idx as u64) ^ ((look.color[0] as u64) << 16) ^ ((look.color[1] as u64) << 8) ^ (look.color[2] as u64));
            }
        }
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        println!(
            "bench_face_colors_overrides_scaling: faces={face_count} overrides={} iters=20 wall_ms={elapsed_ms:.3} out_len={last_len} checksum={checksum:#018x}",
            doc.appearances.faces.len(),
        );
        assert!(last_len > 0);
    }

    /// Regression for #34786: splitting a cylindrical face with a two-line radial sketch creates
    /// three sibling pieces (the 270-degree main body and two 45-degree stripe halves separated by
    /// the seam). Assigning a face appearance to the two stripe pieces must colour only those two
    /// pieces and leave the unassigned 270-degree sibling with the body appearance.
    #[test]
    fn split_cylinder_face_appearance_stays_on_assigned_pieces_only() {
        let mut doc = Document::new("split_cylinder_appearance");
        let sk1: crate::FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "sketch",
            "plane": {"type": "origin", "name": "YZ"},
            "sketch": {
                "points": [
                    {"fixed": true, "id": "origin", "pos": [0.0, 0.0]}
                ],
                "curves": [
                    {"type": "circle", "id": "c1", "c": 0, "r": 4.0, "construction": false}
                ],
                "constraints": [],
                "counters": {"c": 1, "p": 0}
            }
        }))
        .unwrap();
        let sk1_id = doc.add_feature(sk1, Some("Profile")).unwrap();
        let ext: crate::FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "extrude",
            "sketch": sk1_id,
            "profiles": {"type": "all"},
            "extent": {"convention": "total_distance", "direction": "positive", "distance": "11.5 mm"},
            "operation": "new_body",
        }))
        .unwrap();
        doc.add_feature(ext, Some("Cylinder")).unwrap();
        let sk2: crate::FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "sketch",
            "plane": {"type": "offset", "base": {"type": "origin", "name": "YZ"}, "distance": "11.5"},
            "sketch": {
                "points": [
                    {"fixed": true, "id": "origin", "pos": [0.0, 0.0]},
                    {"fixed": false, "id": "p1", "pos": [6.0, 6.0]},
                    {"fixed": false, "id": "p2", "pos": [6.0, -6.0]}
                ],
                "curves": [
                    {"type": "line", "id": "l1", "a": 0, "b": 1, "construction": false},
                    {"type": "line", "id": "l2", "a": 0, "b": 2, "construction": false}
                ],
                "constraints": [],
                "counters": {"l": 2, "p": 2}
            }
        }))
        .unwrap();
        let sk2_id = doc.add_feature(sk2, Some("SplitLines")).unwrap();
        let split: crate::FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "split_face",
            "faces": [[5.75, 4.0, 0.0]],
            "plane": {"type": "origin", "name": "YZ"},
            "sketch": sk2_id,
            "loops": true,
        }))
        .unwrap();
        doc.add_feature(split, Some("SplitCylinder")).unwrap();

        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let errs: Vec<_> = model.results.iter().filter_map(|r| r.error.as_deref().map(|e| (r.name.as_str(), e))).collect();
        assert!(errs.is_empty(), "{errs:?}");
        let body = &model.state().bodies[0];
        let names = crate::naming::names(body);
        let side_faces: Vec<(usize, String, Option<String>)> = names
            .faces
            .iter()
            .enumerate()
            .filter(|(_, n)| n.contains(":side:c1"))
            .map(|(i, n)| (i, n.clone(), names.info.get(i).and_then(|info| info.former.clone())))
            .collect();
        assert_eq!(side_faces.len(), 3, "cylinder side should be split into 3 pieces, got {side_faces:?}");

        let body_look = Look::custom([0x2c, 0x2e, 0x32], 1.0);
        let stripe_look = Look::custom([0xc8, 0xcc, 0xd0], 1.0);
        let black_look = Look::custom([0x10, 0x10, 0x10], 1.0);
        doc.appearances.bodies.insert(body.name.clone(), body_look);
        let centres = crate::naming::face_centres(body).unwrap();
        // Identify the two narrow 45-degree stripe pieces (near +Y, y > 2) vs the 270-degree piece.
        let mut stripe_faces = Vec::new();
        let mut back_face = None;
        for (idx, name, former) in &side_faces {
            let c = centres[*idx];
            if c.y > 2.0 {
                stripe_faces.push((*idx, name.clone(), former.clone(), c));
            } else {
                back_face = Some((*idx, name.clone(), former.clone(), c));
            }
        }
        assert_eq!(stripe_faces.len(), 2, "expected 2 stripe faces near +Y, side_faces={side_faces:?}");
        let (back_idx, back_name, back_former, back_pt) = back_face.expect("expected 1 unassigned 270-degree back face");

        // Subcase 1: live split-role names (`F2:side:c1#[F4:split:right]#1`, `#2`) share colour
        // across the cylinder's own seam, where the last colour given to either half wins, and never
        // bleed across the split lines onto the unassigned 270-degree sibling (`#[F4:split:left]`).
        doc.appearances.faces.push(FaceLook {
            body: body.name.clone(),
            point: stripe_faces[0].3,
            look: stripe_look.clone(),
            name: Some(stripe_faces[0].1.clone()),
            strict_name: false,
            name_only: false,
            certificate: None,
        });
        let single_colors = doc.face_colors(body);
        assert_eq!(
            single_colors.len(),
            2,
            "painting one seam half (`{}`) must colour its unassigned seam twin (`{}`) without bleeding onto `{back_name}`, got {single_colors:?}",
            stripe_faces[0].1,
            stripe_faces[1].1,
        );
        assert!(single_colors.iter().all(|(i, l)| *i != back_idx && l == &stripe_look));
        // Painted again on the other side of the seam, the whole stripe takes the last colour.
        for reverse in [false, true] {
            let mut distinct_doc = doc.clone();
            distinct_doc.appearances.faces = vec![
                FaceLook {
                    body: body.name.clone(),
                    point: stripe_faces[0].3,
                    look: stripe_look.clone(),
                    name: Some(stripe_faces[0].1.clone()),
                    strict_name: false,
                    name_only: false,
                    certificate: None,
                },
                FaceLook {
                    body: body.name.clone(),
                    point: stripe_faces[1].3,
                    look: black_look.clone(),
                    name: Some(stripe_faces[1].1.clone()),
                    strict_name: false,
                    name_only: false,
                    certificate: None,
                },
            ];
            if reverse {
                distinct_doc.appearances.faces.reverse();
            }
            let distinct = distinct_doc.face_colors(body);
            assert_eq!(distinct.len(), 2, "reverse={reverse}: {distinct:?}");
            let last = if reverse { &stripe_look } else { &black_look };
            assert!(distinct.iter().all(|(_, l)| l == last), "reverse={reverse}: {distinct:?}");
            assert!(distinct.iter().all(|(i, _)| *i != back_idx), "reverse={reverse}: {distinct:?}");
        }
        doc.appearances.faces.push(FaceLook {
            body: body.name.clone(),
            point: stripe_faces[1].3,
            look: stripe_look.clone(),
            name: Some(stripe_faces[1].1.clone()),
            strict_name: false,
            name_only: false,
            certificate: None,
        });
        let colors = doc.face_colors(body);
        assert_eq!(colors.len(), 2, "live split-role names must colour only the 2 stripe faces, got {colors:?}");
        assert!(colors.iter().all(|(i, _)| *i != back_idx), "unassigned `{back_name}` must not receive stripe override");

        // Subcase 2: numbered piece names matching the split faces' `former` names (`F2:side:c1#2`,
        // `F2:side:c1#3`) must also stay on those pieces alone instead of flooding via `joined()`
        // onto the unassigned 270-degree sibling.
        let mut former_doc = doc.clone();
        former_doc.appearances.faces.clear();
        for (_, _, former, pt) in &stripe_faces {
            let former = former.clone().expect("split piece keeps its numbered former name");
            former_doc.appearances.faces.push(FaceLook {
                body: body.name.clone(),
                point: *pt,
                look: stripe_look.clone(),
                name: Some(former),
                strict_name: false,
                name_only: false,
                certificate: None,
            });
        }
        let former_colors = former_doc.face_colors(body);
        assert_eq!(
            former_colors.len(),
            2,
            "numbered former split names must colour only the 2 stripe faces (back `{back_former:?}` idx={back_idx} must stay unassigned), got {former_colors:?}"
        );
        assert!(former_colors.iter().all(|(i, _)| *i != back_idx));

        // Subcase 3 (#34786 verbatim): when the three split pieces carry live numbered names
        // `F2:side:c1#1` (270 deg), `F2:side:c1#2` and `F2:side:c1#3` (45 deg each), assigning
        // `#C8CCD0` to `#2` and `#3` must leave `#1` unassigned, and assigning black to `#1`
        // afterwards must leave `#2` and `#3` with `#C8CCD0`.
        let mut numbered_names = names.faces.as_ref().clone();
        let mut numbered_info = names.info.clone();
        numbered_names[back_idx] = "F2:side:c1#1".into();
        numbered_info[back_idx].former = None;
        numbered_names[stripe_faces[0].0] = "F2:side:c1#2".into();
        numbered_info[stripe_faces[0].0].former = None;
        numbered_names[stripe_faces[1].0] = "F2:side:c1#3".into();
        numbered_info[stripe_faces[1].0].former = None;
        let mut numbered_body = body.clone();
        numbered_body.names =
            crate::naming::NameCell::saved(std::sync::Arc::new(crate::history_names::Names::new(numbered_names, numbered_info)), Some(4));
        let mut numbered_doc = doc.clone();
        numbered_doc.appearances.faces = vec![
            FaceLook {
                body: body.name.clone(),
                point: stripe_faces[0].3,
                look: stripe_look.clone(),
                name: Some("F2:side:c1#2".into()),
                strict_name: false,
                name_only: false,
                certificate: None,
            },
            FaceLook {
                body: body.name.clone(),
                point: stripe_faces[1].3,
                look: stripe_look.clone(),
                name: Some("F2:side:c1#3".into()),
                strict_name: false,
                name_only: false,
                certificate: None,
            },
        ];
        let numbered_colors = numbered_doc.face_colors(&numbered_body);
        assert_eq!(
            numbered_colors.len(),
            2,
            "numbered split pieces #2 and #3 must not bleed onto unassigned #1 (idx={back_idx}), got {numbered_colors:?}"
        );
        assert!(numbered_colors.iter().all(|(i, _)| *i != back_idx));
        // Now assign black to #1: #2 and #3 must keep their stripe appearance.
        numbered_doc.appearances.faces.push(FaceLook {
            body: body.name.clone(),
            point: back_pt,
            look: black_look.clone(),
            name: Some("F2:side:c1#1".into()),
            strict_name: false,
            name_only: false,
            certificate: None,
        });
        let after_black = numbered_doc.face_colors(&numbered_body);
        assert_eq!(after_black.len(), 3, "all 3 split faces should now have distinct overrides, got {after_black:?}");
        assert!(after_black.iter().any(|(i, l)| *i == back_idx && l == &black_look), "face #1 must be black");
        for &(idx, _, _, _) in &stripe_faces {
            assert!(after_black.iter().any(|(i, l)| *i == idx && l == &stripe_look), "stripe face {idx} must keep #C8CCD0");
        }

        // Control: an appearance assigned to the original unsplit face (`F2:side:c1`, no `#k`
        // or split role) still reaches all three split pieces.
        let mut whole_doc = doc.clone();
        whole_doc.appearances.faces = vec![FaceLook {
            body: body.name.clone(),
            point: back_pt,
            look: stripe_look.clone(),
            name: Some("F2:side:c1".into()),
            strict_name: false,
            name_only: false,
            certificate: None,
        }];
        let whole_colors = whole_doc.face_colors(&numbered_body);
        assert_eq!(whole_colors.len(), 3, "whole-face override must still cover all 3 split pieces, got {whole_colors:?}");

        // Whole-face override followed by a single seam-piece override: both seam-connected
        // stripe halves take the new stripe override, while the back piece keeps the whole-face
        // colour across the split lines.
        let mut layered_doc = doc.clone();
        layered_doc.appearances.faces = vec![
            FaceLook {
                body: body.name.clone(),
                point: back_pt,
                look: black_look.clone(),
                name: Some("F2:side:c1".into()),
                strict_name: false,
                name_only: false,
                certificate: None,
            },
            FaceLook {
                body: body.name.clone(),
                point: stripe_faces[0].3,
                look: stripe_look.clone(),
                name: Some(stripe_faces[0].1.clone()),
                strict_name: false,
                name_only: false,
                certificate: None,
            },
        ];
        let layered = layered_doc.face_colors(body);
        assert_eq!(layered.len(), 3, "layered overrides should colour all 3 pieces, got {layered:?}");
        assert!(layered.iter().any(|(i, l)| *i == back_idx && l == &black_look), "back face keeps whole-face override");
        for &(idx, _, _, _) in &stripe_faces {
            assert!(layered.iter().any(|(i, l)| *i == idx && l == &stripe_look), "seam half {idx} takes stripe override");
        }
    }
    mod starter_pack {
        use crate::appearance::Look;
        use crate::appearance_pack::*;
        use cad_geom::det::DetMath;
        use std::collections::BTreeSet;

        #[test]
        fn stable_ids_categories_and_original_licences_cover_the_requested_pack() {
            let mut ids = BTreeSet::new();
            let mut names = BTreeSet::new();
            for preset in STARTER_PACK {
                assert!(preset.id.starts_with("starter.") && preset.id.len() <= 128);
                assert!(preset.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'));
                assert!(ids.insert(preset.id));
                assert!(names.insert(preset.name.to_ascii_lowercase()));
                assert_eq!(preset.revision, 1);
                assert_eq!(preset.provenance.license, "MIT OR Apache-2.0");
                assert!(!preset.provenance.author.is_empty());
                assert_eq!(preset.provenance.source, "crates/doc/embedded/assets/appearances/starter_pack.rs");
                assert_eq!(find(preset.id), Some(preset));
                assert_eq!(find(preset.name), Some(preset));
            }
            for (category, count) in [
                (Category::Wood, 8),
                (Category::Metal, 10),
                (Category::Plastic, 10),
                (Category::Glass, 6),
                (Category::Solar, 2),
                (Category::Regolith, 4),
            ] {
                assert!(STARTER_PACK.iter().filter(|p| p.category == category).count() >= count);
            }
        }

        #[test]
        fn opaque_construction_and_owned_look_roundtrip_preserve_current_response() {
            let mut admitted = 0;
            for preset in STARTER_PACK {
                if let Recipe::Opaque(recipe) = preset.recipe {
                    let look = preset.opaque_look().unwrap();
                    assert_eq!(look.opacity, 1.0);
                    assert_eq!(look.color, recipe.color);
                    let surface = look.opaque_surface().unwrap().unwrap();
                    assert_eq!(surface.metallic(), recipe.metallic);
                    assert_eq!(surface.roughness(), recipe.roughness);
                    let json = serde_json::to_value(&look).unwrap();
                    assert_eq!(serde_json::from_value::<Look>(json.clone()).unwrap(), look);
                    assert!(json.get("provenance").is_none() && json.get("requirements").is_none() && json.get("id").is_none());
                    assert_eq!(preset.requirements, &[Requirement::OpaquePbr]);
                    admitted += 1;
                }
            }
            assert!(admitted >= 34);
        }

        #[test]
        fn glass_transmission_recipes_are_valid_but_never_scalar_or_alpha_looks() {
            for preset in STARTER_PACK.iter().filter(|p| p.category == Category::Glass) {
                let Recipe::Glass(recipe) = preset.recipe else { panic!("glass category must carry a glass recipe") };
                recipe.validate().unwrap();
                assert!(!preset.is_opaque());
                assert!(preset.opaque_look().is_err());
                assert_eq!(preset.requirements, &[Requirement::Refraction, Requirement::CertifiedThinOrClosed]);
                // Compatibility of illustrative values only: the real optics adapter must
                // derive and admit these absorption values after geometry certification.
                assert!(recipe.transmission_linear_rgb.iter().all(|t| (-t.det_ln() / recipe.reference_path_mm) <= 100.0));
                for channel in [0.0, -1.0, 1.01, f64::NAN, f64::INFINITY] {
                    let mut bad = recipe;
                    bad.transmission_linear_rgb[0] = channel;
                    assert!(bad.validate().is_err());
                }
                let mut bad = recipe;
                bad.reference_path_mm = 0.0;
                assert!(bad.validate().is_err());
                bad = recipe;
                bad.boundary = GlassBoundary::Thin { thickness_mm: 10001.0 };
                assert!(bad.validate().is_err());
            }
            // The swatch shows the transmission as sRGB codes.
            assert_eq!(find("starter.glass.smoky-neutral").unwrap().preview_color(), [160, 166, 173]);
        }

        #[test]
        fn legacy_library_and_six_existing_finish_names_are_not_overridden_or_duplicated() {
            assert!(!crate::appearance::LIBRARY.is_empty());
            let mut names = BTreeSet::new();
            for &(name, color, opacity) in crate::appearance::LIBRARY {
                assert!(!name.is_empty() && names.insert(name.to_ascii_lowercase()));
                let look = crate::appearance::library(name).unwrap();
                assert_eq!(look.color, color);
                assert_eq!(look.opacity, opacity);
                assert!(look.pbr.is_none());
                assert!(find(name).is_none());
            }
            for name in [
                "Steel - Satin PBR",
                "Aluminum - Satin PBR",
                "Copper - Clean PBR",
                "ABS - Molded PBR",
                "PLA - Smooth PBR",
                "Wood - Oak Uniform PBR Preview",
            ] {
                assert!(STARTER_PACK.iter().all(|p| !p.name.eq_ignore_ascii_case(name)), "existing #1366 finish must remain independent");
            }
        }

        #[test]
        fn uniform_previews_and_planned_resource_scale_are_explicit_and_not_bindings() {
            let mut recipes = 0;
            for preset in STARTER_PACK {
                if let Some(recipe) = preset.future_texture_recipe {
                    assert!(preset.name.contains("Uniform Preview"));
                    assert!(preset.preview_note.contains("Uniform opaque preview only"));
                    assert_eq!(recipe.id, format!("{}.maps-v1", preset.id));
                    assert!(recipe.repeat_mm.iter().all(|v| v.is_finite() && *v > 0.0 && *v <= 10000.0));
                    assert_eq!(recipe.grain_axis, if preset.category == Category::Wood { Some(TextureAxis::V) } else { None });
                    assert_eq!(preset.requirements, &[Requirement::OpaquePbr]);
                    recipes += 1;
                }
            }
            assert!(recipes >= 14);
        }
    }
}

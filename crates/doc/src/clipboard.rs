//! Copies of features (timeline Copy / Paste): references to sketches and features inside the
//! copied set are moved to the copies.

use std::collections::{BTreeMap, BTreeSet};

use crate::persistent_name::{Base, EdgeName, FaceName, FeatureId, Place, Rounds, Suffix};
use crate::walk::{Ref, Walk};
use crate::{FeatureKind, PlaneRef};

/// Remap persistent topology tokens without rewriting arbitrary user expressions or labels.
pub fn remap_topology(name: &str, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) -> String {
    remap_noting_left(name, ids, bodies, &std::cell::Cell::new(false))
}

/// `name` remapped as [`remap_topology`] remaps it, when everything it names was copied: each
/// feature has a copy in `ids` and each body face's body one in `bodies`. It then names the
/// copies' own face or edge. `None` when it names a feature or a body that was not copied, or
/// text of no known form that names neither.
pub fn copied_topology(name: &str, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) -> Option<String> {
    let left = std::cell::Cell::new(false);
    let mapped = remap_noting_left(name, ids, bodies, &left);
    (!left.get()).then_some(mapped)
}

/// The names among `names`, the face and edge names a feature holds, of faces of bodies that the
/// features in `copied` made on their own, in `state`, the model just before that feature. Each body
/// with a face made by a feature such a name names, or numbered on the body it names
/// (`Part:face:3`), was made by one of them, and every name its faces have or answer to names them
/// alone. Copies of those features make such a body again, with the same faces under the names
/// [`copied_topology`] gives. A name of neither kind looks at every body. A name no body has a face
/// of is left out.
pub fn named_on_copied_bodies<'a>(state: &crate::ModelState, names: &'a [String], copied: &BTreeSet<u64>) -> Vec<&'a String> {
    let ids: BTreeMap<u64, u64> = copied.iter().map(|id| (*id, *id)).collect();
    let made = state.bodies.iter().filter(|b| copied.contains(&b.feature));
    let bodies: BTreeMap<String, String> = made.map(|b| (b.name.clone(), b.name.clone())).collect();
    let mut all: Vec<_> = state.bodies.iter().map(|b| (b, crate::naming::names(b), None)).collect();
    let mut kept = Vec::new();
    for name in names {
        let bare = crate::naming::legacy_name(name).unwrap_or(name);
        let faces = EdgeName::parse(bare).map(|edge| edge.faces).unwrap_or_default();
        let named: BTreeSet<u64> = faces.iter().flat_map(FaceName::features).map(|id| id.0).collect();
        let numbered: Vec<String> = faces
            .iter()
            .filter_map(|face| match &face.base {
                Base::BodyFace { body, index } => Some(format!("{body}:face:{index}")),
                _ => None,
            })
            .collect();
        let mut found = false;
        let mut on_copies = true;
        for (b, names, closed) in &mut all {
            let holds = (named.is_empty() && numbered.is_empty())
                || named.iter().any(|id| names.answers_to(*id))
                || numbered.iter().any(|number| crate::naming::is_own_number(b, number));
            if !holds {
                continue;
            }
            found = true;
            // Whether the body was made by the copied features alone, worked out once.
            on_copies &= *closed.get_or_insert_with(|| {
                let every = names.faces.iter().chain(names.info.iter().flat_map(|i| i.aliases.iter().chain(&i.synonyms)));
                copied.contains(&b.feature) && every.filter(|n| !n.is_empty()).all(|n| copied_topology(n, &ids, &bodies).is_some())
            });
        }
        if found && on_copies {
            kept.push(name);
        }
    }
    kept
}

/// [`remap_topology`], setting `left` when it leaves a feature or body of `name` as it is.
fn remap_noting_left(name: &str, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>, left: &std::cell::Cell<bool>) -> String {
    // An older design's name keeps its mark; what follows it is remapped as any name.
    if let Some(old) = crate::naming::legacy_name(name) {
        return format!("{}{}", crate::naming::LEGACY_MARK, remap_noting_left(old, ids, bodies, left));
    }
    // Imported names belong to the complete canonical body prefix, even when that prefix
    // happens to contain text resembling a feature token.
    let body_face = name.rsplit_once(":face:").and_then(|(body, suffix)| Some((bodies.get(body)?, body, suffix)));
    let mut feature = |id: FeatureId, _: Place| {
        let new = ids.get(&id.0).map(|n| FeatureId(*n));
        left.set(left.get() || new.is_none());
        Some(new.unwrap_or(id))
    };
    // An edge name (`A|B`) is remapped one face at a time, so a body face on one side doesn't
    // stop the other side's feature or body from being remapped (#13097). A body whose own
    // name holds a `|` is a single face, not an edge.
    if !body_face.is_some_and(|(_, body, _)| body.contains('|'))
        && let Ok(edge) = EdgeName::parse(name)
        && edge.faces.len() > 1
        && edge.to_string() == name
    {
        let mut faces: Vec<String> = edge.faces.iter().map(|face| remap_noting_left(&face.to_string(), ids, bodies, left)).collect();
        faces.sort();
        let tie = edge.tie.map(|k| format!("~{k}")).unwrap_or_default();
        return format!("{}{tie}", faces.join("|"));
    }
    if let Some((new, _, suffix)) = body_face {
        // What follows the face's number (a copy's `@F9.2`, a piece's `#[…]`) names features too: it
        // is read after a stand-in for the body, whose own name may hold anything.
        if let Ok(face) = FaceName::parse(&format!("B:face:{suffix}"))
            && matches!(face.base, Base::BodyFace { .. })
            && let Some(mapped) = face.map(&mut feature, &mut |_| Some(new.clone()))
        {
            return mapped.to_string();
        }
        left.set(true);
        return format!("{new}:face:{suffix}");
    }
    // A name that reads is remapped by its structure: every feature it names, and a body
    // face's body. Text of no known form is remapped token by token below.
    let mut body = |b: &str| {
        let new = bodies.get(b).cloned();
        left.set(left.get() || new.is_none());
        new
    };
    if let Ok(face) = FaceName::parse(name)
        && !matches!(face.base, Base::Other(_))
        && let Some(mapped) = face.map(&mut feature, &mut body)
    {
        return mapped.to_string();
    }
    // Text of no known form names what was copied only through a feature token it remaps.
    let mut remapped = false;
    let mut out = String::new();
    let mut at = 0;
    while at < name.len() {
        let rest = &name[at..];
        // A feature token starts a name, or one inside it: after `@`, `:` or `|`, in a piece's
        // list of the faces around it (`[`, `,`), or in a sheet panel's name after the panel it
        // was made on (`.`: `F15.F12.base.l2.far`).
        if rest.starts_with('F') && (at == 0 || matches!(name.as_bytes().get(at - 1), Some(b'@' | b':' | b'|' | b'[' | b',' | b'.'))) {
            let end = rest.as_bytes().iter().skip(1).take_while(|b| b.is_ascii_digit()).count() + 1;
            if end > 1
                && matches!(rest.as_bytes().get(end), Some(b':') | Some(b'.'))
                && let Ok(id) = rest[1..end].parse::<u64>()
            {
                match ids.get(&id) {
                    Some(new) => {
                        out.push_str(&format!("F{new}"));
                        at += end;
                        remapped = true;
                        continue;
                    }
                    None => left.set(true),
                }
            }
        }
        let Some(ch) = rest.chars().next() else { break };
        out.push(ch);
        at += ch.len_utf8();
    }
    // Import faces have a canonical body prefix rather than a feature token.
    if let Some((body, suffix)) = out.rsplit_once(":face:")
        && let Some(new) = bodies.get(body)
    {
        return format!("{new}:face:{suffix}");
    }
    left.set(left.get() || !remapped);
    out
}

/// What to do about a face that can't be matched in an independent copy.
const COPY_INSTEAD: &str = "; paste an instance of the component, or copy only its bodies, instead";

/// The faces of one frozen body by their old names; `None` where a name has no one exact face.
pub type FaceMap = BTreeMap<String, Option<String>>;

/// The faces a copy froze into imported bases. Two bodies can hold a face of the same name: a cut
/// names the walls it leaves after the tool's faces, and a tool that is kept has those faces too.
/// So a reference that says which body it is on is looked up on that body first.
#[derive(Clone, Copy)]
pub struct FrozenFaces<'a> {
    /// Every frozen body's faces together: `None` where two bodies disagree.
    shared: &'a FaceMap,
    by_body: Option<&'a BTreeMap<&'a str, &'a FaceMap>>,
    on: Option<&'a FaceMap>,
    /// The body each of the feature's edges was picked on, where a blend rounds several bodies.
    edges: &'a [String],
}

impl<'a> FrozenFaces<'a> {
    /// No frozen body.
    fn none() -> Self {
        static NONE: FaceMap = BTreeMap::new();
        Self::shared(&NONE)
    }

    /// The faces in `shared`, whichever body a reference is on.
    fn shared(shared: &'a FaceMap) -> Self {
        Self { shared, by_body: None, on: None, edges: &[] }
    }

    /// The faces of each body in `by_body`, and of all of them together in `shared`.
    pub fn of_bodies(shared: &'a FaceMap, by_body: &'a BTreeMap<&'a str, &'a FaceMap>) -> Self {
        Self { shared, by_body: Some(by_body), on: None, edges: &[] }
    }

    /// The faces for a reference on `body`. Of a body that isn't frozen, none come first.
    pub fn on(self, body: &str) -> Self {
        Self { on: self.by_body.and_then(|by_body| by_body.get(body).copied()), ..self }
    }

    /// The faces for a reference already moved to `copy`, a copied body's name in `bodies`.
    fn on_copy(self, copy: &str, bodies: &BTreeMap<String, String>) -> Self {
        let source = self.by_body.and_then(|by_body| by_body.iter().find(|(body, _)| bodies.get(**body).is_some_and(|name| name == copy)));
        Self { on: source.map(|(_, faces)| *faces), ..self }
    }

    /// With the body each of the feature's edges was picked on, one for one.
    pub fn edges_on(self, edges: &'a [String]) -> Self {
        Self { edges, ..self }
    }

    /// The faces for a sketch link to `source`: on the one body it reads.
    fn linked(self, source: &solidcraft_sketch::LinkSource) -> Self {
        match source.bodies().as_slice() {
            [body] => self.on(body),
            _ => Self { on: None, ..self },
        }
    }

    /// The faces for the face name and for the edge and vertex names of a sketch link to `source`. A
    /// wrapped sketch's face and what it is placed by can be on two bodies.
    fn linked_names(self, source: &solidcraft_sketch::LinkSource) -> (Self, Self) {
        let solidcraft_sketch::LinkSource::WrappedOnFace { body, place, .. } = source else { return (self.linked(source), self.linked(source)) };
        (self.on(body), place.anchor.as_deref().map_or(self, |anchor| self.linked(anchor)))
    }

    fn get(&self, name: &str) -> Option<&'a Option<String>> {
        self.on.and_then(|faces| faces.get(name)).or_else(|| self.shared.get(name))
    }

    fn is_empty(&self) -> bool {
        self.shared.is_empty() && self.on.is_none_or(BTreeMap::is_empty)
    }
}

/// Rewrite faces through an exact snapshot correspondence. An unavailable or ambiguous
/// correspondence is `None`: a reference to it is refused, never picked again by proximity.
/// Replacements are simultaneous, including the faces inside blend names and piece qualifiers.
pub fn remap_topology_faces(name: &str, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>, faces: &FaceMap) -> crate::Result<String> {
    remap_frozen_faces(name, ids, bodies, FrozenFaces::shared(faces))
}

fn remap_frozen_faces(name: &str, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>, faces: FrozenFaces<'_>) -> crate::Result<String> {
    fn replacement(name: &str, faces: FrozenFaces<'_>) -> crate::Result<Option<FaceName>> {
        let Some(mapped) = faces.get(name) else { return Ok(None) };
        let mapped = mapped
            .as_ref()
            .ok_or_else(|| crate::DocError::Invalid(format!("copied face `{name}` has no unique exact correspondence{COPY_INSTEAD}")))?;
        FaceName::parse(mapped).map(Some).map_err(|_| crate::DocError::Invalid("invalid copied face name".into()))
    }
    fn face(
        name: FaceName,
        ids: &BTreeMap<u64, u64>,
        bodies: &BTreeMap<String, String>,
        faces: FrozenFaces<'_>,
        changed: &mut bool,
    ) -> crate::Result<FaceName> {
        if name.suffixes.len() > 64 {
            return Err(crate::DocError::Invalid("copied face has too many qualifiers".into()));
        }
        // Find the frozen ancestor, keeping any later split or pattern qualifiers. New
        // snapshot ids must not pass through the original feature-id map a second time.
        let mut ancestor = name.clone();
        let mut trailing = Vec::new();
        let (mut mapped, suffixes) = loop {
            if let Some(mapped) = replacement(&ancestor.to_string(), faces)? {
                *changed = true;
                trailing.reverse();
                break (mapped, trailing);
            }
            if let Some(suffix) = ancestor.suffixes.pop() {
                trailing.push(suffix);
                continue;
            }
            let mut base = name.base;
            let base_text = FaceName { base: base.clone(), suffixes: Vec::new() }.to_string();
            let body_face = base_text.rsplit_once(":face:").is_some_and(|(body, _)| bodies.contains_key(body));
            if body_face {
                let text = remap_topology(&base_text, ids, bodies);
                base = FaceName::parse(&text).map_or_else(|_| Base::Other(text), |name| name.base);
            } else {
                match &mut base {
                    Base::Blend { rounds: Rounds::Edge(edge), .. } => {
                        let mut edge_changed = false;
                        for item in &mut edge.faces {
                            *item = face(item.clone(), ids, bodies, faces, &mut edge_changed)?;
                        }
                        if edge.faces.len() > 1 {
                            edge.faces.sort_by_cached_key(ToString::to_string);
                        }
                        check_edge_tie(edge, edge_changed)?;
                        *changed |= edge_changed;
                    }
                    Base::Inner { offsets, .. } => **offsets = face((**offsets).clone(), ids, bodies, faces, changed)?,
                    Base::BodyFace { body, .. } => mapped_name(body, bodies),
                    Base::Other(text) => *text = remap_topology(text, ids, bodies),
                    _ => {}
                }
                if let Base::Made { feature, .. } | Base::Blend { feature, .. } | Base::Inner { feature, .. } = &mut base {
                    feature.0 = ids.get(&feature.0).copied().unwrap_or(feature.0);
                }
            }
            break (FaceName { base, suffixes: Vec::new() }, name.suffixes);
        };
        for suffix in suffixes {
            mapped.suffixes.push(match suffix {
                Suffix::Copy { feature, instance } => {
                    Suffix::Copy { feature: FeatureId(ids.get(&feature.0).copied().unwrap_or(feature.0)), instance }
                }
                Suffix::Piece(q) => {
                    let mut around = q.around().iter().cloned().map(|n| face(n, ids, bodies, faces, changed)).collect::<crate::Result<Vec<_>>>()?;
                    if around.len() > 1 {
                        around.sort_by_cached_key(ToString::to_string);
                    }
                    Suffix::Piece(crate::persistent_name::Qualifier::new(around, q.tie).unwrap_or(q))
                }
                other => other,
            });
        }
        Ok(mapped)
    }
    fn check_edge_tie(edge: &EdgeName, changed: bool) -> crate::Result<()> {
        // A face correspondence does not prove the order of several edges between those
        // faces. Their mesh-derived ~k numbers can change when the snapshot is imported.
        if changed && edge.tie.is_some() {
            return Err(crate::DocError::Invalid(format!("copied numbered edge has no unique exact correspondence{COPY_INSTEAD}")));
        }
        Ok(())
    }
    if faces.is_empty() {
        return Ok(remap_topology(name, ids, bodies));
    }
    if let Some(old) = crate::naming::legacy_name(name) {
        return Ok(format!("{}{}", crate::naming::LEGACY_MARK, remap_frozen_faces(old, ids, bodies, faces)?));
    }
    // A canonical body name may itself contain `|`; check the whole face before parsing an edge.
    if let Some(mapped) = replacement(name, faces)? {
        return Ok(mapped.to_string());
    }
    if name.rsplit_once(":face:").is_some_and(|(body, _)| body.contains('|') && bodies.contains_key(body)) {
        return Ok(remap_topology(name, ids, bodies));
    }
    let Ok(mut edge) = EdgeName::parse(name) else { return Ok(remap_topology(name, ids, bodies)) };
    let mut changed = false;
    for item in &mut edge.faces {
        *item = face(item.clone(), ids, bodies, faces, &mut changed)?;
    }
    if edge.faces.len() > 1 {
        edge.faces.sort_by_cached_key(ToString::to_string);
    }
    check_edge_tie(&edge, changed)?;
    Ok(edge.to_string())
}

fn mapped_name(n: &mut String, names: &BTreeMap<String, String>) {
    if let Some(new) = names.get(n) {
        *n = new.clone();
    }
}

/// Simultaneous generated-parameter substitution: map values may themselves be old keys.
pub fn clone_expression(source: &str, parameters: &BTreeMap<String, String>) -> String {
    // Only the names the expression uses: each substitution below is checked against every new
    // name, so a paste of thousands of inputs would otherwise compare millions of names for each
    // expression, most of which name nothing.
    let used = crate::expr::references(source);
    let parameters: Vec<(&String, &String)> = parameters.iter().filter(|(old, _)| used.contains(old)).collect();
    let mut result = source.to_string();
    let mut temporary = Vec::new();
    for (index, (old, new)) in parameters.iter().enumerate() {
        let mut token = format!("__clone_reference_{index}");
        while source.contains(&token) || parameters.iter().any(|(_, n)| **n == token) {
            token.push('_');
        }
        result = crate::expr::rename_reference(&result, old, &token);
        temporary.push((token, new));
    }
    for (token, new) in temporary {
        result = crate::expr::rename_reference(&result, &token, new);
    }
    result
}

/// The occurrence IDs allocated for a component copy and the root of the copied subtree.
pub struct ClonePlacements<'a> {
    pub occurrences: &'a BTreeMap<u64, u64>,
    /// All occurrences of the source root definition, including the one used to author a feature.
    pub source_roots: &'a BTreeSet<u64>,
    /// The selected destination path, ending at the copy's root placement. A copy into the second
    /// placement of a parent placed twice goes through that placement, not the parent's first one.
    pub root_path: &'a [u64],
    pub doc: &'a crate::Document,
    pub same_document: bool,
}

// An in-place edit renames feature and body references within the same occurrence tree.
#[derive(Clone, Copy)]
enum PlacementRemap<'a> {
    InPlace,
    Clone(Option<&'a ClonePlacements<'a>>),
}

impl PlacementRemap<'_> {
    fn remap(self, path: &mut Vec<u64>, keep_external: bool) -> crate::Result<()> {
        match self {
            Self::InPlace => Ok(()),
            Self::Clone(placements) => remap_occurrence_path(path, placements, keep_external),
        }
    }
}

fn remap_geo(
    g: &mut crate::construct::GeoRef,
    ids: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
    depth: usize,
    placements: PlacementRemap<'_>,
    frozen_body_imports: &BTreeMap<String, u64>,
    frozen_faces: FrozenFaces<'_>,
) -> crate::Result<()> {
    use crate::construct::GeoRef;
    if depth > 64 {
        return Err(crate::DocError::Invalid("clone plane reference depth exceeded".into()));
    }
    match g {
        GeoRef::SketchPoint { sketch, .. } | GeoRef::SketchCurve { sketch, .. } | GeoRef::SketchPlane { sketch } => {
            if let Some(new) = ids.get(sketch) {
                *sketch = *new;
            }
        }
        GeoRef::Face { name: Some(n), body: Some(body), .. } => *n = remap_frozen_faces(n, ids, bodies, frozen_faces.on_copy(body, bodies))?,
        GeoRef::Face { name: Some(n), .. } | GeoRef::Edge { name: Some(n), .. } => *n = remap_frozen_faces(n, ids, bodies, frozen_faces)?,
        GeoRef::PlacedEdge { body, path, author_path, name, .. } => {
            *name = remap_frozen_faces(name, ids, bodies, frozen_faces.on_copy(body, bodies))?;
            // The copy has one placement, so an edge on a sibling placement of the copied
            // component cannot keep its offset from the placement the feature is written in.
            if let PlacementRemap::Clone(Some(p)) = placements {
                let root_of = |path: &[u64]| path.iter().find(|id| p.source_roots.contains(id)).copied();
                if let (Some(edge), Some(author)) = (root_of(path), root_of(author_path))
                    && edge != author
                {
                    return Err(crate::DocError::Invalid(
                        "a copied reference picks an edge on another placement of the copied component: pick the edge again on this placement".into(),
                    ));
                }
            }
            if !path.is_empty() {
                placements.remap(path, true)?;
            }
            if !author_path.is_empty() {
                placements.remap(author_path, false)?;
            }
        }
        GeoRef::Vertex { edges: Some(names), .. } => {
            for n in names {
                *n = remap_frozen_faces(n, ids, bodies, frozen_faces)?;
            }
        }
        GeoRef::Plane { plane } => remap_plane(plane, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?,
        GeoRef::Datum { datum } => placements.remap(&mut datum.path, true)?,
        // The scan is not copied: a copy keeps the point where it is in the copied component.
        GeoRef::CloudPoint { seen, .. } if matches!(placements, PlacementRemap::Clone(_)) => *g = GeoRef::Point { p: *seen },
        GeoRef::Snap { of, .. } => remap_geo(of, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?,
        _ => {}
    }
    Ok(())
}

fn remap_plane(
    p: &mut PlaneRef,
    ids: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
    depth: usize,
    placements: PlacementRemap<'_>,
    frozen_body_imports: &BTreeMap<String, u64>,
    frozen_faces: FrozenFaces<'_>,
) -> crate::Result<()> {
    if depth > 64 {
        return Err(crate::DocError::Invalid("clone plane reference depth exceeded".into()));
    }
    match p {
        PlaneRef::Datum { datum } => placements.remap(&mut datum.path, true)?,
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => {
            remap_plane(base, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?
        }
        PlaneRef::Attached { base, attachment } => {
            remap_plane(base, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
            for point in attachment.refs_mut() {
                remap_geo(point, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
            }
        }
        PlaneRef::ThroughPoint { base, point } => {
            remap_plane(base, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
            remap_geo(point, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
        }
        PlaneRef::AtAngle { base, line, pivot, .. } => {
            remap_plane(base, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
            if let Some(g) = line {
                remap_geo(g, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
            }
            if let Some(g) = pivot {
                remap_geo(g, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
            }
        }
        PlaneRef::Face { name, anchor, .. } => {
            if let Some(anchor) = anchor {
                if let Some(name) = name {
                    *name = remap_topology(name, ids, bodies);
                }
                anchor.remap_target_with_frozen(ids, bodies, frozen_body_imports)?;
            } else if let Some(name) = name {
                *name = remap_frozen_faces(name, ids, bodies, frozen_faces)?;
            }
        }
        _ => {
            for r in p.refs_mut() {
                remap_geo(r, ids, bodies, depth + 1, placements, frozen_body_imports, frozen_faces)?;
            }
        }
    }
    Ok(())
}

/// A plane that lies on the features and bodies of a copied component (a canvas's), moved onto
/// their copies: `ids` maps the feature ids, `bodies` the body names and `parameters` the user
/// parameters to the copy's. A plane that lies on anything that was not copied is refused, and
/// left as it was: the copy would otherwise show it where the original does.
pub fn remap_plane_clone(
    plane: &mut PlaneRef,
    ids: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
    parameters: &BTreeMap<String, String>,
    placements: Option<&ClonePlacements<'_>>,
) -> crate::Result<()> {
    check_plane_copied(plane, ids, bodies, 0)?;
    let mut copy = plane.clone();
    remap_plane(&mut copy, ids, bodies, 0, PlacementRemap::Clone(placements), &BTreeMap::new(), FrozenFaces::none())?;
    // Construction features and edge bodies are references `remap_plane` leaves to the walk.
    copy.walk_refs_mut(&mut |r| match r {
        Ref::Feature(id) => {
            if let Some(new) = ids.get(&id.0) {
                *id = crate::FeatureId(*new);
            }
        }
        Ref::Body(name) => {
            if let Some(new) = bodies.get(name.as_ref()) {
                *name = crate::BodyName(new.clone());
            }
        }
        Ref::Sketch(_) | Ref::FeatureName(_) => {}
    });
    copy.walk_exprs_mut(&mut |(_, e, _, _)| *e = clone_expression(e, parameters).into());
    *plane = copy;
    Ok(())
}

/// The expressions a plane reads (an offset's distance, an angle), for the parameters a copy brings.
pub fn plane_expressions(plane: &PlaneRef) -> Vec<String> {
    let mut out = Vec::new();
    plane.walk_exprs(&mut |(_, e, _, _)| out.push(e.to_string()));
    out
}

fn outside_copy() -> crate::DocError {
    crate::DocError::Invalid("the plane lies on something outside the copy".into())
}

/// Refuse a plane that names a sketch, feature, body or face the copy does not have.
fn check_plane_copied(plane: &PlaneRef, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>, depth: usize) -> crate::Result<()> {
    if depth > 64 {
        return Err(crate::DocError::Invalid("clone plane reference depth exceeded".into()));
    }
    match plane {
        PlaneRef::Construction { feature, .. } if !ids.contains_key(&feature.0) => Err(outside_copy()),
        PlaneRef::Sketch { sketch } if !ids.contains_key(&sketch.0) => Err(outside_copy()),
        PlaneRef::Face { anchor: Some(anchor), .. } if !bodies.contains_key(&anchor.target.body) => Err(outside_copy()),
        PlaneRef::Face { anchor: None, name: Some(name), .. } => check_name_copied(name, ids, bodies),
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => check_plane_copied(base, ids, bodies, depth + 1),
        PlaneRef::Attached { base, attachment } => {
            check_plane_copied(base, ids, bodies, depth + 1)?;
            for point in attachment.refs() {
                check_geo_copied(point, ids, bodies, depth + 1)?;
            }
            Ok(())
        }
        PlaneRef::ThroughPoint { base, point } => {
            check_plane_copied(base, ids, bodies, depth + 1)?;
            check_geo_copied(point, ids, bodies, depth + 1)
        }
        PlaneRef::AtAngle { base, line, pivot, .. } => {
            check_plane_copied(base, ids, bodies, depth + 1)?;
            for g in [line, pivot].into_iter().flatten() {
                check_geo_copied(g, ids, bodies, depth + 1)?;
            }
            Ok(())
        }
        other => {
            for g in other.clone().refs_mut() {
                check_geo_copied(g, ids, bodies, depth + 1)?;
            }
            Ok(())
        }
    }
}

fn check_geo_copied(g: &crate::construct::GeoRef, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>, depth: usize) -> crate::Result<()> {
    use crate::construct::GeoRef;
    if depth > 64 {
        return Err(crate::DocError::Invalid("clone plane reference depth exceeded".into()));
    }
    match g {
        GeoRef::SketchPoint { sketch, .. } | GeoRef::SketchCurve { sketch, .. } | GeoRef::SketchPlane { sketch } if !ids.contains_key(sketch) => {
            Err(outside_copy())
        }
        GeoRef::Axis { feature } | GeoRef::ConstructPoint { feature } if !ids.contains_key(&feature.0) => Err(outside_copy()),
        GeoRef::Face { name: Some(name), .. } | GeoRef::Edge { name: Some(name), .. } => check_name_copied(name, ids, bodies),
        GeoRef::PlacedEdge { body, name, .. } => {
            if !bodies.contains_key(body.as_ref()) {
                return Err(outside_copy());
            }
            check_name_copied(name, ids, bodies)
        }
        GeoRef::Vertex { edges: Some(names), .. } => names.iter().try_for_each(|name| check_name_copied(name, ids, bodies)),
        GeoRef::Plane { plane } => check_plane_copied(plane, ids, bodies, depth + 1),
        GeoRef::Snap { of, .. } => check_geo_copied(of, ids, bodies, depth + 1),
        _ => Ok(()),
    }
}

/// A face or edge name belongs to the copy when every feature it names, and the body of a body
/// face, were copied.
fn check_name_copied(name: &str, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) -> crate::Result<()> {
    let name = crate::naming::legacy_name(name).unwrap_or(name);
    if let Some((body, _)) = name.rsplit_once(":face:")
        && !body.contains('|')
    {
        return if bodies.contains_key(body) { Ok(()) } else { Err(outside_copy()) };
    }
    let faces = match EdgeName::parse(name) {
        Ok(edge) => edge.faces,
        // Text of no known form names nothing that can be checked.
        Err(_) => return Ok(()),
    };
    if faces.iter().flat_map(|face| face.features()).all(|id| ids.contains_key(&id.0)) { Ok(()) } else { Err(outside_copy()) }
}

/// A plane attached to a face of body `old`, with the body's name `new` in it. `None` for any
/// other plane.
pub(crate) fn renamed_face_plane(plane: &PlaneRef, old: &str, new: &str) -> Option<PlaneRef> {
    let anchor = crate::face_anchor::plane_face_anchor(plane).filter(|anchor| anchor.target.body == old)?;
    // An attachment is remapped with its producer, which a rename keeps.
    let ids = BTreeMap::from([(anchor.target.origin_feature, anchor.target.origin_feature)]);
    let bodies = BTreeMap::from([(old.to_string(), new.to_string())]);
    let mut plane = plane.clone();
    remap_plane(&mut plane, &ids, &bodies, 0, PlacementRemap::InPlace, &BTreeMap::new(), FrozenFaces::none()).ok()?;
    Some(plane)
}

/// Map the selected occurrences inside the copied subtree through the destination's ancestors.
/// A reference may keep a valid external placement in the same document.
fn remap_occurrence_path(path: &mut Vec<u64>, placements: Option<&ClonePlacements<'_>>, keep_external: bool) -> crate::Result<()> {
    if path.is_empty() {
        return Err(crate::DocError::Invalid("a copied reference names no placement".into()));
    }
    let outside = || crate::DocError::Invalid("the copied reference names a placement outside the copied tree".into());
    let placements = placements.ok_or_else(outside)?;
    let broken = || crate::DocError::Invalid("the copied placement's path is broken".into());
    let root = *placements.root_path.last().ok_or_else(broken)?;
    let mut mapped = path
        .iter()
        .map(|id| if placements.source_roots.contains(id) { Some(root) } else { placements.occurrences.get(id).copied() })
        .skip_while(Option::is_none)
        .peekable();
    if mapped.peek().is_none() {
        return if keep_external && placements.same_document { placements.doc.placement_frame(path).map(|_| ()) } else { Err(outside()) };
    }
    let mapped = mapped.collect::<Option<Vec<_>>>().ok_or_else(outside)?;
    let mut remapped = placements.root_path.to_vec();
    if mapped.first() == Some(&root) {
        remapped.pop();
    }
    remapped.extend(mapped);
    placements.doc.placement_frame(&remapped).map_err(|_| broken())?;
    *path = remapped;
    Ok(())
}

/// Point `link` of a sketch at the copies of what it reads.
fn remap_sketch_link(
    link: &mut solidcraft_sketch::Link,
    ids: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
    frozen_faces: FrozenFaces<'_>,
) -> crate::Result<()> {
    let (faces, edges) = frozen_faces.linked_names(&link.source);
    remap_link(&mut link.source, ids, bodies, 0);
    for pin in &mut link.sketch_placements {
        if let Some(id) = ids.get(&pin.sketch) {
            pin.sketch = *id;
        }
    }
    if link.auto_face {
        if let Some(n) = link.face_name.as_mut() {
            *n = remap_topology(n, ids, bodies);
        }
    } else if let Some(n) = link.face_name.as_mut() {
        *n = remap_frozen_faces(n, ids, bodies, faces)?;
    }
    for n in link.edge_name.iter_mut().chain(&mut link.vertex_name).chain(&mut link.omit_edges) {
        *n = remap_frozen_faces(n, ids, bodies, edges)?;
    }
    for n in &mut link.curve_edges {
        if !n.is_empty() {
            *n = remap_frozen_faces(n, ids, bodies, edges).unwrap_or_default();
        }
    }
    Ok(())
}

/// A link of a copied component's annotation plane, moved onto the copies of what it reads: `ids` maps the feature
/// ids and `bodies` the body names to the copy's, and `faces` the faces of each body that an import stands in for. One
/// that reads anything that was not copied is refused, and left as it was. Its placement is the caller's to move.
pub fn remap_link_clone(
    link: &mut solidcraft_sketch::Link,
    ids: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
    faces: &BTreeMap<&str, &FaceMap>,
) -> crate::Result<()> {
    static NONE: FaceMap = BTreeMap::new();
    check_link_copied(&link.source, ids, bodies, 0)?;
    let mut copy = link.clone();
    remap_sketch_link(&mut copy, ids, bodies, FrozenFaces::of_bodies(&NONE, faces))?;
    *link = copy;
    Ok(())
}

/// Refuse a link that reads a body, sketch or construction feature the copy does not have, or another component's origin.
fn check_link_copied(
    source: &solidcraft_sketch::LinkSource,
    ids: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
    depth: usize,
) -> crate::Result<()> {
    use solidcraft_sketch::LinkSource as L;
    checked_link(source, depth)?;
    let features_copied = match source {
        L::SketchCurve { sketch: id, .. }
        | L::SketchPoint { sketch: id, .. }
        | L::OnSurface { sketch: id, .. }
        | L::ConstructionPoint { feature: id }
        | L::ConstructionAxis { feature: id }
        | L::ConstructionPlane { feature: id }
        | L::FeatureBodies { feature: id } => ids.contains_key(id),
        // In any case, and an origin plane by any of its names, as they can be typed (`xz`, `front`).
        L::Axis { name } => matches!(name.to_ascii_uppercase().as_str(), "X" | "Y" | "Z"),
        L::Plane { name } => cad_values::Plane::named(name).is_some(),
        L::Intersection { a, b } => {
            check_link_copied(a, ids, bodies, depth + 1)?;
            check_link_copied(b, ids, bodies, depth + 1)?;
            true
        }
        L::FaceOffset { from, .. } => {
            check_link_copied(from, ids, bodies, depth + 1)?;
            true
        }
        L::WrappedOnFace { sketch: id, place, .. } => {
            if let Some(anchor) = &place.anchor {
                check_link_copied(anchor, ids, bodies, depth + 1)?;
            }
            ids.contains_key(id)
        }
        L::Edge { .. }
        | L::Face { .. }
        | L::Body { .. }
        | L::Vertex { .. }
        | L::Iso { .. }
        | L::Helix { .. }
        | L::Spun { .. }
        | L::Origin
        | L::SketchAxis { .. }
        | L::Text { .. } => true,
        // A drawing view's edge is no annotation plane's.
        L::ViewEdge { .. } => false,
    };
    if features_copied && source.bodies().iter().all(|body| bodies.contains_key(*body)) { Ok(()) } else { Err(outside_copy()) }
}

pub(crate) fn remap_link(source: &mut solidcraft_sketch::LinkSource, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>, depth: usize) {
    use solidcraft_sketch::LinkSource;
    if depth > 64 {
        return;
    }
    match source {
        LinkSource::Edge { body, .. }
        | LinkSource::Face { body, .. }
        | LinkSource::Body { body }
        | LinkSource::Vertex { body, .. }
        | LinkSource::Iso { body, .. }
        | LinkSource::Helix { body, .. }
        | LinkSource::Spun { body, .. } => mapped_name(body, bodies),
        LinkSource::SketchCurve { sketch, .. } | LinkSource::SketchPoint { sketch, .. } => {
            if let Some(new) = ids.get(sketch) {
                *sketch = *new;
            }
        }
        LinkSource::OnSurface { sketch, body, .. } => {
            if let Some(new) = ids.get(sketch) {
                *sketch = *new;
            }
            mapped_name(body, bodies);
        }
        LinkSource::WrappedOnFace { sketch, body, place, .. } => {
            if let Some(new) = ids.get(sketch) {
                *sketch = *new;
            }
            mapped_name(body, bodies);
            if let Some(anchor) = &mut place.anchor {
                remap_link(anchor, ids, bodies, depth + 1);
            }
        }
        LinkSource::Intersection { a, b } => {
            remap_link(a, ids, bodies, depth + 1);
            remap_link(b, ids, bodies, depth + 1);
        }
        LinkSource::FaceOffset { body, from, .. } => {
            mapped_name(body, bodies);
            remap_link(from, ids, bodies, depth + 1);
        }
        // A construction point, axis or plane, by id (#28953). Origin axes and planes and a
        // component origin's datum keys are no feature's.
        LinkSource::ConstructionPoint { feature }
        | LinkSource::ConstructionAxis { feature }
        | LinkSource::ConstructionPlane { feature }
        | LinkSource::FeatureBodies { feature } => {
            if let Some(new) = ids.get(feature) {
                *feature = *new;
            }
        }
        _ => {}
    }
}

impl crate::AxisRef {
    /// Point the sketch whose line this is, or the construction axis kept as model geometry, at
    /// its copy. (An axis kept as a construction feature is one of the feature's references.)
    pub(crate) fn remap_owner(&mut self, ids: &BTreeMap<u64, u64>) {
        let owner = match self {
            Self::SketchLine { sketch: Some(sketch), .. } => sketch,
            Self::Model { geo: crate::construct::GeoRef::Axis { feature } } => &mut feature.0,
            _ => return,
        };
        if let Some(new) = ids.get(owner) {
            *owner = *new;
        }
    }

    /// A fixed X, Y or Z axis, or a stated line, carried by `moved` and then seen from the frame
    /// `into` leads to. A fixed axis becomes the line it lands on, or stays the fixed axis when it
    /// is only slid along and `slides`. `None` for any other axis: it is found again on what it
    /// lies on.
    fn carried(&self, moved: &crate::Mat, into: &crate::Mat, slides: bool) -> Option<Self> {
        if matches!(self, Self::World { .. } | Self::Line { .. }) && crate::is_identity(moved) {
            return Some(self.clone());
        }
        match self {
            Self::World { axis } => {
                let at = crate::apply_point(moved, cad_values::Vec3::ZERO);
                let (dir, beside) = match axis.to_ascii_uppercase().as_str() {
                    "X" => (cad_values::Vec3::X, [at.y, at.z]),
                    "Y" => (cad_values::Vec3::Y, [at.x, at.z]),
                    "Z" => (cad_values::Vec3::Z, [at.x, at.y]),
                    _ => return None,
                };
                let turned = crate::apply_vector(moved, dir);
                if slides && turned == dir && beside == [0.0; 2] {
                    return Some(self.clone());
                }
                Some(Self::Line { origin: crate::point_expr(crate::apply_point(into, at)), dir: crate::Dir(crate::apply_vector(into, turned)) })
            }
            Self::Line { origin, dir } => {
                let mut origin = origin.clone();
                crate::map_point_expr(moved, &mut origin);
                Some(Self::Line { origin, dir: crate::Dir(crate::apply_vector(moved, dir.0)) })
            }
            _ => None,
        }
    }
}

impl crate::Document {
    /// Ids for the sources that `features`, about to be copied into this design in this order, only
    /// keep places for ([`crate::Feature::copy_places`]): deleted ones, and ones not copied before them.
    /// Each gets one of its own from the counter. With the id it had, or one the transfer leaves free, a
    /// feature made here later could get that id too and take over its places. In the design they come
    /// from (`same_design`), a source that is still there keeps its id. Without a source left out, no id
    /// is used.
    pub fn ids_for_left_out_sources(&mut self, features: &[crate::Feature], same_design: bool) -> crate::Result<BTreeMap<u64, u64>> {
        let mut known = BTreeSet::from([crate::FeatureId::DANGLING.0]);
        if same_design {
            known.extend(self.features.iter().map(|f| f.id));
        }
        let mut ids = BTreeMap::new();
        for feature in features {
            for crate::CopyLevel(crate::FeatureId(owner), ..) in feature.copy_places.iter().flatten() {
                if known.insert(*owner) {
                    ids.insert(*owner, self.allocate_model_id()?);
                }
            }
            known.insert(feature.id);
        }
        Ok(ids)
    }
}

impl crate::Feature {
    /// Clone identities through typed reference fields. Sketch-local entity IDs stay local.
    pub fn remap_clone(
        &mut self,
        ids: &BTreeMap<u64, u64>,
        names: &BTreeMap<String, String>,
        bodies: &BTreeMap<String, String>,
        parameters: &BTreeMap<String, String>,
        placements: Option<&ClonePlacements<'_>>,
    ) -> crate::Result<()> {
        self.remap_clone_with_frozen(ids, names, bodies, parameters, placements, &BTreeMap::new(), FrozenFaces::none())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn remap_clone_with_frozen(
        &mut self,
        ids: &BTreeMap<u64, u64>,
        names: &BTreeMap<String, String>,
        bodies: &BTreeMap<String, String>,
        parameters: &BTreeMap<String, String>,
        placements: Option<&ClonePlacements<'_>>,
        frozen_body_imports: &BTreeMap<String, u64>,
        frozen_faces: FrozenFaces<'_>,
    ) -> crate::Result<()> {
        self.remap_references(ids, names, bodies, parameters, PlacementRemap::Clone(placements), frozen_body_imports, frozen_faces)
    }

    /// [`crate::Feature::copy_places`] for a copy of this feature: its sources have the ids `ids` gives
    /// the features copied with it, the others those of `left_out`
    /// ([`crate::Document::ids_for_left_out_sources`]).
    pub fn copy_places_with(&self, ids: &BTreeMap<u64, u64>, left_out: &BTreeMap<u64, u64>) -> Vec<Vec<crate::CopyLevel>> {
        let mut places = self.copy_places.clone();
        for level in places.iter_mut().flatten().filter(|level| level.0 != crate::FeatureId::DANGLING) {
            let crate::FeatureId(owner) = level.0;
            if let Some(&id) = ids.get(&owner).or_else(|| left_out.get(&owner)) {
                level.0 = crate::FeatureId(id);
            }
        }
        places
    }

    /// Remap references within the current design. Occurrence paths keep
    /// naming the same placements because no component is copied.
    pub fn remap_references_in_place(
        &mut self,
        ids: &BTreeMap<u64, u64>,
        names: &BTreeMap<String, String>,
        bodies: &BTreeMap<String, String>,
    ) -> crate::Result<()> {
        self.remap_references(ids, names, bodies, &BTreeMap::new(), PlacementRemap::InPlace, &BTreeMap::new(), FrozenFaces::none())
    }

    /// [`Feature::remap_references_in_place`] of the faces `faces` gives other names alone: every
    /// face and edge name the feature holds that names one of them, and nothing else.
    pub(crate) fn remap_faces_in_place(&mut self, faces: &FaceMap) -> crate::Result<()> {
        let none = BTreeMap::new();
        self.remap_references(&BTreeMap::new(), &none, &none, &none, PlacementRemap::InPlace, &BTreeMap::new(), FrozenFaces::shared(faces))
    }

    #[allow(clippy::too_many_arguments)]
    fn remap_references(
        &mut self,
        ids: &BTreeMap<u64, u64>,
        names: &BTreeMap<String, String>,
        bodies: &BTreeMap<String, String>,
        parameters: &BTreeMap<String, String>,
        placements: PlacementRemap<'_>,
        frozen_body_imports: &BTreeMap<String, u64>,
        frozen_faces: FrozenFaces<'_>,
    ) -> crate::Result<()> {
        use FeatureKind as K;
        // A revolve To a planar face keeps the face's anchor, as a sketch on that face does.
        if let K::Revolve { to_ref: Some(crate::ObjectRef(crate::construct::GeoRef::Plane { plane: plane @ PlaneRef::Face { .. } })), .. } =
            &self.kind
        {
            checked_plane(plane, 0)?;
        }
        match &self.kind {
            K::Sketch { plane, sketch } => {
                checked_plane(plane, 0)?;
                for link in &sketch.links {
                    checked_link(&link.source, 0)?;
                }
            }
            K::FrameEndCap { ends, .. } => {
                for end in ends {
                    checked_plane(&end.plane, 0)?;
                }
            }
            K::FrameEndPlate { ends, .. } => {
                for end in ends {
                    checked_plane(&end.plane, 0)?;
                }
            }
            K::FrameTrim { to, .. } => {
                for target in to {
                    match target {
                        crate::frame::TrimTarget::Plane { plane } => checked_plane(plane, 0)?,
                        crate::frame::TrimTarget::Point { point: r }
                        | crate::frame::TrimTarget::Line { line: r }
                        | crate::frame::TrimTarget::Surface { surface: r } => checked_geo(&r.0, 0)?,
                        crate::frame::TrimTarget::Member { .. } | crate::frame::TrimTarget::Body { .. } => {}
                    }
                }
            }
            K::FrameGusset { supports, .. } => {
                for support in supports {
                    checked_plane(&support.plane, 0)?;
                }
            }
            K::FrameJointPlate { joints, .. } => {
                for joint in joints {
                    checked_plane(&joint.plane, 0)?;
                }
            }
            K::Split { plane, plane_trim, .. } => {
                checked_plane(plane, 0)?;
                if let Some(trim) = plane_trim {
                    for plane in &trim.planes {
                        checked_plane(plane, 0)?;
                    }
                }
            }
            K::FramePlate { plane, .. }
            | K::ConstructionPlane { plane }
            | K::SplitFace { plane, .. }
            | K::Mirror { plane, .. }
            | K::SurfaceTrim { plane, .. } => checked_plane(plane, 0)?,
            K::Draft { neutral, .. } => checked_plane(neutral, 0)?,
            K::PartingDraft { plane, .. } => checked_plane(plane, 0)?,
            K::ReplaceFace { target, .. } => checked_plane(target, 0)?,
            K::SurfaceExtend { up_to: Some(crate::ExtendTo::Plane(plane)), .. } => checked_plane(plane, 0)?,
            K::Patch { continuity, .. } => {
                for plane in continuity.edges.iter().filter_map(|e| e.mirror.as_ref()?.plane.as_ref()) {
                    checked_plane(plane, 0)?;
                }
            }
            K::SurfaceMatch { mirror: Some(crate::MirrorSide { plane: Some(plane) }), .. } => checked_plane(plane, 0)?,
            K::SurfaceNetwork { u, v, .. } => {
                for plane in u.iter().chain(v).filter_map(|c| c.mirror.as_ref()?.plane.as_ref()) {
                    checked_plane(plane, 0)?;
                }
            }
            K::Thread { up_to: Some(crate::ThreadLimit::Plane(plane)), .. } => checked_plane(plane, 0)?,
            K::ConstructionAxis { def, .. } => {
                for r in def.refs() {
                    checked_geo(r, 0)?;
                }
            }
            K::ConstructionPoint { def } => {
                for r in def.refs() {
                    checked_geo(r, 0)?;
                }
            }
            K::Revolve { axis: crate::AxisRef::Model { geo }, .. }
            | K::Coil { axis_ref: Some(crate::AxisRef::Model { geo }), .. }
            | K::SurfaceRevolve { axis: crate::AxisRef::Model { geo }, .. }
            | K::Pattern { pattern: crate::PatternKind::Circular { axis_ref: Some(geo), .. }, .. }
            | K::Move { rotate_about: Some(geo), .. } => checked_geo(geo, 0)?,
            K::Pattern { pattern: crate::PatternKind::Rectangular { reference1, reference2, .. }, .. } => {
                for end in [reference1, reference2].into_iter().flatten() {
                    checked_geo(&end.target, 0)?;
                }
            }
            K::FrameMember { pairs, .. } => {
                for p in pairs {
                    checked_geo(&p.a, 0)?;
                    checked_geo(&p.b, 0)?;
                }
            }
            K::Scale { about: Some(crate::ScaleAbout::Pick { at }), .. } => checked_geo(at, 0)?,
            // A Form Revolve about an edge or face, as a Revolve about one.
            K::Form { definition, .. } => {
                if let Some(crate::AxisRef::Model { geo }) = definition.pipe.as_deref().and_then(crate::forms::Pipe::axis) {
                    checked_geo(geo, 0)?;
                }
            }
            _ => {}
        }
        // Typed feature references are remapped once here. The geometry pass handles
        // occurrence paths, topology and sketch IDs embedded in geometry references.
        self.kind.remap_refs(ids, names);
        for fid in &mut self.participant_features {
            if let Some(&mapped) = ids.get(&fid.0) {
                fid.0 = mapped;
            }
        }
        if matches!(placements, PlacementRemap::InPlace) {
            // A source that takes the id of one kept only in the places leaves its own to that one, so
            // the two stay apart. An id given up in the same design is below its counter: no later
            // feature gets it.
            let sources: BTreeSet<_> = ids.keys().copied().collect();
            let targets: BTreeSet<_> = ids.values().copied().collect();
            let swapped: BTreeMap<_, _> = targets.difference(&sources).copied().zip(sources.difference(&targets).copied()).collect();
            self.copy_places = self.copy_places_with(ids, &swapped);
        } else {
            // Which ids are free depends on the whole transfer: whoever copies the feature brings its
            // places with `copy_places_with`.
            self.copy_places.clear();
        }
        for n in &mut self.body_names {
            mapped_name(n, bodies);
        }
        for n in &mut self.participants {
            mapped_name(n, bodies);
        }
        for n in &mut self.param_names {
            mapped_name(n, parameters);
        }
        for n in &mut self.face_names {
            *n = remap_frozen_faces(n, ids, bodies, frozen_faces)?;
        }
        for (face, body) in &mut self.pieces_by_face {
            *face = remap_frozen_faces(face, ids, bodies, frozen_faces)?;
            mapped_name(body, bodies);
        }
        for kept in &mut self.piece_axes {
            kept.remap(ids, bodies);
        }
        for n in self.sheet_walls.iter_mut().flat_map(|w| w.walls.iter_mut().chain([&mut w.face])) {
            *n = remap_frozen_faces(n, ids, bodies, frozen_faces)?;
        }
        for (i, n) in self.edge_names.iter_mut().enumerate() {
            let faces = frozen_faces.edges.get(i).map_or(frozen_faces, |body| frozen_faces.on(body));
            *n = remap_frozen_faces(n, ids, bodies, faces)?;
        }
        self.kind.clone_expressions(parameters);
        self.kind.remap_bodies(bodies);
        if let K::Revolve { to_ref: Some(crate::ObjectRef(crate::construct::GeoRef::Plane { plane: plane @ PlaneRef::Face { .. } })), .. } =
            &mut self.kind
        {
            remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
        }
        match &mut self.kind {
            // An attached side keeps its chain's edges, and its pins, by name.
            K::SurfaceTspline { attached, start, sewn, .. } => {
                remap_tspline_names(attached, start.as_mut(), sewn.as_mut(), ids, bodies, |_| true);
            }
            K::Form { definition, .. } => {
                if let Some(pipe) = &mut definition.pipe {
                    pipe.source.remap_names(ids, bodies);
                    if let Some(crate::AxisRef::Model { geo }) = pipe.axis_mut() {
                        remap_geo(geo, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                    }
                }
                if let Some(profile) = &mut definition.profile {
                    profile.remap_names(ids, bodies);
                }
                if let Some(matching) = &mut definition.matching {
                    matching.remap_names(ids, bodies);
                }
            }
            K::Sketch { plane, sketch } => {
                remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                for n in sketch.dimension_params_mut().into_iter().flatten() {
                    mapped_name(n, parameters);
                }
                for n in sketch.driven_dimension_params_mut().into_iter().flatten() {
                    mapped_name(n, parameters);
                }
                // A 3D constraint held to a construction plane holds the copy's (#28953); one held
                // to a face, the copy's face, by its body and its face's name together.
                for constraint in &mut sketch.wire_constraints {
                    if let Some(solidcraft_sketch::PlaneOf::Model(plane)) = constraint.kind.plane_mut() {
                        let faces = frozen_faces.linked(&plane.source);
                        remap_link(&mut plane.source, ids, bodies, 0);
                        if let Some(n) = plane.face_name.as_mut() {
                            *n = remap_frozen_faces(n, ids, bodies, faces)?;
                        }
                    }
                }
                for link in &mut sketch.links {
                    remap_sketch_link(link, ids, bodies, frozen_faces)?;
                }
            }
            K::FrameEndCap { ends, .. } => {
                for end in ends {
                    remap_plane(&mut end.plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::FrameEndPlate { ends, .. } => {
                for end in ends {
                    remap_plane(&mut end.plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::FrameTrim { to, .. } => {
                for target in to {
                    match target {
                        crate::frame::TrimTarget::Plane { plane } => {
                            remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?
                        }
                        crate::frame::TrimTarget::Point { point: r }
                        | crate::frame::TrimTarget::Line { line: r }
                        | crate::frame::TrimTarget::Surface { surface: r } => {
                            remap_geo(&mut r.0, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?
                        }
                        crate::frame::TrimTarget::Member { .. } | crate::frame::TrimTarget::Body { .. } => {}
                    }
                }
            }
            K::FrameGusset { supports, .. } => {
                for support in supports {
                    remap_plane(&mut support.plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::FrameJointPlate { joints, .. } => {
                for joint in joints {
                    remap_plane(&mut joint.plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::Split { plane, plane_trim, .. } => {
                remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                if let Some(trim) = plane_trim {
                    for plane in &mut trim.planes {
                        remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                    }
                }
            }
            K::FramePlate { plane, .. }
            | K::ConstructionPlane { plane }
            | K::SplitFace { plane, .. }
            | K::Mirror { plane, .. }
            | K::SurfaceTrim { plane, .. } => remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?,
            K::Draft { neutral, .. } => remap_plane(neutral, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?,
            K::PartingDraft { plane, .. } => remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?,
            K::ReplaceFace { target, .. } => remap_plane(target, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?,
            K::SurfaceExtend { up_to: Some(crate::ExtendTo::Plane(plane)), .. } => {
                remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?
            }
            K::Patch { continuity, .. } => {
                for plane in continuity.edges.iter_mut().filter_map(|e| e.mirror.as_mut()?.plane.as_mut()) {
                    remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::SurfaceMatch { mirror: Some(crate::MirrorSide { plane: Some(plane) }), .. } => {
                remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?
            }
            K::SurfaceNetwork { u, v, .. } => {
                for plane in u.iter_mut().chain(v).filter_map(|c| c.mirror.as_mut()?.plane.as_mut()) {
                    remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::Thread { up_to: Some(crate::ThreadLimit::Plane(plane)), .. } => {
                remap_plane(plane, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?
            }
            K::ConstructionAxis { def, .. } => {
                for r in def.refs_mut() {
                    remap_geo(r, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::ConstructionPoint { def } => {
                for r in def.refs_mut() {
                    remap_geo(r, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::Revolve { axis: crate::AxisRef::Model { geo }, .. }
            | K::Coil { axis_ref: Some(crate::AxisRef::Model { geo }), .. }
            | K::SurfaceRevolve { axis: crate::AxisRef::Model { geo }, .. }
            | K::Pattern { pattern: crate::PatternKind::Circular { axis_ref: Some(geo), .. }, .. }
            | K::Move { rotate_about: Some(geo), .. } => remap_geo(geo, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?,
            K::Pattern { pattern: crate::PatternKind::Rectangular { reference1, reference2, .. }, .. } => {
                for end in [reference1, reference2].into_iter().flatten() {
                    remap_geo(&mut end.target, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::FrameMember { pairs, .. } => {
                for p in pairs {
                    remap_geo(&mut p.a, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                    remap_geo(&mut p.b, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?;
                }
            }
            K::Scale { about: Some(crate::ScaleAbout::Pick { at }), .. } => {
                remap_geo(at, ids, bodies, 0, placements, frozen_body_imports, frozen_faces)?
            }
            // An Align frame's joint origin finds its faces and edges by name, as the feature's
            // own face names are found.
            K::Align { from_frame, to_frame, .. } => {
                for fr in [from_frame, to_frame].into_iter().flatten() {
                    if let crate::AlignFrame::Origin { origin } = fr {
                        if let Some(sk) = origin.snap.sketch_feature_mut()
                            && let Some(&mapped) = ids.get(sk)
                        {
                            *sk = mapped;
                        }
                        for n in origin.snap.face_names_mut() {
                            *n = remap_frozen_faces(n, ids, bodies, frozen_faces)?;
                        }
                    }
                }
            }
            K::CapturePosition { moves, .. } => {
                if let PlacementRemap::Clone(Some(clone)) = placements {
                    // A move's inputs are named in the order of the moves: the names of a move
                    // left out (a placement outside the copy) go with it.
                    let mut dropped = Vec::new();
                    let mut start = 0;
                    for m in moves.iter() {
                        let count = K::CapturePosition { moves: vec![m.clone()], joints: Vec::new() }.inputs().len();
                        if !clone.occurrences.contains_key(&m.occurrence) {
                            dropped.push(start..start + count);
                        }
                        start += count;
                    }
                    if !dropped.is_empty() {
                        let names = std::mem::take(&mut self.param_names);
                        self.param_names =
                            names.into_iter().enumerate().filter(|(k, _)| !dropped.iter().any(|r| r.contains(k))).map(|(_, n)| n).collect();
                    }
                    moves.retain(|m| clone.occurrences.contains_key(&m.occurrence));
                    for m in moves {
                        if let Some(&mapped) = clone.occurrences.get(&m.occurrence) {
                            m.occurrence = mapped;
                        }
                        for id in m.path.iter_mut().flatten() {
                            if let Some(&mapped) = clone.occurrences.get(id) {
                                *id = mapped;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl crate::FeatureKind {
    /// The axis a revolve or coil turns its profile about, and a Form Revolve that follows its
    /// profile.
    pub fn turning_axis(&self) -> Option<&crate::AxisRef> {
        match self {
            Self::Revolve { axis, .. } | Self::SurfaceRevolve { axis, .. } | Self::Coil { axis_ref: Some(axis), .. } => Some(axis),
            Self::Form { definition, .. } => definition.pipe.as_deref().filter(|pipe| pipe.follow_path)?.axis(),
            _ => None,
        }
    }

    /// The axis of a revolve or coil, to change: also of a Form Revolve that no longer follows its
    /// profile.
    pub(crate) fn turning_axis_mut(&mut self) -> Option<&mut crate::AxisRef> {
        match self {
            Self::Revolve { axis, .. } | Self::SurfaceRevolve { axis, .. } | Self::Coil { axis_ref: Some(axis), .. } => Some(axis),
            Self::Form { definition, .. } => definition.pipe.as_mut()?.axis_mut(),
            _ => None,
        }
    }

    /// Give a revolve or coil another axis to turn about. Any other feature has none.
    pub fn set_turning_axis(&mut self, new: crate::AxisRef) {
        if let Some(axis) = self.turning_axis_mut() {
            *axis = new;
        }
    }

    /// The axis and settings of a Form Revolve.
    pub fn form_revolve(&self) -> Option<&crate::forms::Revolve> {
        let Self::Form { definition, .. } = self else { return None };
        let crate::forms::Generator::Revolve(revolve) = definition.pipe.as_deref()?.generator.as_ref()? else { return None };
        Some(revolve)
    }

    /// [`Self::form_revolve`], to change.
    pub fn form_revolve_mut(&mut self) -> Option<&mut crate::forms::Revolve> {
        let Self::Form { definition, .. } = self else { return None };
        let crate::forms::Generator::Revolve(revolve) = definition.pipe.as_deref_mut()?.generator.as_mut()? else { return None };
        Some(revolve)
    }

    /// The sketch a revolve or coil turns. `None` for a coil without one, and for a Form Revolve
    /// of the edges of a body.
    pub fn turned_sketch(&self) -> Option<crate::SketchId> {
        match self {
            Self::Revolve { sketch, .. } | Self::SurfaceRevolve { sketch, .. } | Self::Coil { sketch: Some(sketch), .. } => Some(*sketch),
            Self::Form { definition, .. } => match definition.pipe.as_deref()?.source {
                crate::forms::PipeSource::Sketch { sketch, .. } => Some(sketch),
                crate::forms::PipeSource::Edges { .. } => None,
            },
            _ => None,
        }
    }

    /// The axis this revolve or coil has once it is copied or moved and its profile has gone by
    /// `motion`, from where the feature's component saw it to where the new one does: the axis goes
    /// with the profile, so the shape stays. `from` and `to` place the two components. `None` for
    /// an axis that follows what it lies on.
    pub fn axis_with_profile(&self, motion: &crate::Mat, from: &crate::Mat, to: &crate::Mat) -> Option<crate::AxisRef> {
        let axis = self.turning_axis()?;
        if let (Self::Coil { sketch, .. }, crate::AxisRef::World { .. }) = (self, axis) {
            // A coil's fixed axis is the design's, not its component's. It is all that places a coil
            // without a sketch, along itself too.
            let world = crate::mat_mul(to, &crate::mat_mul(motion, &crate::mat_inverse(from)?));
            return axis.carried(&world, &crate::mat_inverse(to)?, sketch.is_some());
        }
        axis.carried(motion, &crate::IDENTITY, true)
    }

    /// Rename the parameters its expressions name (`parameters`, old to new, all at once): its
    /// inputs, placements, a sketch's texts and equations, and a Capture Position's joint values.
    pub fn clone_expressions(&mut self, parameters: &BTreeMap<String, String>) {
        if parameters.is_empty() {
            return;
        }
        for (_, e, _) in self.inputs_mut() {
            *e = clone_expression(e, parameters).into();
        }
        for e in self.placement_exprs_mut() {
            *e = clone_expression(e, parameters).into();
        }
        for e in self.hole_record_texts_mut() {
            *e = clone_expression(e, parameters);
        }
        if let Self::Sketch { sketch, .. } = self {
            for e in sketch.text_exprs_mut() {
                *e = clone_expression(e, parameters);
            }
            // An equation curve's variable is its own: a parameter of that name is not renamed in it.
            for (variable, e) in sketch.equation_exprs_mut() {
                let others: BTreeMap<String, String> =
                    parameters.iter().filter(|(old, _)| old.as_str() != variable).map(|(o, n)| (o.clone(), n.clone())).collect();
                *e = clone_expression(e, &others);
            }
        }
        if let Self::CapturePosition { joints, .. } = self {
            for e in joints.iter_mut().flat_map(|j| j.exprs.iter_mut()).flatten() {
                *e = clone_expression(e, parameters);
            }
        }
    }

    /// Point a pasted feature's picks at what the same paste copied: sketch points, curves and
    /// planes by the copied sketch's id, faces and edges by their names on the copied bodies, as
    /// a copy into a new component does. A pick of something the paste left behind stays on it.
    /// A plane with an exact face attachment and a placed edge are left out: paste maps those
    /// itself (`AnchorPaste`, a Coil's axis), and a second mapping would carry a copy's name on
    /// to the copy of a body that had that name (`X` -> `X (2)` -> `X (2)(2)`).
    pub fn remap_pasted_picks(&mut self, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) -> crate::Result<()> {
        use crate::feature_geometry::Geo;
        use crate::walk::Walk;
        let mut result = Ok(());
        self.walk_geometry_mut(&mut |g| {
            if result.is_ok() {
                result = match g {
                    Geo::Construct(crate::construct::GeoRef::PlacedEdge { .. }) => Ok(()),
                    Geo::Plane(p) if crate::face_anchor::plane_face_anchor(p).is_some() => Ok(()),
                    Geo::Construct(r) => remap_geo(r, ids, bodies, 0, PlacementRemap::InPlace, &BTreeMap::new(), FrozenFaces::none()),
                    Geo::Plane(p) => remap_plane(p, ids, bodies, 0, PlacementRemap::InPlace, &BTreeMap::new(), FrozenFaces::none()),
                    _ => Ok(()),
                };
            }
        });
        // The CAD edges a Form pipe, extrusion or revolve is made of are kept by their names
        // beside their picks, as a copy into a new component remaps them.
        if let Self::Form { definition, .. } = self
            && let Some(pipe) = &mut definition.pipe
        {
            pipe.source.remap_names(ids, bodies);
        }
        // A T-spline's edges and faces are kept by name on the bodies it stands on, which paste has
        // already pointed at their copies: named as the copies' are. On a body the paste left
        // behind they keep their names.
        if let Self::SurfaceTspline { attached, start, sewn, .. } = self {
            let copied = |body: &str| bodies.values().any(|copy| copy == body);
            remap_tspline_names(attached, start.as_mut(), sewn.as_mut(), ids, bodies, copied);
        }
        result
    }
}

/// The edge and face names a T-spline Surface keeps, as its copies' features and bodies name them:
/// its attached sides' chains and pins, a fill's rim, a replacement's edges and its face. Only those
/// on a body `on` takes (by the name the feature has for it now).
fn remap_tspline_names(
    attached: &mut [crate::tspline_surface::Attachment],
    start: Option<&mut crate::tspline_surface::Start>,
    sewn: Option<&mut crate::tspline_surface::Sewn>,
    ids: &BTreeMap<u64, u64>,
    bodies: &BTreeMap<String, String>,
    on: impl Fn(&str) -> bool,
) {
    for a in attached {
        if a.body().is_none_or(|b| on(b.as_ref())) {
            a.remap_names(ids, bodies);
        }
    }
    let target = start.as_ref().and_then(|s| s.target(sewn.as_deref())).is_none_or(|b| on(b.as_ref()));
    if let Some(start) = start.filter(|_| target) {
        start.remap_names(ids, bodies);
    }
    if let Some(sewn) = sewn
        && on(sewn.body.as_ref())
        && let Some(face) = sewn.face.as_mut()
        && !face.name.is_empty()
    {
        face.name = crate::remap_topology(&face.name, ids, bodies);
    }
}

fn checked_geo(g: &crate::construct::GeoRef, depth: usize) -> crate::Result<()> {
    if depth > 64 {
        return Err(crate::DocError::Invalid("copy reference nesting exceeds 64".into()));
    }
    if let crate::construct::GeoRef::Plane { plane } = g {
        checked_plane(plane, depth + 1)?;
    }
    Ok(())
}
fn checked_plane(p: &PlaneRef, depth: usize) -> crate::Result<()> {
    if depth > 64 {
        return Err(crate::DocError::Invalid("copy reference nesting exceeds 64".into()));
    }
    match p {
        PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } => checked_plane(base, depth + 1)?,
        PlaneRef::AtAngle { base, line, pivot, .. } => {
            checked_plane(base, depth + 1)?;
            if let Some(g) = line {
                checked_geo(g, depth + 1)?;
            }
            if let Some(g) = pivot {
                checked_geo(g, depth + 1)?;
            }
        }
        PlaneRef::Midplane { a, b, .. } | PlaneRef::TwoEdges { a, b } | PlaneRef::AxisPoint { axis: a, point: b } => {
            checked_geo(a, depth + 1)?;
            checked_geo(b, depth + 1)?;
        }
        PlaneRef::Perpendicular { plane, line } => {
            checked_geo(plane, depth + 1)?;
            checked_geo(line, depth + 1)?;
        }
        PlaneRef::Attached { base, attachment } => {
            checked_plane(base, depth + 1)?;
            for point in attachment.refs() {
                checked_geo(point, depth + 1)?;
            }
        }
        PlaneRef::ThroughPoint { base, point } => {
            checked_plane(base, depth + 1)?;
            checked_geo(point, depth + 1)?;
        }
        PlaneRef::BestFit { points } => points.iter().try_for_each(|g| checked_geo(g, depth + 1))?,
        PlaneRef::ThreePoints { a, b, c } => {
            checked_geo(a, depth + 1)?;
            checked_geo(b, depth + 1)?;
            checked_geo(c, depth + 1)?;
        }
        PlaneRef::Tangent { face, reference, point, .. } => {
            checked_geo(face, depth + 1)?;
            for r in [reference, point].into_iter().flatten() {
                checked_geo(r, depth + 1)?;
            }
        }
        PlaneRef::AlongPath { path, .. } => checked_geo(path, depth + 1)?,
        _ => {}
    }
    Ok(())
}
fn checked_link(source: &solidcraft_sketch::LinkSource, depth: usize) -> crate::Result<()> {
    if depth > 64 {
        return Err(crate::DocError::Invalid("copy link nesting exceeds 64".into()));
    }
    match source {
        solidcraft_sketch::LinkSource::Intersection { a, b } => {
            checked_link(a, depth + 1)?;
            checked_link(b, depth + 1)?;
        }
        solidcraft_sketch::LinkSource::FaceOffset { from, .. } => checked_link(from, depth + 1)?,
        solidcraft_sketch::LinkSource::WrappedOnFace { place, .. } => {
            place.anchor.iter().try_for_each(|anchor| checked_link(anchor, depth + 1))?;
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod clone_tests {
    use super::*;

    /// A copied wrap reads the copies: of the sketch, of its face's body, and of what it is placed by.
    #[test]
    fn a_wrap_and_what_it_is_placed_by_are_remapped() {
        use solidcraft_sketch::{LinkSource, WrapPlace, WrapSense, WrapSide};
        let wrap = |sketch: u64, body: &str, anchor: LinkSource| LinkSource::WrappedOnFace {
            sketch,
            curves: Vec::new(),
            body: body.into(),
            at: Default::default(),
            place: Box::new(WrapPlace {
                anchor: Some(Box::new(anchor)),
                from: Default::default(),
                angle: 0.0,
                flip: false,
                sense: WrapSense { up: cad_values::Vec3::Z, side: WrapSide::Front, inward: false },
            }),
            made: Vec::new(),
            runs: Vec::new(),
        };
        let ids = BTreeMap::from([(7, 17), (8, 18)]);
        let bodies = BTreeMap::from([("Bar".into(), "Bar 2".into()), ("Lid".into(), "Lid 2".into())]);
        let corner = |body: &str| LinkSource::Vertex { body: body.into(), at: Default::default() };
        let point = |sketch| LinkSource::SketchPoint { sketch, point: "p1".into() };
        for (was, now) in [(corner("Lid"), corner("Lid 2")), (point(8), point(18))] {
            let mut link = wrap(7, "Bar", was);
            check_link_copied(&link, &ids, &bodies, 0).unwrap();
            remap_link(&mut link, &ids, &bodies, 0);
            assert_eq!(link, wrap(17, "Bar 2", now));
        }
        // One that reads a sketch, a face or a place that was not copied is refused.
        for outside in [wrap(9, "Bar", corner("Lid")), wrap(7, "Post", corner("Lid")), wrap(7, "Bar", corner("Post")), wrap(7, "Bar", point(9))] {
            assert!(check_link_copied(&outside, &ids, &bodies, 0).is_err(), "{outside:?}");
        }
    }

    #[test]
    fn the_way_pieces_are_counted_is_remapped_as_the_names_picked_on_them() {
        let mut doc = crate::Document::new("Copy");
        let plane = PlaneRef::Origin { name: "XY".into() };
        let mirror = FeatureKind::Mirror { features: vec![], plane, bodies: vec![], combine: false, placements: vec![] };
        let id = doc.add_feature(mirror, None).unwrap();
        let feature = doc.feature_mut(id).unwrap();
        let pieces = "F8:blend(F6:side:l4|F6:top)#[F6:top]";
        feature.piece_axes = vec![crate::PieceAxis {
            pieces: pieces.into(),
            along: [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            faces: vec![("F6:side:l1".into(), [0.0, -1.0, 0.0]), ("F6:side:l2".into(), [1.0, 0.0, 0.0])],
        }];
        feature.face_names = vec![format!("{pieces}#2")];
        let ids = BTreeMap::from([(6, 16), (8, 18)]);
        feature.remap_references_in_place(&ids, &BTreeMap::new(), &BTreeMap::new()).unwrap();
        let [kept] = feature.piece_axes.as_slice() else { panic!("{:?}", feature.piece_axes) };
        assert_eq!(kept.pieces, "F18:blend(F16:side:l4|F16:top)#[F16:top]");
        assert_eq!(kept.faces.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["F16:side:l1", "F16:side:l2"]);
        assert_eq!(feature.face_names, [format!("{}#2", kept.pieces)]);
    }

    #[test]
    fn remapping_in_place_keeps_mirror_datum_and_distinguishes_body_and_feature_sources() {
        use crate::construct::{DatumItem, DatumRef};
        let datum = DatumRef { path: vec![4, 9], item: DatumItem::XY };
        let mut doc = crate::Document::new("Mirror");
        let id = doc
            .add_feature(
                FeatureKind::Mirror {
                    features: vec![crate::names::FeatureId(7)],
                    plane: PlaneRef::Datum { datum },
                    bodies: vec!["Source".into()],
                    combine: false,
                    placements: vec![vec![4, 9]],
                },
                None,
            )
            .unwrap();
        let before = doc.feature(id).unwrap();
        let mut feature = before.clone();
        let ids = BTreeMap::from([(7, 17)]);
        let bodies = BTreeMap::from([("Source".into(), "Joined".into())]);
        assert!(feature.remap_clone(&ids, &BTreeMap::new(), &bodies, &BTreeMap::new(), None).is_err());
        let mut feature = before.clone();
        let level = |id| crate::CopyLevel(crate::FeatureId(id), 1, 1);
        feature.copy_places = vec![vec![level(0), level(17)], vec![level(0), level(7)]];
        feature.remap_references_in_place(&ids, &BTreeMap::new(), &bodies).unwrap();
        assert_eq!(feature.copy_places, [vec![level(0), level(7)], vec![level(0), level(17)]]);
        let FeatureKind::Mirror { features, plane, bodies, placements, .. } = &feature.kind else { panic!("expected mirror") };
        assert_eq!(features, &[crate::names::FeatureId(17)]);
        assert_eq!(bodies, &[crate::BodyName("Joined".into())]);
        assert_eq!(placements, &[vec![4, 9]]);
        let PlaneRef::Datum { datum } = plane else { panic!("expected placement datum") };
        assert_eq!(datum.path, [4, 9]);
        assert_eq!(datum.item, DatumItem::XY);
    }

    /// #39109: deleted sources a pattern or mirror still keeps places for get ids of their own in the
    /// design it is copied into, the same one for every feature copied, so no feature made there later
    /// takes over their places. A copy without such a source uses no id.
    #[test]
    fn sources_left_out_of_a_transfer_get_ids_of_their_own() {
        let level = |id| crate::CopyLevel(crate::FeatureId(id), 1, 1);
        let kind = || FeatureKind::Mirror {
            features: vec![crate::names::FeatureId(3)],
            plane: PlaneRef::Origin { name: "YZ".into() },
            bodies: Vec::new(),
            combine: false,
            placements: Vec::new(),
        };
        let mirror = |id, copy_places| {
            let mut doc = crate::Document::new("Source");
            let made = doc.add_feature(kind(), None).unwrap();
            crate::Feature { id, copy_places, ..doc.feature(made).unwrap().clone() }
        };
        // Copied: 4 and 7. Deleted in the source: 5 and 6.
        let first = mirror(4, vec![vec![level(0)], vec![level(0), level(5)]]);
        let second = mirror(7, vec![vec![level(0), level(4)], vec![level(0), level(6), level(5)]]);
        let features = [first, second];

        let mut doc = crate::Document::new("Target");
        let left_out = doc.ids_for_left_out_sources(&features, false).unwrap();
        assert_eq!(left_out, BTreeMap::from([(5, 1), (6, 2)]));
        assert_eq!(doc.next_model_id(), 3);
        // The copies get 3 and 4.
        let ids = BTreeMap::from([(4, 3), (7, 4)]);
        assert_eq!(features[0].copy_places_with(&ids, &left_out), [vec![level(0)], vec![level(0), level(1)]]);
        assert_eq!(features[1].copy_places_with(&ids, &left_out), [vec![level(0), level(3)], vec![level(0), level(2), level(1)]]);

        let ordinary = [mirror(4, vec![vec![level(0)]]), mirror(7, vec![vec![level(0), level(4)]])];
        assert_eq!(doc.ids_for_left_out_sources(&ordinary, false).unwrap(), BTreeMap::new());
        assert_eq!(doc.next_model_id(), 3);

        // Within a design, a source that is still there keeps its id. One that is gone doesn't: Undo can
        // have freed it since the copy was taken.
        let there = doc.add_feature(kind(), None).unwrap();
        let next = doc.next_model_id();
        let within = [mirror(8, vec![vec![level(0), level(there)], vec![level(0), level(next)]])];
        assert_eq!(doc.ids_for_left_out_sources(&within, true).unwrap(), BTreeMap::from([(next, next)]));
        assert_eq!(doc.ids_for_left_out_sources(&within, false).unwrap(), BTreeMap::from([(there, next + 1), (next, next + 2)]));

        doc.next_id = u64::MAX;
        assert!(doc.ids_for_left_out_sources(&features, false).is_err());
    }

    #[test]
    fn external_datum_paths_require_an_existing_placement_in_the_same_document() {
        let mut doc = crate::Document::new("datum paths");
        let external = doc.add_component(Some("External"), 0).unwrap();
        let external_placement = doc.occurrence_of(external).unwrap().id;
        let copy = doc.add_component(Some("Copy"), 0).unwrap();
        let root = doc.occurrence_of(copy).unwrap().id;
        let placements =
            ClonePlacements { occurrences: &BTreeMap::new(), source_roots: &BTreeSet::new(), root_path: &[root], doc: &doc, same_document: true };
        let original = vec![external_placement];
        let mut path = original.clone();
        remap_occurrence_path(&mut path, Some(&placements), true).unwrap();
        assert_eq!(path, original);
        let mut broken = vec![external_placement, root];
        assert!(remap_occurrence_path(&mut broken, Some(&placements), true).is_err());
        let other_document = ClonePlacements { same_document: false, ..placements };
        assert!(remap_occurrence_path(&mut path, Some(&other_document), true).is_err());
    }

    #[test]
    fn an_edge_on_a_sibling_placement_of_the_copied_component_is_refused() {
        let doc = crate::Document::new("sibling placements");
        let roots = BTreeSet::from([1, 2]);
        let placements = ClonePlacements { occurrences: &BTreeMap::new(), source_roots: &roots, root_path: &[9], doc: &doc, same_document: true };
        let mut edge = crate::construct::GeoRef::PlacedEdge {
            body: "Box".into(),
            path: vec![2],
            author_path: vec![1],
            at: cad_values::Vec3::ZERO,
            name: "e".into(),
        };
        let original = edge.clone();
        remap_geo(&mut edge, &BTreeMap::new(), &BTreeMap::new(), 0, PlacementRemap::InPlace, &BTreeMap::new(), FrozenFaces::none()).unwrap();
        assert_eq!(edge, original);
        let error = remap_geo(
            &mut edge,
            &BTreeMap::new(),
            &BTreeMap::new(),
            0,
            PlacementRemap::Clone(Some(&placements)),
            &BTreeMap::new(),
            FrozenFaces::none(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("another placement"), "{error}");
    }

    #[test]
    fn construction_feature_ids_are_remapped_only_once_when_copied() {
        use serde_json::json;

        // Construction references are keyed by id (#1134, #28953): a copy maps each once.
        let ids = BTreeMap::from([(5, 6), (6, 9)]);
        let origin = json!({"type": "plane", "plane": {"type": "construction", "feature": 7}});
        for kind in [
            json!({"type": "construction_axis", "def": {"type": "two_points", "a": {"type": "construct_point", "feature": 5}, "b": {"type": "point", "p": [1, 2, 3]}}}),
            json!({"type": "construction_point", "def": {"type": "edge_and_plane", "edge": {"type": "axis", "feature": 5}, "plane": origin}}),
            json!({"type": "construction_plane", "plane": {"type": "perpendicular", "plane": origin, "line": {"type": "axis", "feature": 5}}}),
            json!({"type": "revolve", "sketch": 7, "profiles": {"type": "all"}, "axis": {"type": "model", "geo": {"type": "axis", "feature": 5}}, "angle": "360 deg"}),
        ] {
            let mut value = kind;
            value["id"] = json!(1);
            value["name"] = json!("Copy");
            let mut feature: crate::Feature = serde_json::from_value(value).unwrap();
            let before = serde_json::to_string(&feature).unwrap();
            feature.remap_clone(&ids, &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new(), None).unwrap();
            assert_eq!(serde_json::to_string(&feature).unwrap(), before.replace("\"feature\":5", "\"feature\":6"));
        }
    }

    #[test]
    fn imported_names_and_topology_tokens_have_separate_identity() {
        let ids = BTreeMap::from([(1, 2), (10, 20)]);
        let bodies = BTreeMap::from([("F1:Housing".into(), "F1:Housing (copy)".into())]);
        assert_eq!(remap_topology("F1:Housing:face:0", &ids, &bodies), "F1:Housing (copy):face:0");
        assert_eq!(remap_topology("F10:end@F1.2|F1:+x", &ids, &bodies), "F20:end@F2.2|F2:+x");
        assert_eq!(remap_topology("UserF1:label", &ids, &bodies), "UserF1:label");
    }

    /// A name is the copies' only where every feature and body face it names was copied: a
    /// feature in a piece's qualifier, a blend's edge, a pattern copy or a sheet panel's name
    /// counts as much as the one that made the face.
    #[test]
    fn a_name_is_the_copies_only_where_everything_it_names_was_copied() {
        let ids = BTreeMap::from([(2, 20), (3, 30), (9, 90), (12, 13), (15, 16)]);
        let bodies = BTreeMap::from([("Plate".to_string(), "Plate (2)".to_string())]);
        let copied = |name: &str| copied_topology(name, &ids, &bodies);
        for (name, copy) in [
            ("F3:+x", "F30:+x"),
            // What follows a body face's number is remapped too.
            ("Plate:face:3@F9.2", "Plate (2):face:3@F90.2"),
            ("Plate:face:3#[F2:top]", "Plate (2):face:3#[F20:top]"),
            ("F3:+x|F2:+z", "F20:+z|F30:+x"),
            ("F3:+x#[F2:top]", "F30:+x#[F20:top]"),
            ("F2:face:3", "F20:face:3"),
            ("Plate:face:3", "Plate (2):face:3"),
            ("Plate:face:3|F2:top~1", "F20:top|Plate (2):face:3~1"),
            ("?F3:+x", "?F30:+x"),
            ("F15.F12.base.l2.far", "F16.F13.base.l2.far"),
        ] {
            assert_eq!(copied(name).as_deref(), Some(copy), "{name}");
            assert_eq!(remap_topology(name, &ids, &bodies), copy, "{name}");
        }
        for name in [
            "F3:+x|F1:+z",
            "F3:+x#[F1:top]",
            "F3:+x@F8.2",
            "F8:blend(F2:top|F3:+x)",
            "F3:inner(F1:top)",
            "Other:face:3",
            "Plate:face:3|F1:top",
            "Plate:face:3@F8.2",
            "?F1:+x",
            "F15.F11.base.l2.far",
            "UserF1:label",
        ] {
            assert_eq!(copied(name), None, "{name}");
        }
        // The same name, its Mirror or Pattern not copied.
        let without_9: BTreeMap<u64, u64> = ids.iter().filter(|(id, _)| **id != 9).map(|(id, copy)| (*id, *copy)).collect();
        assert_eq!(copied_topology("Plate:face:3@F9.2", &without_9, &bodies), None);
    }
    #[test]
    fn an_edge_name_with_a_body_face_maps_every_face() {
        // #13097: a body face on either side of an edge must not stop the other side's
        // feature or body from being remapped; remapped faces stay in canonical sorted order.
        let ids: BTreeMap<u64, u64> = [(2, 20)].into_iter().collect();
        let bodies: BTreeMap<String, String> = [
            ("Plate".to_string(), "Plate (copy)".to_string()),
            ("A_Plate".to_string(), "Z_Plate".to_string()),
            ("A|B".to_string(), "A|B (copy)".to_string()),
        ]
        .into_iter()
        .collect();
        assert_eq!(remap_topology("Plate:face:3|F2:top", &ids, &bodies), "F20:top|Plate (copy):face:3");
        assert_eq!(remap_topology("F2:top|Plate:face:3", &ids, &bodies), "F20:top|Plate (copy):face:3");
        assert_eq!(remap_topology("Plate:face:3|F2:top~1", &ids, &bodies), "F20:top|Plate (copy):face:3~1");
        assert_eq!(remap_topology("A_Plate:face:3|F2:top", &ids, &bodies), "F20:top|Z_Plate:face:3");
        // A body whose name holds a `|` is still one face.
        assert_eq!(remap_topology("A|B:face:0", &ids, &bodies), "A|B (copy):face:0");
    }
    #[test]
    fn remapped_edges_vertices_blends_and_qualifiers_keep_canonical_face_order() {
        // #25555: when renumbering crosses a digit boundary (F2->F5, F7->F10), text order flips
        // ("F2" < "F7", but "F10" < "F5"). Every multi-face name must match naming's sorted form.
        let ids = BTreeMap::from([(2, 5), (7, 10), (8, 11)]);
        let bodies = BTreeMap::new();
        assert_eq!(remap_topology("F2:side:l4|F7:+y~2", &ids, &bodies), "F10:+y|F5:side:l4~2");
        assert_eq!(remap_topology("F2:side:l4|F7:+y|F7:+z~2", &ids, &bodies), "F10:+y|F10:+z|F5:side:l4~2");
        assert_eq!(remap_topology("F8:blend(F2:side:l4|F7:+y~2)", &ids, &bodies), "F11:blend(F10:+y|F5:side:l4~2)");
        assert_eq!(remap_topology("F2:top#[F2:side:l4,F7:+y]", &ids, &bodies), "F5:top#[F10:+y,F5:side:l4]");
        assert_eq!(remap_topology("F8:blend(F2:side:l4|F7:+y~2)|F2:top", &ids, &bodies), "F11:blend(F10:+y|F5:side:l4~2)|F5:top");
    }
    #[test]
    fn frozen_face_references_follow_nested_names_and_later_pieces() {
        let faces = BTreeMap::from([
            ("F1:+z".into(), Some("F8:face:5".into())),
            ("F1:-y".into(), Some("F8:face:2".into())),
            // Replacement values are not looked up again.
            ("F8:face:5".into(), Some("F99:face:0".into())),
            ("F2:side".into(), None),
        ]);
        for (old, new) in [
            ("F1:+z|F1:-y", "F8:face:2|F8:face:5"),
            ("F10:blend(F1:+z|F1:-y)", "F10:blend(F8:face:2|F8:face:5)"),
            ("F10:inner(F1:+z)", "F10:inner(F8:face:5)"),
            ("F1:+z#[F11:side,F1:-y]", "F8:face:5#[F11:side,F8:face:2]"),
            ("F11:side#[F1:+z]", "F11:side#[F8:face:5]"),
            ("F1:+z@F11.1", "F8:face:5@F11.1"),
            ("F11:side", "F11:side"),
        ] {
            assert_eq!(remap_topology_faces(old, &BTreeMap::new(), &BTreeMap::new(), &faces).unwrap(), new);
        }
        for name in ["F2:side", "F1:+z|F2:side", "F10:blend(F1:+z|F2:side)", "F11:side#[F2:side]", "F1:+z|F1:-y~2", "F10:blend(F1:+z|F1:-y~2)"] {
            assert!(remap_topology_faces(name, &BTreeMap::new(), &BTreeMap::new(), &faces).is_err(), "{name}");
        }
        // Pasting into another design can reuse original ids for unrelated copied features.
        let ids = BTreeMap::from([(11, 1), (8, 12)]);
        assert_eq!(remap_topology_faces("F11:side|F12:top~2", &ids, &BTreeMap::new(), &faces).unwrap(), "F12:top|F1:side~2");
        assert_eq!(remap_topology_faces("F1:+z|F11:side", &ids, &BTreeMap::new(), &faces).unwrap(), "F1:side|F8:face:5");
        assert_eq!(remap_topology_faces("F1:+z@F11.1", &ids, &BTreeMap::new(), &faces).unwrap(), "F8:face:5@F1.1");
        let bodies = BTreeMap::from([("Body1".into(), "Body1 (copy)".into()), ("F11:Housing".into(), "F11:Housing (copy)".into())]);
        for name in ["F11:Housing:face:0", "Body1:face:0"] {
            assert_eq!(remap_topology_faces(name, &ids, &bodies, &faces).unwrap(), remap_topology(name, &ids, &bodies));
        }
        assert_eq!(remap_topology_faces("F1:+z|F11:Housing:face:0", &ids, &bodies, &faces).unwrap(), "F11:Housing (copy):face:0|F8:face:5");
    }
    #[test]
    fn a_face_name_on_two_frozen_bodies_is_read_on_the_body_the_reference_names() {
        // A cut names its pocket's walls after the kept tool's faces (#35519).
        let plate = FaceMap::from([("F4:side".into(), Some("F8:face:1".into())), ("F2:top".into(), Some("F8:face:2".into()))]);
        let tool = FaceMap::from([("F4:side".into(), Some("F9:face:3".into())), ("F4:top".into(), None)]);
        let shared = FaceMap::from([("F4:side".into(), None), ("F2:top".into(), Some("F8:face:2".into())), ("F4:top".into(), None)]);
        let by_body = BTreeMap::from([("Plate", &plate), ("Tool", &tool)]);
        let faces = FrozenFaces::of_bodies(&shared, &by_body);
        let (ids, bodies) = (BTreeMap::new(), BTreeMap::from([("Plate".to_string(), "Plate (2)".to_string())]));
        let on = |faces, name| remap_frozen_faces(name, &ids, &bodies, faces);
        assert_eq!(on(faces.on("Plate"), "F2:top|F4:side").unwrap(), "F8:face:1|F8:face:2");
        assert_eq!(on(faces.on("Tool"), "F4:side").unwrap(), "F9:face:3");
        assert_eq!(on(faces.on_copy("Plate (2)", &bodies), "F4:side").unwrap(), "F8:face:1");
        // A face only another frozen body has is still found; no body, or no exact face, is refused.
        assert_eq!(on(faces.on("Tool"), "F2:top").unwrap(), "F8:face:2");
        for (faces, name) in [(faces, "F4:side"), (faces.on("Other"), "F4:side"), (faces.on("Tool"), "F4:top")] {
            assert!(on(faces, name).is_err(), "{name}");
        }
    }
    #[test]
    fn parameter_remap_is_simultaneous_and_token_scoped() {
        let map = BTreeMap::from([("d1".into(), "d2".into()), ("d2".into(), "d3".into())]);
        assert_eq!(clone_expression("d1 + d2 + d10 + 2 mm", &map), "d2 + d3 + d10 + 2 mm");
    }
}

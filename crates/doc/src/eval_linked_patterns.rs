//! The patterns of features a linked design has, as its link last read them (#44337): components here take
//! their places from one as from a pattern of this design. The linked design's timeline stays in its file, so
//! the link keeps where each pattern put its copies.

use std::collections::BTreeSet;

use super::pattern_follow::{HolePattern, Opening, can_follow_pattern, carried, instances, openings, refused};
use super::{BTreeMap, Document, Feature, FeatureKind, ModelState, Result, Value, motion_of};
use cad_values::Vec3;

use crate::{DesignLink, FeatureId, Mat, PatternAddress, PatternMemberKey, is_identity};

/// The most copies and openings a link keeps, over all the patterns of its design.
const MAX_LINKED_PLACES: usize = 20_000;

/// A pattern of features of a linked design: what it is called there, and where its copies are.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinkedPattern {
    /// The feature's id in the linked design, after the component of each link that leads to it there: a design
    /// never gives an id twice, so the pattern is found again by it after an update.
    pub id: Vec<u64>,
    pub name: String,
    /// The component of the linked design its places are in (0: the design itself).
    #[serde(default, skip_serializing_if = "is_design")]
    component: u64,
    /// What Moves after the pattern did to its body there.
    #[serde(default = "crate::assembly::identity", skip_serializing_if = "is_identity")]
    frame: Mat,
    /// Where that component is in the linked design, when it is placed there once: a link that keeps all bodies
    /// in one component has them where the design has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placed: Option<Mat>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    openings: Vec<LinkedOpening>,
    /// Every copy the pattern has, and the original's own address first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    copies: Vec<(PatternAddress, CopyPlace)>,
    /// Why components can't take their places from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_design(component: &u64) -> bool {
    *component == 0
}

/// An opening of a feature a [`LinkedPattern`] copies.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct LinkedOpening {
    /// The feature that makes it, by its id in the linked design, and which of its openings it is.
    source: u64,
    key: PatternMemberKey,
    at: Vec3,
    axis: Vec3,
    /// The copies the pattern leaves out of this opening alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<PatternAddress>,
}

/// Where a copy is from the original: the step alone for one that is not turned.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum CopyPlace {
    Step([f64; 3]),
    Turned(Mat),
}

impl CopyPlace {
    fn of(m: &Mat) -> Self {
        let step = Self::Step([m[3][0], m[3][1], m[3][2]]);
        if step.mat() == *m { step } else { Self::Turned(*m) }
    }

    fn mat(&self) -> Mat {
        match self {
            Self::Step([x, y, z]) => [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [*x, *y, *z, 1.0]],
            Self::Turned(m) => *m,
        }
    }
}

/// The hole of a linked design's pattern that components sit in (#44337). What it names is in that design, not
/// in this one, so nothing that renumbers or removes this design's features looks inside.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinkedHole {
    /// [`LinkedPattern::id`].
    pub pattern: Vec<u64>,
    /// The pattern's name when it was picked, for the message when it is gone.
    pub name: String,
    pub(super) source: u64,
    pub(super) key: PatternMemberKey,
}

impl crate::walk::Walk for LinkedHole {}

impl LinkedPattern {
    /// Why components can't take their places from it, as the link last read it.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Whether feature `source` of the linked design (the last of the ids that lead to it) is one it copies.
    pub fn copies_feature(&self, source: u64) -> bool {
        self.openings.iter().any(|o| o.source == source)
    }

    pub(super) fn opening(&self, source: u64, key: &PatternMemberKey) -> bool {
        self.openings.iter().any(|o| o.source == source && o.key == *key)
    }

    /// [`instances`] of an opening.
    pub(super) fn instances(&self, source: u64, key: &PatternMemberKey) -> Vec<(PatternAddress, Mat)> {
        let Some(opening) = self.openings.iter().find(|o| o.source == source && o.key == *key) else { return Vec::new() };
        let left_out: BTreeSet<&PatternAddress> = opening.left_out.iter().collect();
        self.copies.iter().filter(|(address, _)| !left_out.contains(address)).map(|(address, at)| (address.clone(), at.mat())).collect()
    }

    /// How far `at`, a point of its component, is from the axis of its nearest opening.
    fn nearest_axis(&self, at: Vec3) -> Option<f64> {
        let axes = self.openings.iter().flat_map(|o| {
            self.copies.iter().map(move |(_, place)| {
                let m = crate::mat_mul(&self.frame, &place.mat());
                cad_geom::vec_geom::line_point_distance(crate::apply_point(&m, o.at), crate::apply_vector(&m, o.axis), at)
            })
        });
        axes.filter(|off| off.is_finite()).min_by(f64::total_cmp)
    }

    pub(super) fn openings(&self) -> Vec<Opening> {
        self.openings.iter().map(|o| Opening { source: o.source, key: o.key.clone(), at: o.at, axis: o.axis }).collect()
    }
}

/// The link whose bodies feature `import` holds, with its component.
pub(super) fn link_of(doc: &Document, import: u64) -> Option<(u64, &DesignLink)> {
    doc.links.iter().find(|(_, link)| link.feature == import).map(|(component, link)| (*component, link))
}

/// The component of this design that the component of `pattern`, one of the design `link` of component `top`
/// has, is kept as.
pub(super) fn component_here(top: u64, link: &DesignLink, pattern: &LinkedPattern) -> Option<u64> {
    match &link.tree {
        Some(tree) if pattern.component != 0 => tree.components.get(&pattern.component).copied(),
        _ => Some(top),
    }
}

/// A pattern of a design this one links ([`Document::patterns_of_links`]).
#[derive(Clone, Copy, Debug)]
pub struct PatternOfLink<'a> {
    /// The linked component, and the one its holes are in: itself, or one the link keeps inside it.
    pub top: u64,
    pub component: u64,
    /// The feature that holds the linked design's bodies.
    pub import: u64,
    pub pattern: &'a LinkedPattern,
}

impl PatternOfLink<'_> {
    /// The pattern for [`super::follow_pattern`].
    pub fn hole_pattern(&self) -> HolePattern {
        HolePattern::Linked { import: FeatureId(self.import), id: self.pattern.id.clone() }
    }
}

impl Document {
    /// The patterns of features the linked designs have, as their links last read them.
    pub fn patterns_of_links(&self) -> impl Iterator<Item = PatternOfLink<'_>> {
        self.links.iter().flat_map(|(top, link)| {
            let import = link.feature;
            let here = move |pattern| Some(PatternOfLink { top: *top, component: component_here(*top, link, pattern)?, import, pattern });
            link.patterns.iter().flatten().filter_map(here)
        })
    }

    /// The pattern of a linked design that made the face named `name`: the wall of a hole it copied, or of the
    /// hole it copies. `at`: a point of the face in the frame of its component, which tells the patterns of a
    /// design linked in the linked one apart, whose own names are not kept here.
    pub fn pattern_of_linked_face(&self, name: &str, component: u64, at: Vec3) -> Option<PatternOfLink<'_>> {
        let import = crate::persistent_name::FaceName::parse(name).ok()?.made_by()?.0;
        let role = name.strip_prefix(&format!("F{import}:"))?;
        let carried = &self.feature(import)?.link_faces;
        let source = carried.iter().flatten().find(|source| !source.is_empty() && crate::lineage::link_role(import, source, 0) == role)?;
        let source = crate::persistent_name::FaceName::parse(source).ok()?;
        let made_by = source.feature()?.0;
        let follows = |p: &PatternOfLink<'_>| p.import == import && p.component == component && p.pattern.problem.is_none();
        let known =
            |p: &PatternOfLink<'_>| p.pattern.id == [made_by] || !source.is_copy() && p.pattern.id.len() == 1 && p.pattern.copies_feature(made_by);
        let mut patterns = self.patterns_of_links().filter(|p| follows(p) && known(p));
        match (patterns.next(), patterns.next()) {
            (Some(only), None) => return Some(only),
            (Some(_), Some(_)) => return None,
            (None, _) => {}
        }
        let nested = self.links.values().find(|link| link.feature == import)?.patterns.iter().flatten().any(|p| p.id.len() > 1);
        if !nested || !matches!(source.made_by(), Some(id) if source.to_string().starts_with(&format!("F{}:link:", id.0))) {
            return None;
        }
        self.patterns_of_links()
            .filter(|p| follows(p) && p.pattern.id.len() > 1)
            .filter_map(|p| Some((p, p.pattern.nearest_axis(at)?)))
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(p, _)| p)
    }
}

fn component_name(doc: &Document, id: u64) -> &str {
    doc.components.iter().find(|c| c.id == id).map_or("the linked part", |c| c.name.as_str())
}

/// The pattern `hole` names in the design whose bodies feature `import` holds; the reason when it is not there.
pub(super) fn linked_pattern<'a>(doc: &'a Document, import: u64, hole: &LinkedHole) -> Result<&'a LinkedPattern> {
    let Some((component, link)) = link_of(doc, import) else {
        return Err(refused(format!(
            "the link to the design with `{}`, the pattern these components follow, is broken: edit this pattern and pick the pattern to follow again",
            hole.name
        )));
    };
    let part = component_name(doc, component);
    let pattern = link.patterns.iter().flatten().find(|p| p.id == hole.pattern).ok_or_else(|| {
        refused(format!(
            "linked part `{part}` no longer has `{}`, the pattern these components follow: edit this pattern and pick another one, or delete it with its copies",
            hole.name
        ))
    })?;
    if let Some(why) = &pattern.problem {
        return Err(refused(format!("in linked part `{part}`, {why}")));
    }
    if !pattern.opening(hole.source, &hole.key) {
        return Err(refused(format!(
            "`{}` in linked part `{part}` no longer has the hole these components sit in: edit this pattern and pick the pattern to follow again",
            pattern.name
        )));
    }
    Ok(pattern)
}

/// The component of this design that the places of `pattern` are in, of the link of component `top` whose bodies
/// feature `import` holds, and the frame they are in there, with what Moves here did to the part's bodies since.
pub(super) fn place(doc: &Document, st: &ModelState, top: u64, link: &DesignLink, import: &Feature, pattern: &LinkedPattern) -> Result<(u64, Mat)> {
    let component = component_here(top, link, pattern)
        .ok_or_else(|| refused(format!("the component of `{}` is not in linked part `{}` any more", pattern.name, component_name(doc, top))))?;
    let frame = match &link.tree {
        // A link that keeps the design in one component has its bodies where the design has them.
        None if pattern.component != 0 => {
            let placed = pattern.placed.ok_or_else(|| {
                refused(format!(
                    "the part with `{}` is in linked part `{}` more than once, and the link keeps all its bodies in one component: keep the design's components in the link to follow the pattern",
                    pattern.name,
                    component_name(doc, top)
                ))
            })?;
            crate::mat_mul(&placed, &pattern.frame)
        }
        _ => pattern.frame,
    };
    let from = doc.feature_index(import.id).unwrap_or(0);
    let until = doc.marker.unwrap_or(doc.features.len());
    let bodies: Vec<String> =
        st.bodies.iter().filter(|b| b.feature == import.id && doc.model_body_component(b) == component).map(|b| b.name.clone()).collect();
    let on = |name: &str| bodies.iter().any(|b| b == name);
    let since = || doc.features.iter().take(until).skip(from.saturating_add(1)).filter(|g| !g.suppressed);
    let apart = || {
        refused(format!(
            "bodies of `{}` were moved apart or put into another component: components can't follow `{}` there",
            component_name(doc, component),
            pattern.name
        ))
    };
    if since().any(|g| matches!(&g.kind, FeatureKind::BodyTransfer { bodies, .. } if bodies.iter().any(|b| on(b.as_ref())))) {
        return Err(apart());
    }
    if !since().any(|g| st.moved.get(&g.id).is_some_and(|r| r.bodies.iter().any(|b| on(b)))) {
        return Ok((component, frame));
    }
    let motion = motion_of(doc, st, import, component, from, None, &bodies).ok_or_else(apart)?;
    Ok((component, crate::mat_mul(&motion, &frame)))
}

impl Document {
    /// The link whose bodies feature `import` holds has another design now: a pattern of components that follows
    /// one of its patterns keeps it only when the new design has it under the same name too, since an id alone
    /// says nothing in another design. It gives no places otherwise, until a pattern is picked again.
    pub fn keep_linked_holes_by_name(&mut self, import: u64) {
        let has: Vec<(Vec<u64>, String)> =
            link_of(self, import).into_iter().flat_map(|(_, link)| link.patterns.iter().flatten()).map(|p| (p.id.clone(), p.name.clone())).collect();
        for f in &mut self.features {
            if let FeatureKind::Pattern { pattern: crate::PatternKind::Follow { pattern, linked: Some(hole), .. }, .. } = &mut f.kind
                && pattern.0 == import
                && !has.iter().any(|(id, name)| *id == hole.pattern && *name == hole.name)
            {
                hole.pattern.clear();
            }
        }
    }
}

/// The patterns of features of `doc` for a link to it to keep, also those of the designs it links. One that
/// components can't follow says why.
pub fn linked_patterns(doc: &Document, st: &ModelState) -> Vec<LinkedPattern> {
    let vals = doc.evaluation_values();
    let once = |component: u64| match component {
        0 => Some(crate::IDENTITY),
        c => doc.component_placement_paths(c).filter(|paths| paths.len() == 1).map(|_| doc.component_transform(c)),
    };
    let mut out = Vec::new();
    let mut left = MAX_LINKED_PLACES;
    let mut keep = |mut pattern: LinkedPattern| {
        match left.checked_sub(pattern.copies.len().saturating_add(pattern.openings.len())) {
            Some(rest) => left = rest,
            None => {
                pattern.copies.clear();
                pattern.openings.clear();
                pattern.problem = Some(format!("`{}` has more copies than a link keeps: components can't follow it", pattern.name));
            }
        }
        out.push(pattern);
    };
    for f in doc.features.iter().filter(|f| matches!(&f.kind, FeatureKind::Pattern { features, .. } if !features.is_empty())) {
        let mut pattern = LinkedPattern {
            id: vec![f.id],
            name: f.name.clone(),
            component: f.component,
            frame: crate::IDENTITY,
            placed: once(f.component),
            openings: Vec::new(),
            copies: Vec::new(),
            problem: None,
        };
        if let Err(why) = read(doc, &vals, st, f, &mut pattern) {
            pattern.openings.clear();
            pattern.copies.clear();
            pattern.problem = Some(why.to_string());
        } else {
            pattern.placed = once(pattern.component);
        }
        keep(pattern);
    }
    for (top, link) in &doc.links {
        let Some(import) = doc.feature(link.feature) else { continue };
        for inner in link.patterns.iter().flatten() {
            let mut pattern = inner.clone();
            pattern.id.insert(0, *top);
            pattern.component = *top;
            if pattern.problem.is_none() {
                match place(doc, st, *top, link, import, inner) {
                    Ok((component, frame)) => (pattern.component, pattern.frame) = (component, frame),
                    Err(why) => {
                        pattern.openings.clear();
                        pattern.copies.clear();
                        pattern.problem = Some(why.to_string());
                    }
                }
            }
            pattern.placed = once(pattern.component);
            keep(pattern);
        }
    }
    out
}

/// Fill `pattern` with the places of `f`, a pattern of features of `doc`.
fn read(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, f: &Feature, pattern: &mut LinkedPattern) -> Result<()> {
    can_follow_pattern(doc, f)?;
    if f.suppressed || doc.feature_index(f.id).zip(doc.marker).is_some_and(|(at, marker)| at >= marker) {
        return Err(refused(format!("`{}`, the pattern the holes are made by, is suppressed or rolled back", f.name)));
    }
    let carried = carried(doc, st, f)?;
    pattern.component = carried.component;
    pattern.frame = carried.places.unwrap_or(crate::IDENTITY);
    // Every opening has the copies of the pattern but those left out of it alone: they are kept once.
    let mut all: Vec<(PatternAddress, Mat)> = Vec::new();
    let mut known = BTreeSet::new();
    let mut found = Vec::new();
    for opening in openings(doc, vals, st, f, None)? {
        let has = instances(doc, vals, st, f, FeatureId(opening.source), &opening.key)?;
        for (address, m) in &has {
            if known.insert(address.clone()) {
                all.push((address.clone(), *m));
            }
        }
        if found.len().saturating_add(all.len()) > MAX_LINKED_PLACES {
            return Err(refused(format!("`{}` has more copies than a link keeps: components can't follow it", f.name)));
        }
        found.push((opening, has.into_iter().map(|(address, _)| address).collect::<BTreeSet<_>>()));
    }
    for (opening, has) in found {
        let left_out = all.iter().map(|(address, _)| address).filter(|address| !has.contains(address)).cloned().collect();
        pattern.openings.push(LinkedOpening { source: opening.source, key: opening.key, at: opening.at, axis: opening.axis, left_out });
    }
    pattern.copies = all.into_iter().map(|(address, m)| (address, CopyPlace::of(&m))).collect();
    Ok(())
}

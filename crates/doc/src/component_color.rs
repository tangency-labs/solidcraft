//! Identification colours, independent of materials and appearances.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::taken_faces::{self, Taken, Way};
use crate::{Document, FeatureKind, ModelBody, ModelState};

/// A uniform tint covers more specific choices without deleting them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tint {
    pub color: [u8; 3],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uniform: bool,
}

/// Which name on a feature owns the body. An older editor updates these names on rename
/// even though it cannot update the identification section.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Output {
    Body(usize),
    Kept(usize),
    Split(usize),
    Member(String),
}

type BodySlot = (u64, Output);

/// Which of the faces its body took over from other bodies a mark covers: those of the bodies that
/// were in it when the mark was set. A body a later feature takes in keeps its own look.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Reach {
    /// Features made from this id on came after the mark.
    before: u64,
    /// Features there were that came after the rollback marker then.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    beyond: BTreeSet<u64>,
}

impl Reach {
    fn covers(&self, feature: u64) -> bool {
        feature < self.before && !self.beyond.contains(&feature)
    }

    /// What it covers among features with other ids: of a copy of the design it was set in, or of a
    /// history that came in for a body. `became` names each of them with the one it was there, or
    /// `None` where the marked body had its faces from the start, which every mark covers. `next` is
    /// the next feature's id here.
    fn among(&self, next: u64, became: impl IntoIterator<Item = (u64, Option<u64>)>) -> Reach {
        let left_out = |was: Option<u64>| was.is_some_and(|was| !self.covers(was));
        Reach { before: next, beyond: became.into_iter().filter(|(_, was)| left_out(*was)).map(|(now, _)| now).collect() }
    }
}

/// A body's mark with what it covers, to give to another body: a copy, a piece, a clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyMark {
    pub tint: Tint,
    reach: Option<Reach>,
}

/// Saved choices for Component Colors. Only a modelling view reads these.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentificationColors {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bodies: BTreeMap<String, Tint>,
    /// Read once on open. The writer derives fresh slots from the current pins.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    slots: BTreeMap<String, BodySlot>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<u64, [u8; 3]>,
    /// Components whose own identification colour extends to their children, and whether
    /// it is uniform. Older component colours still apply only to directly owned bodies.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assemblies: BTreeMap<u64, bool>,
    /// The design root has no component record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<Tint>,
    /// What the marks of `bodies` cover; one without an entry covers its whole body.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) body_reach: BTreeMap<String, Reach>,
    /// The same of the components' marks, the design root's as component 0.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) component_reach: BTreeMap<u64, Reach>,
}

/// The identification colours someone set that show on a body. Never an automatic palette colour.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdentificationMarks {
    /// The mark of the whole body: its own, its component's or the design root's. `None` where it
    /// does not cover every face (a body without a mark was joined to it since): `faces` then lists
    /// those it does cover too.
    pub body: Option<Tint>,
    /// Faces of the body's B-rep with a mark of their own, which goes before `body`, by index.
    pub faces: Vec<(usize, [u8; 3])>,
}

impl IdentificationMarks {
    pub fn is_empty(&self) -> bool {
        self.body.is_none() && self.faces.is_empty()
    }
}

/// A mark that can show on a face of a body, the body's own first, then its components' from the
/// nearest up.
#[derive(Clone, Copy)]
struct Mark<'a> {
    tint: Tint,
    /// Whether it is the body's own.
    own: bool,
    reach: Option<&'a Reach>,
}

impl Mark<'_> {
    /// Whether it covers a face that came to the body as `by` says (`None`: the body's from the start).
    fn covers(&self, by: Option<&Taken>) -> bool {
        by.is_none_or(|by| self.reach.is_none_or(|reach| reach.covers(by.came_by())))
    }
}

/// The mark that shows of those `shown` keeps: the outermost uniform one, else the nearest.
fn foremost(marks: &[Mark], shown: impl Fn(&Mark) -> bool) -> Option<Tint> {
    let uniform = marks.iter().rev().filter(|mark| shown(mark)).find(|mark| mark.tint.uniform);
    uniform.or_else(|| marks.iter().find(|mark| shown(mark))).map(|mark| mark.tint)
}

/// How deep the faces a blend lies between are followed, blends themselves.
const MAX_BLENDS: usize = 16;

/// What the marks show on the faces of one body.
struct FaceMarks<'a> {
    doc: &'a Document,
    name: &'a str,
    component: u64,
    /// Where each marked feature is in the timeline: of two that made a face what it is, the later
    /// one's mark shows.
    order: BTreeMap<u64, usize>,
    /// The marks of each body asked for.
    marks: std::cell::RefCell<BTreeMap<(String, u64), std::rc::Rc<Vec<Mark<'a>>>>>,
}

impl<'a> FaceMarks<'a> {
    fn new(doc: &'a Document, body: &'a ModelBody) -> Self {
        let marked = &doc.identification.features;
        let order = if marked.is_empty() {
            BTreeMap::new()
        } else {
            doc.features.iter().enumerate().filter(|(_, f)| marked.contains_key(&f.id)).map(|(at, f)| (f.id, at)).collect()
        };
        FaceMarks { doc, name: body.definition_name(), component: body.component, order, marks: Default::default() }
    }

    fn of(&self, body: &str, component: u64) -> std::rc::Rc<Vec<Mark<'a>>> {
        let mut known = self.marks.borrow_mut();
        known.entry((body.to_string(), component)).or_insert_with(|| self.doc.marks_on(body, component).into()).clone()
    }

    /// The bodies a face that went `way` was on, from the one it is on back to its first: the marks
    /// of each and how the face came there.
    fn bodies<'w>(&self, way: &'w [Taken]) -> Vec<(std::rc::Rc<Vec<Mark<'a>>>, Option<&'w Taken>)> {
        let mut on = (self.name, self.component);
        let mut out = Vec::new();
        for step in way.iter().rev() {
            // A target renamed since is the same body.
            if step.body != on.0 {
                out.push((self.of(on.0, on.1), Some(step)));
            }
            on = (&step.body, step.component);
        }
        out.push((self.of(on.0, on.1), None));
        out
    }

    /// The colour of the feature that made the face named `name`: the outermost marked copy's back
    /// to its seed's maker.
    fn maker(&self, name: &str) -> Option<(u64, [u8; 3])> {
        let features = &self.doc.identification.features;
        let of = |id: u64| features.get(&id).map(|color| (id, *color));
        if name.contains("@F")
            && let Ok(parsed) = crate::persistent_name::FaceName::parse(name)
        {
            // A split's neighbouring faces are not part of this chain.
            for suffix in parsed.suffixes.iter().rev() {
                if let crate::persistent_name::Suffix::Copy { feature, .. } = suffix
                    && let Some(found) = of(feature.0)
                {
                    return Some(found);
                }
            }
        }
        of(crate::persistent_name::made_by(name)?)
    }

    /// The colour someone gave the face named `name` itself: a uniform mark of a body it is or was on,
    /// the Combine's that brought it, or the maker's.
    fn explicit(&self, name: &str, way: &[Taken]) -> Option<[u8; 3]> {
        let maker = self.maker(name);
        for (marks, by) in self.bodies(way) {
            let shown = |mark: &Mark| mark.tint.uniform && mark.covers(by);
            if let Some(tint) = foremost(&marks, shown) {
                return Some(tint.color);
            }
            // A Combine makes no face, nor does a pattern of one: its colour is that of the faces its
            // tools, or their copies, brought.
            let Some(by) = by else { continue };
            for id in by.copied.into_iter().chain([by.by]) {
                if let Some(color) = self.doc.identification.features.get(&id)
                    && (by.copied.is_some() || self.doc.feature(id).is_some_and(|f| matches!(f.kind, FeatureKind::Combine { .. })))
                {
                    let later = maker.filter(|(maker, _)| self.order.get(maker) > self.order.get(&id));
                    return Some(later.map_or(*color, |(_, color)| color));
                }
            }
        }
        maker.map(|(_, color)| color)
    }

    /// The colour of the bodies a face that went `way` was on: a body's own mark before a
    /// component's, the last one set on it before an earlier one.
    fn inherited(&self, way: &[Taken]) -> Option<[u8; 3]> {
        let bodies = self.bodies(way);
        [true, false]
            .into_iter()
            .find_map(|own| bodies.iter().find_map(|(marks, by)| foremost(marks, |mark| mark.own == own && mark.covers(*by)).map(|tint| tint.color)))
    }

    /// What shows on the face named `name`, which went one of `ways`: its colour, or `Some(None)`
    /// where nobody marked it. `None` where its origins do not agree.
    fn shown(&self, name: &str, taken: &taken_faces::TakenFaces, ways: &BTreeSet<Way>, depth: usize) -> Option<Option<[u8; 3]>> {
        let explicit = agreed(ways.iter().map(|way| self.explicit(name, way)))?;
        if explicit.is_some() {
            return Some(explicit);
        }
        // A blend nobody marked goes with the two faces it lies between, where they look the same.
        if depth < MAX_BLENDS
            && let Some((a, b)) = taken_faces::sides(name)
        {
            let side = |side: &str| self.shown(side, taken, &ways_of(taken, side), depth + 1);
            if let (Some(a), Some(b)) = (side(a), side(b))
                && a == b
            {
                return Some(a);
            }
        }
        agreed(ways.iter().map(|way| self.inherited(way)))
    }
}

fn ways_of(taken: &taken_faces::TakenFaces, name: &str) -> BTreeSet<Way> {
    taken.get(taken_faces::key(name)).cloned().unwrap_or_else(|| BTreeSet::from([Way::new()]))
}

/// What all of `each` say, where they say the same.
fn agreed<T: PartialEq>(mut each: impl Iterator<Item = T>) -> Option<T> {
    let first = each.next()?;
    each.all(|other| other == first).then_some(first)
}

/// Why no face shows the mark of a Combine ([`Document::combine_marks_nothing`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnmarkedCombine {
    /// It is not in the model: suppressed, rolled back or not computed.
    NotBuilt,
    /// Its result is a mesh body, whose facets have no history.
    Mesh,
    /// The file came from a build that did not record which body each face was on.
    NotRecorded,
    /// None of its tools left a face on the result.
    NoToolFace,
}

impl IdentificationColors {
    /// The body marks of `other`, instead of these.
    pub fn take_bodies(&mut self, other: &IdentificationColors) {
        self.bodies.clone_from(&other.bodies);
        self.body_reach.clone_from(&other.body_reach);
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_none() && self.bodies.is_empty() && self.features.is_empty() && self.assemblies.is_empty()
    }
}

/// Automatic colours select this palette in creation order; cycling uses the same order. It lives
/// in `solidcraft-color` so the view's other identification colours (Surface Types) share it.
pub use solidcraft_color::IDENTIFICATION_PALETTE as PALETTE;

/// Select a colour in creation order, wrapping at the end of the palette.
pub fn automatic_color(index: u64) -> [u8; 3] {
    PALETTE.get((index % PALETTE.len() as u64) as usize).copied().unwrap_or([230, 161, 92])
}

pub fn next_color(color: [u8; 3]) -> [u8; 3] {
    let index = PALETTE.iter().position(|c| *c == color).map_or(0, |i| (i + 1) % PALETTE.len());
    PALETTE.get(index).copied().unwrap_or([230, 161, 92])
}

impl Document {
    /// The colour component `id` has where nobody gave it one.
    fn component_automatic_color(&self, id: u64) -> [u8; 3] {
        let at = self.components.iter().enumerate().find(|(_, c)| c.id == id);
        at.map_or_else(|| automatic_color(0), |(position, c)| automatic_color(c.identification_color_index.unwrap_or(position as u64)))
    }

    pub fn component_identification_color(&self, id: u64) -> [u8; 3] {
        self.components.iter().enumerate().find(|(_, c)| c.id == id).map_or_else(
            || automatic_color(0),
            |(position, c)| c.identification_color.unwrap_or_else(|| automatic_color(c.identification_color_index.unwrap_or(position as u64))),
        )
    }

    /// Record the owner only for coloured bodies, in one pass over the pinned names.
    pub fn write_identification_slots(&self, value: &mut serde_json::Value) -> serde_json::Result<()> {
        let colors = &self.identification.bodies;
        if colors.is_empty() {
            return Ok(());
        }
        let mut slots = BTreeMap::new();
        for f in &self.features {
            if let crate::FeatureKind::FrameMember { names, .. } = &f.kind {
                for (line, name) in names {
                    if colors.contains_key(name) {
                        slots.insert(name, (f.id, Output::Member(line.clone())));
                    }
                }
            }
            for (names, output) in
                [(&f.body_names, Output::Body as fn(usize) -> Output), (&f.kept_names, Output::Kept), (&f.split_names, Output::Split)]
            {
                for (i, name) in names.iter().enumerate() {
                    if colors.contains_key(name) {
                        slots.entry(name).or_insert_with(|| (f.id, output(i)));
                    }
                }
            }
        }
        if !slots.is_empty()
            && let Some(section) = value.get_mut("identification").and_then(serde_json::Value::as_object_mut)
        {
            section.insert("slots".into(), serde_json::to_value(slots)?);
        }
        Ok(())
    }

    /// Rebuild the map simultaneously, so renaming A to B and reusing A cannot move
    /// the mark to the wrong body. A deleted output has no successor.
    pub(crate) fn restore_identification_names(&mut self) {
        self.restore_identification_slots();
        self.restore_identification_reach();
    }

    /// Builds before marks had a reach showed each on its whole body: it covers every body taken
    /// into it so far. What goes with no mark is dropped.
    fn restore_identification_reach(&mut self) {
        let all = Reach { before: self.next_feature_id(), beyond: BTreeSet::new() };
        let marked: Vec<u64> = self.components.iter().filter(|c| c.identification_color.is_some()).map(|c| c.id).collect();
        let colors = &mut self.identification;
        colors.body_reach.retain(|name, _| colors.bodies.contains_key(name));
        for name in colors.bodies.keys() {
            colors.body_reach.entry(name.clone()).or_insert_with(|| all.clone());
        }
        let marked: BTreeSet<u64> = marked.into_iter().chain(colors.root.map(|_| 0)).collect();
        colors.component_reach.retain(|id, _| marked.contains(id));
        for id in marked {
            colors.component_reach.entry(id).or_insert_with(|| all.clone());
        }
    }

    fn next_feature_id(&self) -> u64 {
        self.features.iter().map(|f| f.id.saturating_add(1)).max().unwrap_or(0).max(self.next_id)
    }

    /// The reach of a mark set now: the bodies in the model at the rollback marker, as they are.
    fn reach_now(&self) -> Reach {
        let beyond = self.marker.map(|at| self.features.iter().skip(at).map(|f| f.id).collect()).unwrap_or_default();
        Reach { before: self.next_feature_id(), beyond }
    }

    /// The reach of a mark set now over one with `old`: the same one where it covers the same
    /// features, so setting a mark again changes nothing, though undone features used up ids since.
    fn reach_again(&self, old: Option<&Reach>) -> Reach {
        let now = self.reach_now();
        let same = |old: &&Reach| self.features.iter().all(|f| old.covers(f.id) == now.covers(f.id));
        old.filter(same).cloned().unwrap_or(now)
    }

    /// Mark body `name` (by its definition's name), or take its mark away: the whole body as it is,
    /// not what a later feature joins to it.
    pub fn mark_identification_body(&mut self, name: &str, tint: Option<Tint>) {
        let mark = tint.map(|tint| BodyMark { tint, reach: Some(self.reach_again(self.identification.body_reach.get(name))) });
        self.set_identification_body_mark(name, mark);
    }

    /// The mark of body `name` itself, to give to another body.
    pub fn identification_body_mark(&self, name: &str) -> Option<BodyMark> {
        Some(BodyMark { tint: self.identification_body(name)?, reach: self.identification.body_reach.get(name).cloned() })
    }

    /// Give body `name` a mark taken from another body, or none.
    pub fn set_identification_body_mark(&mut self, name: &str, mark: Option<BodyMark>) {
        let colors = &mut self.identification;
        let BodyMark { tint, reach } = match mark {
            Some(mark) => mark,
            None => {
                colors.bodies.remove(name);
                colors.body_reach.remove(name);
                return;
            }
        };
        colors.bodies.insert(name.to_string(), tint);
        match reach {
            Some(reach) => colors.body_reach.insert(name.to_string(), reach),
            None => colors.body_reach.remove(name),
        };
    }

    /// Mark component `id` (0: the design root) and what is under it, or take its mark away. False
    /// when there is no such component.
    pub fn mark_identification_component(&mut self, id: u64, tint: Option<Tint>) -> bool {
        if id == 0 {
            self.identification.root = tint;
            self.reach_component_now(id, tint.is_some());
            return true;
        }
        let known = self.set_component_identification_color(id, tint.map(|tint| tint.color));
        if let Some(tint) = tint.filter(|_| known) {
            self.identification.assemblies.insert(id, tint.uniform);
        }
        known
    }

    /// Give component `id` a colour of its own, over what it colours already, or put it back to the
    /// automatic one. False when there is no such component below the design root.
    pub fn set_component_identification_color(&mut self, id: u64, color: Option<[u8; 3]>) -> bool {
        let Some(component) = self.components.iter_mut().find(|c| c.id == id) else { return false };
        component.identification_color = color;
        if color.is_none() {
            self.identification.assemblies.remove(&id);
        }
        self.reach_component_now(id, color.is_some());
        true
    }

    fn reach_component_now(&mut self, id: u64, marked: bool) {
        if marked {
            let reach = self.reach_again(self.identification.component_reach.get(&id));
            self.identification.component_reach.insert(id, reach);
        } else {
            self.identification.component_reach.remove(&id);
        }
    }

    /// Whether someone set an identification colour anywhere in the design: also by Component Color,
    /// which older designs have alone.
    pub fn has_identification_marks(&self) -> bool {
        !self.identification.is_empty() || self.components.iter().any(|c| c.identification_color.is_some())
    }

    /// `mark` of a body of a design whose features became `features` here (old id to new), for the
    /// body that came of it: it covers the features here that it covered there.
    pub fn identification_mark_of_copy(&self, mark: Option<BodyMark>, features: &BTreeMap<u64, u64>) -> Option<BodyMark> {
        let next = self.next_feature_id();
        let became = || features.iter().map(|(old, new)| (*new, Some(*old)));
        mark.map(|BodyMark { tint, reach }| BodyMark { tint, reach: reach.map(|reach| reach.among(next, became())) })
    }

    /// The features `made` came into this design for bodies it had without a history (Break Link).
    /// Give body `name` `mark`, which it had before: what these features made or took in was the
    /// marked body's own, so the mark covers it. Any other feature it left out stays left out.
    pub fn identification_mark_with_history(&self, mark: Option<BodyMark>, made: &BTreeSet<u64>) -> Option<BodyMark> {
        mark.map(|BodyMark { tint, reach }| BodyMark { tint, reach: reach.map(|reach| self.reach_with_history(&reach, made)) })
    }

    /// The same for the marks of the design's components and its root.
    pub fn components_marks_with_history(&mut self, made: &BTreeSet<u64>) {
        let reach = self.identification.component_reach.iter().map(|(id, reach)| (*id, self.reach_with_history(reach, made))).collect();
        self.identification.component_reach = reach;
    }

    fn reach_with_history(&self, reach: &Reach, made: &BTreeSet<u64>) -> Reach {
        reach.among(self.next_feature_id(), self.features.iter().map(|f| (f.id, (!made.contains(&f.id)).then_some(f.id))))
    }

    /// Give the marks of what was cloned from `source` the reach they have there: `features`,
    /// `bodies` and `components` say what each became here. `components` has only those the clone
    /// made: one that was there before keeps its own mark and what that covers.
    pub fn clone_identification_reach(
        &mut self,
        source: &Document,
        features: &BTreeMap<u64, u64>,
        bodies: &BTreeMap<String, String>,
        components: &BTreeMap<u64, u64>,
    ) {
        let next = self.next_feature_id();
        let here = |reach: &Reach| reach.among(next, features.iter().map(|(old, new)| (*new, Some(*old))));
        for (old, new) in bodies {
            if let Some(reach) = source.identification.body_reach.get(old) {
                self.identification.body_reach.insert(new.clone(), here(reach));
            }
        }
        for (old, new) in components {
            if let Some(reach) = source.identification.component_reach.get(old) {
                self.identification.component_reach.insert(*new, here(reach));
            }
        }
    }

    fn restore_identification_slots(&mut self) {
        let slots = std::mem::take(&mut self.identification.slots);
        if slots.is_empty() {
            return;
        }
        let features: BTreeMap<_, _> = self.features.iter().map(|f| (f.id, f)).collect();
        let colors = std::mem::take(&mut self.identification.bodies);
        let mut reach = std::mem::take(&mut self.identification.body_reach);
        for (old, tint) in colors {
            let reach = reach.remove(&old);
            let Some((id, output)) = slots.get(&old) else {
                self.identification.bodies.insert(old.clone(), tint);
                self.identification.body_reach.extend(reach.map(|reach| (old, reach)));
                continue;
            };
            let Some(f) = features.get(id) else { continue };
            let name = match output {
                Output::Body(i) => f.body_names.get(*i),
                Output::Kept(i) => f.kept_names.get(*i),
                Output::Split(i) => f.split_names.get(*i),
                Output::Member(line) => match &f.kind {
                    crate::FeatureKind::FrameMember { names, .. } => names.get(line),
                    _ => None,
                },
            };
            if let Some(name) = name.filter(|n| !n.is_empty()) {
                self.identification.bodies.insert(name.clone(), tint);
                self.identification.body_reach.extend(reach.map(|reach| (name.clone(), reach)));
            }
        }
    }

    pub fn identification_body(&self, name: &str) -> Option<Tint> {
        self.identification.bodies.get(name).copied()
    }

    pub fn identification_feature(&self, id: u64) -> Option<Tint> {
        self.identification.features.get(&id).map(|&color| Tint { color, uniform: false })
    }

    pub fn identification_component(&self, id: u64) -> Option<Tint> {
        let colors = &self.identification;
        if id == 0 {
            return colors.root;
        }
        let color = self.components.iter().find(|c| c.id == id)?.identification_color?;
        Some(Tint { color, uniform: colors.assemblies.get(&id) == Some(&true) })
    }

    /// The nearest explicit colour wins unless an ancestor requests a uniform colour.
    /// A component definition shares the choice across all its placements.
    pub fn identification_tint(&self, body: &ModelBody) -> Tint {
        self.identification_mark(body).unwrap_or_else(|| Tint { color: self.component_identification_color(body.component), uniform: false })
    }

    /// The colours someone set that show on `body`, for whatever keeps the usual finish of the
    /// rest: [`Self::identification_tint`] and [`Self::identification_faces`] without the
    /// automatic component colours.
    pub fn identification_marks(&self, body: &ModelBody) -> IdentificationMarks {
        let tint = self.identification_mark(body);
        let shown = self.unlike_the_body(body);
        if tint.is_none() || shown.values().all(Option::is_some) {
            return IdentificationMarks { body: tint, faces: shown.into_iter().filter_map(|(face, color)| Some((face, color?))).collect() };
        }
        // Some of its faces nobody marked: no mark is the whole body's.
        let rest = tint.map(|tint| tint.color);
        let faces = (0..body.body.face_count()).filter_map(|face| Some((face, shown.get(&face).copied().unwrap_or(rest)?))).collect();
        IdentificationMarks { body: None, faces }
    }

    /// The marks on body `name` of `component`, its own first ([`Mark`]). Only an assembly's and the
    /// root's reach a component below; a component's own colour is its bodies'.
    fn marks_on(&self, name: &str, component: u64) -> Vec<Mark<'_>> {
        let colors = &self.identification;
        let own = colors.bodies.get(name).map(|&tint| Mark { tint, own: true, reach: colors.body_reach.get(name) });
        let mut out: Vec<Mark> = own.into_iter().collect();
        let mut id = component;
        // Bound the walk even for a damaged component tree.
        for _ in 0..self.components.len().min(1000) {
            if id == 0 {
                break;
            }
            let Some(at) = self.components.iter().find(|c| c.id == id) else { break };
            let scope = colors.assemblies.get(&id);
            if let Some(color) = at.identification_color
                && (id == component || scope.is_some())
            {
                let tint = Tint { color, uniform: scope == Some(&true) };
                out.push(Mark { tint, own: false, reach: colors.component_reach.get(&id) });
            }
            if colors.assemblies.is_empty() {
                break;
            }
            id = at.parent;
        }
        out.extend(colors.root.map(|tint| Mark { tint, own: false, reach: colors.component_reach.get(&0) }));
        out
    }

    /// [`Self::identification_tint`], or nothing where only an automatic colour is left.
    fn identification_mark(&self, body: &ModelBody) -> Option<Tint> {
        foremost(&self.marks_on(body.definition_name(), body.component), |_| true)
    }

    /// Whether a face can look unlike its body for the body it was on before.
    fn marks_can_come_along(&self) -> bool {
        let colors = &self.identification;
        (colors.root.is_some()
            || !colors.bodies.is_empty()
            || !colors.features.is_empty()
            || self.components.iter().any(|c| c.identification_color.is_some()))
            && self.features.iter().any(taken_faces::takes_bodies)
    }

    /// The faces of `body` that do not show its [`Self::identification_mark`], with what they show:
    /// `None` where nobody marked them. Each face is followed by its exact name through trims,
    /// splits, copies and the bodies it was on. A face the history does not name, or whose origins
    /// do not agree, looks like the body.
    fn unlike_the_body(&self, body: &ModelBody) -> BTreeMap<usize, Option<[u8; 3]>> {
        let mark = self.identification_mark(body);
        let come_along = self.marks_can_come_along();
        let local = !self.identification.features.is_empty() && !mark.is_some_and(|mark| mark.uniform);
        if body.body.is_mesh() || !(local || come_along) {
            return BTreeMap::new();
        }
        let names = crate::naming::names(body);
        let marks = FaceMarks::new(self, body);
        let mark = mark.map(|mark| mark.color);
        let shown = |index: usize, name: &str| {
            let info = names.info.get(index)?;
            let (name, aliases, taken) = match info.exact.as_deref() {
                Some(exact) => (exact.name.as_str(), &exact.aliases, &exact.taken),
                None if info.verified => (name, &info.aliases, &info.taken),
                None => return None,
            };
            if taken.is_empty() && !local {
                return None;
            }
            let taken = body.names.taken(taken);
            // A piece named anew (a Split Face's) went the way its face went; a blend that never left
            // its body only knows the ways of the faces beside it.
            let known = taken.get(taken_faces::key(name)).cloned();
            let all = || {
                if taken.is_empty() || taken_faces::sides(name).is_some() {
                    BTreeSet::from([Way::new()])
                } else {
                    taken.values().flatten().cloned().collect()
                }
            };
            let ways = known.unwrap_or_else(all);
            let mut each = vec![(name, ways)];
            each.extend(aliases.iter().map(|alias| (alias.as_str(), ways_of(&taken, alias))));
            // A merged face may span several machining steps. Never apply one step's colour across
            // another step's unmarked or differently marked area: it looks as the body it was on.
            let shown = agreed(each.iter().map(|(name, ways)| marks.shown(name, &taken, ways, 0))).flatten();
            shown.or_else(|| agreed(each.iter().flat_map(|(_, ways)| ways).map(|way| marks.inherited(way))))
        };
        let faces = names.faces.iter().enumerate();
        faces.filter_map(|(index, name)| Some((index, shown(index, name).filter(|color| *color != mark)?))).collect()
    }

    /// The faces of `body` whose colour is not its [`Self::identification_tint`]: marked otherwise,
    /// or marked by nobody on a body that is, which show their component's automatic colour.
    pub fn identification_faces(&self, body: &ModelBody) -> Vec<(usize, [u8; 3])> {
        let automatic = || self.component_automatic_color(body.component);
        self.unlike_the_body(body).into_iter().map(|(face, color)| (face, color.unwrap_or_else(automatic))).collect()
    }

    /// What the colours of single faces follow from, for a view that keeps what it drew: `None`
    /// where every body has one colour.
    pub fn identification_faces_key(&self) -> Option<u64> {
        use std::hash::{Hash as _, Hasher as _};
        let colors = &self.identification;
        let come_along = self.marks_can_come_along();
        if colors.features.is_empty() && !come_along {
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        colors.features.hash(&mut h);
        if come_along {
            (&colors.bodies, &colors.body_reach, &colors.assemblies, colors.root, &colors.component_reach).hash(&mut h);
            for c in &self.components {
                (c.id, c.parent, c.identification_color, c.identification_color_index).hash(&mut h);
            }
        }
        Some(h.finish())
    }

    /// Why marking Combine `id` would colour nothing: a Combine makes no face of its own, so its
    /// mark shows on those its tools brought. `None` where there is one, or `id` is no Combine.
    pub fn combine_marks_nothing(&self, model: &crate::Model, state: &ModelState, id: u64) -> Option<UnmarkedCombine> {
        let f = self.feature(id)?;
        let FeatureKind::Combine { .. } = &f.kind else { return None };
        let built = model.result(id).is_some_and(|r| r.error.is_none());
        let at = self.features.iter().position(|x| x.id == id);
        if f.suppressed || !built || self.marker.is_some_and(|marker| at.is_some_and(|at| at >= marker)) {
            return Some(UnmarkedCombine::NotBuilt);
        }
        let brought = |b: &ModelBody| {
            let of = |taken: &taken_faces::TakenFaces| taken.values().flatten().flatten().any(|step| step.by == id);
            !b.body.is_mesh() && crate::naming::names(b).info.iter().any(|i| of(&i.taken) || i.exact.as_deref().is_some_and(|i| of(&i.taken)))
        };
        if state.bodies.iter().any(brought) {
            return None;
        }
        Some(if state.bodies.iter().any(|b| b.feature == id && b.body.is_mesh()) {
            UnmarkedCombine::Mesh
        } else if model.lacks_taken_faces() {
            UnmarkedCombine::NotRecorded
        } else {
            UnmarkedCombine::NoToolFace
        })
    }

    /// Fill older records in stored order and repair stale counters without changing saved indices.
    pub(crate) fn normalise_component_color_indices(&mut self) -> crate::Result<()> {
        let mut next = self.next_component_color_index;
        for component in &self.components {
            if let Some(index) = component.identification_color_index {
                next = next.max(index.checked_add(1).ok_or_else(|| crate::DocError::Invalid("component colour sequence exhausted".into()))?);
            }
        }
        for component in &mut self.components {
            if component.identification_color_index.is_none() {
                let following = next.checked_add(1).ok_or_else(|| crate::DocError::Invalid("component colour sequence exhausted".into()))?;
                component.identification_color_index = Some(next);
                next = following;
            }
        }
        self.next_component_color_index = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_copies_inherit_the_nearest_coloured_copy_before_the_source() {
        use cad_values::Vec3;

        let mut doc = Document::default();
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap();
        let mut body = ModelBody::new("Copy".into(), solid, 3);
        // A copy of a copy, then a split. The neighbouring copy identifies the piece only.
        let mut names: Vec<_> = (0..body.body.face_count()).map(|i| format!("F6:face:{i}")).collect();
        names[0] = "F1:top@F2.1@F3.1#[F4:side@F5.1]".into();
        body.names = crate::naming::NameCell::known(names.into());
        let (source, inner, outer) = ([100, 100, 100], [200, 0, 0], [0, 0, 200]);
        doc.identification.features = BTreeMap::from([(1, source), (2, inner), (3, outer), (5, [0, 200, 0])]);
        assert_eq!(doc.identification_faces(&body), [(0, outer)]);
        doc.identification.features.remove(&3);
        assert_eq!(doc.identification_faces(&body), [(0, inner)]);
        doc.identification.features.remove(&2);
        assert_eq!(doc.identification_faces(&body), [(0, source)]);
        doc.identification.features.remove(&1);
        assert!(doc.identification_faces(&body).is_empty());
    }

    const RED: [u8; 3] = [224, 32, 64];
    const BLUE: [u8; 3] = [0, 90, 200];
    const GREEN: [u8; 3] = [0, 160, 60];

    fn plain(color: [u8; 3]) -> Option<Tint> {
        Some(Tint { color, uniform: false })
    }

    fn block(id: u64, name: &str, corner: [&str; 3], size: [&str; 3]) -> serde_json::Value {
        let [length, width, height] = size;
        serde_json::json!({"id": id, "name": name, "body_names": [name], "type": "box", "corner": corner, "length": length, "width": width,
            "height": height, "operation": "new_body"})
    }

    /// A plate 40 × 30 × 10 mm at the origin, a tool 12 × 10 × 10 mm on (10, 10, 5) and a body apart
    /// from both, then `more`.
    fn plate_and_tool(more: Vec<serde_json::Value>) -> Document {
        let blocks = [
            block(1, "Plate", ["0", "0", "0"], ["40", "30", "10"]),
            block(2, "Tool", ["10", "10", "5"], ["12", "10", "10"]),
            block(3, "Apart", ["70", "0", "0"], ["10", "10", "10"]),
        ];
        let features: Vec<_> = blocks.into_iter().chain(more).collect();
        let next_id = features.len() as u64 + 1;
        Document { next_id, features: serde_json::from_value(features.into()).unwrap(), ..Document::default() }
    }

    fn combine(target: &str, tool: &str, operation: &str) -> serde_json::Value {
        serde_json::json!({"id": 4, "name": "Combine", "type": "combine", "target": target, "tools": [tool], "operation": operation})
    }

    fn built(doc: &Document) -> crate::Model {
        let mut model = crate::Model::new();
        model.evaluate(doc);
        for r in &model.results {
            assert!(r.error.is_none(), "{:?}", r.error);
        }
        model
    }

    /// The colour of every face of body `name`, by the feature that made the face, as someone set it.
    fn shown(doc: &Document, state: &ModelState, name: &str) -> BTreeMap<u64, Vec<Option<[u8; 3]>>> {
        let body = state.body(name).unwrap();
        let marks = doc.identification_marks(body);
        let drawn: BTreeMap<_, _> = doc.identification_faces(body).into_iter().collect();
        let own: BTreeMap<_, _> = marks.faces.iter().copied().collect();
        let mut out: BTreeMap<u64, Vec<Option<[u8; 3]>>> = BTreeMap::new();
        let names = crate::naming::names(body);
        for (face, (name, info)) in names.faces.iter().zip(&names.info).enumerate() {
            let name = info.exact.as_deref().map_or(name, |exact| &exact.name);
            let color = own.get(&face).copied().or(marks.body.map(|tint| tint.color));
            // The view draws the same, with the automatic colour where there is no mark.
            let tint = drawn.get(&face).copied().unwrap_or(doc.identification_tint(body).color);
            assert_eq!(tint, color.unwrap_or(doc.component_automatic_color(body.component)), "face {name}");
            out.entry(crate::persistent_name::made_by(name).unwrap()).or_default().push(color);
        }
        out
    }

    /// Every face `feature` made on a body shows `color`; there are some.
    #[track_caller]
    fn all(shown: &BTreeMap<u64, Vec<Option<[u8; 3]>>>, feature: u64, color: Option<[u8; 3]>) {
        let faces = shown.get(&feature).unwrap_or_else(|| panic!("no face of feature {feature}"));
        assert!(faces.iter().all(|c| *c == color), "faces of feature {feature}: {faces:?}");
    }

    #[test]
    fn a_marked_body_keeps_its_colour_in_the_body_it_is_combined_with() {
        for operation in ["join", "cut", "intersect"] {
            // (red as the tool, red as the target)
            for (target, tool) in [("Plate", "Tool"), ("Tool", "Plate")] {
                let mut doc = plate_and_tool(vec![]);
                let ids = BTreeMap::from([("Plate", 1), ("Tool", 2)]);
                doc.mark_identification_body("Tool", plain(RED));
                doc.features.push(serde_json::from_value(combine(target, tool, operation)).unwrap());
                doc.next_id = 5;
                let model = built(&doc);
                let state = model.state();
                assert!(state.body(tool).is_none());
                let faces = shown(&doc, &state, target);
                assert_eq!(faces[&2].len(), 5, "{operation} into {target}");
                all(&faces, 2, Some(RED));
                all(&faces, 1, None);
                assert!(doc.identification_marks(state.body("Apart").unwrap()).is_empty());

                // Both marked, each keeps its own.
                doc.mark_identification_body("Plate", None);
                let mut both = doc.clone();
                both.marker = Some(3);
                both.mark_identification_body("Plate", plain(BLUE));
                both.marker = None;
                let faces = shown(&both, &state, target);
                all(&faces, ids["Tool"], Some(RED));
                all(&faces, ids["Plate"], Some(BLUE));

                // A mark on the result covers all of it, a tool's faces too; taking it away shows
                // the tool's again.
                let mut after = doc.clone();
                after.mark_identification_body(target, plain(GREEN));
                assert_eq!(after.identification_marks(state.body(target).unwrap()), IdentificationMarks { body: plain(GREEN), faces: vec![] });
                after.mark_identification_body(target, None);
                if target == "Plate" {
                    all(&shown(&after, &state, target), 2, Some(RED));
                } else {
                    assert!(after.identification_marks(state.body(target).unwrap()).is_empty());
                }

                // The consumed body's mark changes and goes as any other.
                doc.mark_identification_body(tool, plain(GREEN));
                all(&shown(&doc, &state, target), ids[tool], Some(GREEN));
                doc.mark_identification_body(tool, None);
                doc.mark_identification_body(target, None);
                assert!(doc.identification_marks(state.body(target).unwrap()).is_empty());
            }
        }
    }

    /// #45740: undone features use up ids. The same mark again changes nothing after that, unless
    /// there is a feature now that the first mark did not cover.
    #[test]
    fn the_same_mark_again_changes_nothing_but_what_it_covers() {
        let mut doc = plate_and_tool(Vec::new());
        doc.components.push(serde_json::from_value(serde_json::json!({"id": 9, "name": "Part"})).unwrap());
        let mark = |doc: &mut Document| {
            doc.mark_identification_body("Plate", plain(RED));
            assert!(doc.mark_identification_component(9, plain(BLUE)) && doc.mark_identification_component(0, plain(GREEN)));
            (doc.identification.clone(), doc.to_json())
        };
        mark(&mut doc);
        doc.next_id += 3;
        let before = doc.to_json();
        let (first, after) = mark(&mut doc);
        assert_eq!(after, before);
        doc.features.push(serde_json::from_value(combine("Plate", "Tool", "join")).unwrap());
        doc.features.last_mut().unwrap().id = 8;
        let (again, _) = mark(&mut doc);
        assert_ne!(again.body_reach, first.body_reach);
        assert_ne!(again.component_reach, first.component_reach);
        assert!(again.body_reach["Plate"].covers(8) && !first.body_reach["Plate"].covers(8));
    }

    #[test]
    fn a_marked_component_s_faces_keep_its_colour_on_another_component_s_body() {
        let mut doc = plate_and_tool(vec![combine("Plate", "Tool", "join")]);
        let (plate, tool) = (doc.add_component(Some("Plate part"), 0).unwrap(), doc.add_component(Some("Tool part"), 0).unwrap());
        for (id, component) in [(1, plate), (2, tool), (4, plate)] {
            doc.feature_mut(id).unwrap().component = component;
        }
        let model = built(&doc);
        let state = model.state();
        doc.marker = Some(3);
        assert!(doc.mark_identification_component(tool, plain(RED)));
        doc.marker = None;
        let faces = shown(&doc, &state, "Plate");
        all(&faces, 2, Some(RED));
        all(&faces, 1, None);
        // The body's own mark goes before the component's.
        doc.mark_identification_body("Tool", plain(GREEN));
        all(&shown(&doc, &state, "Plate"), 2, Some(GREEN));
        doc.mark_identification_body("Tool", None);
        // The other way round: the target's component, marked before the join.
        doc.mark_identification_component(tool, None);
        doc.marker = Some(3);
        doc.mark_identification_component(plate, plain(BLUE));
        doc.marker = None;
        let faces = shown(&doc, &state, "Plate");
        all(&faces, 2, None);
        all(&faces, 1, Some(BLUE));
        // Marked as it is now, all of it is blue.
        doc.mark_identification_component(plate, plain(BLUE));
        assert_eq!(doc.identification_marks(state.body("Plate").unwrap()), IdentificationMarks { body: plain(BLUE), faces: vec![] });
        // Uniform hides the choices below it, but not on what was joined to it later.
        doc.mark_identification_body("Tool", plain(RED));
        doc.mark_identification_component(plate, Some(Tint { color: BLUE, uniform: true }));
        assert!(doc.identification_marks(state.body("Plate").unwrap()).faces.is_empty());
        doc.marker = Some(3);
        doc.mark_identification_component(plate, Some(Tint { color: BLUE, uniform: true }));
        doc.marker = None;
        all(&shown(&doc, &state, "Plate"), 2, Some(RED));
        assert!(!doc.mark_identification_component(999, plain(RED)));
    }

    #[test]
    fn colours_stay_through_a_later_cut_saving_and_another_size() {
        // The slot parts the tool's top and two of its sides in two.
        let slot = serde_json::json!({"id": 5, "name": "Slot", "type": "box", "corner": ["15", "-1", "12"], "length": "2", "width": "40",
            "height": "10", "operation": "cut"});
        let mut doc = plate_and_tool(vec![]);
        doc.mark_identification_body("Tool", plain(RED));
        doc.features.extend([combine("Plate", "Tool", "join"), slot].map(|f| serde_json::from_value(f).unwrap()));
        doc.next_id = 6;
        let doc = Document::from_json(&doc.to_json()).unwrap();
        let model = built(&doc);
        let faces = shown(&doc, &model.state(), "Plate");
        assert!(faces[&2].len() > 5, "the slot splits the tool's faces: {faces:?}");
        all(&faces, 2, Some(RED));
        all(&faces, 1, None);
        all(&faces, 5, None);

        // Saved with its model, as a design file is, and opened again.
        let open = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(open.identification, doc.identification);
        let mut kept = crate::Model::adopt(&open, &model.saved(&doc).unwrap()).unwrap();
        assert!(!kept.lacks_taken_faces());
        assert_eq!(shown(&open, &kept.state(), "Plate"), faces);
        // The slot is evaluated anew over the saved Combine.
        let mut wider = open.clone();
        let mut slot = serde_json::to_value(wider.feature(5).unwrap()).unwrap();
        slot["length"] = "3".into();
        *wider.feature_mut(5).unwrap() = serde_json::from_value(slot).unwrap();
        kept.evaluate(&wider);
        assert_eq!(shown(&wider, &kept.state(), "Plate"), faces);
        // The tool gets another size, everything after it with it.
        let mut taller = serde_json::to_value(wider.feature(2).unwrap()).unwrap();
        taller["height"] = "14".into();
        *wider.feature_mut(2).unwrap() = serde_json::from_value(taller).unwrap();
        kept.evaluate(&wider);
        assert_eq!(shown(&wider, &kept.state(), "Plate"), faces);
    }

    #[test]
    fn a_design_marked_before_marks_had_a_reach_looks_as_it_did() {
        let mut doc = plate_and_tool(vec![combine("Plate", "Tool", "join")]);
        doc.mark_identification_body("Plate", plain(BLUE));
        doc.identification.features.insert(2, RED);
        let mut old: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        let section = old["identification"].as_object_mut().unwrap();
        assert!(section.remove("body_reach").is_some());
        let mut open = Document::from_json(&old.to_string()).unwrap();
        let model = built(&open);
        let faces = shown(&open, &model.state(), "Plate");
        all(&faces, 1, Some(BLUE));
        all(&faces, 2, Some(RED));
        open.identification.features.clear();
        assert_eq!(open.identification_marks(model.state().body("Plate").unwrap()), IdentificationMarks { body: plain(BLUE), faces: vec![] });
        // What is joined to it from now on keeps its own look.
        let join = serde_json::json!({"id": 100, "name": "Late", "type": "combine", "target": "Plate", "tools": ["Late tool"], "operation": "join"});
        open.features.push(serde_json::from_value(block(101, "Late tool", ["30", "10", "5"], ["5", "10", "10"])).unwrap());
        open.features.push(serde_json::from_value(join).unwrap());
        let faces = shown(&open, &built(&open).state(), "Plate");
        all(&faces, 101, None);
        all(&faces, 1, Some(BLUE));
    }

    #[test]
    fn a_model_kept_without_the_bodies_of_its_faces_shows_the_old_colours_until_computed() {
        fn forget(record: &mut serde_json::Value) {
            match record {
                serde_json::Value::Object(map) => {
                    for key in ["taken", "exact", "taken_face_records"] {
                        map.remove(key);
                    }
                    map.values_mut().for_each(forget);
                }
                serde_json::Value::Array(all) => all.iter_mut().for_each(forget),
                _ => {}
            }
        }
        let mut doc = plate_and_tool(vec![combine("Plate", "Tool", "join")]);
        doc.mark_identification_body("Tool", plain(RED));
        let mut saved = built(&doc).saved(&doc).unwrap();
        forget(&mut saved.records);
        let model = crate::Model::adopt(&doc, &saved).unwrap();
        assert!(model.lacks_taken_faces());
        assert!(doc.identification_marks(model.state().body("Plate").unwrap()).is_empty());
        assert_eq!(doc.combine_marks_nothing(&model, &model.state(), 4), Some(UnmarkedCombine::NotRecorded));
        // Saved again, it still says so.
        assert!(crate::Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap().lacks_taken_faces());
        // Compute All.
        let model = built(&doc);
        assert!(!model.lacks_taken_faces());
        assert_eq!(doc.combine_marks_nothing(&model, &model.state(), 4), None);
        all(&shown(&doc, &model.state(), "Plate"), 2, Some(RED));
    }

    #[test]
    fn a_combine_s_colour_goes_to_the_faces_its_tools_brought() {
        for operation in ["join", "cut", "intersect"] {
            let mut doc = plate_and_tool(vec![combine("Plate", "Tool", operation)]);
            let model = built(&doc);
            let state = model.state();
            assert_eq!(doc.combine_marks_nothing(&model, &state, 4), None);
            doc.identification.features.insert(4, RED);
            let faces = shown(&doc, &state, "Plate");
            assert_eq!(faces[&2].len(), 5);
            all(&faces, 2, Some(RED));
            all(&faces, 1, None);
            assert!(doc.identification_marks(state.body("Apart").unwrap()).is_empty());
            // It is the later choice: the tool's own shows again without it.
            doc.identification.features.insert(2, GREEN);
            all(&shown(&doc, &state, "Plate"), 2, Some(RED));
            doc.identification.features.remove(&4);
            all(&shown(&doc, &state, "Plate"), 2, Some(GREEN));
        }
        // A tool wholly inside the plate leaves nothing to colour.
        let mut inside = plate_and_tool(vec![combine("Plate", "Tool", "join")]);
        *inside.feature_mut(2).unwrap() = serde_json::from_value(block(2, "Tool", ["10", "10", "2"], ["12", "10", "5"])).unwrap();
        let model = built(&inside);
        assert_eq!(inside.combine_marks_nothing(&model, &model.state(), 4), Some(UnmarkedCombine::NoToolFace));
        assert_eq!(inside.combine_marks_nothing(&model, &model.state(), 1), None);
        inside.marker = Some(3);
        assert_eq!(inside.combine_marks_nothing(&model, &model.state(), 4), Some(UnmarkedCombine::NotBuilt));
    }

    #[test]
    fn a_fillet_or_chamfer_takes_the_colour_both_its_faces_have() {
        let fillet = |edge: [f64; 3]| serde_json::json!({"id": 5, "name": "Round", "type": "fillet", "edges": [edge], "radius": "2"});
        let chamfer = serde_json::json!({"id": 5, "name": "Bevel", "type": "chamfer", "edges": [[20.0, 0.0, 10.0]], "distance": "2"});
        for blend in [fillet([20.0, 0.0, 10.0]), chamfer] {
            let mut doc = plate_and_tool(vec![blend]);
            let model = built(&doc);
            let state = model.state();
            doc.identification.features.insert(1, RED);
            let faces = shown(&doc, &state, "Plate");
            assert_eq!(faces[&5].len(), 1);
            all(&faces, 5, Some(RED));
            doc.identification.features.insert(5, GREEN);
            let faces = shown(&doc, &state, "Plate");
            all(&faces, 5, Some(GREEN));
            all(&faces, 1, Some(RED));
        }
        // On the edge a tool meets the plate at, the two faces differ: nothing is guessed. Between
        // two of the tool's faces it is the tool's.
        for (edge, both) in [([16.0, 10.0, 10.0], false), ([16.0, 10.0, 15.0], true)] {
            let mut doc = plate_and_tool(vec![combine("Plate", "Tool", "join"), fillet(edge)]);
            let model = built(&doc);
            let state = model.state();
            let color = both.then_some(RED);
            doc.identification.features.insert(2, RED);
            all(&shown(&doc, &state, "Plate"), 5, color);
            doc.identification.features.clear();
            doc.mark_identification_body("Tool", plain(RED));
            all(&shown(&doc, &state, "Plate"), 5, color);
            doc.mark_identification_body("Tool", None);
            doc.identification.features.insert(4, RED);
            all(&shown(&doc, &state, "Plate"), 5, color);
        }
    }

    #[test]
    fn pattern_copies_keep_the_colour_of_what_they_copy() {
        let along_y = serde_json::json!({"type": "rectangular", "dir1": [0.0, 1.0, 0.0], "count1": "2", "spacing1": "50"});
        let bodies = serde_json::json!({"id": 5, "name": "Row", "type": "pattern", "features": [], "bodies": ["Plate"], "pattern": along_y});
        // The plate alone, by its feature.
        let mut doc = plate_and_tool(vec![bodies.clone()]);
        let model = built(&doc);
        let state = model.state();
        let copy = state.bodies.iter().find(|b| b.feature == 5).unwrap().name.clone();
        doc.identification.features.insert(1, RED);
        let faces = shown(&doc, &state, &copy);
        assert_eq!(faces[&1].len(), 6);
        all(&faces, 1, Some(RED));
        doc.identification.features.insert(5, GREEN);
        all(&shown(&doc, &state, &copy), 1, Some(GREEN));
        all(&shown(&doc, &state, "Plate"), 1, Some(RED));
        doc.identification.features.remove(&5);
        all(&shown(&doc, &state, &copy), 1, Some(RED));

        // What a Combine brought stays with the copy, however it was marked, a mark of the copy goes
        // before it.
        let mut doc = plate_and_tool(vec![combine("Plate", "Tool", "join"), bodies]);
        let model = built(&doc);
        let state = model.state();
        let copy = state.bodies.iter().find(|b| b.feature == 5).unwrap().name.clone();
        doc.mark_identification_body("Tool", plain(RED));
        for body in ["Plate", copy.as_str()] {
            let faces = shown(&doc, &state, body);
            assert_eq!(faces[&2].len(), 5);
            all(&faces, 2, Some(RED));
            all(&faces, 1, None);
        }
        doc.mark_identification_body(&copy, plain(BLUE));
        assert_eq!(doc.identification_marks(state.body(&copy).unwrap()), IdentificationMarks { body: plain(BLUE), faces: vec![] });
        doc.mark_identification_body(&copy, None);
        all(&shown(&doc, &state, &copy), 2, Some(RED));
        doc.mark_identification_body("Tool", None);
        doc.identification.features.insert(4, GREEN);
        all(&shown(&doc, &state, &copy), 2, Some(GREEN));

        // A pattern of features: the pegs on the plate keep their feature's colour.
        let peg = serde_json::json!({"id": 6, "name": "Peg", "type": "box", "corner": ["2", "2", "10"], "length": "3", "width": "3",
            "height": "4", "operation": "join"});
        let pegs = serde_json::json!({"id": 7, "name": "Pegs", "type": "pattern", "features": [6], "pattern": {"type": "rectangular",
            "dir1": [0.0, 1.0, 0.0], "count1": "3", "spacing1": "10"}});
        let mut doc = plate_and_tool(vec![peg, pegs]);
        let model = built(&doc);
        let state = model.state();
        doc.identification.features.insert(6, RED);
        let faces = shown(&doc, &state, "Plate");
        assert_eq!(faces[&6].len(), 15);
        all(&faces, 6, Some(RED));
        doc.identification.features.insert(7, GREEN);
        let faces = shown(&doc, &state, "Plate");
        assert_eq!(faces[&6].iter().filter(|c| **c == Some(GREEN)).count(), 10);
        doc.identification.features.remove(&7);
        all(&shown(&doc, &state, "Plate"), 6, Some(RED));

        // A pattern of a Combine with its tool: every copy of the tool is red with the Combine or the tool.
        let copies = serde_json::json!({"id": 5, "name": "Cuts", "type": "pattern", "features": [2, 4], "pattern": {"type": "rectangular",
            "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "15"}});
        for operation in ["join", "cut"] {
            let mut doc = plate_and_tool(vec![combine("Plate", "Tool", operation), copies.clone()]);
            let model = built(&doc);
            let state = model.state();
            let count = shown(&doc, &state, "Plate")[&2].len();
            assert_eq!(count, 10);
            doc.mark_identification_body("Tool", plain(RED));
            all(&shown(&doc, &state, "Plate"), 2, Some(RED));
            doc.mark_identification_body("Tool", None);
            doc.identification.features.insert(4, RED);
            all(&shown(&doc, &state, "Plate"), 2, Some(RED));
            all(&shown(&doc, &state, "Plate"), 1, None);
            // The pattern's own colour is its copies'.
            doc.identification.features.insert(5, GREEN);
            let faces = shown(&doc, &state, "Plate");
            assert_eq!(faces[&2].iter().filter(|c| **c == Some(GREEN)).count(), 5);
            doc.identification.features.clear();
            doc.identification.features.insert(1, BLUE);
            all(&shown(&doc, &state, "Plate"), 1, Some(BLUE));
            // A feature after it, and the model a file keeps, say the same.
            let round = serde_json::json!({"id": 6, "name": "Round", "type": "fillet", "edges": [[20.0, 0.0, 10.0]], "radius": "2"});
            doc.features.push(serde_json::from_value(round).unwrap());
            doc.identification.features.insert(4, RED);
            doc.next_id = 7;
            let doc = Document::from_json(&doc.to_json()).unwrap();
            let model = built(&doc);
            let faces = shown(&doc, &model.state(), "Plate");
            assert_eq!((faces[&2].len(), faces[&6].len()), (10, 1));
            all(&faces, 2, Some(RED));
            all(&faces, 1, Some(BLUE));
            all(&faces, 6, Some(BLUE));
            let kept = crate::Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
            assert_eq!(shown(&doc, &kept.state(), "Plate"), faces);
        }
    }

    #[test]
    fn a_kept_tool_named_by_its_feature_takes_its_colour_along_when_renamed() {
        for tools in [serde_json::json!({"tools": [], "tool_features": [2]}), serde_json::json!({"tools": ["Tool"]})] {
            let mut join = combine("Plate", "Tool", "join");
            join["keep_tools"] = true.into();
            join.as_object_mut().unwrap().extend(tools.as_object().unwrap().clone());
            let mut doc = plate_and_tool(vec![join]);
            doc.mark_identification_body("Tool", plain(RED));
            let mut model = built(&doc);
            let faces = shown(&doc, &model.state(), "Plate");
            all(&faces, 2, Some(RED));
            doc.rename_body_keys("Tool", "Pin");
            doc.feature_mut(2).unwrap().body_names = vec!["Pin".into()];
            if let FeatureKind::Combine { tools, .. } = &mut doc.feature_mut(4).unwrap().kind {
                tools.iter_mut().for_each(|tool| *tool = "Pin".into());
            }
            assert!(model.rename_body(&doc, "Tool", "Pin"), "the model follows the name alone");
            assert!(doc.identification_body("Pin").is_some());
            assert_eq!(shown(&doc, &model.state(), "Plate"), faces, "before the next recompute");
            assert_eq!(shown(&doc, &built(&doc).state(), "Plate"), faces, "and after it");
        }
    }

    #[test]
    fn copies_of_a_kept_tool_changed_since_keep_the_faces_it_had() {
        // The tool is cut between its Combine and the pattern of that: the copies are of the whole one.
        let mut join = combine("Plate", "Tool", "join");
        join["keep_tools"] = true.into();
        let cut = serde_json::json!({"id": 5, "name": "Notch", "type": "box", "corner": ["9", "9", "4"], "length": "4", "width": "12",
            "height": "12", "operation": "cut", "participants": ["Tool"]});
        let copies = serde_json::json!({"id": 6, "name": "Copies", "type": "pattern", "features": [4], "pattern": {"type": "rectangular",
            "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "15"}});
        let mut doc = plate_and_tool(vec![join, cut, copies]);
        doc.identification.features.insert(5, GREEN);
        let model = built(&doc);
        let state = model.state();
        assert_eq!(shown(&doc, &state, "Tool")[&5].len(), 1, "the notch is the tool's");
        let faces = shown(&doc, &state, "Plate");
        assert!(!faces.contains_key(&5), "no face of the plate comes from the notch: {faces:?}");
        assert_eq!(faces[&2].len(), 10);
        all(&faces, 2, None);
        doc.mark_identification_body("Tool", plain(RED));
        let faces = shown(&doc, &state, "Plate");
        all(&faces, 2, Some(RED));
        all(&faces, 1, None);
        let kept = crate::Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
        assert_eq!(shown(&doc, &kept.state(), "Plate"), faces);
    }

    #[test]
    fn a_blend_on_one_of_two_copies_goes_with_the_faces_beside_it() {
        // Two copies of the tool, marked apart and joined to the plate: the faces of both have one
        // name but for the copy.
        let row = serde_json::json!({"id": 5, "name": "Row", "type": "pattern", "features": [], "bodies": ["Tool"], "pattern": {"type":
            "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "3", "spacing1": "13"}});
        let mut doc = plate_and_tool(vec![row]);
        doc.features.iter_mut().find(|f| f.id == 2).unwrap().kind =
            serde_json::from_value::<crate::Feature>(block(2, "Tool", ["1", "10", "5"], ["12", "10", "10"])).unwrap().kind;
        let copies: Vec<String> = built(&doc).state().bodies.iter().filter(|b| b.feature == 5).map(|b| b.name.clone()).collect();
        assert_eq!(copies.len(), 2);
        let marks = [("Tool", RED), (&copies[0], GREEN), (&copies[1], BLUE)];
        for (body, color) in marks {
            doc.mark_identification_body(body, plain(color));
        }
        let join = serde_json::json!({"id": 6, "name": "Join", "type": "combine", "target": "Plate", "tools": ["Tool", copies[0], copies[1]], "operation": "join"});
        doc.features.push(serde_json::from_value(join).unwrap());
        // The front top edge of each in turn.
        for (at, (_, color)) in marks.into_iter().enumerate() {
            let mut doc = doc.clone();
            let round =
                serde_json::json!({"id": 7, "name": "Round", "type": "fillet", "edges": [[7.0 + 13.0 * at as f64, 10.0, 15.0]], "radius": "2"});
            doc.features.push(serde_json::from_value(round).unwrap());
            doc.next_id = 8;
            let model = built(&doc);
            let faces = shown(&doc, &model.state(), "Plate");
            assert_eq!(faces[&7].len(), 1);
            all(&faces, 7, Some(color));
            let kept = crate::Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
            assert_eq!(shown(&doc, &kept.state(), "Plate"), faces);
        }
    }

    #[test]
    fn copies_of_a_combine_right_after_its_tool_keep_its_colours() {
        let plate = block(1, "Plate", ["0", "0", "0"], ["40", "30", "10"]);
        let tool = block(2, "Tool", ["5", "10", "5"], ["12", "10", "10"]);
        let pin = block(3, "Pin", ["8", "12", "12"], ["4", "4", "8"]);
        let pinned = combine("Tool", "Pin", "join");
        let boss = serde_json::json!({"name": "Boss", "type": "box", "corner": ["8", "12", "12"], "length": "4", "width": "4", "height": "8",
            "operation": "join", "participants": ["Tool"]});
        let round = serde_json::json!({"name": "Round", "type": "fillet", "edges": [[11.0, 10.0, 15.0]], "radius": "2"});
        // What the step right before the Combine made of the tool, with the faces each feature made on one copy.
        for (what, steps, own) in [
            ("made", vec![], vec![(2, 5)]),
            ("joined", vec![&pin, &pinned], vec![(2, 5), (3, 5)]),
            ("changed", vec![&boss], vec![(2, 5), (3, 5)]),
            ("rounded", vec![&round], vec![(2, 5), (3, 1)]),
        ] {
            for operation in ["join", "cut"] {
                // The pin and the round are out of the plate, and no cut shows them.
                if operation == "cut" && what != "made" {
                    continue;
                }
                let mut steps: Vec<_> = [&plate, &tool].into_iter().chain(steps.iter().copied()).cloned().collect();
                steps.push(combine("Plate", "Tool", operation));
                let at = steps.len();
                steps.push(serde_json::json!({"name": "Copies", "type": "pattern", "features": [at], "pattern": {"type": "rectangular",
                    "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "18"}}));
                steps.iter_mut().zip(1..).for_each(|(step, id)| step["id"] = id.into());
                let features = serde_json::from_value(steps.into()).unwrap();
                let doc = Document { next_id: at as u64 + 2, features, ..Document::default() };
                let mut doc = Document::from_json(&doc.to_json()).unwrap();
                let model = built(&doc);
                let state = model.state();
                // Marked before the pin was joined to it, the tool keeps the pin's own colour.
                doc.marker = Some(2);
                doc.mark_identification_body("Tool", plain(RED));
                doc.marker = None;
                doc.mark_identification_body("Pin", plain(GREEN));
                let faces = shown(&doc, &state, "Plate");
                all(&faces, 1, None);
                for (feature, count) in &own {
                    assert_eq!(faces[feature].len(), count * 2, "{what}, {operation}: {faces:?}");
                    all(&faces, *feature, Some(if what == "joined" && *feature == 3 { GREEN } else { RED }));
                }
                assert_eq!(faces.len(), own.len() + 1, "{what}, {operation}: {faces:?}");
                // So do the file's own model and one computed again after it.
                let open = Document::from_json(&doc.to_json()).unwrap();
                let mut kept = crate::Model::adopt(&open, &model.saved(&doc).unwrap()).unwrap();
                assert_eq!(shown(&open, &kept.state(), "Plate"), faces, "{what}, {operation}");
                let mut wider = open.clone();
                let mut copies = serde_json::to_value(wider.feature(at as u64 + 1).unwrap()).unwrap();
                copies["pattern"]["spacing1"] = "19".into();
                *wider.feature_mut(at as u64 + 1).unwrap() = serde_json::from_value(copies).unwrap();
                kept.evaluate(&wider);
                assert_eq!(shown(&wider, &kept.state(), "Plate"), faces, "{what}, {operation}");
                // The Combine's colour goes to all its tool brought, the pattern's to its copies.
                doc.mark_identification_body("Tool", None);
                doc.mark_identification_body("Pin", None);
                doc.identification.features.insert(at as u64, BLUE);
                doc.identification.features.insert(at as u64 + 1, GREEN);
                let faces = shown(&doc, &state, "Plate");
                all(&faces, 1, None);
                for (feature, count) in &own {
                    for color in [BLUE, GREEN] {
                        assert_eq!(faces[feature].iter().filter(|c| **c == Some(color)).count(), *count, "{what}, {operation}: {faces:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_placed_tool_and_its_copies_keep_its_colour() {
        // The tool is a further placement of a part, 4 mm beside the first one.
        let mut doc = plate_and_tool(vec![]);
        let part = doc.add_component(Some("Part"), 0).unwrap();
        doc.feature_mut(2).unwrap().component = part;
        let beside = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-4.0, 0.0, 0.0, 1.0]];
        doc.add_occurrence(part, 0, beside).unwrap();
        let model = built(&doc);
        let world = crate::eval::world_state(&doc, &model.state()).unwrap();
        let placed = world.bodies.iter().find(|b| b.name != "Tool" && b.definition_name() == "Tool").unwrap().name.clone();
        let copies = serde_json::json!({"id": 5, "name": "Copies", "type": "pattern", "features": [4], "pattern": {"type": "rectangular",
            "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "15"}});
        for operation in ["join", "cut"] {
            for copied in [false, true] {
                let mut doc = doc.clone();
                let mut combine = combine("Plate", &placed, operation);
                combine["keep_tools"] = true.into();
                doc.features.push(serde_json::from_value(combine).unwrap());
                if copied {
                    doc.features.push(serde_json::from_value(copies.clone()).unwrap());
                }
                doc.next_id = 6;
                let model = built(&doc);
                let state = model.state();
                let count = if copied { 10 } else { 5 };
                let marks = |doc: &mut Document, by: usize, color: Option<Tint>| match by {
                    0 => doc.mark_identification_body("Tool", color),
                    1 => assert!(doc.mark_identification_component(part, color)),
                    _ => {
                        doc.identification.features.remove(&4);
                        doc.identification.features.extend(color.map(|tint| (4, tint.color)));
                    }
                };
                for by in 0..3 {
                    marks(&mut doc, by, plain(RED));
                    let faces = shown(&doc, &state, "Plate");
                    assert_eq!((faces.len(), faces[&2].len()), (2, count), "{operation}: {faces:?}");
                    all(&faces, 2, Some(RED));
                    all(&faces, 1, None);
                    let kept = crate::Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap();
                    assert_eq!(shown(&doc, &kept.state(), "Plate"), faces, "{operation}");
                    marks(&mut doc, by, None);
                }
                // The names a design can hold stay as they were.
                let names = crate::naming::names(state.body("Plate").unwrap());
                assert!(names.info.iter().all(|info| !info.verified), "{:?}", names.faces);
            }
        }
    }

    #[test]
    fn marks_are_the_colours_someone_set_and_never_the_palette() {
        use cad_values::Vec3;

        let mut doc = Document::default();
        let assembly = doc.add_component(Some("Assembly"), 0).unwrap();
        let part = doc.add_component(Some("Part"), assembly).unwrap();
        let mut body = ModelBody::new("Body".into(), solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1., 1., 1.)).unwrap(), 1);
        body.component = part;
        body.names = crate::naming::NameCell::known((0..body.body.face_count()).map(|i| format!("F1:face:{i}")).collect::<Vec<_>>().into());
        let automatic = Tint { color: doc.component_identification_color(part), uniform: false };
        assert!(doc.identification_marks(&body).is_empty());
        assert_eq!(doc.identification_tint(&body), automatic);

        // A component's colour covers its own bodies only, unless it was set for an assembly.
        let (red, green, blue, grey) = ([224, 32, 64], [0, 200, 0], [0, 0, 200], [90, 90, 90]);
        let component = |doc: &mut Document, id, color| doc.components.iter_mut().find(|c| c.id == id).unwrap().identification_color = color;
        component(&mut doc, assembly, Some(green));
        assert_eq!(doc.identification_marks(&body).body, None);
        doc.identification.assemblies.insert(assembly, false);
        assert_eq!(doc.identification_marks(&body).body, plain(green));
        component(&mut doc, part, Some(blue));
        assert_eq!(doc.identification_marks(&body).body, plain(blue));
        doc.identification.bodies.insert("Body".into(), Tint { color: red, uniform: false });
        assert_eq!(doc.identification_marks(&body), IdentificationMarks { body: plain(red), faces: Vec::new() });

        // The root's comes last, and a uniform one covers all of them, the faces of a feature too.
        doc.identification.features.insert(1, grey);
        doc.identification.root = plain(grey);
        let marks = doc.identification_marks(&body);
        assert_eq!((marks.body, marks.faces.len()), (plain(red), 6));
        doc.identification.root = Some(Tint { color: grey, uniform: true });
        assert_eq!(doc.identification_marks(&body), IdentificationMarks { body: doc.identification.root, faces: Vec::new() });
        assert_eq!(doc.identification_tint(&body), doc.identification.root.unwrap());

        // Cleared one by one, nothing is left and the body has its automatic colour again.
        doc.identification = IdentificationColors { root: plain(grey), ..Default::default() };
        component(&mut doc, assembly, None);
        component(&mut doc, part, None);
        assert_eq!(doc.identification_marks(&body).body, plain(grey));
        doc.identification.root = None;
        assert!(doc.identification_marks(&body).is_empty());
        assert_eq!(doc.identification_tint(&body), automatic);
    }

    #[test]
    fn refused_component_removal_keeps_its_uniform_colour() {
        let mut doc = Document::default();
        let source = doc.add_component(Some("Source"), 0).unwrap();
        doc.components[0].identification_color = Some([70, 80, 90]);
        doc.identification.assemblies.insert(source, true);
        let sphere = crate::FeatureKind::Sphere {
            center: crate::point_expr(cad_values::Vec3::ZERO),
            radius: "5".into(),
            operation: crate::Operation::NewBody,
        };
        let ball = doc.add_feature_in(sphere, None, source).unwrap();
        doc.feature_mut(ball).unwrap().body_names = vec!["Ball".into()];
        let transfer = crate::FeatureKind::BodyTransfer { bodies: vec!["Ball".into()], from: source, to: 0, transform: crate::IDENTITY };
        let moved = doc.add_feature(transfer, None).unwrap();
        let before = doc.to_json();
        assert!(doc.remove_component_tree(source).is_err());
        assert_eq!(doc.to_json(), before);
        doc.delete_feature(moved).unwrap();
        doc.remove_component_tree(source).unwrap();
        assert!(!doc.identification.assemblies.contains_key(&source));
    }

    #[test]
    fn old_components_default_to_stable_colors_and_overrides_round_trip() {
        let mut doc = Document::default();
        let id = doc.add_component(Some("Part"), 0).unwrap();
        let automatic = doc.component_identification_color(id);
        let mut legacy: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        legacy["components"][0].as_object_mut().unwrap().remove("identification_color");
        if let Some(pending) = legacy.get_mut("format_pending").and_then(|v| v.as_array_mut()) {
            pending.retain(|name| name != "component-identification-colors");
        }
        let restored = Document::from_json(&legacy.to_string()).unwrap();
        assert_eq!(restored.component_identification_color(id), automatic);
        assert_eq!(restored.components[0].identification_color, None);
        let override_color = next_color(automatic);
        assert_ne!(override_color, automatic);
        doc.components[0].identification_color = Some(override_color);
        doc.components[0].name = "Renamed".into();
        let saved = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(saved.component_identification_color(id), override_color);
        assert_eq!(saved.components[0].identification_color, Some(override_color));
    }

    #[test]
    fn creation_order_wraps_and_survives_deletion_reordering_and_reopening() {
        let mut doc = Document::default();
        let mut ids = Vec::new();
        for index in 0..25 {
            // IDs also belong to occurrences, so their numeric values are not colour indices.
            let id = doc.add_component(None, 0).unwrap();
            assert_eq!(doc.component_identification_color(id), PALETTE[index % PALETTE.len()]);
            ids.push(id);
        }
        let retained = ids[1];
        doc.components.retain(|c| c.id != ids[0]);
        doc.occurrences.retain(|o| o.component != ids[0]);
        doc.components.reverse();
        let mut restored = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(restored.component_identification_color(retained), PALETTE[1]);
        let next = restored.add_component(None, 0).unwrap();
        assert_eq!(restored.component_identification_color(next), PALETTE[1]);
        assert_eq!(restored.next_component_color_index, 26);
    }

    #[test]
    fn legacy_order_and_overrides_are_preserved_and_stale_counters_repaired() {
        let mut doc = Document::default();
        let first = doc.add_component(None, 0).unwrap();
        let second = doc.add_component(None, first).unwrap();
        doc.components[1].identification_color = Some([1, 2, 3]);
        let mut json: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        json.as_object_mut().unwrap().remove("next_component_color_index");
        for component in json["components"].as_array_mut().unwrap() {
            component.as_object_mut().unwrap().remove("identification_color_index");
        }
        if let Some(pending) = json.get_mut("format_pending").and_then(|v| v.as_array_mut()) {
            pending.retain(|name| name != "sequential-component-colors");
        }
        let mut restored = Document::from_json(&json.to_string()).unwrap();
        assert_eq!(restored.components[0].identification_color_index, Some(0));
        assert_eq!(restored.components[1].identification_color_index, Some(1));
        assert_eq!(restored.component_identification_color(first), PALETTE[0]);
        assert_eq!(restored.component_identification_color(second), [1, 2, 3]);
        let third = restored.add_component(None, 0).unwrap();
        assert_eq!(restored.component_identification_color(third), PALETTE[2]);
        restored.next_component_color_index = 0;
        let mut repaired = Document::from_json(&restored.to_json()).unwrap();
        let fourth = repaired.add_component(None, 0).unwrap();
        assert_eq!(repaired.component_identification_color(fourth), PALETTE[3]);
        let mut hostile: serde_json::Value = serde_json::from_str(&repaired.to_json()).unwrap();
        hostile["components"][0]["identification_color_index"] = u64::MAX.into();
        assert!(Document::from_json(&hostile.to_string()).is_err());
    }

    #[test]
    fn cycling_visits_every_palette_color_and_wraps() {
        let original = automatic_color(123);
        let mut seen = std::collections::BTreeSet::new();
        let mut color = original;
        for _ in 0..PALETTE.len() {
            assert!(seen.insert(color));
            color = next_color(color);
        }
        assert_eq!(color, original);
        assert_eq!(automatic_color(0), PALETTE[0]);
        assert_eq!(automatic_color(1), PALETTE[1]);
        assert_eq!(automatic_color(24), PALETTE[0]);
    }
}

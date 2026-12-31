//! Additional Forms stay staged until Finish; editor Cancel never mutates the document.
use super::*;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    pub definition: Arc<crate::doc::forms::Definition>,
    /// Imported subdivision level. Older staged records inherit the active level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<usize>,
}
impl Part {
    pub(super) fn valid_name(name: &str) -> bool {
        !name.is_empty() && name.len() <= 256 && !name.contains('\0')
    }
}
impl Form {
    pub fn from_import(definitions: Vec<(String, crate::doc::forms::Definition, usize)>) -> Result<Self> {
        if definitions.is_empty() || definitions.len() > 16 {
            return Err(error("import 1..16 Forms at a time"));
        }
        let mut definitions = definitions.into_iter();
        let (_, definition, levels) = definitions.next().ok_or_else(|| error("no imported Form"))?;
        let levels = definition.cage.preview_level(levels).map_err(error)?;
        let mut form = Self::from_definition(definition, levels, None)?;
        for (name, definition, levels) in definitions {
            if !Part::valid_name(&name) {
                return Err(error("invalid imported Form object name"));
            }
            if levels > solidcraft_feature_forms::MAX_LEVELS {
                return Err(error("invalid imported Form subdivision level"));
            }
            let id = form.next_part;
            form.next_part += 1;
            form.parts.insert(id, Part { name, definition: Arc::new(definition), levels: Some(levels) });
        }
        Ok(form)
    }
    pub fn replace_import(&mut self, mut next: Self) {
        let parts = std::mem::take(&mut next.parts);
        let next_part = next.next_part;
        self.replace_primitive(next);
        self.parts = parts;
        self.next_part = next_part;
    }
    pub fn adopt_pipe(&mut self, mut definition: crate::doc::forms::Definition) -> Result<()> {
        if self.repair.is_some() || definition.pipe.is_none() || !self.parts.is_empty() || !self.consumed.is_empty() {
            return Err(error("finish staged Forms before adopting a pipe source"));
        }
        // A pipe on another path, or a sweep along another path, replaces the Form; regenerating
        // one keeps its frozen points or is refused. A loft keeps its path only with every section.
        let check = self.pipe.as_ref().zip(definition.pipe.as_ref()).is_some_and(|(a, b)| a.same_sources(b));
        // Freeze stops a pipe from following its path, also one regenerated in place.
        if check
            && !self.frozen.is_empty()
            && let Some(pipe) = &mut definition.pipe
        {
            pipe.follow_path = false;
        }
        self.adopt_definition(definition, true, check)
    }
    pub fn adopt_profile(&mut self, definition: crate::doc::forms::Definition) -> Result<()> {
        if !self.parts.is_empty() || !self.consumed.is_empty() {
            return Err(error("finish the staged Forms before creating a Form Surface"));
        }
        // Reattaching the support moves the points with it. A Surface on another face replaces the Form.
        let same = self.profile.as_ref().zip(definition.profile.as_ref()).is_some_and(|(a, b)| a.source.same_face(&b.source));
        let check = same && self.repair.is_none();
        self.adopt_definition(definition, true, check)
    }
    /// Keep the authored guide positions, including any sculpt, as subdivision
    /// controls. The new surface no longer interpolates the solid's fixed rim.
    pub(crate) fn detach_surface(&mut self) -> Result<()> {
        let mut definition = self.definition();
        if definition.profile.take().is_none() {
            return Err(error("select a Form Surface before detaching its guide grid"));
        }
        // The cage and its frozen points stay as they are; only the surface's rim stops being held.
        self.adopt_definition(definition, true, false)?;
        // Undo brings back the staged operation with the attached surface.
        if let Some(attached) = self.undo.last_mut() {
            Arc::make_mut(attached).finish_operation = Some(self.finish_options.operation.clone());
        }
        // A boolean staged before switching to Surface must not cut the support.
        self.update_finish_options(crate::schema::forms_prototype::FinishOptions { operation: Some("new".into()), tolerance: None, result: None });
        Ok(())
    }
    pub fn consumed_features(&self) -> impl Iterator<Item = u64> + '_ {
        self.consumed.keys().copied()
    }
    pub fn consumes(&self, feature: u64) -> bool {
        self.consumed.contains_key(&feature)
    }
    /// Replace the Form by `definition`. With `check` its frozen points must stay where they are;
    /// otherwise `definition` brings its own: none for a new Form, the current ones when the whole
    /// Form or its support moves.
    pub(super) fn adopt_definition(&mut self, mut definition: crate::doc::forms::Definition, checkpoint: bool, check: bool) -> Result<()> {
        // Edit Face reads the face's net back from the cage by point number: a step that keeps
        // the points (a whole-cage move or scale) keeps the session; one that changes them can't.
        if self.edit_face.is_some() && definition.cage.points.len() != self.cage.points.len() {
            return Err(error("Edit Face keeps the face's control net: move its points (drag, Smooth, Freeze), or Cancel"));
        }
        let levels = definition.cage.preview_level(self.levels).map_err(error)?;
        definition.frozen = self.frozen_for(&definition, check)?;
        let mut candidate = Self::from_definition(definition, levels, self.editing_feature)?;
        candidate.isolated = self.isolated;
        candidate.repair = self.repair.clone();
        if candidate.pipe.as_ref().zip(self.pipe.as_ref()).is_some_and(|(a, b)| a.source == b.source) {
            candidate.pipe_segments = self.pipe_segments.clone();
        }
        if checkpoint {
            self.checkpoint();
        }
        candidate.undo = std::mem::take(&mut self.undo);
        candidate.parts = std::mem::take(&mut self.parts);
        candidate.consumed = std::mem::take(&mut self.consumed);
        candidate.next_part = self.next_part;
        candidate.authoring_component = self.authoring_component;
        candidate.authoring_path = self.authoring_path.clone();
        candidate.finish_options = self.finish_options.clone();
        candidate.finish_revision = self.finish_revision;
        candidate.tool_original = self.tool_original.clone();
        candidate.edit_face = self.edit_face.clone();
        candidate.driven = self.driven.clone();
        candidate.revision = self.revision.wrapping_add(1);
        *self = candidate;
        Ok(())
    }
    pub fn unweld_parts(&mut self, edges: &[[usize; 2]], separate: bool, name: &str, tolerance: f64) -> Result<Option<u64>> {
        if self.parts.len() >= 16 || !Part::valid_name(name) {
            return Err(error("Unweld requires a bounded part count and name"));
        }
        let mut definition = self.definition();
        // Each part keeps the frozen points that land in it; `split_frozen` checks that none moves.
        let [definition, other] = if self.hierarchy.is_some() {
            if !separate || !self.parts.is_empty() || !self.consumed.is_empty() {
                return Err(error("refined Unweld requires two separate Forms and no other staged objects"));
            }
            let mut halves = crate::doc::forms::prepare_refined_unweld(&definition, edges, tolerance)?;
            // The halves keep the source's numbers, each with the controls it still shows.
            let same: BTreeMap<_, _> = (0..self.cage.points.len()).map(|id| (id, id)).collect();
            let [Some(a), Some(b)] = halves.each_ref().map(|half| half.hierarchy.as_ref()) else {
                return Err(error("refined Unweld lost a hierarchy"));
            };
            let cages = [a.evaluate().map_err(error)?, b.evaluate().map_err(error)?];
            let frozen = self.split_frozen([(&cages[0], Some(a), &same), (&cages[1], Some(b), &same)])?;
            for (half, frozen) in halves.iter_mut().zip(frozen) {
                half.frozen = frozen;
            }
            halves
        } else {
            let [(a, in_a), (b, in_b)] = self.cage.split_seam_with_map(edges).map_err(error)?;
            if let Some(pipe) = &mut definition.pipe {
                pipe.follow_path = false;
            }
            if !separate {
                // The two parts in one Form have their seam points in the same places, which no
                // partner search by position can tell apart.
                definition.symmetry = None;
                // Both parts are compact, so their union keeps a's numbers and puts b's after them.
                let offset = a.points.len();
                let in_b = in_b.into_iter().map(|(old, new)| (old, new + offset)).collect();
                let union = a.disjoint_union(&b).map_err(error)?;
                let [first, second] = self.split_frozen([(&union, None, &in_a), (&union, None, &in_b)])?;
                definition.cage = union;
                definition.frozen = first.union(&second).copied().collect();
                self.adopt_definition(definition, true, false)?;
                return Ok(None);
            }
            let [first, second] = self.split_frozen([(&a, None, &in_a), (&b, None, &in_b)])?;
            // Both parts keep the symmetry, or it is off in both: one message is then true of all.
            let (in_first, in_second) = self.symmetry_found_in(&a).zip(self.symmetry_found_in(&b)).unzip();
            let other = crate::doc::forms::Definition { cage: b, frozen: second, symmetry: in_second, ..definition.clone() };
            definition.cage = a;
            definition.frozen = first;
            definition.symmetry = in_first;
            [definition, other]
        };
        let id = self.next_part;
        let next = id.checked_add(1).ok_or_else(|| error("Form part identity budget exceeded"))?;
        self.adopt_definition(definition, true, false)?;
        self.parts.insert(id, Part { name: name.to_owned(), definition: Arc::new(other), levels: None });
        self.next_part = next;
        Ok(Some(id))
    }
    pub fn weld_definition(&mut self, other: &crate::doc::forms::Definition, first: [usize; 2], second: [usize; 2]) -> Result<()> {
        // Weld closes the whole opening of `second`; a match goes only with its own opening.
        if other.matched_opening()?.is_some_and(|ring| !ring.contains(&second[0])) {
            return Err(match_would_be_lost("to weld"));
        }
        // Joining openings keeps this Form's point numbers.
        self.weld_other(other, |cage, other| Ok((cage.weld_openings(other, first, second)?, None, ())))
    }
    /// Weld of another Form within a distance: its rim points at most `distance` mm from rim points
    /// of this Form join them. What it joined.
    pub fn weld_definition_within(
        &mut self,
        other: &crate::doc::forms::Definition,
        distance: f64,
    ) -> Result<solidcraft_feature_forms::topology_tools::WeldCount> {
        self.weld_other(other, |cage, other| cage.weld_rims_within(other, distance).map(|(cage, map, count)| (cage, Some(map), count)))
    }
    /// Joins another Form's cage, brought into this Form's frame, with `join`, which tells where
    /// this Form's points went when it renumbers them, and what else it has to say.
    fn weld_other<T>(
        &mut self,
        other: &crate::doc::forms::Definition,
        join: impl FnOnce(&Cage, &Cage) -> std::result::Result<(Cage, Option<BTreeMap<usize, usize>>, T), solidcraft_feature_forms::SubdivisionError>,
    ) -> Result<T> {
        if self.hierarchy.is_some() || other.hierarchy.is_some() {
            return Err(error("Weld requires standalone base cages without local refinement"));
        }
        if !other.frozen.is_empty() {
            return Err(error("the other Form has frozen points; unfreeze them there first"));
        }
        let mut cage = other.cage.clone();
        other.placement.validate()?;
        for p in &mut cage.points {
            *p = self.placement.local_point(other.placement.point(*p));
        }
        let (cage, map, told) = join(&self.cage, &cage).map_err(error)?;
        // A match holds its opening by point numbers, and a weld by distance can change the
        // opening's points while every number stays.
        if let (Some(matching), Some(map)) = (&self.matching, &map) {
            let ring = |cage: &Cage| solidcraft_feature_forms::matching::opening(cage, matching.config.edge).ok();
            if (0..self.cage.points.len()).any(|id| map.get(&id) != Some(&id)) || ring(&self.cage) != ring(&cage) {
                return Err(error("changing a matched opening's topology requires matching the new opening again"));
            }
        }
        let mut definition = self.definition();
        if let Some(pipe) = &mut definition.pipe {
            pipe.follow_path = false;
        }
        definition.symmetry = self.symmetry_found_in(&cage);
        definition.frozen = self.kept_frozen(&cage, None, definition.symmetry.as_ref(), map.as_ref())?;
        definition.cage = cage;
        self.adopt_definition(definition, true, false)?;
        Ok(told)
    }
    /// The Form's symmetry in a cage that Weld or Unweld made of it: the partners found again by
    /// position, as after every base topology tool. `None` turns symmetry off, which the command's
    /// reply says: the cage does not have it, or it was off already.
    fn symmetry_found_in(&self, cage: &Cage) -> Option<solidcraft_feature_forms::symmetry::Symmetry> {
        let found = self.symmetry.as_ref()?.rederive(cage).ok()?;
        // The points have their partners; the faces and creases have to match as well. Nothing
        // later checks that for a mirror, whose saved record is read by its partners alone.
        found.validate_reflection(cage).ok()?;
        Some(found)
    }
}
/// The refusal of another Form whose matched opening would still be open after it joined.
pub(super) fn match_would_be_lost(purpose: &str) -> EngineError {
    error(format!(
        "the other Form has an opening matched to a support, and that opening would stay open without its match; join the whole matched opening, \
         or select a Form without a match {purpose}"
    ))
}

//! The material a step gives the bodies that come from it ([`crate::Feature::material`],
//! [`crate::BodyOrigin`]). It is looked up, never copied onto the bodies: a changed grade reaches
//! every tube, plate, piece and copy at once, with nothing evaluated again.

use serde::{Deserialize, Serialize};

use crate::document::{BodyCreators, CopyMaterialSources};
use crate::{Document, FeatureKind, PlaneRef};

/// The material a Frame Member or an Endplate Connector gives its bodies.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureMaterial {
    /// A material by name, as `material.assign` names one.
    Named(String),
    /// Each plate has the material of the member it is on.
    Member,
}

impl FeatureMaterial {
    /// The material it names itself.
    pub fn named(&self) -> Option<&str> {
        match self {
            FeatureMaterial::Named(name) => Some(name),
            FeatureMaterial::Member => None,
        }
    }
}

/// Where a body's material comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialSource<'a> {
    /// The body's own entry in [`Document::materials`].
    Own,
    /// The entry of the body it is a copy of.
    Copy(&'a str),
    /// The step it comes from.
    Step(u64),
    /// Its connector (`step`), which follows the member `body`.
    Member { step: u64, body: &'a str },
}

impl Document {
    /// Where `body`'s material comes from; `None` for a body with none, weighed as the default.
    pub fn material_source(&self, body: &str) -> Option<MaterialSource<'_>> {
        self.resolved_material_entry(body, &BodyCreators::search(self)).map(|(source, _)| source)
    }

    /// The material `body` has, or would have, with none of its own, and where that comes from.
    pub fn followed_material(&self, body: &str) -> Option<(MaterialSource<'_>, &str)> {
        self.followed_material_entry(body, &BodyCreators::search(self))
    }

    /// Whether `body` is a copy or comes from a frame or connector: without a material of its own it
    /// follows theirs, so one that is to weigh as the default needs an entry that says so.
    pub fn follows_a_material(&self, body: &str) -> bool {
        self.body_origins.contains_key(body) || self.has_copy_material_lineage(body)
    }

    /// Whether `body`'s own `Default` is to be kept as an entry: without it a frame's or connector's
    /// body has the step's material. One that is not built now (its step suppressed or rolled back)
    /// can't be told from any other body, so every one is kept in a design with such a step; a copy
    /// without its own has its source's, as ever.
    pub fn keeps_default(&self, body: &str) -> bool {
        self.body_origins.contains_key(body)
            || self.features.iter().any(|f| crate::body_origin::gives_origins(&f.kind)) && !self.has_copy_material_lineage(body)
    }

    /// Whether a configuration's `Default` for `body` says it is the default. A copy of a tube or plate
    /// whose step has no material says it for having none of its own, as in every design saved before
    /// steps had one: it has its source's.
    pub(crate) fn default_cell_is_kept(&self, body: &str) -> bool {
        if !self.has_copy_material_lineage(body) {
            return self.keeps_default(body);
        }
        match self.body_origins.get(body) {
            Some(origin) => self.feature(origin.step).is_some_and(|f| f.material.is_some()),
            None => self.copied_from_an_unbuilt_step_with_a_material(body),
        }
    }

    /// Whether `body` is a copy, of a copy or not, of a body no step names, in a design with a frame or
    /// connector that has a material and is not built now: `body` has no origin while it isn't, and
    /// those steps don't keep the names of their bodies as others do.
    fn copied_from_an_unbuilt_step_with_a_material(&self, body: &str) -> bool {
        let built = |id: u64| self.body_origins.values().any(|origin| origin.step == id);
        if !self.features.iter().any(|f| crate::body_origin::gives_origins(&f.kind) && f.material.is_some() && !built(f.id)) {
            return false;
        }
        let gives = |name: &str| !self.features.iter().any(|f| f.body_names.iter().any(|n| n == name));
        let creators = BodyCreators::search(self);
        let mut seen = std::collections::HashSet::new();
        let mut left = vec![body];
        while let Some(name) = left.pop() {
            if !seen.insert(name) {
                continue;
            }
            match creators.copy_material_sources(name) {
                CopyMaterialSources::None if gives(name) => return true,
                CopyMaterialSources::None => {}
                CopyMaterialSources::Single(seed) => left.push(seed),
                CopyMaterialSources::Unanimous(seeds) => left.extend(seeds.iter().map(|seed| seed.0.as_str())),
            }
        }
        false
    }

    /// Gives `body` an entry of its own for the material in force, before the history it has it from
    /// goes.
    pub fn keep_material_in_force(&mut self, body: &str) {
        let Some((source, material)) = self.resolved_material_entry(body, &BodyCreators::search(self)) else { return };
        if source == MaterialSource::Own || material == crate::DEFAULT_MATERIAL {
            return;
        }
        let material = material.to_string();
        if self.material_from_file(body) {
            self.file_materials.insert(body.to_string(), material.clone());
        }
        self.materials.insert(body.to_string(), material);
    }

    /// The material the step `body` comes from gives it. `resolve` finds that of a member's body.
    pub(crate) fn step_material<'a>(
        &'a self,
        body: &str,
        creators: &BodyCreators<'a>,
        resolve: impl FnOnce(&'a str) -> Option<&'a str>,
    ) -> Option<(MaterialSource<'a>, &'a str)> {
        let origin = self.body_origins.get(body)?;
        let f = creators.step(origin.step)?;
        let FeatureMaterial::Member = f.material.as_ref()? else {
            return f.material.as_ref()?.named().map(|name| (MaterialSource::Step(f.id), name));
        };
        let FeatureKind::FrameEndPlate { ends, .. } = &f.kind else { return None };
        let end = ends.get(origin.end?)?;
        let PlaneRef::Face { anchor: Some(anchor), .. } = &end.plane else { return None };
        let member = anchor.target.body.as_str();
        // A tube joined into another body since is found by the frame that made it.
        let of_frame = || creators.step(end.member.feature.0)?.material.as_ref()?.named();
        resolve(member).or_else(of_frame).map(|name| (MaterialSource::Member { step: f.id, body: member }, name))
    }
}

#[cfg(test)]
#[path = "step_material_tests.rs"]
mod tests;

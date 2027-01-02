//! Which Frame Member or Endplate Connector each body comes from: the tubes and plates a step
//! makes, the pieces later split off them, and their copies. A body reads the material of that
//! step (`Feature::material`), so a wrong answer here would weigh it wrongly without a word: a
//! body whose step can't be told has none.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::eval::{BodySlice, ModelBody, ModelState};
use crate::lineage::{Lineage, Operand};
use crate::{Document, Feature, FeatureKind};

/// The step a body comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BodyOrigin {
    /// The Frame Member or Endplate Connector's feature id.
    pub step: u64,
    /// For a plate, which of its connector's `ends` it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<usize>,
}

/// Whether `kind` makes bodies that have an origin.
pub(crate) fn gives_origins(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::FrameMember { .. } | FeatureKind::FrameEndPlate { .. })
}

/// The bodies with an origin by name, the first of a name, with the feature that made each.
fn known(bodies: &BodySlice) -> HashMap<String, (u64, BodyOrigin)> {
    let mut known = HashMap::new();
    for b in bodies {
        if let Some(origin) = b.origin {
            known.entry(b.name.clone()).or_insert((b.feature, origin));
        }
    }
    known
}

/// The one origin of the bodies a joined piece is made of, `of` giving each operand's: none where
/// they differ or one of the model's bodies has none. A body a copied tool was only trimmed against
/// (a cope) counts where nothing else says.
fn agreed(lineage: &Lineage, of: &impl Fn(&Operand) -> Option<BodyOrigin>) -> Option<BodyOrigin> {
    let (trimmed_by, made_of): (Vec<&Operand>, Vec<&Operand>) =
        lineage.operands_held().into_iter().partition(|operand| matches!(operand, Operand::Historical(_)));
    if made_of.iter().any(|operand| matches!(operand, Operand::Body(_) | Operand::Copy { .. }) && of(operand).is_none()) {
        return None;
    }
    let found = |operands: Vec<&Operand>| operands.into_iter().filter_map(of).collect::<Vec<_>>();
    let mut origins = found(made_of);
    if origins.is_empty() {
        origins = found(trimmed_by);
    }
    let first = *origins.first()?;
    origins.iter().all(|origin| *origin == first).then_some(first)
}

/// Gives the bodies of `after`, the state step `f` made from `before`, their origins. A plate has
/// its own already, from the connector's evaluation.
pub(crate) fn note(after: &mut ModelState, before: &ModelState, doc: &Document, f: &Feature) {
    if gives_origins(&f.kind) && !doc.features.iter().take_while(|g| g.id != f.id).any(|g| gives_origins(&g.kind)) {
        // Nothing before the first frame has an origin to miss.
        after.origins_unknown = false;
    }
    let old = known(&before.bodies);
    let kept = |b: &ModelBody| {
        if b.feature == f.id {
            matches!(f.kind, FeatureKind::FrameMember { .. }).then_some(BodyOrigin { step: f.id, end: None })
        } else {
            // Changed in place: under its name, from the feature that made it.
            old.get(&b.name).filter(|(feature, _)| *feature == b.feature).map(|(_, origin)| *origin)
        }
    };
    // Only a body that gets an origin is copied: the others stay shared with the states before.
    for b in after.bodies.filter_mut(|b| b.origin.is_none() && kept(b).is_some()) {
        b.origin = kept(b);
    }
    let joins = matches!(f.kind, FeatureKind::Pattern { join: true, .. } | FeatureKind::Mirror { combine: true, .. });
    let copies = joins
        || matches!(
            f.kind,
            FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. } | FeatureKind::Move { copy: true, .. } | FeatureKind::Split { .. }
        );
    // The material a cut keeps (`kept_removed`) is a new body, not a piece of the one it was cut from.
    if !after.bodies.iter().any(|b| b.origin.is_none() && b.feature == f.id && !b.kept_removed && (copies || b.split_from.is_some())) {
        return;
    }
    let now = known(&after.bodies);
    let named = |name: &str| old.get(name).or_else(|| now.get(name)).map(|(_, origin)| *origin);
    for b in after.bodies.filter_mut(|b| b.origin.is_none() && b.feature == f.id && !b.kept_removed) {
        if let Some(from) = &b.split_from {
            b.origin = named(from);
            continue;
        }
        let Some(lineage) = b.lineage().filter(|_| copies) else { continue };
        let of = |operand: &Operand| match operand {
            Operand::Body(name) | Operand::Copy { body: name, .. } => named(name),
            Operand::Historical(body) => body.origin,
            // A tool built again from a frame's step: the step says enough, a plate also needs its end.
            Operand::CopiedTool { feature, source, .. } => source.as_deref().and_then(named).or_else(|| {
                let frame = doc.feature(*feature).is_some_and(|g| matches!(g.kind, FeatureKind::FrameMember { .. }));
                frame.then_some(BodyOrigin { step: *feature, end: None })
            }),
            _ => None,
        };
        b.origin = if joins { agreed(&lineage, &of) } else { lineage.own_sources().into_iter().find_map(of) };
    }
}

impl ModelBody {
    /// The Frame Member or Endplate Connector this body comes from, where one is known.
    pub fn origin(&self) -> Option<&BodyOrigin> {
        self.origin.as_ref()
    }
}

impl ModelState {
    /// The origin of each body that has one, by name. In a state read from a model saved before
    /// origins were ([`Self::origins_known`]), only of the bodies a step of `doc` made itself.
    pub fn body_origins(&self, doc: &Document) -> BTreeMap<String, BodyOrigin> {
        let made_itself = |b: &ModelBody| {
            let f = doc.feature(b.feature).filter(|_| self.origins_unknown)?;
            let end = match &f.kind {
                FeatureKind::FrameMember { .. } => None,
                // An end's plate and its face plate have name slots of their own.
                FeatureKind::FrameEndPlate { .. } => Some(f.body_names.iter().position(|n| *n == b.name)? / 2),
                _ => return None,
            };
            Some(BodyOrigin { step: f.id, end })
        };
        let mut origins = BTreeMap::new();
        for b in &self.bodies {
            if let Some(origin) = b.origin.or_else(|| made_itself(b)) {
                origins.entry(b.name.clone()).or_insert(origin);
            }
        }
        origins
    }

    /// False when this state builds on a model saved before origins were: its pieces and copies
    /// may have one that is not noted, until the design is evaluated again.
    pub fn origins_known(&self) -> bool {
        !self.origins_unknown
    }
}

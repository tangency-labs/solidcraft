//! Selection dimensions are a view of existing fields. Providers own
//! witnesses and measured values. Hosts own picking and label placement.
use super::{Binding, Bound, checked_fields};
use crate::{InstanceEpoch, Node, NodeId};
use std::collections::{BTreeMap, BTreeSet};

/// Use persistent topology or sketch identities, never a mesh index.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Witness {
    Feature(NodeId),
    Face(NodeId),
    Edge(NodeId),
    Sketch(NodeId),
}

/// Local constraint names can repeat in different sketches or occurrences.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DimensionId {
    pub owner: NodeId,
    pub local: NodeId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Measurement {
    pub id: DimensionId,
    /// None for a measurement with no parameter, such as a total area.
    pub field: Option<NodeId>,
    /// Publication affects annotation placement, never edit authority.
    pub published: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Emphasis {
    Passive,
    Active,
    Chosen,
}

/// Only an explicit edit request for the chosen mark can produce Edit.
/// Reveal navigates to the independent field without writing to it.
pub enum Access<'a> {
    ReadOnly,
    Reveal(&'a Node),
    Edit(&'a Node),
}

pub struct Mark<'a> {
    pub measurement: Measurement,
    pub witnesses: BTreeSet<Witness>,
    bound: Option<Bound<'a>>,
}

impl<'a> Mark<'a> {
    pub fn field(&self) -> Option<&'a Node> {
        self.bound.map(|field| field.node)
    }

    pub fn binding(&self) -> Option<&'a Binding> {
        self.bound.map(|field| field.binding)
    }
}

/// Keep one per selection context, independent of hover and pointer capture.
#[derive(Default)]
pub struct Selection {
    chosen: Option<(InstanceEpoch, Measurement)>,
}

pub struct Dimensions<'a> {
    instance: &'a InstanceEpoch,
    selection: &'a mut Selection,
    marks: BTreeMap<DimensionId, Mark<'a>>,
}

impl Selection {
    /// The host can keep the same highlight when laying out independent
    /// drawing passes for features and sketches in the same selection.
    pub fn chosen(&self) -> Option<&DimensionId> {
        self.chosen.as_ref().map(|(_, measurement)| &measurement.id)
    }

    pub fn visible_emphasis(&self, id: &DimensionId) -> Emphasis {
        match self.chosen() {
            None => Emphasis::Passive,
            Some(chosen) if chosen == id => Emphasis::Chosen,
            Some(_) => Emphasis::Active,
        }
    }

    pub fn clear(&mut self) {
        self.chosen = None;
    }

    /// Reconcile a complete provider pass. The same mark survives a
    /// redraw, reordered witnesses and revision changes. A removed mark,
    /// changed field, stale module or invalid pass ends the activation.
    /// The active tool can substitute its field for a saved measurement
    /// without creating a second mark, editor or accessibility stop.
    pub fn collect<'a>(
        &'a mut self,
        instance: &'a InstanceEpoch,
        bindings: &'a [Binding],
        fields: &'a [Node],
        draft: &[(DimensionId, NodeId)],
        reports: impl IntoIterator<Item = (Witness, Measurement)>,
    ) -> Result<Dimensions<'a>, String> {
        let previous = self.chosen.take();
        if bindings.iter().any(|binding| binding.field.first_segment() != instance.module) {
            return Err("dimension binding belongs to another module".into());
        }
        let fields = checked_fields(bindings, fields)?;
        let mut overrides = BTreeMap::new();
        for (id, field) in draft {
            if !fields.contains_key(field) || overrides.insert(id, field).is_some() {
                return Err(format!("invalid draft binding for {id:?}"));
            }
        }
        let mut marks = BTreeMap::new();
        for (witness, mut measurement) in reports {
            if let Some(&field) = overrides.get(&measurement.id) {
                let Some(saved) = &measurement.field else {
                    return Err(format!("cannot bind a pure measurement {:?}", measurement.id));
                };
                // A saved field can live outside the current draft. When it
                // is present, preserve results and links to their true driver.
                if let Some(original) = fields.get(saved)
                    && fields.get(field).is_some_and(|draft| original.binding.unit != draft.binding.unit)
                {
                    return Err(format!("dimension unit mismatch for {:?}", measurement.id));
                }
                if fields.get(saved).is_none_or(|bound| bound.binding.authority == super::Authority::Input) {
                    measurement.field = Some(field.clone());
                }
            }
            let bound =
                measurement.field.as_ref().map(|id| fields.get(id).copied().ok_or_else(|| format!("unknown dimension field {id}"))).transpose()?;
            let mark =
                marks.entry(measurement.id.clone()).or_insert_with(|| Mark { measurement: measurement.clone(), witnesses: BTreeSet::new(), bound });
            if mark.measurement != measurement {
                return Err(format!("conflicting dimension {:?}", measurement.id));
            }
            mark.witnesses.insert(witness);
        }
        self.chosen = previous.filter(|(epoch, measurement)| {
            epoch == instance && marks.get(&measurement.id).is_some_and(|mark| mark.measurement.field == measurement.field)
        });
        Ok(Dimensions { instance, selection: self, marks })
    }
}

impl<'a> Dimensions<'a> {
    pub fn marks(&self) -> impl Iterator<Item = &Mark<'a>> {
        self.marks.values()
    }

    /// Call only after ordinary selection has yielded to a dimension hit.
    /// The ID used for the passive hit is unchanged by activation.
    pub fn activate(&mut self, id: &DimensionId) -> bool {
        let Some(mark) = self.marks.get(id) else { return false };
        self.selection.chosen = Some((self.instance.clone(), mark.measurement.clone()));
        true
    }

    pub fn emphasis(&self, id: &DimensionId) -> Option<Emphasis> {
        self.marks.get(id)?;
        Some(self.selection.visible_emphasis(id))
    }

    pub fn access(&self) -> Option<Access<'a>> {
        let (_, chosen) = self.selection.chosen.as_ref()?;
        let mark = self.marks.get(&chosen.id)?;
        Some(match mark.bound {
            Some(Bound { driver: Some(driver), node, .. }) if node.id == driver.id => Access::Edit(driver),
            Some(Bound { driver: Some(driver), .. }) => Access::Reveal(driver),
            _ => Access::ReadOnly,
        })
    }
}

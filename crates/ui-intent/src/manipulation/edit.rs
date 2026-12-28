//! Ordered manipulation edits for one module-owned draft. Hosts supply absolute
//! quantities. Only the module resolves operation IDs into writable fields.

use super::{Authority, ManipulationSet, Motion, Unit};
use crate::{Act, CanvasKind, Effect, HostInstance, InstanceEpoch, Intent, Node, NodeId, NodeKind, Outcome, Phase, Rejection, ValueData};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Millimetres and radians, with accumulated turns left unwrapped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Candidate {
    Surface(super::surface::Location),
    Span(f64),
    Turn(f64),
    Translate([f64; 2]),
}

/// The revision is the one observed at Begin. Keeping it on every message
/// prevents delayed updates from joining a later reuse of the same host ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub id: u64,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Begin { operation: NodeId, capture: Capture },
    Update { capture: Capture, sequence: u64, value: Candidate },
    Commit { capture: Capture, sequence: u64, value: Candidate },
    Cancel { capture: Capture },
}

impl Edit {
    /// Build the existing intent envelope. The receiver checks the pairing too.
    pub fn intent(self, instance: InstanceEpoch, node: NodeId) -> Result<Intent, String> {
        // JSON would otherwise turn non-finite quantities into null.
        if let Self::Update { value, .. } | Self::Commit { value, .. } = &self {
            let finite = match value {
                Candidate::Span(n) | Candidate::Turn(n) => n.is_finite(),
                Candidate::Surface(location) => location.point_mm.iter().all(|n| n.is_finite()),
                Candidate::Translate(pair) => pair.iter().all(|n| n.is_finite()),
            };
            if !finite {
                return Err("non-finite manipulation value".into());
            }
        }
        let phase = self.phase();
        let data = serde_json::to_value(self).map_err(|e| e.to_string())?;
        Ok(Intent { node, instance, phase, act: Act::Canvas(data) })
    }

    fn phase(&self) -> Phase {
        match self {
            Self::Begin { .. } | Self::Update { .. } => Phase::Live,
            Self::Commit { .. } => Phase::Commit,
            Self::Cancel { .. } => Phase::Cancel,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewTag {
    instance: InstanceEpoch,
    canvas: NodeId,
    host: HostInstance,
    capture: Option<Capture>,
    revision: u64,
    request: u64,
}

/// Module-owned routing for exact entry of a Translate operation. Supply the
/// two current offsets in operation order, in millimetres.
pub struct PairEdit {
    pub operation: NodeId,
    pub accept: NodeId,
    pub cancel: NodeId,
    pub current: [f64; 2],
}

impl PairEdit {
    /// Put these two IDs on the fallback's accept and cancel actions. Use the
    /// session's attempt_revision, or the initial revision for its first description.
    /// Hosts activate the IDs they saw, even when sending after a later refresh.
    pub fn actions(&self, attempt_revision: u64) -> Result<[NodeId; 2], crate::IdError> {
        let attempt = attempt_revision.to_string();
        Ok([self.accept.child(&attempt)?, self.cancel.child(&attempt)?])
    }
}

fn wake() -> Outcome {
    Outcome { effects: vec![Effect::WakeAfter { ms: 0 }], ..Outcome::default() }
}

enum Source {
    Pair { operation: NodeId, values: [Option<f64>; 2], edited: [bool; 2] },
    Spatial { operation: NodeId, capture: Capture, sequence: u64 },
    Surface { operation: NodeId, location: super::surface::Location, edited: [bool; 4] },
    Exact(NodeId),
}

struct Active<D> {
    host: HostInstance,
    source: Source,
    before: D,
    revision: u64,
}

/// One write lock covers the whole coupled draft, including expressions and
/// dependent fields. Build a fresh session with a new epoch when the tool,
/// mode, document or target changes. Never restore an old snapshot into it.
pub struct EditSession<D> {
    instance: InstanceEpoch,
    canvas: NodeId,
    set: ManipulationSet,
    draft: D,
    revision: u64,
    active: Option<Active<D>>,
    preview: Option<PreviewTag>,
    preview_request: u64,
    revoked_through: u64,
    error: Option<String>,
}

impl<D: Clone> EditSession<Option<D>> {
    /// Borrow an existing module-owned draft for one synchronous dispatch.
    /// Initialize this session with None. Outside the callback only the active
    /// rollback snapshot is retained, even if dispatch returned an error.
    pub fn with_draft<R>(&mut self, draft: &mut Option<D>, dispatch: impl FnOnce(&mut Self) -> R) -> R {
        std::mem::swap(&mut self.draft, draft);
        let result = dispatch(self);
        std::mem::swap(&mut self.draft, draft);
        result
    }
}

impl<D: Clone> EditSession<D> {
    /// Supply the current canonical draft and its checked canvas description.
    /// All writable fields in this edit group advance together.
    pub fn new(instance: InstanceEpoch, canvas: &Node, draft: D) -> Result<Self, String> {
        let NodeKind::Canvas { kind: CanvasKind::ManipulationSet, data, fallback } = &canvas.kind else {
            return Err("expected a manipulation canvas".into());
        };
        let set = ManipulationSet::decode_canvas(&canvas.id, data, fallback)?;
        let NodeKind::Group { children, .. } = &fallback.kind else { return Err("missing fallback group".into()) };
        let revision = children
            .iter()
            .find_map(|child| {
                let NodeKind::Value(value) = &child.kind else { return None };
                set.bindings.iter().any(|b| b.field == child.id && b.authority == Authority::Input).then_some(value.revision)
            })
            .ok_or("missing driver revision")?;
        if set.operations.iter().any(|op| {
            matches!(&op.motion, Motion::Surface(surface)
            if surface.recipe.revision.instance != instance || surface.binding.support.first_segment() != instance.module)
        }) {
            return Err("inconsistent surface instance".into());
        }
        if canvas.id.first_segment() != instance.module || set.bindings.iter().any(|b| b.field.first_segment() != instance.module) {
            return Err("inconsistent manipulation owner".into());
        }
        Ok(Self {
            instance,
            canvas: canvas.id.clone(),
            set,
            draft,
            revision,
            active: None,
            preview: None,
            preview_request: 0,
            revoked_through: 0,
            error: None,
        })
    }

    pub fn draft(&self) -> &D {
        &self.draft
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Stable through live previews. Completion and cancellation both advance
    /// the revision before a new attempt can be acquired on the same host.
    pub fn attempt_revision(&self) -> u64 {
        self.active.as_ref().map_or(self.revision, |active| active.revision)
    }

    /// A rejected release leaves an error to display, but no capture.
    /// Hosts may start a correction while Apply is still disabled.
    pub fn is_editing(&self) -> bool {
        self.active.is_some()
    }

    pub fn can_apply(&self) -> bool {
        !self.is_editing() && self.error.is_none()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Keep a copy with the preview request. Publish its result only while
    /// this exact tag is still current, including after a dialog replacement.
    pub fn preview(&self) -> Option<&PreviewTag> {
        self.preview.as_ref()
    }

    /// A successful older drawing can be shown temporarily while a spatial
    /// capture continues. Never use this for errors or as a settled result.
    pub fn accepts_intermediate(&self, tag: &PreviewTag) -> bool {
        let Some(Active { host, source: Source::Spatial { capture, .. }, .. }) = &self.active else { return false };
        self.error.is_none()
            && self.preview.as_ref().is_some_and(|latest| {
                latest.capture == Some(*capture)
                    && tag.capture == latest.capture
                    && tag.host == *host
                    && tag.instance == latest.instance
                    && tag.canvas == latest.canvas
                    && tag.revision < latest.revision
                    && tag.request > self.revoked_through
                    && tag.request < latest.request
            })
    }

    /// Check before publishing either geometry or an error from a worker.
    pub fn accepts_preview(&self, tag: &PreviewTag) -> bool {
        self.preview.as_ref() == Some(tag)
    }

    /// A disconnected host loses its lock. For loss of a single pointer
    /// capture send Edit::Cancel with the original capture and epoch instead.
    pub fn disconnect(&mut self, host: HostInstance) -> bool {
        if self.active.as_ref().is_none_or(|active| active.host != host) {
            return false;
        }
        let Some(active) = self.active.take() else { return false };
        self.draft = active.before;
        self.revision = self.revision.saturating_add(1);
        self.request_preview(host, None);
        self.error = None;
        true
    }

    /// Invoke from Module::handle_from. The reducer receives one complete
    /// candidate on an isolated draft. It validates tool-specific constraints
    /// and recomputes dependent fields without executing document commands.
    pub fn handle(
        &mut self,
        host: HostInstance,
        intent: Intent,
        reduce: impl FnOnce(&mut D, &[(NodeId, ValueData)]) -> Result<(), String>,
    ) -> Result<Outcome, Rejection> {
        self.handle_with_surface(host, intent, |draft, writes, location| {
            if location.is_some_and(|location| location.attachment.is_some()) {
                return Err("surface attachment requires owner validation".into());
            }
            reduce(draft, writes)
        })
    }

    /// Surface owners validate the complete location on the isolated draft
    /// before applying any field writes.
    pub fn handle_with_surface(
        &mut self,
        host: HostInstance,
        intent: Intent,
        reduce: impl FnOnce(&mut D, &[(NodeId, ValueData)], Option<&super::surface::Location>) -> Result<(), String>,
    ) -> Result<Outcome, Rejection> {
        let stale = || Rejection::Stale(Box::new(intent.clone()));
        if intent.instance != self.instance || self.active.as_ref().is_some_and(|active| active.host != host) {
            return Err(stale());
        }
        let (capture, writes) = match &intent.act {
            Act::Canvas(data) if intent.node == self.canvas => {
                let edit = Edit::deserialize(data).map_err(|_| Rejection::Invalid)?;
                if edit.phase() != intent.phase {
                    return Err(Rejection::Invalid);
                }
                match edit {
                    Edit::Begin { operation, capture } => {
                        if self.active.is_some() || capture.revision != self.revision || !self.set.operations.iter().any(|op| op.id == operation) {
                            return Err(stale());
                        }
                        if self.revision == u64::MAX {
                            return Err(Rejection::Invalid);
                        }
                        self.start(host, Source::Spatial { operation, capture, sequence: 0 });
                        return Ok(wake());
                    }
                    Edit::Cancel { capture } => {
                        if !matches!(&self.active, Some(Active { source: Source::Spatial { capture: current, .. }, .. }) if *current == capture) {
                            return Err(stale());
                        }
                        self.disconnect(host);
                        return Ok(wake());
                    }
                    Edit::Update { capture, sequence, value } | Edit::Commit { capture, sequence, value } => {
                        let Some(Active { source: Source::Spatial { operation, capture: current, sequence: last }, .. }) = &mut self.active else {
                            return Err(stale());
                        };
                        if *current != capture || sequence <= *last {
                            return Err(stale());
                        }
                        let op = self.set.operations.iter().find(|op| op.id == *operation).ok_or_else(stale)?;
                        *last = sequence;
                        let writes = match (&op.motion, value) {
                            (Motion::Span { length, .. }, Candidate::Span(mm)) => vec![(length.clone(), ValueData::Length(mm))],
                            (Motion::Turn { angle, .. }, Candidate::Turn(rad)) => vec![(angle.clone(), ValueData::Angle(rad))],
                            (Motion::Translate { offsets: [a, b], .. }, Candidate::Translate([u, v])) => {
                                vec![(a.clone(), ValueData::Length(u)), (b.clone(), ValueData::Length(v))]
                            }
                            (Motion::Surface(surface), Candidate::Surface(location)) if surface.accepts(&location) => {
                                let writes = surface_writes(surface, &location);
                                return self
                                    .submit(host, Some(capture), intent.phase, &writes, |draft, writes| reduce(draft, writes, Some(&location)));
                            }
                            _ => return self.reject_candidate(host, intent.phase, "wrong candidate type for operation".into()),
                        };
                        (Some(capture), writes)
                    }
                }
            }
            Act::SetAt { revision, value } => {
                if *revision != self.attempt_revision() {
                    return Err(stale());
                }
                if let Some(active) = &self.active
                    && !matches!(&active.source, Source::Exact(field) if *field == intent.node)
                {
                    return Err(stale());
                }
                if intent.phase == Phase::Cancel {
                    return self.disconnect(host).then(wake).ok_or_else(stale);
                }
                if self.set.operations.iter().any(|op| {
                    matches!(&op.motion, Motion::Surface(surface)
                    if surface.binding.support == intent.node || surface.binding.coordinates.contains(&intent.node))
                }) || !self.set.bindings.iter().any(|b| b.field == intent.node && b.authority == Authority::Input)
                {
                    return Err(Rejection::Invalid);
                }
                if self.active.is_none() && self.revision < u64::MAX {
                    self.start(host, Source::Exact(intent.node.clone()));
                }
                (None, vec![(intent.node.clone(), value.clone())])
            }
            _ => return Err(Rejection::Invalid),
        };

        self.submit(host, capture, intent.phase, &writes, |draft, writes| reduce(draft, writes, None))
    }

    /// Stage exact Surface fields together. The owner supplies the latest
    /// accepted location and applies a complete support and point on submit.
    pub fn handle_surface(
        &mut self,
        host: HostInstance,
        intent: Intent,
        operation: &NodeId,
        current: super::surface::Location,
        reduce: impl FnOnce(&mut D, &[(NodeId, ValueData)], &super::surface::Location) -> Result<(), String>,
    ) -> Result<Outcome, Rejection> {
        let stale = || Rejection::Stale(Box::new(intent.clone()));
        if intent.instance != self.instance
            || self.active.as_ref().is_some_and(|active| {
                active.host != host || !matches!(&active.source, Source::Surface { operation: current, .. } if current == operation)
            })
        {
            return Err(stale());
        }
        let Some(Motion::Surface(surface)) = self.set.operations.iter().find(|op| &op.id == operation).map(|op| &op.motion) else {
            return Err(Rejection::Invalid);
        };
        let [accept, cancel] = surface.binding.actions(self.attempt_revision()).map_err(|_| Rejection::Invalid)?;
        match (&intent.act, intent.phase) {
            (Act::Activate, Phase::Commit) if intent.node == cancel => self.disconnect(host).then(wake).ok_or_else(stale),
            (Act::Activate, Phase::Commit) if intent.node == accept => {
                let Some(Active { source: Source::Surface { location, .. }, .. }) = &self.active else { return Err(stale()) };
                let location = location.clone();
                let writes = surface_writes(surface, &location);
                self.submit(host, None, Phase::Commit, &writes, |draft, writes| reduce(draft, writes, &location))
            }
            (Act::Activate, Phase::Commit) => Err(stale()),
            (Act::SetAt { revision, value }, phase) if *revision == self.attempt_revision() => {
                let coord = surface.binding.coordinates.iter().position(|id| id == &intent.node);
                let component = match coord {
                    Some(axis) => axis,
                    None if surface.binding.support == intent.node => surface.binding.coordinates.len(),
                    None => return Err(Rejection::Invalid),
                };
                if phase == Phase::Cancel {
                    if !matches!(&self.active, Some(Active { source: Source::Surface { edited, .. }, .. }) if edited[component]) {
                        return Err(stale());
                    }
                    return self.disconnect(host).then(wake).ok_or_else(stale);
                }
                let mut next = match &self.active {
                    Some(Active { source: Source::Surface { location, .. }, .. }) => location.clone(),
                    _ if self.revision < u64::MAX => current,
                    _ => return Err(stale()),
                };
                match (coord, value) {
                    (Some(axis), ValueData::Length(mm)) if self.set.driver(&intent.node, Unit::Millimetres).is_some_and(|b| b.accepts(*mm)) => {
                        next.point_mm[axis] = *mm
                    }
                    (None, ValueData::Choice(ids)) => {
                        let [id] = ids.as_slice() else { return Err(Rejection::Invalid) };
                        next.support = id.parse().map_err(|_| Rejection::Invalid)?;
                        if id != &next.support.to_string() {
                            return Err(Rejection::Invalid);
                        }
                    }
                    _ => return Err(Rejection::Invalid),
                }
                if !surface.accepts(&next) {
                    return Err(Rejection::Invalid);
                }
                if let Some(Active { source: Source::Surface { location, edited, .. }, .. }) = &mut self.active {
                    *location = next;
                    edited[component] = true;
                } else {
                    let mut edited = [false; 4];
                    edited[component] = true;
                    self.start(host, Source::Surface { operation: operation.clone(), location: next, edited });
                }
                Ok(wake())
            }
            (Act::SetAt { .. }, _) => Err(stale()),
            _ => Err(Rejection::Invalid),
        }
    }

    pub fn staged_surface(&self) -> Option<(&NodeId, super::surface::Location)> {
        let Source::Surface { operation, location, .. } = &self.active.as_ref()?.source else { return None };
        Some((operation, location.clone()))
    }

    /// Route the two fallback fields and their accept/cancel actions here.
    /// A field commit stages that component. Only the pair action commits both.
    /// Defer coupled validation until both fields are staged or the user accepts.
    /// Both values are checked. The reducer receives only authored writes, so
    /// it can validate the resulting draft without replacing untouched expressions.
    /// Send the attempt's cancel action on capture loss, or disconnect the host.
    pub fn handle_pair(
        &mut self,
        host: HostInstance,
        intent: Intent,
        pair: PairEdit,
        reduce: impl FnOnce(&mut D, &[(NodeId, ValueData)]) -> Result<(), String>,
    ) -> Result<Outcome, Rejection> {
        let stale = || Rejection::Stale(Box::new(intent.clone()));
        if intent.instance != self.instance
            || self.active.as_ref().is_some_and(|active| {
                active.host != host || !matches!(&active.source, Source::Pair { operation, .. } if operation == &pair.operation)
            })
        {
            return Err(stale());
        }
        let op = self.set.operations.iter().find(|op| op.id == pair.operation).ok_or(Rejection::Invalid)?;
        let Motion::Translate { offsets, .. } = &op.motion else { return Err(Rejection::Invalid) };
        let fields = offsets.clone();
        let [accept, cancel] = pair.actions(self.attempt_revision()).map_err(|_| Rejection::Invalid)?;
        if accept == cancel || fields.contains(&accept) || fields.contains(&cancel) {
            return Err(Rejection::Invalid);
        }
        let phase = match &intent.act {
            Act::Activate if intent.phase == Phase::Commit && intent.node == cancel => {
                return self.disconnect(host).then(wake).ok_or_else(stale);
            }
            Act::Activate if intent.phase == Phase::Commit && intent.node == accept => Phase::Commit,
            Act::Activate if intent.phase == Phase::Commit => return Err(stale()),
            Act::SetAt { revision, value } => {
                if *revision != self.attempt_revision() {
                    return Err(stale());
                }
                let index = fields.iter().position(|field| field == &intent.node).ok_or(Rejection::Invalid)?;
                // Host, operation and attempt match. Only a field that
                // contributed to this attempt can abandon the staged pair.
                if intent.phase == Phase::Cancel {
                    if !matches!(&self.active, Some(Active { source: Source::Pair { edited, .. }, .. }) if edited[index]) {
                        return Err(stale());
                    }
                    return self.disconnect(host).then(wake).ok_or_else(stale);
                }
                if self.active.is_none() {
                    if self.revision == u64::MAX {
                        return Err(Rejection::Invalid);
                    }
                    self.start(host, Source::Pair { operation: pair.operation, values: pair.current.map(Some), edited: [false; 2] });
                }
                let Some(Active { source: Source::Pair { values, edited, .. }, .. }) = &mut self.active else { return Err(stale()) };
                edited[index] = true;
                values[index] = match value {
                    ValueData::Length(n) if self.set.driver(&intent.node, Unit::Millimetres).is_some_and(|b| b.accepts(*n)) => Some(*n),
                    _ => None,
                };
                if values.contains(&None) {
                    return self.invalid("invalid offset".into());
                }
                if !edited.iter().all(|v| *v) {
                    // A correction restores the canonical draft's drawing while
                    // this partial tuple is still staged and cannot be applied.
                    if self.error.take().is_some() && self.preview.is_none() {
                        self.request_preview(host, None);
                    }
                    return Ok(wake());
                }
                Phase::Live
            }
            _ => return Err(Rejection::Invalid),
        };
        let Some(Active { source: Source::Pair { values, edited, .. }, .. }) = &self.active else { return Err(stale()) };
        let [Some(x), Some(y)] = *values else { return Err(Rejection::Invalid) };
        let [a, b] = fields;
        let edited = *edited;
        let candidate = [(a, ValueData::Length(x)), (b, ValueData::Length(y))];
        self.submit(host, None, phase, &candidate, |next, both| {
            let writes = match edited {
                [true, true] => both,
                [true, false] => &both[..1],
                [false, true] => &both[1..],
                [false, false] => return Err("no edited offsets".into()),
            };
            reduce(next, writes)
        })
    }

    /// The fallback can show a valid staged component before its partner is entered.
    pub fn staged_pair(&self) -> Option<(&NodeId, [Option<f64>; 2])> {
        let Source::Pair { operation, values, .. } = &self.active.as_ref()?.source else { return None };
        Some((operation, *values))
    }

    fn reject_candidate(&mut self, host: HostInstance, phase: Phase, reason: String) -> Result<Outcome, Rejection> {
        // A terminal scalar edit or pointer release ends its attempt even
        // on rejection. Restore the authored draft, retire stale messages
        // and retain the error until the next successful edit. Paired
        // fields keep their staged values for correction via pair actions.
        if phase == Phase::Commit
            && matches!(&self.active, Some(Active { source: Source::Spatial { .. } | Source::Exact(_), .. }))
            && self.disconnect(host)
        {
            self.error = Some(reason);
            return Err(Rejection::Invalid);
        }
        self.invalid(reason)
    }

    fn invalid(&mut self, reason: String) -> Result<Outcome, Rejection> {
        self.revoked_through = self.preview_request;
        self.preview = None;
        self.error = Some(reason);
        Err(Rejection::Invalid)
    }

    fn submit(
        &mut self,
        host: HostInstance,
        capture: Option<Capture>,
        phase: Phase,
        writes: &[(NodeId, ValueData)],
        reduce: impl FnOnce(&mut D, &[(NodeId, ValueData)]) -> Result<(), String>,
    ) -> Result<Outcome, Rejection> {
        // Reserve a final revision for cancellation even at the counter limit.
        let revision = self.revision.checked_add(1).ok_or(Rejection::Invalid)?;
        if revision == u64::MAX && phase == Phase::Live {
            return Err(Rejection::Invalid);
        }
        let mut next = self.draft.clone();
        let valid = writes.iter().all(|(field, data)| {
            let (unit, n) = match data {
                ValueData::Length(mm) => (Unit::Millimetres, *mm),
                ValueData::Angle(rad) => (Unit::Radians, *rad),
                ValueData::Choice(ids) => {
                    return self.set.operations.iter().any(|op| {
                        let Motion::Surface(surface) = &op.motion else { return false };
                        let [id] = ids.as_slice() else { return false };
                        &surface.binding.support == field
                            && id.parse::<u16>().is_ok_and(|index| id == &index.to_string() && surface.support(index).is_some())
                    });
                }
                _ => return false,
            };
            self.set.driver(field, unit).is_some_and(|binding| binding.accepts(n))
        });
        let result = if valid { reduce(&mut next, writes) } else { Err("invalid unit or value outside the allowed domain".into()) };
        if let Err(reason) = result {
            return self.reject_candidate(host, phase, reason);
        }
        self.draft = next;
        self.revision = revision;
        self.error = None;
        self.request_preview(host, capture);
        if phase == Phase::Commit {
            self.active = None;
        }
        Ok(wake())
    }

    fn request_preview(&mut self, host: HostInstance, capture: Option<Capture>) {
        // A retry can share the previous request's host, capture and draft revision.
        self.preview_request = self.preview_request.saturating_add(1);
        self.preview = Some(PreviewTag {
            instance: self.instance.clone(),
            canvas: self.canvas.clone(),
            host,
            capture,
            revision: self.revision,
            request: self.preview_request,
        });
    }

    fn start(&mut self, host: HostInstance, source: Source) {
        // Acquisition alone leaves any outstanding drawing of this draft current.
        self.active = Some(Active { host, source, before: self.draft.clone(), revision: self.revision });
    }
}

fn surface_writes(surface: &super::surface::Motion, location: &super::surface::Location) -> Vec<(NodeId, ValueData)> {
    let mut writes = vec![(surface.binding.support.clone(), ValueData::Choice(vec![location.support.to_string()]))];
    writes.extend(surface.binding.coordinates.iter().cloned().zip(location.point_mm.map(ValueData::Length)));
    writes
}

//! Persistent split slots, matched by certified faces inherited from the input body.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use solidcraft_kernel::history::FaceOrigin;

use crate::lineage::{Lineage, Operand};
use crate::{BodyId, ModelBody};

const MAX_SLOTS: usize = 10_000;
const MAX_FACES: usize = 256;
const MAX_FACE_NAME_BYTES: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Vec<SplitIdentitySlot>")]
pub struct SplitIdentitySlotList(Vec<SplitIdentitySlot>);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitIdentitySlot {
    source: BodyId,
    output: u64,
    part: usize,
    faces: Vec<String>,
    /// Exact input and output records for a piece without a unique face certificate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replay: Option<String>,
    /// An output from a discarded timeline branch can only reserve its number.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retired: bool,
}

impl TryFrom<Vec<SplitIdentitySlot>> for SplitIdentitySlotList {
    type Error = &'static str;

    fn try_from(slots: Vec<SplitIdentitySlot>) -> Result<Self, Self::Error> {
        let mut ids = BTreeSet::new();
        let mut parts = BTreeSet::new();
        if slots.len() > MAX_SLOTS
            || slots.iter().any(|slot| {
                slot.source.feature == 0
                    || slot.part == 0
                    || slot.part >= u32::MAX as usize
                    || (slot.output >> 51) != 1
                    || !ids.insert(slot.output)
                    || (!slot.retired && !parts.insert((slot.source, slot.part)))
                    || (slot.faces.is_empty() && slot.replay.is_none() && !slot.retired)
                    || slot.replay.as_ref().is_some_and(|key| key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()))
                    || slot.faces.len() > MAX_FACES
                    || slot.faces.iter().any(|name| name.is_empty() || name.len() > MAX_FACE_NAME_BYTES)
                    || slot.faces.windows(2).any(|faces| faces[0] >= faces[1])
            })
        {
            return Err("invalid or duplicate split body identity slots");
        }
        Ok(Self(slots))
    }
}

/// One piece of an input body, in evaluation order.
pub(crate) struct SplitCandidate {
    pub(crate) source: BodyId,
    pub(crate) faces: Vec<String>,
    pub(crate) replay: Option<String>,
}

/// Exact records can restore a piece only if both its input and result are unchanged.
/// This evidence deliberately uses no body aliases, mesh or approximate measurements.
pub(crate) fn exact_piece_record(source: &ModelBody, piece: &ModelBody) -> Option<String> {
    use sha2::{Digest, Sha256};
    struct Writer(Sha256);
    impl std::io::Write for Writer {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.update(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let source = source.body.try_record().ok()?;
    let piece = piece.body.try_record().ok()?;
    if source.faces.is_empty() || piece.faces.is_empty() {
        return None;
    }
    let mut writer = Writer(Sha256::new());
    serde_json::to_writer(&mut writer, &(source, piece)).ok()?;
    Some(format!("{:x}", writer.0.finalize()))
}

impl SplitIdentitySlotList {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn remember(&mut self, current: &Self) {
        for slot in &current.0 {
            if let Some(old) = self.0.iter_mut().find(|old| old.output == slot.output) {
                if old != slot {
                    old.clone_from(slot);
                }
            } else if self.0.len() < MAX_SLOTS {
                self.0.push(slot.clone());
            }
        }
        self.0.sort_unstable_by_key(|slot| slot.output);
    }

    /// Keep only the numbers that were not already present in the restored version.
    pub(crate) fn reserve_from(&mut self, left: &Self, restored: Option<&Self>) {
        let mut used: BTreeSet<_> = self.0.iter().chain(restored.into_iter().flat_map(|slots| &slots.0)).map(|slot| slot.output).collect();
        for slot in &left.0 {
            if !used.insert(slot.output) {
                continue;
            }
            self.0.push(SplitIdentitySlot {
                source: slot.source,
                output: slot.output,
                part: slot.part,
                faces: Vec::new(),
                replay: None,
                retired: true,
            });
        }
        self.0.sort_unstable_by_key(|slot| slot.output);
    }

    pub(crate) fn with_reservations(&self, retired: &Self) -> Self {
        let mut merged = self.clone();
        merged.reserve_from(retired, Some(self));
        merged
    }

    pub(crate) fn assign(
        &self,
        feature: u64,
        multiple_sources: bool,
        candidates: &[SplitCandidate],
        mut used: BTreeSet<u64>,
    ) -> crate::Result<(Vec<(BodyId, usize)>, Self)> {
        let mut matched = unique_pairs(
            self.0.iter().map(|slot| {
                (!slot.retired && !slot.faces.is_empty() && !used.contains(&slot.output)).then_some((slot.source, slot.faces.as_slice()))
            }),
            candidates.iter().map(|candidate| (!candidate.faces.is_empty()).then_some((candidate.source, candidate.faces.as_slice()))),
        );
        let old_faces = face_owners(self.0.iter().map(|slot| (slot.source, slot.faces.as_slice())));
        let new_faces = face_owners(candidates.iter().map(|candidate| (candidate.source, candidate.faces.as_slice())));
        // A face supports a match only when exactly one piece kept it on each side. All such
        // faces must agree in both directions. No positional or nearest-shape tie-break.
        let mut possible = BTreeSet::new();
        let already_matched: BTreeSet<_> = matched.values().copied().collect();
        for (face, old) in old_faces {
            if let (Some(old), Some(Some(new))) = (old, new_faces.get(&face))
                && self.0.get(old).is_some_and(|slot| !used.contains(&slot.output))
                && !already_matched.contains(&old)
                && !matched.contains_key(new)
            {
                possible.insert((old, *new));
            }
        }
        let unique_old = unique_indices(possible.iter().map(|&(old, _)| Some(old)));
        let unique_new = unique_indices(possible.iter().map(|&(_, new)| Some(new)));
        matched.extend(possible.into_iter().filter_map(|(old, new)| {
            (unique_old.get(&old).is_some_and(Option::is_some) && unique_new.get(&new).is_some_and(Option::is_some)).then_some((new, old))
        }));
        let already_matched: BTreeSet<_> = matched.values().copied().collect();
        let replayed = unique_pairs(
            self.0.iter().enumerate().map(|(index, slot)| {
                slot.replay
                    .as_deref()
                    .filter(|_| !slot.retired && !used.contains(&slot.output) && !already_matched.contains(&index))
                    .map(|key| (slot.source, key))
            }),
            candidates
                .iter()
                .enumerate()
                .map(|(index, candidate)| candidate.replay.as_deref().filter(|_| !matched.contains_key(&index)).map(|key| (candidate.source, key))),
        );
        matched.extend(replayed);

        if self.0.len().saturating_add(candidates.len() - matched.len()) > MAX_SLOTS {
            return Err(crate::DocError::Invalid("too many reserved split body outputs".into()));
        }

        used.extend(self.0.iter().map(|slot| slot.output));
        let mut next_part = BTreeMap::<BodyId, usize>::new();
        for slot in &self.0 {
            let next = next_part.entry(slot.source).or_default();
            *next = (*next).max(slot.part);
        }
        let unique_candidates = unique_indices(candidates.iter().map(|piece| Some((piece.source, piece.faces.as_slice()))));
        let unique_records = unique_indices(candidates.iter().map(|piece| piece.replay.as_deref().map(|key| (piece.source, key))));
        let mut current = Self::default();
        let assignments = candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| {
                let (id, part) = if let Some(old) = matched.get(&index).and_then(|i| self.0.get(*i)) {
                    (BodyId { feature, output: old.output }, old.part)
                } else {
                    let part = next_part.entry(candidate.source).or_default();
                    *part = part.saturating_add(1);
                    (crate::body_id::split_body_id(feature, multiple_sources.then_some(candidate.source), *part, &mut used), *part)
                };
                let certified = !candidate.faces.is_empty()
                    && unique_candidates.get(&(candidate.source, candidate.faces.as_slice())).is_some_and(Option::is_some);
                let replay = if certified {
                    None
                } else {
                    let Some(key) =
                        candidate.replay.as_ref().filter(|key| unique_records.get(&(candidate.source, key.as_str())).is_some_and(Option::is_some))
                    else {
                        return Err(crate::DocError::Invalid("cannot record a stable identity for a split piece".into()));
                    };
                    Some(key.clone())
                };
                current.0.push(SplitIdentitySlot {
                    source: candidate.source,
                    output: id.output,
                    part,
                    faces: if certified { candidate.faces.clone() } else { Vec::new() },
                    replay,
                    retired: false,
                });
                Ok((id, part))
            })
            .collect::<crate::Result<_>>()?;
        Ok((assignments, current))
    }
}

fn unique_indices<T: Ord>(keys: impl Iterator<Item = Option<T>>) -> BTreeMap<T, Option<usize>> {
    let mut indices = BTreeMap::new();
    for (index, key) in keys.enumerate() {
        if let Some(key) = key {
            indices.entry(key).and_modify(|previous| *previous = None).or_insert(Some(index));
        }
    }
    indices
}

fn unique_pairs<T: Ord>(old: impl Iterator<Item = Option<T>>, new: impl Iterator<Item = Option<T>>) -> BTreeMap<usize, usize> {
    let old = unique_indices(old);
    unique_indices(new).into_iter().filter_map(|(key, new)| Some((new?, old.get(&key).copied().flatten()?))).collect()
}

fn face_owners<'a>(pieces: impl Iterator<Item = (BodyId, &'a [String])>) -> BTreeMap<(BodyId, &'a str), Option<usize>> {
    let mut owners = BTreeMap::new();
    for (index, (source, faces)) in pieces.enumerate() {
        for face in faces {
            owners.entry((source, face.as_str())).and_modify(|previous| *previous = None).or_insert(Some(index));
        }
    }
    owners
}

/// Read topology from the kernel history of this split. A Cut can give each lump a shared
/// intermediate stage before its faces lead back to the input body. Unverified names and
/// generated tool faces do not certify the identity of a piece of this particular input.
pub(crate) fn inherited_faces(piece: &ModelBody, source: &ModelBody) -> Vec<String> {
    fn collect(lineage: &Lineage, origin: FaceOrigin, source: &str, found: &mut BTreeSet<usize>, depth: usize) {
        let FaceOrigin::Face { operand, face } = origin else { return };
        match lineage.operands.get(operand).map(AsRef::as_ref) {
            Some(Operand::Body(name)) if name == source => {
                found.insert(face);
            }
            Some(Operand::Stage(stage)) if depth < 8 => {
                if let Some(face) = stage.lineage.history.faces.get(face) {
                    for &up in &face.origins {
                        collect(&stage.lineage, up, source, found, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }
    let Some(lineage) = piece.lineage() else { return Vec::new() };
    let Some(names) = crate::naming::resolve_names_no_mesh(source, 32) else { return Vec::new() };
    let mut indices = BTreeSet::new();
    for &origin in lineage.history.faces.iter().flat_map(|face| &face.origins) {
        collect(&lineage, origin, &source.name, &mut indices, 0);
    }
    let mut names: Vec<_> = indices
        .into_iter()
        .filter(|&i| names.verified(i))
        .filter_map(|i| names.faces.get(i))
        .filter(|name| !name.is_empty() && name.len() <= MAX_FACE_NAME_BYTES)
        .cloned()
        .collect();
    names.sort_unstable();
    names.dedup();
    if names.len() > MAX_FACES { Vec::new() } else { names }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn certified_piece_lineage_survives_reordering_and_does_not_break_ties() {
        let source = BodyId { feature: 2, output: 0 };
        let piece = |faces: &[&str]| SplitCandidate { source, faces: faces.iter().map(|face| face.to_string()).collect(), replay: None };
        let (first, saved) =
            SplitIdentitySlotList::default().assign(3, false, &[piece(&["end-a", "outer"]), piece(&["end-b", "outer"])], BTreeSet::new()).unwrap();
        assert_ne!(first[0].0, first[1].0);
        let (reordered, _) = saved.assign(3, false, &[piece(&["end-b", "new", "outer"]), piece(&["end-a", "outer"])], BTreeSet::new()).unwrap();
        assert_eq!(reordered, [first[1], first[0]]);

        let (ambiguous, _) = saved.assign(3, false, &[piece(&["end-a", "end-b"]), piece(&["outer"])], BTreeSet::new()).unwrap();
        assert!(ambiguous.iter().all(|fresh| !first.contains(fresh)));
        assert_eq!([ambiguous[0].1, ambiguous[1].1], [3, 4]);
    }

    #[test]
    fn split_body_records_replay_without_face_certificates_and_discarded_outputs_stay_reserved() {
        let source = BodyId { feature: 2, output: 0 };
        let piece = |byte: &str| SplitCandidate { source, faces: Vec::new(), replay: Some(byte.repeat(64)) };
        let (original, authored) = SplitIdentitySlotList::default().assign(3, false, &[piece("a"), piece("b")], BTreeSet::new()).unwrap();
        let (edit, edited) = authored.assign(3, false, &[piece("a"), piece("c")], BTreeSet::new()).unwrap();
        assert_eq!(edit[0], original[0]);
        assert_ne!(edit[1], original[1]);
        let mut retired = SplitIdentitySlotList::default();
        retired.reserve_from(&edited, Some(&authored));
        let saved = authored.with_reservations(&retired);
        let reopened: SplitIdentitySlotList = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        let (undo, _) = reopened.assign(3, false, &[piece("b"), piece("a")], BTreeSet::new()).unwrap();
        assert_eq!(undo, [original[1], original[0]]);
        let (divergent, _) = reopened.assign(3, false, &[piece("a"), piece("d")], BTreeSet::new()).unwrap();
        assert_eq!(divergent[0], original[0]);
        assert_ne!(divergent[1].0, edit[1].0);
    }
}

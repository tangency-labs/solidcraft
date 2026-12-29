//! A saved model some of whose bodies could not be read, or were read with other faces than were
//! saved (another version's saved form): what can be kept of it is kept.
//!
//! - A body whose faces are not the saved ones one for one keeps its shape. What the records say
//!   of its faces by number is left out, so its faces are named by place, never by a guess.
//! - A body that cannot be read takes no other with it. Where only earlier steps held it, those
//!   steps' states are left out, as in a thinned file. Where the final state held it, the others
//!   of that state are kept to compare a rebuild with ([`SavedModel::is_partial`]).

use super::{Json, MAX_HELD, SavedModel, json, runs};
use solidcraft_kernel::Body;

/// A kernel body of a saved model as it was read.
#[derive(Clone, Debug)]
pub struct ReadBody {
    pub body: Body,
    /// Its faces are the saved ones, in the saved order.
    pub same_faces: bool,
    /// Its history came with it.
    pub whole: bool,
    /// The version that saved it showed it at another size than it has ([`solidcraft_kernel::SavedBody`]).
    pub shown_wrong: bool,
}

/// A body of the final state whose saved shape could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreadName {
    pub name: String,
    /// The features that made and changed it, in order, as far as the saved states tell.
    pub features: Vec<u64>,
    /// Which of the model's kernel bodies is its shape.
    pub body: usize,
}

fn index(v: Option<&Json>, len: usize) -> Option<usize> {
    v.and_then(Json::as_u64).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < len)
}

fn list<'a>(records: &'a Json, key: &str) -> Option<&'a Vec<Json>> {
    records.get(key).and_then(Json::as_array)
}

/// The model bodies the state record `s` lists, by its runs of consecutive ones.
fn bodies_of(s: &Json, len: usize) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for run in s.get("bodies")?.as_array()? {
        let first = index(run.get(0), len)?;
        let count = index(run.get(1), len.saturating_add(1))?;
        out.extend(first..first.checked_add(count).filter(|end| *end <= len)?);
    }
    Some(out)
}

impl SavedModel {
    /// The model `records` describe with the kernel bodies that could be read (`None`: could not),
    /// and the bodies of its final state that could not. `None` for the model when no body was
    /// read; `None` for all of it when the records are not well formed.
    pub fn of_read(mut records: Json, read: Vec<Option<ReadBody>>) -> Option<(Option<SavedModel>, Vec<UnreadName>)> {
        let whole = |k: usize| matches!(read.get(k), Some(Some(b)) if b.whole);
        // Rounds name edges by number, and need the history of the body they made.
        if let Some(rounds) = records.get_mut("rounds").and_then(Json::as_array_mut) {
            rounds.retain(|r| match (index(r.get("body"), read.len()), index(r.get("before"), read.len())) {
                (Some(body), Some(before)) => whole(body) && whole(before),
                // Not well formed: refused where the records are read.
                _ => true,
            });
        }
        for r in records.get_mut("model_bodies").and_then(Json::as_array_mut)? {
            let own = index(r.get("body"), read.len()).and_then(|k| read.get(k)?.as_ref());
            let (changed, shown_wrong) = own.map_or((false, false), |b| (!b.same_faces, b.shown_wrong));
            if let Some(r) = r.as_object_mut().filter(|_| shown_wrong) {
                r.insert("shown_wrong".into(), json!(true));
            }
            if let Some(r) = r.as_object_mut().filter(|_| changed) {
                r.insert("faces_by_place".into(), json!(true));
                for by_number in ["sketch_frames", "unchecked_faces"] {
                    r.remove(by_number);
                }
            }
        }
        let unread: Vec<bool> = read.iter().map(Option::is_none).collect();
        if !unread.contains(&true) {
            let bodies = read.into_iter().flatten().map(|b| b.body).collect();
            return Some((Some(SavedModel { records, bodies }), Vec::new()));
        }
        // Every state lists its bodies: a hostile file must not make that list longer than one
        // that is read may be.
        let counts = list(&records, "states")?.iter().filter_map(|s| s.get("bodies")?.as_array()).flatten().filter_map(|r| r.get(1)?.as_u64());
        if counts.fold(0u64, u64::saturating_add) > u64::try_from(MAX_HELD).unwrap_or(u64::MAX) {
            return None;
        }
        let names = unread_names(&records, &unread)?;
        // An unread body has no place of its own in the list: nothing kept refers to it.
        let Some(stand_in) = read.iter().flatten().next().map(|b| b.body.clone()) else { return Some((None, names)) };
        let bodies: Vec<Body> = read.into_iter().map(|b| b.map_or_else(|| stand_in.clone(), |b| b.body)).collect();
        let pieces = vec![Vec::new(); bodies.len()];
        if names.is_empty() {
            let model = SavedModel { records, bodies }.thinned_without(&pieces, usize::MAX, &unread)?.0;
            return Some((Some(model), names));
        }
        without_bodies(&mut records, &unread)?;
        let mut model = SavedModel { records, bodies }.thinned_without(&pieces, usize::MAX, &unread)?.0;
        model.records.as_object_mut()?.insert("partial".into(), json!(true));
        Some((Some(model), names))
    }

    /// Whether bodies are missing from it that could not be read ([`SavedModel::of_read`]): what it
    /// has may be compared with and kept body by body, but it is never a design's model.
    pub fn is_partial(&self) -> bool {
        self.records.get("partial").and_then(Json::as_bool) == Some(true)
    }

    /// The bodies of its final state that the version that saved it showed at another size than they
    /// have ([`ReadBody::shown_wrong`]).
    pub fn shown_wrong(&self) -> Vec<String> {
        let model_bodies = list(&self.records, "model_bodies");
        let last = model_bodies.and_then(|all| final_bodies(&self.records, all.len())).unwrap_or_default();
        last.into_iter()
            .filter_map(|m| model_bodies?.get(m))
            .filter(|r| r.get("shown_wrong").and_then(Json::as_bool) == Some(true))
            .filter_map(|r| r.get("name")?.as_str().map(str::to_string))
            .collect()
    }
}

/// The model bodies of the final state, of `len` in all; none where no feature was evaluated.
fn final_bodies(records: &Json, len: usize) -> Option<Vec<usize>> {
    let states = list(records, "states")?;
    let last = list(records, "features")?
        .iter()
        .rev()
        .find(|f| f.get("skipped").and_then(Json::as_bool) == Some(false) && f.get("errored").and_then(Json::as_bool) != Some(true));
    let Some(last) = last else { return Some(Vec::new()) };
    bodies_of(states.get(index(last.get("state"), states.len())?)?, len)
}

/// The bodies of the final state whose kernel bodies are `unread`.
fn unread_names(records: &Json, unread: &[bool]) -> Option<Vec<UnreadName>> {
    let model_bodies = list(records, "model_bodies")?;
    let mut out = Vec::new();
    for m in final_bodies(records, model_bodies.len())? {
        let r = model_bodies.get(m)?;
        let body = index(r.get("body"), unread.len())?;
        if unread.get(body) == Some(&true) {
            let name = r.get("name")?.as_str()?.to_string();
            let features = features_of(records, &name, r.get("feature")?.as_u64()?)?;
            out.push(UnreadName { name, features, body });
        }
    }
    Some(out)
}

/// The feature that made body `name` (`maker`), then those after whose state has another shape for
/// it than the state before.
fn features_of(records: &Json, name: &str, maker: u64) -> Option<Vec<u64>> {
    let (states, model_bodies) = (list(records, "states")?, list(records, "model_bodies")?);
    let called: Vec<usize> =
        model_bodies.iter().enumerate().filter(|(_, r)| r.get("name").and_then(Json::as_str) == Some(name)).map(|(m, _)| m).collect();
    let mut out = vec![maker];
    let mut shape = None;
    for f in list(records, "features")? {
        // A feature whose state was left out of the file says nothing.
        let Some(state) = index(f.get("state"), states.len()).and_then(|s| states.get(s)) else { continue };
        let now = state.get("bodies")?.as_array()?.iter().find_map(|run| {
            let first = index(run.get(0), model_bodies.len())?;
            let end = first.checked_add(index(run.get(1), model_bodies.len().saturating_add(1))?)?;
            let m = *called.get(called.partition_point(|m| *m < first))?;
            (m < end).then(|| model_bodies.get(m)?.get("body")?.as_u64()).flatten()
        });
        let id = f.get("id").and_then(Json::as_u64)?;
        if now.is_some() && now != shape && !out.contains(&id) {
            out.push(id);
        }
        shape = now;
    }
    Some(out)
}

/// Take the model bodies whose kernel bodies are `unread` out of every state.
fn without_bodies(records: &mut Json, unread: &[bool]) -> Option<()> {
    let model_bodies = list(records, "model_bodies")?;
    let gone = model_bodies.iter().map(|r| unread.get(index(r.get("body"), unread.len())?).copied()).collect::<Option<Vec<bool>>>()?;
    let len = model_bodies.len();
    for s in records.get_mut("states")?.as_array_mut()? {
        let kept: Vec<usize> = bodies_of(s, len)?.into_iter().filter(|m| gone.get(*m) == Some(&false)).collect();
        s.as_object_mut()?.insert("bodies".into(), json!(runs(&kept)));
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, FeatureKind, Model, Operation};

    fn block(doc: &mut Document, corner: [&str; 3], size: [&str; 3]) -> u64 {
        let kind = FeatureKind::Box {
            corner: corner.map(crate::Expr::from),
            length: size[0].into(),
            width: size[1].into(),
            height: size[2].into(),
            centred: false,
            operation: Operation::NewBody,
            turn: None,
        };
        doc.add_feature(kind, None).unwrap()
    }

    /// Two blocks, 10 x 10 x 10 and 20 x 10 x 5, and their saved model as it is read, each body as
    /// `how` says (by its volume).
    fn two_blocks(how: impl Fn(f64) -> Option<(bool, bool)>) -> (Document, Option<SavedModel>, Vec<UnreadName>) {
        let mut doc = Document::new("two blocks");
        block(&mut doc, ["0", "0", "0"], ["10", "10", "10"]);
        block(&mut doc, ["50", "0", "0"], ["20", "10", "5.5"]);
        let mut model = Model::default();
        model.evaluate(&doc);
        let saved = model.saved(&doc).unwrap();
        let read = saved
            .bodies
            .iter()
            .map(|b| {
                how(solidcraft_kernel::measure(b).unwrap().volume).map(|(same_faces, whole)| ReadBody {
                    body: b.clone(),
                    same_faces,
                    whole,
                    shown_wrong: false,
                })
            })
            .collect();
        let (model, unread) = SavedModel::of_read(saved.records, read).unwrap();
        (doc, model, unread)
    }

    /// Everything read as it was saved: the model is taken as it is.
    #[test]
    fn a_model_read_whole_is_the_saved_one() {
        let (doc, model, unread) = two_blocks(|_| Some((true, true)));
        let model = model.unwrap();
        assert!(unread.is_empty() && !model.is_partial());
        assert_eq!(Model::adopt(&doc, &model).unwrap().state().bodies.len(), 2);
    }

    /// One body of the final state unreadable: the other is still there to compare a rebuild
    /// with, and the model is no design's.
    #[test]
    fn a_body_that_cannot_be_read_takes_no_other_with_it() {
        let (doc, model, unread) = two_blocks(|v| (v < 1050.0).then_some((true, true)));
        let model = model.unwrap();
        assert!(model.is_partial());
        let state = model.final_state().unwrap();
        assert_eq!(state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume.round()).collect::<Vec<_>>(), [1000.0]);
        assert_eq!(unread.iter().map(|u| u.features.clone()).collect::<Vec<_>>(), [vec![doc.features[1].id]]);
        assert_ne!(unread[0].name, state.bodies[0].name);
        assert!(Model::adopt(&doc, &model).is_err());
        assert!(Model::adopt_from_another_build(&doc, &model).is_err());
    }

    /// None readable: no model, and both named.
    #[test]
    fn a_model_with_no_readable_body_names_them_all() {
        let (_, model, unread) = two_blocks(|_| None);
        assert!(model.is_none());
        assert_eq!(unread.len(), 2);
    }

    /// A body opened with other faces is there, its faces named by place: the saved names, by the
    /// number each face had, are not taken for it. The other body's are.
    #[test]
    fn faces_that_are_not_the_saved_ones_are_named_by_place() {
        let (_, model, unread) = two_blocks(|v| Some((v < 1050.0, v < 1050.0)));
        assert!(unread.is_empty());
        let state = model.unwrap().final_state().unwrap();
        assert_eq!(state.bodies.iter().map(|b| b.names.is_saved()).collect::<Vec<_>>(), [true, false]);
        assert!(state.bodies.iter().all(|b| crate::naming::face_names(b).iter().filter(|n| !n.is_empty()).count() == 6));
    }

    /// A round's body whose history was left out keeps its shape; the record of the rounds that
    /// made it goes with the history it needs, and the model still opens.
    #[test]
    fn a_rounded_body_without_its_history_still_opens() {
        let mut doc = Document::new("rounded");
        block(&mut doc, ["0", "0", "0"], ["20", "20", "20"]);
        let round = serde_json::from_value(json!({"type": "fillet", "edges": [[10.0, 0.0, 20.0]], "radius": "2"})).unwrap();
        let round = doc.add_feature(round, None).unwrap();
        let mut model = Model::default();
        model.evaluate(&doc);
        assert_eq!(model.result(round).unwrap().error, None);
        let saved = model.saved(&doc).unwrap();
        assert_eq!(saved.records["rounds"].as_array().unwrap().len(), 1);
        let faces = saved.bodies.iter().map(Body::face_count).max();
        let read = saved.bodies.iter().map(|b| Some(ReadBody { body: b.clone(), same_faces: true, whole: false, shown_wrong: false })).collect();
        let (kept, _) = SavedModel::of_read(saved.records, read).unwrap();
        let kept = kept.unwrap();
        assert_eq!(kept.records["rounds"], json!([]));
        let state = kept.final_state().unwrap();
        assert_eq!(Some(state.bodies[0].body.face_count()), faces);
    }
}

//! The names of the caps of two-sided extrudes in a design from before format 52 (#37119), given as
//! this build names them once the design is evaluated ([`solidcraft_doc::old_cap_names`]), and those
//! of contour flanges' panels that a build since 0.44 left (#20235, [`solidcraft_doc::old_panel_names`]).

use solidcraft_doc::{Document, Feature};

use super::open_saved_model::difference;
use crate::Session;

/// Rename them in `s`, just opened, or after a command for those an open could not settle (of an
/// extrude that was suppressed, say). It is no unsaved change and no undo step, and it is kept only
/// where the design comes out the same with the new names. A panel's new name is always kept: its
/// saved place tells it, and a feature whose old name found nothing may build with it. Returns
/// whether a rename was kept.
pub(crate) fn settle(s: &mut Session) -> bool {
    let panels = settle_panels(s);
    settle_caps(s) || panels
}

fn settle_panels(s: &mut Session) -> bool {
    let Some(doc) = solidcraft_doc::old_panel_names::renamed(&s.doc, &s.model) else { return false };
    let clean = !s.document_differs();
    s.set_doc(doc);
    s.refresh();
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    true
}

fn settle_caps(s: &mut Session) -> bool {
    let Some(doc) = solidcraft_doc::old_cap_names::renamed(&s.doc, &s.model) else { return false };
    let clean = !s.document_differs();
    let before = (s.doc.clone(), s.model.clone());
    s.set_doc(doc);
    s.refresh();
    if !same(&before.1, &s.model) {
        (s.doc, s.model) = before;
        s.refresh();
        return false;
    }
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    true
}

/// Whether two evaluations of one design fail at the same features and leave the same bodies.
fn same(a: &solidcraft_doc::Model, b: &solidcraft_doc::Model) -> bool {
    let failed = |m: &solidcraft_doc::Model| m.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect::<Vec<_>>();
    let (was, now) = (a.state(), b.state());
    failed(a) == failed(b) && was.bodies.len() == now.bodies.len() && was.bodies.iter().all(|body| difference(body, now.body(&body.name)).is_none())
}

/// Take into `doc`, edited meanwhile, the new names of `from`, the same design as it was settled
/// beside the window: for the features no edit has touched. Whether there was one.
pub(crate) fn take(doc: &mut Document, from: &Document) -> bool {
    let mut taken = false;
    for f in &from.features {
        if let Some(mine) = doc.feature_mut(f.id)
            && mine.old_cap_names.len() > f.old_cap_names.len()
            && only_renamed(mine, f)
        {
            mine.clone_from(f);
            taken = true;
        }
    }
    taken
}

/// Whether `new` is `old` with some of its old names given otherwise, and nothing else changed.
fn only_renamed(old: &Feature, new: &Feature) -> bool {
    let (Ok(mut a), Ok(mut b)) = (serde_json::to_value(old), serde_json::to_value(new)) else { return false };
    for v in [&mut a, &mut b] {
        if let Some(fields) = v.as_object_mut() {
            fields.remove("old_cap_names");
        }
    }
    alike(&a, &b, &old.old_cap_names)
}

fn alike(a: &serde_json::Value, b: &serde_json::Value, renamed: &[String]) -> bool {
    use serde_json::Value;
    match (a, b) {
        (Value::String(a), Value::String(b)) => a == b || renamed.iter().any(|name| a.contains(name.as_str())),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b, renamed)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| alike(a, b, renamed))),
        _ => a == b,
    }
}

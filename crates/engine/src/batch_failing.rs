//! The features a batch leaves failing (#24349). Every step of a batch can go through and still
//! make a feature fail: a parameter change that makes a shell's wall too thick only lists the shell
//! in its own `errors`. A batch reads every feature's error before its first step ([`Before::read`])
//! and, after its last, names the features that fail now and did not fail before
//! ([`Before::newly_failing`]).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::Session;

/// The design a batch started on and every feature's error in its timeline, by feature id
/// (`None`: it builds).
pub struct Before {
    document: String,
    errors: BTreeMap<u64, Option<String>>,
}

impl Before {
    pub fn read(s: &Session) -> Before {
        let errors = s.doc.features.iter().map(|f| (f.id, s.model.result(f.id).and_then(|r| r.error.clone()))).collect();
        Before { document: s.document_id.clone(), errors }
    }

    /// The features that fail in `s` and did not fail before, or were not there (`new_feature`),
    /// in timeline order: `[{id, name, type, error, new_feature}]`, as `batch`'s `report` lists
    /// them. None when `s` holds another design than the one read (a step opened or started one):
    /// its feature ids say nothing about the design the batch started on.
    pub fn newly_failing(&self, s: &Session) -> Vec<Value> {
        if s.document_id != self.document {
            return Vec::new();
        }
        s.doc
            .features
            .iter()
            .filter_map(|f| {
                let error = s.model.result(f.id)?.error.clone()?;
                let was = self.errors.get(&f.id);
                if was.is_some_and(Option::is_some) {
                    return None;
                }
                Some(json!({"id": f.id, "name": f.name, "type": f.kind.type_name(), "error": error, "new_feature": was.is_none()}))
            })
            .collect()
    }

    /// `reply` (an object) with `failing` added when the batch left features failing.
    pub fn add_to(&self, s: &Session, mut reply: Value) -> Value {
        let failing = self.newly_failing(s);
        if !failing.is_empty()
            && let Some(o) = reply.as_object_mut()
        {
            o.insert("failing".into(), Value::Array(failing));
        }
        reply
    }
}

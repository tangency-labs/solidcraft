//! Save symmetric Thicken skin references on nested copies with their full instance suffix.
//! Older designs retaining numbered skins are rewritten from exact Thicken history.
//! The last release warns about the newer format and keeps fields it cannot read.
use serde_json::Value;

fn split_instance(s: &str) -> (&str, String) {
    let (base, suffix) = crate::history_names::instance_suffix(s);
    (base, suffix.to_owned())
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    crate::symmetric_thicken_skin_names::migrate(v, split_instance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn symmetric_thicken_nested_copy_names_keep_full_suffix() {
        let source = "F3:side:l1@F4.2@F5.1";
        let old = format!("F6:inner({source})#1");
        let current = format!("F6:inner({source})");
        let map = BTreeMap::from([(old.clone(), current.clone())]);
        for suffix in ["", "@F7.2@F8.1"] {
            let expected = format!("{current}{suffix}");
            let available = BTreeSet::from([expected.clone()]);
            let mut refs = json!({"face_names": [format!("{old}{suffix}"), current]});
            crate::symmetric_thicken_skin_names::rewrite(&mut refs, &map, &available, split_instance);
            assert_eq!(refs["face_names"][0], expected);
            assert_eq!(refs["face_names"][1], current);
            let once = refs.clone();
            crate::symmetric_thicken_skin_names::rewrite(&mut refs, &map, &available, split_instance);
            assert_eq!(refs, once);
        }
    }
}

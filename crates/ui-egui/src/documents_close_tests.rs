//! `document.close` in the window: why a `document_id` that is not the active design's is refused.

use serde_json::json;
use solidcraft_engine::Session;

use crate::documents::{close_clean, open_tab};
use crate::{Services, SolveApp};

/// A `document_id` naming an open tab that is not the active one is refused as such, not as
/// "the active document changed" (nothing changed during the call); an id no tab has says so.
#[test]
fn document_close_names_why_a_document_id_is_refused() {
    let mut a = SolveApp::new(Session::default(), Services::default());
    a.session.doc_mut().name = "TabA".into();
    a.session.mark_saved();
    let id_a = a.session.document_id.clone();
    let mut b = Session::default();
    b.doc_mut().name = "TabB".into();
    b.mark_saved();
    let id_b = b.document_id.clone();
    open_tab(&mut a, b).unwrap();
    assert_eq!(a.session.document_id, id_b);

    let err = close_clean(&mut a, &json!({"document_id": id_a})).unwrap_err();
    assert!(err.contains("not the active one") && err.contains("`document`"), "{err}");
    assert!(!err.contains("changed"), "{err}");
    let err = close_clean(&mut a, &json!({"document_id": "no-such-design"})).unwrap_err();
    assert!(err.contains("no open design has that document_id"), "{err}");
    assert_eq!(a.docs.count(), 2);
    assert_eq!(a.session.document_id, id_b);

    let reply = close_clean(&mut a, &json!({"document_id": id_b})).unwrap();
    assert_eq!(reply["closed_document_id"], id_b, "{reply}");
    assert_eq!(a.session.document_id, id_a);
}

//! An Offset Face that picks one piece of a split face by the face's own name (`piece_face_names`)
//! saves `piece_bounds` (#40984): for each such pick its face name and the names of the faces around
//! the piece, and no names for a pick of a face that was whole. A later edit can give
//! the face's own name to another piece; with this the pick stays on the piece between those faces,
//! or the feature asks for it to be picked again. A design saved before it has none and finds its
//! faces by name as before. No step rewrites it. The last release warns about the newer format
//! number, keeps the field it doesn't read, and finds the faces by name.

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_pick_of_a_whole_face_is_saved_without_names() {
        let saved = json!({"face": "F1:-z"});
        let read: crate::PieceBounds = serde_json::from_value(saved).unwrap();
        assert!(read.bounds.is_empty());
        assert!(serde_json::to_value(&read).unwrap().get("bounds").is_none());
    }
}

//! Face numbers as people read them (#34670).
//!
//! A body's faces are stored by a 0-based index, and commands, scripts and JSON take and report
//! that index (`faces: [7]`). A person counts from 1: Select Other lists the face at index 7 as
//! "Face 8". Every face number shown to a person goes through this module, so the same face is
//! never "face 7" in one message and "Face 8" in another:
//!
//! - [`number`]: the number a person reads, for labels and lists ("Face 8").
//! - [`face`]: "face 8 (index 7)", for messages and warnings: a script or an agent reads them
//!   too, and gives the index back.
//! - [`faces`]: the same for a list of faces.

/// The number a person reads for the face at 0-based `index`: counted from 1.
pub fn number(index: usize) -> usize {
    index.saturating_add(1)
}

/// The face at 0-based `index` in a message: "face 8 (index 7)".
pub fn face(index: usize) -> String {
    format!("face {} (index {index})", number(index))
}

/// Faces at 0-based `indices` in a message: "face 8 (index 7)" for one, "faces 8, 9 (indices 7,
/// 8)" for several, empty for none.
pub fn faces(indices: &[usize]) -> String {
    match indices {
        [] => String::new(),
        [one] => face(*one),
        _ => {
            let numbers = indices.iter().map(|i| number(*i).to_string()).collect::<Vec<_>>().join(", ");
            let raw = indices.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
            format!("faces {numbers} (indices {raw})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Index 7 is the eighth face: people read 8, scripts give 7 back.
    #[test]
    fn a_face_number_counts_from_one_and_keeps_its_index() {
        assert_eq!(number(0), 1);
        assert_eq!(number(7), 8);
        assert_eq!(number(usize::MAX), usize::MAX);
        assert_eq!(face(7), "face 8 (index 7)");
        assert_eq!(faces(&[]), "");
        assert_eq!(faces(&[7]), "face 8 (index 7)");
        assert_eq!(faces(&[7, 8]), "faces 8, 9 (indices 7, 8)");
    }
}

use super::*;

/// Each kind's ids take what is added to them, sorted, with no id twice, and no other kind's change.
#[test]
fn added_ids_go_to_their_own_kind_sorted_once() {
    let mut on = OnSheet { tables: vec![9, 4], ..OnSheet::default() };
    on.add(SheetKind::Table, [7, 4, 1]);
    on.add(SheetKind::RevisionTag, [3]);
    on.add(SheetKind::Note, []);
    assert_eq!(on.tables, [1, 4, 7, 9]);
    assert_eq!(on.tags, [3]);
    assert_eq!(OnSheet { tables: Vec::new(), tags: Vec::new(), ..on }, OnSheet::default());
}

/// Every kind has a list of its own: one id added under each kind leaves one id in each list.
#[test]
fn every_kind_adds_to_a_list_of_its_own() {
    let mut on = OnSheet::default();
    for (id, kind) in (1..).zip(SheetKind::ALL.iter().copied()) {
        on.add(kind, [id]);
    }
    let lists = [
        &on.views,
        &on.dimensions,
        &on.balloons,
        &on.notes,
        &on.centre_marks,
        &on.centre_lines,
        &on.centre_circles,
        &on.tags,
        &on.placed_symbols,
        &on.images,
        &on.feature_frames,
        &on.datum_features,
        &on.tables,
    ];
    assert!(lists.iter().all(|list| list.len() == 1), "{on:?}");
    assert!(on.sketches.is_empty() && on.fills.is_empty());
}

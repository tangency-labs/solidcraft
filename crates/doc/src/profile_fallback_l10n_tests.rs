//! Reading profile fallback notes back from a feature's warning text: the engine keeps the
//! English wording for scripts and for tests, and the interface translates it by these parts.

use super::{ProfileFallbackKind, profile_fallback_parts};

fn read_back(text: &str) -> super::ProfileFallbackText<'_> {
    profile_fallback_parts(text).unwrap_or_else(|| panic!("not read back: {text}"))
}

#[test]
fn all_five_profile_fallback_notes_read_back_with_their_parts() {
    let cut = concat!(
        "the profile of Sketch1 bounded by `l1`, `a2` is cut by another curve now; ",
        "using the 3 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(cut);
    assert_eq!(read.kind, ProfileFallbackKind::CutByCurve);
    assert_eq!((read.before, read.after), ("", ""));
    assert_eq!((read.sketch, read.curves, read.count), ("Sketch1", "`l1`, `a2`", 3));

    let shared = concat!(
        "no profile of Sketch6 is bounded by exactly `l3`, `l9`, `a1`, `l6`, `a2`, `l7` any more ",
        "(`a1`, `a2` no longer on it, `l4` new); using the profile that shares 4 of its 6 curves",
    );
    let read = read_back(shared);
    assert_eq!(read.kind, ProfileFallbackKind::SharedCurves);
    assert_eq!(read.sketch, "Sketch6");
    assert_eq!(read.curves, "`l3`, `l9`, `a1`, `l6`, `a2`, `l7`");
    assert_eq!(read.changes, "`a1`, `a2` no longer on it, `l4` new");
    assert_eq!((read.shared, read.total), (4, 6));

    let hairline = concat!(
        "no profile of Quarter is bounded by exactly `s1`, `s2` any more ",
        "(`s2` no longer on it, a hairline piece the profile search now leaves out); ",
        "using the profile with the rest of its curves",
    );
    let read = read_back(hairline);
    assert_eq!(read.kind, ProfileFallbackKind::Hairline);
    assert_eq!(read.gone, "`s2`");
    assert_eq!((read.sketch, read.curves), ("Quarter", "`s1`, `s2`"));

    let sided_cut = concat!(
        "the profile of Bowl that lies inside `l1`, outside `a2` is cut by another curve now; ",
        "using the 7 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(sided_cut);
    assert_eq!(read.kind, ProfileFallbackKind::SidedCut);
    assert_eq!((read.sketch, read.sides, read.count), ("Bowl", "inside `l1`, outside `a2`", 7));

    let sided_shared =
        concat!("no profile of Bowl lies right of `l1` any more; ", "using the profile that lies the same way on 2 of those 3 curves",);
    let read = read_back(sided_shared);
    assert_eq!(read.kind, ProfileFallbackKind::SidedShared);
    assert_eq!((read.sketch, read.sides, read.shared, read.total), ("Bowl", "right of `l1`", 2, 3));
}

#[test]
fn profile_fallback_notes_keep_neighbouring_warnings_and_names_with_markers() {
    let joined = concat!(
        "an earlier warning; no profile of Sketch: cut is bounded by exactly `l1` any more ",
        "(`l1` no longer on it); using the profile that shares 1 of its 2 curves; a later warning",
    );
    let read = read_back(joined);
    assert_eq!(read.before, "an earlier warning; ");
    assert_eq!(read.after, "; a later warning");
    assert_eq!(read.sketch, "Sketch: cut");

    let bounded_name = concat!(
        "the profile of Plate bounded by rim bounded by `l1` is cut by another curve now; ",
        "using the 2 pieces inside it (islands inside it stay holes)",
    );
    assert_eq!(read_back(bounded_name).sketch, "Plate bounded by rim");

    let shared_name = concat!(
        "no profile of Plate bounded by rim is bounded by exactly `l1` any more (`l1` no longer on it); ",
        "using the profile that shares 1 of its 2 curves",
    );
    assert_eq!(read_back(shared_name).sketch, "Plate bounded by rim");

    // A sketch name can itself contain the note marker; only a marker at the start of a note
    // (the string start or just after "; ") begins one.
    let embedded_marker = concat!(
        "no profile of Plate no profile of rim is bounded by exactly `l1` any more (`l1` no longer on it); ",
        "using the profile that shares 1 of its 2 curves",
    );
    assert_eq!(read_back(embedded_marker).sketch, "Plate no profile of rim");

    let lies_name =
        concat!("no profile of Bowl lies east lies right of `l1` any more; ", "using the profile that lies the same way on 2 of those 3 curves");
    let read = read_back(lies_name);
    assert_eq!(read.sketch, "Bowl lies east");
    assert_eq!(read.sides, "right of `l1`");

    let sided_bounded_name = concat!(
        "the profile of Plate bounded by rim that lies inside `l1` is cut by another curve now; ",
        "using the 2 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(sided_bounded_name);
    assert_eq!(read.kind, ProfileFallbackKind::SidedCut);
    assert_eq!(read.sketch, "Plate bounded by rim");
    assert_eq!(read.sides, "inside `l1`");

    // A quoted curve in the sketch name must not be taken as a bounded-cut clause: the sided
    // clause nearest the cut terminator wins and the full sketch name is kept.
    let sided_after_quoted_bounded = concat!(
        "the profile of Plate bounded by `rim` that lies inside `l1` is cut by another curve now; ",
        "using the 2 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(sided_after_quoted_bounded);
    assert_eq!(read.kind, ProfileFallbackKind::SidedCut);
    assert_eq!(read.sketch, "Plate bounded by `rim`");
    assert_eq!(read.sides, "inside `l1`");

    // A quoted curve id may itself contain the structural wording; it must stay one unit and be
    // read as a bounded cut, not split into a sketch name and side clause.
    let curve_id_with_lies = concat!(
        "the profile of Plate bounded by `l1 that lies east`, `a2` is cut by another curve now; ",
        "using the 2 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(curve_id_with_lies);
    assert_eq!(read.kind, ProfileFallbackKind::CutByCurve);
    assert_eq!(read.sketch, "Plate");
    assert_eq!(read.curves, "`l1 that lies east`, `a2`");

    let joined_shared_then_hairline = concat!(
        "no profile of First is bounded by exactly `l1` any more (`l1` no longer on it); using the profile that shares 1 of its 2 curves; ",
        "no profile of Second is bounded by exactly `s2` any more (`s2` no longer on it, a hairline piece the profile search now leaves out); using the profile with the rest of its curves",
    );
    assert_eq!(read_back(joined_shared_then_hairline).kind, ProfileFallbackKind::SharedCurves);

    // A note before a cut note must be read first; otherwise the interface loop leaves it English.
    let shared_before_cut = concat!(
        "no profile of First is bounded by exactly `l1` any more (`l1` no longer on it); using the profile that shares 1 of its 2 curves; ",
        "the profile of Second bounded by `l2` is cut by another curve now; using the 3 pieces inside it (islands inside it stay holes)",
    );
    assert_eq!(read_back(shared_before_cut).kind, ProfileFallbackKind::SharedCurves);
    assert_eq!(read_back(shared_before_cut).sketch, "First");

    // A structural terminator after a sketch name that contains the wording is still found.
    let more_in_name = concat!(
        "no profile of Plate any more (draft) is bounded by exactly `l1` any more (`l1` no longer on it); ",
        "using the profile that shares 1 of its 2 curves",
    );
    assert_eq!(read_back(more_in_name).sketch, "Plate any more (draft)");
    assert_eq!(read_back(more_in_name).kind, ProfileFallbackKind::SharedCurves);

    // CUT wording inside a sketch name must not hide the real shared-curves note after it.
    let cut_in_name = concat!(
        "no profile of Plate is cut by another curve now; using the draft is bounded by exactly `l1` any more (`l1` no longer on it); ",
        "using the profile that shares 1 of its 2 curves",
    );
    let read = read_back(cut_in_name);
    assert_eq!(read.kind, ProfileFallbackKind::SharedCurves);
    assert_eq!(read.sketch, "Plate is cut by another curve now; using the draft");

    // A rejected note must not consume the next note's terminator and name: keep the rejected
    // prefix in `before` and read the valid shared-curves note for `Second`.
    let rejected_then_shared = concat!(
        "no profile of Sketch1 is bounded by exactly curves any more; ",
        "no profile of Second is bounded by exactly `l1` any more (`l1` no longer on it); ",
        "using the profile that shares 1 of its 2 curves",
    );
    let read = read_back(rejected_then_shared);
    assert_eq!(read.kind, ProfileFallbackKind::SharedCurves);
    assert_eq!(read.sketch, "Second");
    assert_eq!(read.before, "no profile of Sketch1 is bounded by exactly curves any more; ");

    // A rejected cut note must not swallow a later cut note either.
    let rejected_then_cut = concat!(
        "the profile of Broken bounded by curves is cut by another curve now; ",
        "the profile of Good bounded by `l1` is cut by another curve now; ",
        "using the 3 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(rejected_then_cut);
    assert_eq!(read.kind, ProfileFallbackKind::CutByCurve);
    assert_eq!(read.sketch, "Good");
    assert_eq!(read.before, "the profile of Broken bounded by curves is cut by another curve now; ");

    // The quote-aware scan compares bytes, so a multi-byte sketch name must not panic: the old
    // `&text[at..]` slice landed inside `É` on the first unquoted offset.
    let unicode_name = concat!(
        "the profile of Équerre bounded by `l1` is cut by another curve now; ",
        "using the 2 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(unicode_name);
    assert_eq!(read.kind, ProfileFallbackKind::CutByCurve);
    assert_eq!(read.sketch, "Équerre");
    assert_eq!(read.curves, "`l1`");

    // Consecutive structural clauses share a space; the last one is the real cut clause and the
    // first is part of the sketch name.
    let repeated_bounded = concat!(
        "the profile of Plate bounded by bounded by `l1` is cut by another curve now; ",
        "using the 2 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(repeated_bounded);
    assert_eq!(read.kind, ProfileFallbackKind::CutByCurve);
    assert_eq!(read.sketch, "Plate bounded by");
    assert_eq!(read.curves, "`l1`");

    // A bounded phrase inside a quoted curve id must not beat the structural sided clause.
    let bounded_in_curve_id = concat!(
        "the profile of Bowl that lies inside `rim bounded by x` is cut by another curve now; ",
        "using the 2 pieces inside it (islands inside it stay holes)",
    );
    let read = read_back(bounded_in_curve_id);
    assert_eq!(read.kind, ProfileFallbackKind::SidedCut);
    assert_eq!(read.sketch, "Bowl");
    assert_eq!(read.sides, "inside `rim bounded by x`");

    for other in [
        "no profile of Sketch1 is bounded by exactly curves any more",
        "no profile of Sketch1 is bounded by exactly `l1` any more (); using the profile that shares x of its 2 curves",
        "the profile of Sketch1 bounded by `l1` is cut by another curve now; using the n pieces inside it (islands inside it stay holes)",
        "some other warning",
    ] {
        assert!(profile_fallback_parts(other).is_none(), "{other}");
    }
}

#[test]
fn a_left_out_loop_note_reads_back_beside_its_neighbours() {
    const GONE: &str = "any more (each of those curves deleted or made construction); leaving it out of the feature";
    let gone = format!("no profile of Holes is bounded by exactly `c1`, `c2` {GONE}");
    let read = read_back(&gone);
    assert_eq!(read.kind, ProfileFallbackKind::Gone);
    assert_eq!((read.before, read.after), ("", ""));
    assert_eq!((read.sketch, read.curves), ("Holes", "`c1`, `c2`"));

    // The wording inside the sketch name: the last structural clause is the note's.
    let named = format!("no profile of Plate is bounded by exactly rim {GONE} is bounded by exactly `c1` {GONE}");
    let read = read_back(&named);
    assert_eq!(read.kind, ProfileFallbackKind::Gone);
    assert_eq!(read.sketch, format!("Plate is bounded by exactly rim {GONE}"));
    assert_eq!(read.curves, "`c1`");

    // Joined before a shared-curves note: the shared note's tail is not taken for this one.
    let then_shared = format!(
        "an earlier warning; no profile of First is bounded by exactly `c1` {GONE}; {}",
        "no profile of Second is bounded by exactly `l1` any more (`l1` no longer on it); using the profile that shares 1 of its 2 curves"
    );
    let read = read_back(&then_shared);
    assert_eq!(read.kind, ProfileFallbackKind::Gone);
    assert_eq!((read.before, read.sketch, read.curves), ("an earlier warning; ", "First", "`c1`"));
    let next = read_back(read.after);
    assert_eq!((next.kind, next.before, next.sketch), (ProfileFallbackKind::SharedCurves, "; ", "Second"));

    // And after one: both are read, in order.
    let after_hairline = format!(
        "{}; no profile of Second is bounded by exactly `c3` {GONE}",
        "no profile of Quarter is bounded by exactly `s1`, `s2` any more (`s2` no longer on it, a hairline piece the profile search now leaves out); using the profile with the rest of its curves"
    );
    let read = read_back(&after_hairline);
    assert_eq!(read.kind, ProfileFallbackKind::Hairline);
    let next = read_back(read.after);
    assert_eq!((next.kind, next.sketch, next.curves, next.after), (ProfileFallbackKind::Gone, "Second", "`c3`", ""));

    for other in [
        "no profile of Holes is bounded by exactly `c1` any more (each of those curves deleted); leaving it out of the feature".to_string(),
        format!("no profile of Holes is bounded by exactly the curves [\"c1\"] {GONE}"),
    ] {
        assert!(profile_fallback_parts(&other).is_none(), "{other}");
    }
}

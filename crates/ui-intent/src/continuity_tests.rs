use super::*;
use crate::form::Element;

#[test]
fn every_level_has_its_word_and_a_label_that_names_its_code() {
    for level in 0..=HIGHEST {
        assert_eq!(word(level), format!("g{level}"));
        assert_eq!(parse(word(level)), Some(level));
        assert_eq!(parse(&format!(" G{level} ")), Some(level));
        // The friendly name first, the code after it: "Curvature (G2)".
        assert!(label(level).ends_with(&format!(" (G{level})")), "{}", label(level));
        assert!(tip_id(level).starts_with("ui.continuity_") && tip_id(level).ends_with("_tip"), "{}", tip_id(level));
    }
    for bad in ["", "g5", "curvature", "g 1"] {
        assert_eq!(parse(bad), None, "{bad:?}");
    }
}

#[test]
fn a_feature_shows_only_the_levels_it_builds() {
    let match_levels = Levels::new(1, 3);
    assert_eq!(match_levels.labels(), &["Tangent (G1)", "Curvature (G2)", "Curvature change (G3)"]);
    assert_eq!(Levels::new(0, 9).labels().len(), HIGHEST + 1, "clamped to G4");
    assert_eq!(Levels::new(3, 1).labels(), &["Tangent (G1)"], "a reversed run is one level");
    let help = match_levels.help(|id| id.to_string(), Some("note"));
    assert_eq!(help.lines().collect::<Vec<_>>(), [tip_id(1), tip_id(2), tip_id(3), "note"]);
    assert_eq!(match_levels.help(|id| id.to_string(), None).lines().count(), 3);
}

/// The field shows the chosen level, writes back what is picked, and a level the feature does
/// not build shows (and becomes) its lowest.
#[test]
fn the_field_round_trips_the_level() {
    let levels = Levels::new(1, 3);
    let shown = |level: &mut usize, pick: Option<usize>| {
        field("cont", "Continuity", level, levels, "help", |mut f| {
            let Element::Choice { selected, options, .. } = &mut f.element else { panic!("a choice") };
            let at = **selected;
            assert_eq!(options.len(), 3);
            if let Some(pick) = pick {
                **selected = pick;
            }
            assert_eq!(f.help, Some("help"));
            at
        })
    };
    let mut level = 2;
    assert_eq!(shown(&mut level, None), 1);
    assert_eq!(level, 2);
    assert_eq!(shown(&mut level, Some(2)), 1);
    assert_eq!(level, 3);
    let mut level = 0;
    assert_eq!(shown(&mut level, None), 0);
    assert_eq!(level, 1, "G0 is not offered: the lowest offered");
}

/// The own option comes first and is `None`; the levels follow it.
#[test]
fn the_field_with_its_own_option_round_trips() {
    let levels = Levels::new(1, 2);
    let shown = |level: &mut Option<usize>, pick: Option<usize>| {
        field_with_own("cont", "Continuity", "Natural", level, levels, "help", |mut f| {
            let Element::Choice { selected, options, .. } = &mut f.element else { panic!("a choice") };
            assert_eq!(*options, &["Natural", "Tangent (G1)", "Curvature (G2)"]);
            let at = **selected;
            if let Some(pick) = pick {
                **selected = pick;
            }
            at
        })
    };
    let mut level = None;
    assert_eq!(shown(&mut level, None), 0);
    assert_eq!(level, None);
    assert_eq!(shown(&mut level, Some(2)), 0);
    assert_eq!(level, Some(2));
    assert_eq!(shown(&mut level, None), 2);
    let mut level = Some(4);
    assert_eq!(shown(&mut level, None), 0, "a level not offered shows the own option");
    assert_eq!(level, None);
}

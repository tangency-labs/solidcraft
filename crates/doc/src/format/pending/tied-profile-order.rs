//! A sketch lists profiles largest first, so rounding in the areas decides the order of profiles
//! of one area, such as the lobes two crossed ellipses cut; nothing new is saved. #29898 (areas
//! summed about a loop's first point, not the origin) changed that rounding, so an older design's
//! pick of such a lobe by its place in the list took another lobe. A design saved before #29898
//! has its picks by place (`indices`) rewritten as it opens, from the order the profiles had when
//! areas were summed about the origin to their order now. Where a curve is an arc, those areas'
//! last digits came from the system the design was saved on: see [`Former::OfSomeSystem`].
//!
//! Which designs that is: format 88 and older. #29898 merged after 0.61.0 folded format 88 and
//! before 0.62.0 folded format 89, so every release from 0.62.0 on, the nightlies from 2026-12-12
//! and every later build saved picks in the new order, and the step leaves them alone. A design
//! saved by a main build between the two folds says format 89 with changes pending and may come
//! from either side of #29898; it is taken as saved after it, as most such builds were.
//!
//! Test builds on scx from 2026-12-17 to APP-196 listed profiles of one area in the order their
//! loops are found, and recorded this name: `tied-profiles-largest-first.rs` follows their picks.
//! This name must stay: designs those builds saved say it.
use crate::profile_places::Former;
use solidcraft_sketch::AreaSums;

/// The last design format written before #29898 changed the order of tied profiles.
const LAST_FORMAT_BEFORE_29898: u32 = 88;

/// Every pick by place says it is one.
pub const TEXT_WORDS: &[&str] = &["indices"];

/// Runs once per design, as every pending step does (`format_pending` records it), and a design
/// this build saves says a format past 88, so it never runs on picks already in the new order.
pub fn text_step(text: &str, _applied: Option<&[String]>) -> crate::Result<Option<String>> {
    crate::profile_places::follow(text, Former::OfSomeSystem(AreaSums::AboutOrigin), |version| version <= LAST_FORMAT_BEFORE_29898)
}

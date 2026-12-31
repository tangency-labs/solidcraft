//! Split Body saves `passed_by_once`: a solid of the body that the tool passes by comes out once
//! (#40668). An older design has no such field and gets that solid once for each side of the cut,
//! as it was saved, so a feature that uses or removes either copy still finds it. The last release
//! warns about the newer format number, opens what it can read and keeps the rest: it ignores
//! `passed_by_once` and gives both copies.

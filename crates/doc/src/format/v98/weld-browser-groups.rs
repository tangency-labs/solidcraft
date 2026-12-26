//! Browser groups and order lists may be for the Welds folder (`folder: "welds"`) or the
//! Annotations folder's weld symbols (`folder: "weld_symbols"`), holding weld ids as their items,
//! in component 0 (W41). Older designs need no transformation: they have no such groups, and their
//! welds list as they always did. The last release opens the design with a notice that it comes
//! from a newer format and drops these groups as groups of a folder it does not know, so its welds
//! list ungrouped; saving there loses the groups.

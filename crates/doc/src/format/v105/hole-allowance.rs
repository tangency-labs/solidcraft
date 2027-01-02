//! A Hole can save `"allowance"`, a length expression (#36051): the hole is drilled that much
//! wider (narrower when it is negative) than the size it has without it, its `diameter`, its
//! bolt's ISO 273 size or its thread's drill, so one parameter can give every hole a printer's
//! allowance. A clearance hole's record can save `"head_diameter"` and `"far_head_diameter"`, the
//! counterbore's or countersink's diameter text its screw `head` gave the near recess and the far
//! seat (`far: "same"`): a recess whose diameter is still that text grows by the allowance too. An
//! older design has none of them and needs no step: its holes keep their sizes and save the same
//! bytes, and a recess of theirs counts as given. The last release opens such a design with the
//! newer-file warning and drills the hole and its recesses at their sizes without the allowance,
//! because its typed reading leaves the fields out; saving there keeps them, as `newer_file` does.

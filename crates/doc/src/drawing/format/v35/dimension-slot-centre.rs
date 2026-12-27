//! A drawing's named point (`ModelPoint`) can now be the centre of a slot: two named edges, its round
//! ends, saved with `"end_of_first": "slot_centre"` (#38838). Older drawings have no such point and
//! open unchanged; nothing in them is rewritten. The last release doesn't know the `slot_centre`
//! value: it warns about the newer drawing format number, opens the rest of the drawing, and sets
//! aside each record with such a point, keeping it as it was saved through a save.

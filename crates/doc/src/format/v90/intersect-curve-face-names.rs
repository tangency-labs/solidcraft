//! A sketch link made with Intersect can save `curve_edges`: for each of its curves, in the order
//! of the link's curves, the persistent name of the model face that section curve lies on
//! (`F<feature>:...`, the name of a face, not of an edge), empty for a curve no one face names
//! exactly. When a parameter moves the model so far that the section comes back in another order,
//! the fresh pieces are matched to the link's curves by these names, so a curve keeps its id with
//! its face (#29144). Older designs have no names on an Intersect link (empty): such a link is
//! matched by shape and order, exactly as before, and records the names the next time it is
//! refreshed. The last release warns about this newer design format and keeps the field it
//! cannot read; it refreshes an Intersect link without updating those names, so a design edited
//! there is matched by shape and order again where its names no longer fit its curves.

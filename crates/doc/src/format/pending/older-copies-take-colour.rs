//! A design saved before the bodies a Pattern or Mirror of features makes took their source's
//! material (`model-cache-copied-from`, #41598) now gives them its appearance and identification
//! colour too, as it opens (#45079): each copy that has none of its own gets an entry under its
//! name, and the next save writes it. A design saved since that change opens as it was saved. No
//! step is needed: the copies' sources are known only once the design is evaluated. The last release
//! opens a design saved with these entries with its notice of a newer format and shows them.

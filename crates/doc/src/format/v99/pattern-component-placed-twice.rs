//! A Pattern of components may list one component more than once: two of its placements picked
//! for one pattern (#34451). Each of that component's picked placements is then saved in `seeds`,
//! in the order it is listed, its first placement included, and its copies are a block per listing
//! in `occurrences`. An older design lists a component twice only when a script named it twice,
//! with no `seeds`: every listing is still copied from the component's first placement, as it was
//! then, so nothing is rewritten. The last
//! release warns about the newer format and copies every listing of such a component from the same
//! placement, so the copies of its second placement sit over those of its first until it is saved
//! again by a release that reads this.

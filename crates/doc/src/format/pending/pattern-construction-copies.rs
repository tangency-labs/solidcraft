//! A Pattern's `features` may be construction planes, axes and points (#26900). Each copy is
//! construction geometry of its own without a feature, known by an id out of reach of feature ids
//! (`construct::copy_id`: the pattern's id, which source it copies and its instance), and a sketch,
//! plane or other feature that stands on a copy saves that id where it saves a construction's.
//! An older design has no such pattern and no such id, and opens as it did. The last release warns
//! about the newer format number and opens what it can read: it cannot copy construction
//! geometry, so the pattern fails, and what stands on its copies reports a missing construction.

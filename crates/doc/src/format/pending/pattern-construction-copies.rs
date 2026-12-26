//! A Pattern's `features` may be one construction plane, axis or point (#26900). Each copy is
//! construction geometry of its own without a feature, known by an id out of reach of feature ids
//! and below 2^53 (`construct::copy_id`: the pattern's id, the source's place in `features` and its
//! instance), and a sketch, plane or other feature that stands on a copy saves that id where it
//! saves a construction's. A design from before this has no such id. A pattern in it that lists
//! construction geometry failed to build ("cannot be patterned or mirrored yet"): one that lists a
//! single construction now makes its copies, and one that lists it with anything else still fails,
//! saying why. The last release warns about the newer format number and opens what it can read: it
//! cannot copy construction geometry, so the pattern fails, and what stands on its copies reports a
//! missing construction.

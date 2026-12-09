//! Save the id a spot weld's point has in the system it came from (#24180): a fixed point pick's
//! `source`, `{id, system?}`, on the point so spots that share one weld keep their own ids, and
//! apart from the weld's label. An id is used once in a system, and once among the points with no
//! system. Older designs have none, and nothing changes for them. The last release warns about the
//! newer format and preserves the weld data it cannot read when saving.

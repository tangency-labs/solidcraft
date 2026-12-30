//! An Import's product tree can say `18446744073709551615` (`u64::MAX`) in `items`, where it says
//! which solid of the STEP file each body is: this body is a mesh or another shape that stands in
//! for one of several bodies of its part, and nothing in the file says for which. The bodies it
//! stands in for keep their own entries, with their names, for a later read that has them. Older
//! designs have no such entry, so nothing in them is rewritten. The last release warns about the
//! newer format number and opens the design. It looks for a solid of that number, finds none, and
//! brings in the bodies it reads from the file under the names the file gives them.

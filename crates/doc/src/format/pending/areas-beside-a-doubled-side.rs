//! An area of a sketch beside another one is found where a side of it in lines and arcs is drawn twice
//! (#44824), and stands in the list of areas from then on. Nothing new is saved. An older design that
//! picks an area by its number has the number of the list without that one: as it opens, the number is
//! put right by the sketch itself (`renumber_profiles` in `format.rs`), not by a step here. The last
//! release warns about the newer format number, opens the design, and counts without that area.

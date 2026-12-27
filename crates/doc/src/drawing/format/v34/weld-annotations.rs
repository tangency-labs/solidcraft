//! Drawings save their weld symbols (#33763): weld annotations (`weld_annotations`) on their views,
//! each with what it points at by name (an edge or a curved face's outline), its elbow's place on
//! paper, the weld it spells and whether it asks for ISO 2553 system B (its convention follows the
//! drawing's drafting profile). An older drawing has none of them
//! and opens unchanged. The last release warns about the newer format number, opens what it can read
//! and keeps the rest: it sets the weld annotations aside and writes them back when it saves.

//! Drawings save their edge indications (#37705): edge indications (`edge_indications`) on their
//! views, each with the edge it points at by name, its symbol's place on paper, its limits and, if
//! set, their direction and that they hold all round. An older drawing has none of them and opens
//! unchanged. The last release warns about the newer format number, opens what it can read and
//! keeps the rest: it sets the edge indications aside and writes them back when it saves.

//! Save that a weld symbol's tail has its items below one another (W550): `tail_lines` in a
//! `symbol_look` (a weld's settings) and in `weld_symbol_look` (the design's default). Left out where
//! it is not set, and older designs have none: their tails stay on one line. The last release warns
//! about the newer format number, opens what it can read and keeps the rest.

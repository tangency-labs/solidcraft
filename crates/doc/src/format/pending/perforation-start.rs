//! A `sheet_perforate` feature over a whole sheet saves `start` (`[along, across]`, mm): where its
//! rows start from the lower left corner of the panel the flat is taken from. An older design has
//! none, and its rows started from the corner of the finished flat: opening it gives each field the
//! start that leaves every hole where it is, so it needs no rewrite here. A field inside a sketch's
//! outline starts from the outline's corner, as before. The last release refuses a design with this
//! change (the newer format number).

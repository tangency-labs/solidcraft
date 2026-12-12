//! A fillet saves `overflow`: `keep_edges` (a round bigger than a face beside its edge ends on that
//! face's far edge and keeps it, what a new fillet gets) or `roll_past` (it rolls past the edge on
//! the face continued and swallows it), #30466. Every save writes it, whatever its value, so each
//! saved design states its own choice. An older design has none, and its fillets read as
//! `roll_past` and rebuild as they were (until 2027-01-10, when a missing field reads as
//! `keep_edges`, #30576). The last release warns about the newer format, opens what it can read and
//! keeps the rest: it ignores `overflow` and builds every fillet rolling past.

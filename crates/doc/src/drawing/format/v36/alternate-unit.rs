//! A drawing can show its dimensions' lengths in a second unit (#22084): `alternate_unit`, such as
//! `{"unit": "in", "decimals": 3, "place": "brackets"}` (after the first value, in brackets) or
//! with `"place": "below"` (on a line under it). A dimension can choose its own (`{"unit": {...}}`)
//! or none (`"none"`). Written only when set. An older drawing has none and reads as it did, in one
//! unit. The last release warns about the newer format number, opens what it can read and keeps the rest.

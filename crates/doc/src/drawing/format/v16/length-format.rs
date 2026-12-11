//! A drawing can write the length of its dimensions as fractional inches (`length_format`:
//! `{"fractional_inch": {"denominator": 16}}`, rounded to the nearest 1/2 to 1/64) where its length
//! unit is the inch. Written only when it is not the decimal. An older drawing has none and reads as
//! it did: decimal. The last release warns about the newer format number, opens what it can read and
//! keeps the rest.

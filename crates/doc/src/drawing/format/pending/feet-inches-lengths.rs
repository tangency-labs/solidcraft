//! A drawing's `length_format`, and a dimension's own, may be a third value (#35953):
//! `{"feet_inches": {"denominator": 16}}`, which writes a length as `10' 3 1/2"`, rounded to the
//! nearest 1/2 to 1/64 of an inch, where the length unit is the inch or the foot. Saved only when it
//! is chosen. An older drawing keeps the format it has, or none, and reads as it did. The last
//! release does not know the value: it warns about the newer format number, opens what it can read
//! and keeps the drawing as saved.

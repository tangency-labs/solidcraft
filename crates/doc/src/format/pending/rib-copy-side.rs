//! A `rib` feature's `copies_keep_side`, saved only when true, which new ribs and webs are: a
//! mirrored or patterned copy of a one-sided wall along the sketch's normal grows to the side the
//! wall itself took (#37240), where a copy decided again from its own sketch plane and, with
//! bodies on both sides, a mirrored one went the other way. Older designs need no transformation:
//! without the field each copy decides again, as before. The last release warns about the newer
//! format, opens what it can read and keeps the field it cannot read when saving.

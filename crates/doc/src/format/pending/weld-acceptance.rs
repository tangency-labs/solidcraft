//! Save whose limits a design's welds are accepted by (#40780): `weld_acceptance`, `iso5817` or
//! `aws_d1_1`; saved only when it is not `from_symbols`, the symbols' standard deciding as before.
//! Older designs have none, and their welds are judged as they were; a choice a build does not know
//! is read as `from_symbols`. The last release warns about the newer format, keeps judging by the
//! symbols' standard, and keeps the field it cannot read when saving.

//! Save a design's weld symbol standard (#24180 W42): `weld_standard`, one of `iso2553_2019_a`,
//! `iso2553_2019_b` or `aws_a2_4_2020`, which new welds take when they name none; saved only when
//! set. Older designs have none, and nothing changes for them; a standard a build does not know is
//! dropped on reading. The last release warns about the newer format and keeps the field it cannot
//! read when saving.

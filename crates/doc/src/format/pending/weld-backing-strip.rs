//! A butt weld's `root` can be `backing_permanent` or `backing_removable` (a backing strip left in
//! place or taken off after welding, ISO 2553:2019 `M` and `MR`), and its picks can have a
//! `backing` group: the face of the strip the root lies on (T50). Older designs have neither and
//! read as before. The last release refuses either value when it checks the design's welds, so it
//! does not open a design that has one.

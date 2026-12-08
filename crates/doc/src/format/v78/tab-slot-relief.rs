//! A `tab_slot` feature can hold router reliefs: `relief` (`dogbone` or `tbone`), the router
//! bit's `bit_diameter`, the T-bone `relief_side` and `relief_tab_roots`. Older designs have none
//! of them and are cut as before (no reliefs), so nothing in them is rewritten. The last release
//! opens a design that has them with a warning about the newer format, keeps the fields it
//! cannot read and saves them back as they were.

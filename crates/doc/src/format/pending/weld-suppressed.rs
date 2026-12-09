//! Save a weld turned off (#24180 W36): `suppressed: true` on its record, written only when set.
//! Older designs have none, and nothing changes for them. The last release refuses a weld record
//! with the field (its records deny unknown fields), so a design with a suppressed weld needs this
//! version to open.

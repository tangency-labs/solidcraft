//! Save the corners of a weld's path the user turned one by one in the Weld panel's preview:
//! `corners_at`, each a point at the corner and how it turns (`corners`' values). A weld that
//! picked no single corner saves none, and older designs have none: every corner turns as the
//! weld's `corners` says. The last release warns about the newer format and preserves the weld
//! data it cannot read when saving.

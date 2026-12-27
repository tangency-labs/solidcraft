//! A design saves its materials' contact properties (`material_contacts`, by material name:
//! static and dynamic friction and restitution), set with `material.contact`, which the OpenUSD
//! physics export writes as physics materials. Older designs have none, so a simulator uses its
//! own friction, as before. The last release warns about the newer format number and opens the
//! design without them.

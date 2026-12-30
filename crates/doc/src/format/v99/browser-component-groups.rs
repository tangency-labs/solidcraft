//! Browser groups (`browser_groups`, `browser_order`, and `visibility.hidden_folders` keys
//! `<scope>/g<id>`) can now organize child component occurrences under `folder: "components"`,
//! storing placed occurrence ids as string item keys and nested groups up to 8 levels. Older
//! designs have no `"components"` groups and open unchanged. The last release warns about the
//! newer format number, opens the design with its geometry and keeps the groups when saving.

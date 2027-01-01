//! Rib and Web save each end's stop mode and optional distance or support clearance.
//! Older designs use Automatic at both ends and keep their Extend ends behavior.
//! The last release warns and preserves the new fields on save, but builds the
//! original wall length without the end settings.

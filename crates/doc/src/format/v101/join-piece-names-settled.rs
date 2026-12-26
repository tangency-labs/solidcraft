//! A design saves `pieces_named_before` (`true`) while its joins from an older build have not been given
//! their record of which piece keeps the body's name (`name_kept_by`, #37253), so the next open does it.
//! A design without this mark may hold such joins too, without saying so: the first build to store the
//! record skipped it for some designs, and then saved them as its own. The open looks at the joins of
//! each of these designs again and leaves those that have a record as they are, so no step is needed.
//! The last release opens a design with the mark with a warning about the newer format and keeps
//! everything in it.

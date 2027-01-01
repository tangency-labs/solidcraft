//! A point cloud's property may be one SolidCraft worked out (#39298): its record then has
//! `neighbours`, over how many nearest neighbours of each point the property Spacing was taken, so
//! that reading the cloud's file again works it out again. Its numbers are saved as those of the
//! file's properties are. A property of the file says nothing; older designs need no migration step.
//!
//! The last release opens a design that has it with the newer-file warning (`newer_file`): it
//! colours and filters by Spacing as by any property, and drops it when it reads the file again.

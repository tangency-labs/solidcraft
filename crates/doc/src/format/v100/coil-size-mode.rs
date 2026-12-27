//! A coil keeps how it was sized: the dialog's Size by mode, the height as typed and what the
//! height measures (`sizing` on a `coil` feature, so editing reopens it as it was made). It is
//! saved only when the coil was sized by height: older designs have none, and their coils open
//! and edit as they always did, showing revolutions and pitch.
//! The last release warns about the newer format, opens what it can read and keeps the rest:
//! it reads such a coil without `sizing`, and saving it drops the field.

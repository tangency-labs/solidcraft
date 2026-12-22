//! Visibility saves the occurrence paths where a sketch is hidden while another copy shows.
//! Older designs have no such paths. The last release warns about the newer format number,
//! and shows the shared sketch setting. Saving in that release can lose these paths if an
//! edit removes the last visibility setting it knows about.

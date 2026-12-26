//! Amalgamate tool sources keep `parameters`, an optional map of the tool design's parameter
//! names to expressions applied on top of its configuration row. Missing means no overrides;
//! older designs and their embedded geometry rebuild unchanged. Editing values reads the tool
//! again. The last release warns about this newer format and preserves fields it cannot read.

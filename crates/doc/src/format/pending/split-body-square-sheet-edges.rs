//! A new Split Body on sheet metal saves `square_sheet_edges` when true.
//! A plane then cuts each piece square to the stock, leaving clearance for
//! an angled cut. Without the field, older designs keep their original solid
//! split, section names and body selection point. No data is rewritten.
//! The last release warns about the newer format, opens what it can read
//! using the original solid split, and preserves the unknown field on save.

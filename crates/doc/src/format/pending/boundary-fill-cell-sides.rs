//! A Boundary Fill saves for each picked cell which tool bodies it lies in and outside, and the way
//! towards it from each plane (`cell_sides`, #45357), with the cell point it was picked by. A design
//! without it takes the cell its point is in on every rebuild, as before; an edit of the fill saves
//! the sides of that cell. The last release warns and keeps the field on save, but goes by the point.
//! A point picked anew there no longer matches the saved one, so it chooses the cell here too.

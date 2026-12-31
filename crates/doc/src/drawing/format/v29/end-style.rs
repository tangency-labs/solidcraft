//! A sheet can save `terminator`, how its dimension lines, leaders and balloons' leaders end
//! (`filled_arrow`, `closed_arrow`, `open_arrow`, `oblique`, `dot`, `open_circle` or `none`), and a
//! dimension can save its own for each end over its sheet's, `first_end` and `second_end`. A sheet
//! or dimension saved without one reads as the filled arrow every drawing had before and saves
//! without it, so older drawings keep their format and bytes with no upgrade step. The last release warns about the newer drawing format,
//! opens what it can read and keeps the rest.

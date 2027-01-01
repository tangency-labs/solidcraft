//! Save a plug weld's depth of filling: size `s`, the height it is filled to above the part below
//! (ISO 2553:2019 5.6, 5.7), and `penetration` "partial" with it. A plug with no `s`, and every older
//! design, fills its hole. A flat plug may now save no size at all, as an edge weld may: its `h` is the
//! crown or dip of a curved face only. Older designs keep the `h` they saved. The last release refuses a
//! plug with `s` or with no size, warns about the newer format and preserves the weld data it cannot read
//! when saving.

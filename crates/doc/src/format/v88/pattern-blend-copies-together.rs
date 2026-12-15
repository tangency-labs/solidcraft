//! A pattern saves `blend_copies_together: true` when it is made: its copies of a fillet or chamfer
//! that cannot meet are blended in one kernel call, not one by one (#27889), and their rounds are
//! named after the edges they round. An older design has none: its copies are blended one by one,
//! as before, and keep the names by place (`F<pattern>:face:<k>`) its later features picked them
//! by. Editing an older pattern keeps it so. The last release refuses a design with this change
//! (the newer format number).

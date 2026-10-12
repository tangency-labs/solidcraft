//! Manufacturing data is saved: `manufacture`, the tool library and the setups with their
//! operations. A design from before the change has none and needs no transformation: it opens
//! with an empty library and no setups. The last release refuses a design that has it (it asks
//! for an update) instead of opening it and dropping its setups on the next save.

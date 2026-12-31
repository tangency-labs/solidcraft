//! A Form saves what Finish makes: `"result": "solid"` or `"result": "surface"` in its
//! definition (Create Form on the Model tab starts a solid Form, on the Surface tab a surface
//! Form, and the Form's card switches it). A design saved before has no `result`, and its Forms
//! make what they always did: a solid of a closed cage and a surface of an open one. The last
//! release warns about the newer format number, opens what it can read and keeps the rest.

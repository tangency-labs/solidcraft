pub use crate::facets::rim::{Rim, reconstruct};
use serde_json::{Value, json};
pub fn features(rim: &Rim, id: usize, name: &str) -> [Value; 2] {
    [
        json!({"id":id,"component":1,"name":if rim.inward {"Inner rim profile"}else{"Rim profile"},"type":"sketch","suppressed":false,
          "plane":{"type":"custom","plane":{"origin":rim.base,"x_dir":[1,0,0],"y_dir":[0,1,0]}},
          "sketch":{"points":[{"id":"origin","pos":[0,0],"fixed":true}],"curves":[
          {"id":"c1","type":"circle","c":0,"r":rim.outer,"construction":false},
          {"id":"c2","type":"circle","c":0,"r":rim.inner,"construction":false}],
          "constraints":[],"counters":{"c":2}}}),
        json!({"id":id+1,"component":1,"name":if rim.inward {"Inner rim wall"}else{"Cylindrical rim"},"suppressed":false,"type":"extrude",
          "sketch":id,"profiles":{"type":"curves","loops":[["c1"]],"sides":[[{"curve":"c1","side":"inside"}]]},
          "extent":{"distance":rim.height.to_string(),"direction":"positive","convention":"total_distance"},
          "operation":if rim.inward {"cut"}else{"join"},"participants":[name]}),
    ]
}

//! Read 18 retained f32 words followed by another row, print exact f32 bits.
#![allow(dead_code)]
mod filtered;
use filtered::make_anchor;
use std::io::{self,BufRead};
fn main() -> Result<(),Box<dyn std::error::Error>>{
    for line in io::stdin().lock().lines(){
        let line=line?;
        let words:Vec<f32>=line.split_whitespace().map(|x|x.parse::<u32>().map(f32::from_bits)).collect::<Result<_,_>>()?;
        assert_eq!(words.len(),18);
        let vec=|k:usize|<[f32;3]>::try_from(&words[k*3..k*3+3]).unwrap();
        if let Some(a)=make_anchor(vec(0),vec(1),vec(2),[vec(3),vec(4),vec(5)]) {
            print!("{}",u8::from(a.entry));
            for x in a.base.into_iter().chain(a.high).chain(a.low).chain(a.radius) {
                print!(" {}",x.to_bits());
            }
            println!();
        } else {println!("-");}
    }
    Ok(())
}

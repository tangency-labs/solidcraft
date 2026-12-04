#[allow(dead_code)]
mod filtered;
use filtered::{Candidate,intersect};
use std::io::{self,BufRead};

fn main() -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        let line=line?;
        let v:Vec<f32>=line.split_ascii_whitespace()
            .map(|w|f32::from_bits(u32::from_str_radix(w,16).expect("f32 bits in hex"))).collect();
        assert_eq!(v.len(),18);
        let pt=|p:usize| [v[p],v[p+1],v[p+2]];
        match intersect(pt(0),pt(3),pt(6),[pt(9),pt(12),pt(15)]) {
            Candidate::Hit{travel,entry}=>println!("hit {} {:016x} {:016x}",u8::from(entry),travel.low.to_bits(),travel.high.to_bits()),
            Candidate::Miss=>println!("miss"),
            Candidate::NeedsExact=>println!("exact"),
        }
    }
    Ok(())
}

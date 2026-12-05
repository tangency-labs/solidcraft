use naga::{front::wgsl::parse_str, TypeInner};
fn main() -> Result<(),Box<dyn std::error::Error>> {
    let path=std::env::args().nth(1).ok_or("missing shader source path")?;
    let text=std::fs::read_to_string(path)?;
    let st=text.find("struct Ray {").ok_or("missing shader Ray")?;
    let end=text[st..].find("};").ok_or("unterminated shader Ray")?;
    let snippet=&text[st..st+end+2];
    let module=parse_str(snippet).map_err(|e|e.emit_to_string(snippet))?;
    let ray=module.types.iter().find(|(_,t)|t.name.as_deref()==Some("Ray")).ok_or("missing Ray")?.1;
    let TypeInner::Struct {members,span}=&ray.inner else {return Err("Ray not a struct".into());};
    let names:Vec<_>=members.iter().map(|m|(m.name.as_deref().unwrap_or(""),m.offset)).collect();
    assert_eq!((*span,names.len()),(176,11));
    assert_eq!(&names[6..],&[("shadow_segment",96),("shadow_origin",112),("transport_low",128),("state",144),("medium",160)]);
    println!("Ray span {span}; segment 96; shadow origin 112; transport low 128; state 144; medium 160");
    Ok(())
}

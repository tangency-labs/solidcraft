//! Conservative CPU fast-path model. Escalate an undecidable case; never tie on rounded t.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds { pub low: f64, pub high: f64 }
impl Bounds {
    fn exact(v: f64) -> Self { Self { low: v, high: v } }
    fn rounded(low: f64, high: f64) -> Self {
        Self { low: low.next_down(), high: high.next_up() }
    }
    fn add(self, r: Self) -> Self { Self::rounded(self.low+r.low,self.high+r.high) }
    fn sub(self, r: Self) -> Self { Self::rounded(self.low-r.high,self.high-r.low) }
    fn neg(self) -> Self { Self { low: -self.high, high: -self.low } }
    fn mul(self, r: Self) -> Self {
        let q = [self.low*r.low,self.low*r.high,self.high*r.low,self.high*r.high];
        Self::rounded(q.into_iter().fold(f64::INFINITY,f64::min),
                      q.into_iter().fold(f64::NEG_INFINITY,f64::max))
    }
    fn over_positive(self, r: Self) -> Option<Self> {
        if r.low<=0.0 { return None; }
        let q=[self.low/r.low,self.low/r.high,self.high/r.low,self.high/r.high];
        q.into_iter().all(f64::is_finite).then(||Self::rounded(
            q.into_iter().fold(f64::INFINITY,f64::min),
            q.into_iter().fold(f64::NEG_INFINITY,f64::max)))
    }
}
type V = [Bounds;3];
fn sub(a:V,b:V)->V { std::array::from_fn(|i|a[i].sub(b[i])) }
fn add(a:V,b:V)->V { std::array::from_fn(|i|a[i].add(b[i])) }
fn dot(a:V,b:V)->Bounds { a[0].mul(b[0]).add(a[1].mul(b[1])).add(a[2].mul(b[2])) }
fn cross(a:V,b:V)->V {
    std::array::from_fn(|i|a[(i+1)%3].mul(b[(i+2)%3]).sub(a[(i+2)%3].mul(b[(i+1)%3])))
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Candidate { Miss, Hit { travel: Bounds, entry: bool }, NeedsExact }
/// Model for uploaded retained f32 geometry/direction. Origin is an explicit
/// two-word expansion. Inputs are exact binary values, not estimated CAD points.
pub fn intersect(hi:[f32;3], lo:[f32;3], d:[f32;3], tri:[[f32;3];3])->Candidate {
    if hi.iter().chain(&lo).chain(&d).chain(tri.iter().flatten())
        .any(|v| !v.is_finite() || v.abs()>1.0e12)
        || d==[0.;3] { return Candidate::NeedsExact; }
    let cv=|v:[f32;3]|v.map(|s|Bounds::exact(f64::from(s)));
    let [a,b,c]=tri.map(cv); let d=cv(d);
    let rel=add(sub(cv(hi),a),cv(lo));
    let e=sub(b,a); let f=sub(c,a);
    let p=cross(d,f); let q=cross(rel,e);
    let determinant=dot(e,p);
    let entry=determinant.low>0.0;
    if determinant.low<=0.0 && determinant.high>=0.0 { return Candidate::NeedsExact; }
    let sign=|p:Bounds|if entry {p} else {p.neg()};
    let det=sign(determinant);
    let u=sign(dot(rel,p)); let v=sign(dot(d,q)); let w=det.sub(u.add(v));
    let tnum=sign(dot(f,q));
    let signs=[u,v,w,tnum];
    if signs.iter().any(|b| b.high<0.0) { return Candidate::Miss; }
    if signs.iter().any(|b| b.low<=0.0) { return Candidate::NeedsExact; }
    match tnum.over_positive(det) {
        Some(travel)=>Candidate::Hit {travel,entry},
        None=>Candidate::NeedsExact,
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Order { First, Second, NeedsExact }
/// This proof says which precedes the other; orientation is never a tie-breaker.
pub fn order(a:Bounds,b:Bounds)->Order {
    if a.high<b.low { Order::First } else if b.high<a.low { Order::Second }
    else { Order::NeedsExact }
}

#[cfg(test)] mod tests {
    use super::*;
    fn plane(x:f32)->[[f32;3];3] { [[x,0.,0.],[x,0.,2.],[x,2.,0.]] }
    fn hit(c:Candidate)->Bounds { match c {Candidate::Hit{travel,entry:true}=>travel,_=>panic!("{c:?}")} }
    #[test] fn f32_travel_tie_is_ordered_when_intervals_do_not_overlap() {
        let r=[-10000.,0.25,0.5];let v=[1.,0.,0.];
        let a=hit(intersect(r,[0.;3],v,plane(1.0)));
        let b=hit(intersect(r,[0.;3],v,plane(1.0_f32.next_up())));
        assert_eq!(a.low as f32,b.low as f32);
        assert_eq!(order(a,b),Order::First);assert_eq!(order(b,a),Order::Second);
        assert_eq!(order(a,a),Order::NeedsExact);
    }
    #[test] fn certifies_split_coordinates_at_large_placement() {
        let a=hit(intersect([32768.,0.25,0.5],[-2_f32.powi(-30),0.,0.],
                            [1.,0.,0.],plane(32768.)));
        let exact=2_f64.powi(-30);
        assert!(a.low<=exact && a.high>=exact);
        assert!(a.low>0.);
    }
    #[test] fn decisions_are_conservative_at_boundaries() {
        assert_eq!(intersect([-1.,0.,0.5],[0.;3],[1.,0.,0.],plane(0.)),Candidate::NeedsExact);
        assert_eq!(intersect([-1.,-0.1,0.5],[0.;3],[1.,0.,0.],plane(0.)),Candidate::Miss);
        assert_eq!(intersect([1.,0.25,0.5],[0.;3],[1.,0.,0.],plane(0.)),Candidate::Miss);
        assert_eq!(intersect([-1.,0.25,0.5],[0.;3],[0.,1.,0.],plane(0.)),Candidate::NeedsExact);
    }
    #[test] fn finite_enclosures_hold_on_grazing_constructed_rays() {
        for p in 1..36 {
            for shift in [-32768.,-1.,0.,1.,32768.] {
                let v=[2_f32.powi(-p),0.,0.];
                let r=[shift-0.25,0.25,0.5];
                let a=hit(intersect(r,[0.;3],v,plane(shift)));
                let t=0.25/f64::from(v[0]);
                assert!(a.low<=t && t<=a.high);
            }
        }
    }
}

/// A triangle-local origin constructor from retained incident data, no point
/// projection or epsilon. Geometry/primitive identity remains caller-owned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub base: [f32;3],
    pub high: [f32;3],
    pub low: [f32;3],
    pub radius: [f32;3],
    pub entry: bool,
}
pub fn make_anchor(hi:[f32;3], lo:[f32;3], direction:[f32;3], tri:[[f32;3];3])->Option<Anchor> {
    let Candidate::Hit{travel,entry}=intersect(hi,lo,direction,tri) else {return None;};
    let cv=|v:[f32;3]|v.map(|s|Bounds::exact(f64::from(s)));
    let [a,b,c]=tri.map(cv); let d=cv(direction);
    let rel=add(sub(cv(hi),a),cv(lo));
    let e=sub(b,a); let f=sub(c,a);
    let p=cross(d,f); let q=cross(rel,e);
    let orient=|x:Bounds|if entry{x}else{x.neg()};
    let det=orient(dot(e,p));
    let u=orient(dot(rel,p)).over_positive(det)?;
    let v=orient(dot(d,q)).over_positive(det)?;
    let mut out=Anchor{base:tri[0],high:[0.;3],low:[0.;3],radius:[0.;3],entry};
    for k in 0..3 {
        // Both independently enclose the same exact local component.
        let bary=e[k].mul(u).add(f[k].mul(v));
        let path=rel[k].add(d[k].mul(travel));
        let lower=bary.low.max(path.low);
        let upper=bary.high.min(path.high);
        if !lower.is_finite() || !upper.is_finite() || lower>upper {return None;}
        let middle=lower+(upper-lower)*0.5;
        let h=middle as f32;
        let l=(middle-f64::from(h)) as f32;
        if !h.is_finite() || !l.is_finite() {return None;}
        // Account for f64 rounding of the split center as well as coordinate
        // evaluation so the radius stays valid for very small residual words.
        let center=Bounds::exact(f64::from(h)).add(Bounds::exact(f64::from(l)));
        let radius=(center.high-lower).max(upper-center.low).max(0.).next_up();
        let err0=radius as f32;
        let err=if f64::from(err0)<radius {err0.next_up()}else{err0};
        if !err.is_finite() {return None;}
        out.high[k]=h;out.low[k]=l;out.radius[k]=err;
    }
    Some(out)
}

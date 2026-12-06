// Independent bounded CPU power audit for PENCERT1 retained mesh packets.
// Build: c++ -std=c++20 -O3 -fopenmp retained_toroid_energy.cpp -o energy
// Run: energy GLASS SUPPORT SX SY SZ RX RY RZ RAY_COUNT [MAX_DEPTH [AZIMUTH_PHASE]]
//             [--ior N | --ior-rgb N_R N_G N_B] [--sigma-mm R G B] [--receiver-half-mm X Y]
// Parameters: exterior air, user-assigned homogeneous dielectric, rectangular
// detector half-extents in mm; neutral defaults are IOR 1.5 and no extinction.
// Power is normalized per channel inside the nominated launch cone. The
// cradle is a black blocker, not Ti; this is not authored lighting or BSDF.
#include <algorithm>
#include <array>
#include <bit>
#include <cmath>
#include <cstdint>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <limits>
#include <numbers>
#include <stdexcept>
#include <string>
#include <vector>

struct V {
    double x{},y{},z{};
    V operator+(V v) const { return {x+v.x,y+v.y,z+v.z}; }
    V operator-(V v) const { return {x-v.x,y-v.y,z-v.z}; }
    V operator*(double s) const { return {x*s,y*s,z*s}; }
    double get(int i) const { return i==0?x:i==1?y:z; }
};
double dot(V a,V b) { return a.x*b.x+a.y*b.y+a.z*b.z; }
V cross(V a,V b) { return {a.y*b.z-a.z*b.y,a.z*b.x-a.x*b.z,a.x*b.y-a.y*b.x}; }
V unit(V a) {
    double n=std::sqrt(dot(a,a));
    if (!(n>0 && std::isfinite(n))) throw std::runtime_error("invalid direction");
    return a*(1/n);
}
V low(V a,V b) { return {std::min(a.x,b.x),std::min(a.y,b.y),std::min(a.z,b.z)}; }
V high(V a,V b) { return {std::max(a.x,b.x),std::max(a.y,b.y),std::max(a.z,b.z)}; }
constexpr auto inf=std::numeric_limits<double>::infinity();
constexpr double eps=1e-8; // ambiguity band in mm; never claim it is exact
struct Box {
    V a{inf,inf,inf}, b{-inf,-inf,-inf};
    void add(V p) { a=low(a,p); b=high(b,p); }
    bool hit(V o,V d,double limit) const {
        double lo=0, hi=limit;
        for(int k=0;k<3;++k) {
            double q=d.get(k), l=a.get(k)-o.get(k)-eps, h=b.get(k)-o.get(k)+eps;
            if(q==0) { if(l>0 || h<0) return false; continue; }
            l/=q; h/=q;
            if(l>h) std::swap(l,h);
            lo=std::max(lo,l); hi=std::min(hi,h);
            if(lo>hi) return false;
        }
        return hi>=eps;
    }
};
struct Tri { V a,e1,e2,n,c; Box box; int owner; };
struct Node { Box box; int begin,end,left=-1,right=-1; };
struct Hit { double t=inf; int index=-1; bool ambiguous=false; };
struct Scene {
    std::vector<Tri> tris;
    std::vector<Node> nodes;
    int build(int begin,int end) {
        Box b,centers;
        for(int i=begin;i<end;++i) {
            b.add(tris[i].box.a); b.add(tris[i].box.b); centers.add(tris[i].c);
        }
        const int node=static_cast<int>(nodes.size());
        nodes.push_back({b,begin,end});
        if(end-begin>4) {
            V s=centers.b-centers.a;
            int k=s.x>s.y?(s.x>s.z?0:2):(s.y>s.z?1:2), mid=(begin+end)/2;
            std::nth_element(tris.begin()+begin,tris.begin()+mid,tris.begin()+end,
                [k](const Tri& a,const Tri& b){return a.c.get(k)<b.c.get(k);});
            int l=build(begin,mid),r=build(mid,end);
            nodes[node].left=l; nodes[node].right=r;
        }
        return node;
    }
    void visit(int i,V o,V d,int last,Hit& result) const {
        const auto& node=nodes[i];
        if(!node.box.hit(o,d,result.t+eps)) return;
        if(node.left!=-1) {
            visit(node.left,o,d,last,result); visit(node.right,o,d,last,result); return;
        }
        for(int k=node.begin;k<node.end;++k) {
            if(k==last) continue;
            const auto& a=tris[k];
            V p=cross(d,a.e2);
            double det=dot(a.e1,p);
            if(std::abs(det)<1e-14) continue;
            V from=o-a.a, q=cross(from,a.e1);
            double u=dot(from,p)/det, v=dot(d,q)/det;
            if(u<-1e-12 || v<-1e-12 || u+v>1+1e-12) continue;
            double t=dot(a.e2,q)/det;
            if(t<=0 || t>result.t+eps) continue;
            if(std::abs(t-result.t)<=eps) {
                const auto& b=tris[result.index];
                if(a.owner!=b.owner || dot(a.n,b.n)<1-1e-10) result.ambiguous=true;
                if(t<result.t) { result.t=t; result.index=k; }
            } else {
                result={t,k,t<=eps};
            }
        }
    }
};
std::vector<Tri> read(const std::string& path,int owner) {
    std::ifstream f(path,std::ios::binary|std::ios::ate);
    auto length=f.tellg();
    if(length<44 || length>8+36*200000 || (length-std::streamoff(8))%36!=0)
        throw std::runtime_error("bad triangle packet length");
    f.seekg(0);
    std::array<char,8> magic{};
    f.read(magic.data(),8);
    if(std::string(magic.data(),8)!="PENCERT1") throw std::runtime_error("bad packet magic");
    auto point=[&]{
        std::array<double,3> c{};
        for(auto& d:c) {
            std::array<unsigned char,4> bytes{};
            if(!f.read(reinterpret_cast<char*>(bytes.data()),4)) throw std::runtime_error("truncated packet");
            std::uint32_t u{};
            for(int i=0;i<4;++i) u|=std::uint32_t(bytes[i])<<(8*i);
            d=std::bit_cast<float>(u);
            if(!std::isfinite(d)) throw std::runtime_error("invalid vertex");
        }
        return V{c[0],c[1],c[2]};
    };
    std::vector<Tri> ts;
    for(int i=8;i<length;i+=36) {
        V a=point(),b=point(),c=point();
        Box box; box.add(a); box.add(b); box.add(c);
        ts.push_back({a,b-a,c-a,unit(cross(b-a,c-a)),(a+b+c)*(1./3),box,owner});
    }
    return ts;
}
enum Term { Beer, Support, ReceiverDirect, ReceiverReflection, ReceiverFirstThrough,
    ReceiverHigher, Escape, Cutoff, Unresolved, Count };
struct Totals {
    std::array<std::array<long double,3>,Count> p{};
    std::uint64_t splits=0, tir=0;
    void put(Term k,int band,double power) { p[k][band]+=power; }
    void merge(const Totals& a) {
        for(int k=0;k<Count;++k) for(int b=0;b<3;++b) p[k][b]+=a.p[k][b];
        splits+=a.splits; tir+=a.tir;
    }
};
struct OpticalScene {
    std::array<double,3> ior{1.5,1.5,1.5};
    std::array<double,3> sigma{};
    std::array<double,2> receiver_half{2,2};

    void validate() const {
        // This reference models ordinary dielectric interfaces in air,
        // not effective-index metamaterials or an arbitrary exterior medium.
        for(double n:ior) if(!(n>=1 && n<=8))
            throw std::runtime_error("each IOR band must be between 1 and 8");
        for(double a:sigma) if(!std::isfinite(a) || a<0)
            throw std::runtime_error("extinction must be finite and nonnegative");
        for(double a:receiver_half) if(!std::isfinite(a) || a<=0)
            throw std::runtime_error("receiver half-extents must be finite and positive");
    }
};
struct Ray { V o,d; double power; int last,depth,transmissions; bool inside; };
void trace(const Scene& scene,V origin,V direction,V receiver,const OpticalScene& optical,
           int band,int max_depth,Totals& totals) {
    std::array<Ray,130> stack{};
    int pending=1;
    stack[0]={origin,direction,1,-1,0,0,false};
    while(pending) {
        const auto r=stack[--pending];
        if(r.depth==max_depth || r.power<=1e-10) { totals.put(Cutoff,band,r.power); continue; }
        Hit hit;
        scene.visit(0,r.o,r.d,r.last,hit);
        V receiver_hit{};
        if(r.d.z!=0) {
            const double t=(receiver.z-r.o.z)/r.d.z;
            receiver_hit=r.o+r.d*t;
            if(t>eps && t<hit.t-eps && std::abs(receiver_hit.x-receiver.x)<=optical.receiver_half[0]
                && std::abs(receiver_hit.y-receiver.y)<=optical.receiver_half[1]) {
                const Term category=r.inside?Unresolved:r.depth==0?ReceiverDirect:
                    r.transmissions==0?ReceiverReflection:
                    r.depth==2 && r.transmissions==2?ReceiverFirstThrough:ReceiverHigher;
                totals.put(category,band,r.power);
                continue;
            }
        }
        if(hit.index==-1) {
            totals.put(r.inside?Unresolved:Escape,band,r.power); continue;
        }
        if(hit.ambiguous) { totals.put(Unresolved,band,r.power); continue; }
        const auto& tri=scene.tris[hit.index];
        const double power=r.inside?r.power*std::exp(-optical.sigma[band]*hit.t):r.power;
        if(r.inside) totals.put(Beer,band,r.power-power);
        if(tri.owner==1) { totals.put(Support,band,power); continue; }
        const V n=tri.n*(r.inside?-1:1);
        const double ci=-dot(r.d,n);
        if(!(ci>1e-12)) { totals.put(Unresolved,band,power); continue; }
        const double n_glass=optical.ior[band];
        const double ni=r.inside?n_glass:1., nt=r.inside?1.:n_glass, eta=ni/nt;
        const double ct2=1-eta*eta*(1-ci*ci);
        const V p=r.o+r.d*hit.t;
        const V reflected=unit(r.d+n*(2*ci));
        if(ct2<=0) {
            ++totals.tir;
            stack[pending++]={p,reflected,power,hit.index,r.depth+1,r.transmissions,r.inside}; continue;
        }
        const double ct=std::sqrt(ct2);
        const double rs=(ni*ci-nt*ct)/(ni*ci+nt*ct);
        const double rp=(nt*ci-ni*ct)/(nt*ci+ni*ct);
        const double reflectance=(rs*rs+rp*rp)*.5;
        const V transmitted=unit(r.d*eta+n*(eta*ci-ct));
        ++totals.splits;
        stack[pending++]={p,reflected,power*reflectance,hit.index,r.depth+1,r.transmissions,r.inside};
        stack[pending++]={p,transmitted,power*(1-reflectance),hit.index,r.depth+1,r.transmissions+1,!r.inside};
    }
}
void verify_slab() {
    Scene scene;
    for(double z:{.5,-.5}) {
        V a{-10,-10,z}, b{10,-10,z}, c{0,10,z};
        if(z<0) std::swap(b,c);
        Box box; box.add(a); box.add(b); box.add(c);
        scene.tris.push_back({a,b-a,c-a,unit(cross(b-a,c-a)),(a+b+c)*(1./3),box,0});
    }
    scene.build(0,2);
    for(const OpticalScene& optical: {OpticalScene{{1,1,1},{.01,.04,.08},{.25,.25}},
                                     OpticalScene{{1.5,1.5,1.5},{0,0,0},{.5,2}},
                                     OpticalScene{{1.54,1.54,1.54},{.012,.009,.006},{2,2}},
                                     OpticalScene{{1.3,1.5,2.1},{.06,.02,.1},{1,.75}}}) {
        optical.validate();
        for(int band=0;band<3;++band) {
            const double n_glass=optical.ior[band];
            const double r=std::pow((n_glass-1)/(n_glass+1),2);
            Totals totals;
            trace(scene,{0,0,3},{0,0,-1},{0,0,-1},optical,band,96,totals);
            const double t=std::exp(-optical.sigma[band]);
            const double first=(1-r)*(1-r)*t;
            const double all=first/(1-r*r*t*t);
            if(std::abs(totals.p[ReceiverFirstThrough][band]-first)>3e-13L
                || std::abs(totals.p[ReceiverHigher][band]-(all-first))>2e-10L
                || totals.p[Unresolved][band]!=0)
                throw std::runtime_error("analytic slab disagrees");
            long double p=0;
            for(const auto& term:totals.p) p+=term[band];
            if(std::abs(p-1)>2e-12L) throw std::runtime_error("slab power did not close");
        }
    }
    const OpticalScene narrow{{1.5,1.5,1.5},{0,0,0},{.25,.25}}, wide{{1.5,1.5,1.5},{0,0,0},{.75,.25}};
    Totals a,b;
    trace(scene,{.5,0,3},{0,0,-1},{0,0,-1},narrow,0,96,a);
    trace(scene,{.5,0,3},{0,0,-1},{0,0,-1},wide,0,96,b);
    if(a.p[ReceiverFirstThrough][0]!=0 || b.p[ReceiverFirstThrough][0]<=0)
        throw std::runtime_error("detector half-extent has no effect");
    std::cout<<"Slab series, band IOR/extinction, detector half-extents and power ledger pass\n";
}

int main(int argc,char** argv) try {
    if(argc==2 && std::string(argv[1])=="--self-test") { verify_slab(); return 0; }
    if(argc<10)
        throw std::runtime_error("usage: energy GLASS SUPPORT SX SY SZ RX RY RZ RAYS "
            "[MAX_DEPTH [AZIMUTH_PHASE]] [--ior N | --ior-rgb N_R N_G N_B] [--sigma-mm R G B] [--receiver-half-mm X Y]");
    const auto real=[](const char* argument,const char* label) {
        std::size_t end{}; const std::string value=argument;
        const double d=std::stod(value,&end);
        if(end!=value.size() || !std::isfinite(d))
            throw std::runtime_error(std::string("invalid ")+label);
        return d;
    };
    auto read_vec=[&](int i) {
        return V{real(argv[i],"coordinate"),real(argv[i+1],"coordinate"),
                 real(argv[i+2],"coordinate")};
    };
    const V source=read_vec(3), receiver=read_vec(6);
    std::size_t end{};
    const std::string count=argv[9];
    const auto rays=std::stoll(count,&end);
    if(rays<64 || rays>8'388'608 || end!=count.size()) throw std::runtime_error("invalid ray budget");
    int depth=64, next=10;
    auto is_flag=[&]{ return next<argc && std::string(argv[next]).starts_with("--"); };
    if(next<argc && !is_flag()) {
        const std::string depth_arg=argv[next++];
        depth=std::stoi(depth_arg,&end);
        if(depth<2 || depth>128 || end!=depth_arg.size())
            throw std::runtime_error("invalid depth budget");
    }
    double phase=0;
    if(next<argc && !is_flag()) {
        phase=real(argv[next++],"azimuth phase");
        if(!(phase>=0 && phase<1)) throw std::runtime_error("invalid azimuth phase");
    }
    OpticalScene optical;
    unsigned seen=0;
    while(next<argc) {
        const std::string option=argv[next++];
        unsigned field=0, size=0;
        // A shared flag bit rejects scalar + per-band input in either order.
        if(option=="--ior" || option=="--ior-rgb") { field=1; size=option=="--ior"?1:3; }
        else if(option=="--sigma-mm") { field=2; size=3; }
        else if(option=="--receiver-half-mm") { field=4; size=2; }
        else throw std::runtime_error("unknown optical option: "+option);
        if((seen&field) || argc-next<static_cast<int>(size))
            throw std::runtime_error("duplicate optical option or missing values: "+option);
        seen|=field;
        if(field==1 && size==1) optical.ior.fill(real(argv[next++],"IOR"));
        else if(field==1)
            for(double& n:optical.ior) n=real(argv[next++],"IOR band");
        else if(field==2)
            for(double& a:optical.sigma) a=real(argv[next++],"extinction");
        else
            for(double& a:optical.receiver_half) a=real(argv[next++],"receiver half-extent");
    }
    optical.validate();
    Scene scene;
    scene.tris=read(argv[1],0);
    auto support=read(argv[2],1);
    scene.tris.insert(scene.tris.end(),support.begin(),support.end());
    scene.build(0,static_cast<int>(scene.tris.size()));
    const auto& box=scene.nodes[0].box;
    const V center=(box.a+box.b)*.5;
    const V delta=center-source;
    const double radius=std::sqrt(dot(box.b-center,box.b-center));
    const double sine=radius/std::sqrt(dot(delta,delta));
    if(!(sine>0 && sine<1)) throw std::runtime_error("source must be outside bounding sphere");
    const double min_cos=std::sqrt(1-sine*sine);
    const V axis=unit(delta);
    const V x=unit(cross(axis,std::abs(axis.z)<.9?V{0,0,1}:V{0,1,0})), y=cross(axis,x);
    constexpr int groups=64;
    std::array<Totals,groups> sums{};
    #pragma omp parallel for schedule(dynamic)
    for(int g=0;g<groups;++g) {
        for(auto i=rays*g/groups;i<rays*(g+1)/groups;++i) {
            const double c=1-(1-min_cos)*(i+.5)/rays;
            const double theta=2*std::numbers::pi*std::fmod(phase+i*.6180339887498948482,1.0);
            const double q=std::sqrt(1-c*c);
            const V direction=axis*c+x*(q*std::cos(theta))+y*(q*std::sin(theta));
            for(int b=0;b<3;++b) trace(scene,source,direction,receiver,optical,b,depth,sums[g]);
        }
    }
    Totals all;
    for(const auto& group:sums) all.merge(group);
    std::cout<<std::setprecision(12);
    const std::array<const char*,Count> names={"glass_absorbed","support_blocked","receiver_direct",
        "receiver_reflection","receiver_first_through","receiver_higher",
        "escaped","cutoff","unresolved"};
    for(int k=0;k<Count;++k) {
        std::cout<<names[k];
        for(auto p:all.p[k]) std::cout<<" "<<p/rays;
        std::cout<<"\n";
    }
    std::cout<<"branches_rgb "<<all.splits<<" tir_rgb "<<all.tir<<"\n";
    for(int b=0;b<3;++b) {
        long double p=0;
        for(const auto& k:all.p) p+=k[b];
        if(std::abs(p/rays-1)>2e-12L) throw std::runtime_error("power ledger did not close");
    }
    std::cout<<"closed cone_sr "<<2*std::numbers::pi*(1-min_cos)<<"\n";
} catch(const std::exception& e) { std::cerr<<e.what()<<"\n"; return 2; }

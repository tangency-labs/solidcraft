"""Independently replay finite-source paths over a pinned retained rotor mesh.

The retained flux source is a host fixture, not distributed here. Compare a
small first-through or single internal reflection subset, never substitute this for the full photon map.
The right-handed, Y-up-to-receiver fixture parameters and source SHA-256
are supplied in a separate private configuration; no asset is embedded.
"""
import argparse
import ast
from collections import Counter
import hashlib
import json
from fractions import Fraction as Q
import math
from pathlib import Path
import re
import struct
import subprocess

from boundary import Ray, Unresolved, f32
from certified_bvh import CertifiedBvh
from continuation import Continuation
from optical_finite_curved import add, dot, length, scale, snell, sub, unit

HERE = Path(__file__).resolve().parent
WAVE = HERE.parents[2] / "crates/gpu/src/wavefront"
BIN_SIDE = 16


def require(condition, message):
    if not condition:
        raise ValueError(message)


def fixture(path):
    with path.open("rb") as f:
        data = f.read(4097)
    require(len(data) <= 4096, "oversized fixture description")
    value = json.loads(data)
    require(type(value) is dict and set(value) == {
        "source_sha256", "panel_center", "screen_box", "screen_y",
        "panel_half_extents", "ior", "sigma",
    }, "unexpected fixture schema")
    require(type(value["source_sha256"]) is str and
            re.fullmatch(r"[a-f0-9]{64}", value["source_sha256"]), "invalid source pin")

    def vector(v, n):
        require(type(v) is list and len(v) == n and all(
            type(x) in (float, int) and abs(x) <= 1e5 and math.isfinite(x) for x in v
        ), "invalid fixture coordinates")
        return [f32(x) for x in v]

    value["panel_center"] = vector(value["panel_center"], 3)
    value["screen_box"] = vector(value["screen_box"], 4)
    for k in ("screen_y", "ior", "sigma"):
        value[k], = vector([value[k]], 1)
    ext = value["panel_half_extents"]
    require(type(ext) is list and len(ext) == 2, "expected two rectangular panels")
    value["panel_half_extents"] = [vector(e, 2) for e in ext]
    x0, x1, z0, z1 = value["screen_box"]
    require(x0 < x1 and z0 < z1 and value["panel_center"][1] < value["screen_y"]
            and all(a > 0 and b > 0 for a,b in value["panel_half_extents"])
            and 1 < value["ior"] <= 4 and 0 <= value["sigma"] <= 1,
            "invalid fixture horizon or optics")
    return value


def mesh_from(path, pin):
    with path.open("rb") as f:
        raw = f.read((1 << 20) + 1)
    if len(raw) > 1 << 20 or hashlib.sha256(raw).hexdigest() != pin:
        raise ValueError("unrecognized historical rotor fixture")
    literal, = re.findall(r"^const ROTOR:.*?=(\[.*\]);$", raw.decode(), re.M)
    return [tuple(tuple(map(f32, p)) for p in t) for t in ast.literal_eval(literal)]


def pack(mesh, ior):
    nodes, faces, order = [None], [], []

    def node(items, slot):
        points = [p for _, t in items for p in t]
        bounds = [fn(p[k] for p in points) for fn in (min,max) for k in range(3)]
        if len(items) <= 4:
            i,n = len(faces),len(items)
            for original, tri in items:
                order.append(original)
                row = [0.] * 36
                for j,p in zip((0,4,8),tri,strict=True):
                    row[j:j+3] = p
                row[3],row[35] = 1,ior
                faces.append(struct.pack("<36f",*row))
        else:
            i,n = len(nodes),0
            nodes.extend([None,None])
            m = len(items)//2
            node(items[:m],i)
            node(items[m:],i+1)
        nodes[slot] = struct.pack("<3fI3fI",*bounds[:3],i,*bounds[3:],n)

    node(list(enumerate(mesh)),0)
    geometry,tree = b"".join(faces),b"".join(nodes)
    return geometry,CertifiedBvh(geometry,tree),order


def radical(i, base):
    scale, result = 1., 0.
    while i:
        i,digit = divmod(i,base)
        scale /= base
        result += digit*scale
    return result


def launch(config):
    px, py, pz = config["panel_center"]
    x0, x1, z0, z1 = config["screen_box"]
    y = config["screen_y"]
    for width,height in config["panel_half_extents"]:
        for i in range(128):
            s,t,u,v = (radical(i+1,b) for b in (2,3,5,7))
            o = (px+width*(2*s-1),py,pz+height*(2*t-1))
            if i<112:
                d = unit(sub(((x0+x1)/2+(x1-x0)*(u-.5),y,(z0+z1)/2+(z1-z0)*(v-.5)),o))
            else:
                d = (math.sqrt(u)*math.cos(math.tau*v),math.sqrt(1-u),
                     math.sqrt(u)*math.sin(math.tau*v))
            o,d = tuple(map(f32,o)),tuple(map(f32,d))
            screen = add(o,scale(d,(y-o[1])/d[1]))
            project = ((y-o[1])/d[1])**2 / ((x1-x0)*(z1-z0)*d[1]) if inside(screen, config) else 0
            cosine = d[1]/math.pi
            yield o,d,cosine/(0.875*project+0.125*cosine)/128


def horizon(ray, config, outgoing=False):
    screen = config.get("return_screen_y") if outgoing else None
    returning = screen is not None
    d = ray.direction[1]
    if (returning and d>=0) or (not returning and d<=0):
        return None
    y = screen if returning else config["screen_y"]
    t = (y-ray.origin[1])/d
    return t if t>0 else None


def add_return_screen(config, mesh, y):
    require(type(y) in (float,int) and math.isfinite(y) and abs(y)<=1e5,
            "invalid return screen ordinate")
    y = f32(y)
    require(config["panel_center"][1] < y < min(p[1] for t in mesh for p in t),
            "return screen must be strictly between the finite panels and the rotor")
    return dict(config, return_screen_y=y)


def inside(p, config):
    x0,x1,z0,z1 = config["screen_box"]
    return x0 <= p[0] < x1 and z0 <= p[2] < z1


def reflectance(ci,ct,ni,nt):
    s = (ni*ci-nt*ct)/(ni*ci+nt*ct)
    p = (nt*ci-ni*ct)/(nt*ci+ni*ct)
    return (s*s+p*p)/2


def get_event(model,ray,config,carry=None):
    return model.first_event(ray,continuation=carry,end=horizon(ray, config)).event


def oracle(model,item,config,reflected=False):
    ior, sigma = config["ior"], config["sigma"]
    o,d,_ = item
    primary = Ray(o,d)
    f = get_event(model,primary,config)
    if f is None:
        p = primary.at(horizon(primary,config))
        return 0,-1,-1,0.,p,float(inside(p,config)),(0,0,0),0.,(-1,0.,0.)
    if f.kind != "glass-entry" or len(f.hits)!=1:
        raise Unresolved("unsupported incident rotor facet group")
    h1, = f.hits
    a = h1.triangle.primitive
    into,ci,ct = snell(unit(d),unit(tuple(map(float,h1.normal))),1/ior)
    entry = reflectance(ci,ct,1,ior)
    carrier = Continuation.from_hit(primary,f,into,"transmit",model.revision)
    second = get_event(model,carrier.ray,config,carrier)
    if second.kind!="glass-exit" or len(second.hits)!=1:
        raise Unresolved("unsupported internal rotor facet group")
    h2, = second.hits
    b = h2.triangle.primitive
    t1,t2 = float(h1.t),float(h2.t)
    inside_dir, last, source = into, second, carrier
    path_length, reflect_fraction = t2, 1.
    info = (-1,0.,0.)
    if reflected:
        outward = unit(tuple(map(float,h2.normal)))
        # Compute Fresnel independently and derive reflection with the
        # vector reflection identity. TIR still has a reflected leg.
        try:
            _,ci,ct = snell(into,scale(outward,-1),ior)
            reflect_fraction = reflectance(ci,ct,ior,1)
        except ValueError:
            reflect_fraction = 1.
        inside_dir = unit(sub(into,scale(outward,2*dot(into,outward))))
        source = Continuation.from_hit(carrier.ray,second,inside_dir,"reflect",model.revision)
        last = get_event(model,source.ray,config,source)
        if last.kind!="glass-exit" or len(last.hits)!=1:
            raise Unresolved("unsupported reflected rotor exit")
        h3, = last.hits
        info = (h3.triangle.primitive,float(h3.t),reflect_fraction)
        path_length += info[1]
    normal = unit(scale(tuple(map(float,last.hits[0].normal)),-1))
    try:
        forward,ci,ct = snell(inside_dir,normal,ior)
    except ValueError:
        return 3,a,b,t1,(0,0,0),0.,None,t2,info
    exit = reflectance(ci,ct,ior,1)
    outside = Continuation.from_hit(source.ray,last,forward,"transmit",model.revision)
    end = horizon(outside.ray,config,outgoing=True)
    if end is None:
        return 4,a,b,t1,(0,0,0),0.,forward,t2,info
    later = model.first_event(outside.ray,continuation=outside,end=end).event
    if later is not None:
        return 6,a,b,t1,(0,0,0),0.,forward,t2,info
    p = outside.ray.at(end)
    if not inside(p,config):
        return 4,a,b,t1,(0,0,0),0.,forward,t2,info
    flux = (1-entry)*reflect_fraction*(1-exit)*math.exp(-sigma*path_length)
    return 5,a,b,t1,p,flux,forward,t2,info


def shader(config, reflected=False):
    prod = (WAVE/"wavefront.wgsl").read_text()
    decl = prod[prod.index("struct Triangle"):prod.index("struct Node")]
    helper = prod[prod.index("fn shell_dp_sum"):prod.index("// Single transmitted Snell path")]
    x0,x1,z0,z1 = config["screen_box"]
    constants = "".join(f"const {name}: f32 = {value!r};\n" for name,value in (
        ("SCREEN_Y", config["screen_y"]), ("SCREEN_X0",x0), ("SCREEN_X1",x1),
        ("SCREEN_Z0",z0), ("SCREEN_Z1",z1), ("ROTOR_IOR",config["ior"]), ("ROTOR_SIGMA",config["sigma"]),
    ))
    constants += f"const ROTOR_REFLECT: bool = {str(reflected).lower()};\n"
    returning = "return_screen_y" in config
    constants += f"const ROTOR_RETURN_SCREEN: bool = {str(returning).lower()};\n"
    constants += f"const ROTOR_RETURN_Y: f32 = {float(config.get('return_screen_y',0.0))!r};\n"
    return decl+helper+(WAVE/"smooth_interface.wgsl").read_text()+constants+(
        HERE/"rotor_finite_first_through.wgsl").read_text()


def control(geometry, launches, probe, tmp, config, reflected=False):
    wgsl = tmp/"probe.wgsl"
    wgsl.write_text(shader(config, reflected))
    raw = struct.pack("<2I",120,len(launches))+geometry
    raw += b"".join(struct.pack("<8f",*o,i//128,*d,weight)
                    for i,(o,d,weight) in enumerate(launches))
    r = subprocess.run([str(probe),str(wgsl)],input=raw,stdout=subprocess.PIPE,timeout=10,check=True)
    stop = len(launches) * 64
    require(len(r.stdout) == stop + BIN_SIDE**2*16, "truncated native receipt")
    records = list(struct.iter_unpack("<16f",r.stdout[:stop]))
    bins = list(struct.iter_unpack("<4f",r.stdout[stop:]))
    return records, bins


def cell(p, config):
    x0,x1,z0,z1 = config["screen_box"]
    if not inside(p, config):
        raise ValueError("deposit outside the half-open receiver")
    u = math.floor((float(p[0])-x0)*BIN_SIDE/(x1-x0))
    v = math.floor((float(p[2])-z0)*BIN_SIDE/(z1-z0))
    require(0 <= u < BIN_SIDE and 0 <= v < BIN_SIDE, "deposit outside the bin grid")
    return u+v*BIN_SIDE


def compare_bins(cpu, native, reflected=False):
    require(len(cpu)==len(native)==BIN_SIDE**2, "wrong receiver ledger length")
    errors = [0.,0.]
    for exp,row in zip(cpu,native):
        require(all(math.isfinite(x) and x >= 0 for x in row) and tuple(exp[2:])==row[2:],
                "receiver bin count disagrees with CPU")
        for source in range(2):
            require(exp[source] != 0. or row[source] == 0.,
                    "nonzero native energy in an empty source bin")
            errors[source] = max(errors[source], abs(exp[source]-row[source]))
    totals = [math.fsum(row[source] for row in native) for source in range(2)]
    cpu_totals = [math.fsum(row[source] for row in cpu) for source in range(2)]
    require(max(errors)<1e-6 and all((0<=a<=1 if reflected else 0<a<=1) and abs(a-b)<2e-6 for a,b in zip(totals,cpu_totals)),
            "receiver flux disagrees with CPU")
    digest = hashlib.sha256(b"".join(struct.pack("<4f",*row) for row in native)).hexdigest()
    return {"bins_per_source":len(native),"maximum_bin_w_error":max(errors),
            ("native_single_reflection_w_per_w" if reflected else "native_first_through_w_per_w"):totals,"receiver_bin_sha256":digest}



def verify(mesh, probe, tmp, config, reverse=False, reflected=False):
    geom,model,_ = pack(mesh[::-1] if reverse else mesh, config["ior"])
    launches = list(launch(config))
    records, native = control(geom,launches,probe,tmp,config,reflected) if probe else (None,None)
    cpu = [[0.,0.,0,0] for _ in range(BIN_SIDE**2)]
    tags,totals = Counter(),[0.,0.]
    pos,landed,energy,t_error,reflectance_error = 0.,0.,0.,0.,0.
    back_exits = total_internal = 0
    for i,ray in enumerate(launches):
        try:
            expected = oracle(model,ray,config,reflected)
        except Unresolved as exc:
            raise AssertionError(f"unresolved oracle sample {i}: {exc}") from exc
        state,a,b,t,p,w,d,t2,(third,t3,f2) = expected
        tags[state] += 1
        if reflected and third >= 0:
            back_exits += int(d is not None and d[1] < 0)
            total_internal += int(f2 == 1.)
        if state==5:
            watt = w*ray[2]
            source = i//128
            totals[source] += watt
            bin = cpu[cell(p, config)]
            bin[source] += watt
            bin[source+2] += 1
        if records is not None:
            code,ga,gb,gt,*rest=records[i]
            gp,gw,gd,g2=rest[:3],rest[3],rest[4:7],rest[7]
            gthird,g3,gf2,_=rest[8:]
            require(all(map(math.isfinite, records[i])) and (code,ga,gb,gthird)==(state,a,b,third),
                    "wrong native outcome, primitive or nonfinite receipt")
            t_error = max(t_error,abs(gt-t),abs(g2-t2),abs(g3-t3))
            if state in (0,5):
                delta=length(sub(tuple(map(float,p)),gp))
                pos=max(pos,delta)
                if state==5:
                    landed=max(landed,delta)
                energy=max(energy,abs(gw-w))
            reflectance_error=max(reflectance_error,abs(gf2-f2))
            require(reflectance_error<1e-4, "reflected Fresnel exceeds tolerance")
            if d is not None:
                require(length(sub(gd,d))<1e-4, "refraction direction exceeds tolerance")
    if "return_screen_y" in config:
        require(reflected and tags[5]>=20 and all(w>0 for w in totals),
                "insufficient positive reflected receiver evidence")
    if reflected:
        # The forward screen may receive no single-reflection paths. Require
        # actual reflected interface work and compare even an all-zero grid.
        require(sum(tags[k] for k in (3,4,5,6)) >= 20, "insufficient reflected interface evidence")
    else:
        require(tags[5]>=20 and all(w>0 for w in totals), "insufficient transmitted evidence")
    require(t_error<1e-3 and pos<1e-2 and energy<1e-4, "native error exceeds tolerance")
    deposit = compare_bins(cpu, native, reflected) if native is not None else {}
    reflected_diagnostics = ({
        "sourceward_exit_rays":back_exits, "total_internal_reflection_rays":total_internal,
        "maximum_reflected_fresnel_error":reflectance_error if native is not None else None,
    } if reflected else {})
    return {**deposit,**reflected_diagnostics,"rays":len(launches),"state_counts":dict(tags),
            "receiver_side":"return" if "return_screen_y" in config else "forward",
            ("cpu_single_reflection_w_per_w" if reflected else "cpu_first_through_w_per_w"):totals,"maximum_travel_error_mm":t_error,
            "maximum_landing_error_mm":pos,"maximum_deposit_position_error_mm":landed,
            "maximum_branch_weight_error":energy,"reverse":reverse}


if __name__=="__main__":
    arg=argparse.ArgumentParser(description=__doc__)
    arg.add_argument("flux_source",type=Path)
    arg.add_argument("scratch",type=Path)
    arg.add_argument("fixture",type=Path)
    arg.add_argument("--probe",type=Path)
    arg.add_argument("--reflected",action="store_true",help="force one interior reflection, then try exit")
    arg.add_argument("--return-screen-y",type=float,help="optional virtual detector between panels and rotor")
    a=arg.parse_args()
    config=fixture(a.fixture)
    mesh=mesh_from(a.flux_source,config["source_sha256"])
    require(len(mesh)==120, "unexpected rotor triangle count")
    if a.return_screen_y is not None:
        require(a.reflected, "return detector requires the reflected branch")
        config=add_return_screen(config,mesh,a.return_screen_y)
    outcomes = [verify(mesh,a.probe,a.scratch,config,reverse,a.reflected) for reverse in (False,True)]
    require(outcomes[0].get("receiver_bin_sha256") == outcomes[1].get("receiver_bin_sha256"),
            "reordered scene changed the native receiver ledger bits")
    for result in outcomes:
        print(json.dumps(result,sort_keys=True),flush=True)

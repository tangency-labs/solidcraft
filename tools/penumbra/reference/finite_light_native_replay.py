#!/usr/bin/env python3
"""Materialize a standalone GPU replay from generated finite-light TSV vectors.

prepare VECTORS DIRECTORY writes replay.wgsl, studios.bin and queries.bin.
Dispatch main with ceil(query_count/64) groups. Bind three storage buffers
(studios read-only, queries read-only, receipts read-write). Receipts need
exactly 96 bytes per query, then map them as receipts.bin. No dispatch here.

check VECTORS RECEIPTS verifies production RNG independently of proxies and
tests the measured proxies' ticket result independently of CPU proxy parity.
Ordinary proxy/mass drift gates by default. Numeric stress drift is reported
but not silently promoted to success for the prospective native proposal.
"""
import argparse
from pathlib import Path
import struct
import sys

ROOT = Path(__file__).resolve().parents[3]
TICKETS = 1 << 24
RECEIPT = struct.Struct("<24I")


def extract(source, start, end):
    if source.count(start) != 1:
        raise ValueError(f"expected exactly one production source marker: {start}")
    tail = source.split(start, 1)[1]
    if end not in tail:
        raise ValueError(f"missing production source end marker: {end}")
    return tail.split(end, 1)[0]


# Only one geometry expression changes between these trials. All retain
# the same PCG, packed inputs, ticket math, and area/min² branch.
DOT_TRIALS = {
    "intrinsic": "dot(displacement,displacement)+0.25*area",
    # Split operators are not a guarantee about driver contraction.
    "ordered": "(displacement.x*displacement.x+displacement.y*displacement.y)"
               "+displacement.z*displacement.z+0.25*area",
    "fma": "(fma(displacement.x,displacement.x,displacement.y*displacement.y)"
           "+displacement.z*displacement.z)+0.25*area",
}


def shader(dot_trial="intrinsic", receipt_field="proxy", ratio_trial="native"):
    src = (ROOT / "crates/gpu/src/wavefront/wavefront.wgsl").read_text()
    light = "struct Light {" + extract(src, "struct Light {", "struct Studio")
    rng = "fn random(" + extract(src, "fn random(", "}") + "}"
    hashing = "fn hash32(" + extract(src, "fn hash32(", "}") + "}"
    choose = extract(src, "fn choose_studio_light(", "fn random(")
    weights = extract(choose, "var dominant_weight=0.0;", "if !(total>0.0)")
    intrinsic = DOT_TRIALS["intrinsic"]
    if weights.count(intrinsic) != 1:
        raise ValueError("production proxy dot expression changed")
    weights = weights.replace(intrinsic, DOT_TRIALS[dot_trial])
    ratio = ""
    if ratio_trial in {"strict", "scaled"}:
        original = "select(peak*e.v.x/max(e.u.w,geometry),peak*area/geometry,area>0.0)"
        if weights.count(original) != 1:
            raise ValueError("production proxy division changed")
        weights = weights.replace(original, "finite_light_strict_ratio("
                                            "select(peak*e.v.x,peak*area,area>0.0),"
                                            "select(max(e.u.w,geometry),geometry,area>0.0))")
        ratio = Path(__file__).with_name("finite_light_strict_ratio.wgsl").read_text()
    scaled_before = scaled_after = ""
    if ratio_trial == "scaled":
        ratio += Path(__file__).with_name("finite_light_scaled_proxy.wgsl").read_text()
        scaled_before = "var unscaled: array<RatioBinary32,16>; var largest = RatioBinary32(0u, 0);"
        scaled_after = """
        for (var i = 0u; i < n; i++) {
            proxy[i] = proxy_pack(proxy_same_scale(unscaled[i], largest));
            /* SCALED DIAGNOSTIC */
        }
        """
        needle = "proxy[i]=w;"
        if weights.count(needle) != 1:
            raise ValueError("production proxy assignment changed")
        weights = weights.replace(needle, """
            let peak_bits = max(proxy_nonnegative_bits(e.rgb.x),
                max(proxy_nonnegative_bits(e.rgb.y),proxy_nonnegative_bits(e.rgb.z)));
            let factor_bits = select(bitcast<u32>(e.v.x),bitcast<u32>(area),area>0.0);
            let d = select(max(e.u.w,geometry),geometry,area>0.0);
            let binary = proxy_product_ratio(peak_bits, factor_bits, d);
            unscaled[i] = binary;
            if binary.sig != 0u && binary.sig != 0xffffffffu &&
               (largest.sig == 0u || binary.exp > largest.exp ||
                (binary.exp == largest.exp && binary.sig > largest.sig)) {
                largest = binary;
            }
            proxy[i]=w;
        """)
    field = {
        "proxy": "w",
        "denominator": "select(max(e.u.w,geometry),geometry,area>0.0)",
        "numerator": "select(peak*e.v.x,peak*area,area>0.0)",
    }[receipt_field]
    # Keep weights used by actual selection unchanged and record a second
    # value only in the tail of each receipt for separate diagnostics.
    if weights.count("proxy[i]=w;") != 1:
        raise ValueError("production proxy assignment changed")
    weights = weights.replace("proxy[i]=w;", f"proxy[i]=w; stage_value[i]={field};")
    if ratio_trial == "scaled":
        if receipt_field == "proxy":
            scaled_after = scaled_after.replace("/* SCALED DIAGNOSTIC */", "stage_value[i]=proxy[i];")
    kernel = r"""
struct ReplayStudio { lights: array<Light, 16> }
struct Query { hit_and_transport: vec4<u32>, rig_and_count: vec4<u32> }
struct Receipt { words: array<u32, 24> }
@group(0) @binding(0) var<storage, read> studios: array<ReplayStudio>;
@group(0) @binding(1) var<storage, read> queries: array<Query>;
@group(0) @binding(2) var<storage, read_write> receipts: array<Receipt>;
struct ProxyReplay { proxy: array<f32,16>, stage_value: array<f32,16> }
fn production_proxies(studio: ReplayStudio, hit: vec3<f32>, n: u32) -> ProxyReplay {
    var proxy: array<f32,16>;
    var stage_value: array<f32,16>;
    var total=0.0;
    var dominant=0u;
    var dominant_weight=0.0;
    /* SCALE BEFORE */
    /* WEIGHTS */
    /* SCALE AFTER */
    return ProxyReplay(proxy, stage_value);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&queries) { return; }
    let q = queries[id.x];
    let hit = bitcast<vec3<f32>>(q.hit_and_transport.xyz);
    let n = q.rig_and_count.y;
    let proxy = production_proxies(studios[q.rig_and_count.x], hit, n);
    var direct_rng = hash32(q.hit_and_transport.w ^ 0x4c494748u);
    let start = direct_rng;
    let draw = random(&direct_rng);
    let ticket = u32(draw * 16777216.0);
    let table = light_ticket_table(proxy.proxy, n, true);
    let sample = sample_light_ticket(table, ticket);
    let next_u = u32(random(&direct_rng) * 16777216.0);
    let next_v = u32(random(&direct_rng) * 16777216.0);
    var out: Receipt;
    out.words[0] = start;
    out.words[1] = ticket;
    out.words[2] = sample.light;
    out.words[3] = sample.mass;
    out.words[4] = next_u;
    out.words[5] = next_v;
    out.words[6] = table.count;
    out.words[7] = bitcast<u32>(sample.inverse_pmf);
    for (var i = 0u; i < n; i++) { out.words[8u+i] = bitcast<u32>(proxy.stage_value[i]); }
    receipts[id.x] = out;
}
"""
    tickets = Path(__file__).with_name("finite_light_tickets.wgsl").read_text()
    return (light + rng + "\n" + hashing + "\n" + tickets + ratio + kernel.replace("/* WEIGHTS */", weights)
        .replace("/* SCALE BEFORE */", scaled_before).replace("/* SCALE AFTER */", scaled_after))


def vectors(path):
    rigs = []
    queries = []
    for line in path.read_text().splitlines():
        if line.startswith("#"):
            continue
        row = line.split("\t")
        kind, tier, rig = row[:3]
        rig = int(rig)
        if kind == "studio":
            if rig != len(rigs) or tier not in {"ordinary", "stress"}:
                raise ValueError("unexpected rig ordering/tier")
            n, packed = int(row[3]), bytes.fromhex(row[4])
            if not 1 <= n <= 16 or len(packed) != 1024:
                raise ValueError("bad packed Studio")
            rigs.append((tier, n, packed))
        elif kind == "query":
            rig_tier, n, _ = rigs[rig]
            xyz = tuple(int(x, 16) for x in row[3].split(","))
            proxy = tuple(int(x, 16) for x in row[11].split(","))
            if rig_tier != tier or len(xyz) != 3 or len(proxy) != n:
                raise ValueError("bad query")
            transport, *expected = (int(x, 16) for x in row[4:11])
            queries.append((tier, (*xyz, transport, rig, n, 0, 0), expected, proxy))
        else:
            raise ValueError("unexpected row type")
    if not rigs or not queries:
        raise ValueError("missing replay cases")
    return rigs, queries


def exact_pick(bits, ticket):
    # Independently recompute from measured f32 bits; no float PMF synthesis.
    if any(v & 0x7fff_ffff > 0x7f7f_ffff or v > 0x8000_0000 for v in bits):
        return 0xffff_ffff, 0, 0
    exp = max(1, max((v >> 23) & 255 for v in bits))
    weights = []
    for raw in bits:
        e = (raw >> 23) & 255
        mantissa = (raw & 0x7f_ffff) + (0x80_0000 if e else 0)
        divisor = 1 << (exp - max(1, e))
        weights.append((2 * mantissa + divisor) // (2 * divisor))
    n = len(weights)
    total = sum(weights)
    previous = prefix = 0
    floor = TICKETS // (8 * n)
    for i, weight in enumerate(weights):
        prefix += weight
        end = ((i + 1) * floor + (prefix * (TICKETS - n * floor) + total // 2) // total
               if total else (i + 1) * TICKETS // n)
        if ticket < end:
            return i, end - previous, n
        previous = end
    raise ValueError("valid ticket escaped its table")


def check(queries, path, *, require_stress_parity=False, stress_proxy_ulp=0):
    raw = path.read_bytes()
    if len(raw) != len(queries) * RECEIPT.size:
        raise ValueError("bad receipt size")
    stats = {tier: dict(rows=0, rng=0, gpu_cdf=0, inverse=0, proxy_drift=0, source_drift=0,
                            mass_drift=0, max_mass_delta=0, max_proxy_ulp=0, proxy_over_budget=0)
             for tier in ("ordinary", "stress")}
    for (tier, q, ref, expected_proxy), got in zip(queries, RECEIPT.iter_unpack(raw)):
        rec = stats[tier]
        rec["rows"] += 1
        rec["rng"] += (*got[:2], *got[4:6]) != (*ref[:2], *ref[4:6])
        actual = got[8:8 + q[5]]
        pick = exact_pick(actual, ref[1])
        rec["gpu_cdf"] += (got[2], got[3], got[6]) != pick
        expected_inverse = struct.unpack("<I", struct.pack("<f", TICKETS / pick[1] if pick[1] else 0.0))[0]
        # WGSL division may differ by one representable binary32 value.
        rec["inverse"] += abs(got[7] - expected_inverse) > (1 if pick[1] else 0)
        rec["proxy_drift"] += actual != expected_proxy
        max_ulp_delta = max(abs(a - b) for a, b in zip(actual, expected_proxy))
        rec["max_proxy_ulp"] = max(rec["max_proxy_ulp"], max_ulp_delta)
        rec["proxy_over_budget"] += max_ulp_delta > (stress_proxy_ulp if tier == "stress" else 0)
        rec["source_drift"] += got[2] != ref[2]
        rec["mass_drift"] += got[3] != ref[3]
        rec["max_mass_delta"] = max(rec["max_mass_delta"], abs(got[3] - ref[3]))
    for tier, result in stats.items():
        print(f"{tier}: " + " ".join(f"{k}={v}" for k, v in result.items()))
    exact_arithmetic = not any(s["rng"] or s["gpu_cdf"] or s["inverse"] for s in stats.values())
    tiers = ("ordinary", "stress") if require_stress_parity else ("ordinary",)
    proxy_parity = not any(stats[tier][key] for tier in tiers
                           for key in ("proxy_over_budget", "source_drift", "mass_drift"))
    return exact_arithmetic and proxy_parity



def diagnostic_reference(rigs, q, field, trial):
    def f32(value):
        try:
            return struct.unpack("<f", struct.pack("<f", value))[0]
        except OverflowError:
            return float("inf") if value > 0 else -float("inf")

    hit = struct.unpack("<3f", struct.pack("<3I", *q[:3]))
    for i in range(q[5]):
        light = struct.unpack_from("<16f", rigs[q[4]][2], 64 * i)
        area, peak = light[3], max(light[4:7])
        if field == "numerator":
            value = f32(peak * (area if area else light[12]))
        else:
            x, y, z = (f32(a - b) for a, b in zip(light, hit))
            xy = (f32(x*x + f32(y*y)) if trial == "fma" else f32(f32(x*x) + f32(y*y)))
            d2 = f32(f32(xy + f32(z*z)) + f32(0.25 * area))
            value = max(f32(1e-12), d2, 0.0 if area else light[11])
        yield struct.unpack("<I", struct.pack("<f", value))[0]


def diagnose(rigs, queries, path, field, trial):
    raw = path.read_bytes()
    if len(raw) != len(queries) * RECEIPT.size:
        raise ValueError("bad diagnostic receipt size")
    stats = {tier: dict(words=0, mismatch=0, max_ulp_delta=0, rng_mismatch=0)
             for tier in ("ordinary", "stress")}
    for (tier, q, ref, _), got in zip(queries, RECEIPT.iter_unpack(raw)):
        rec = stats[tier]
        rec["rng_mismatch"] += (*got[:2], *got[4:6]) != (*ref[:2], *ref[4:6])
        ref_values = tuple(diagnostic_reference(rigs, q, field, trial))
        for actual, expected in zip(got[8:8 + q[5]], ref_values):
            rec["words"] += 1
            rec["mismatch"] += actual != expected
            rec["max_ulp_delta"] = max(rec["max_ulp_delta"], abs(actual - expected))
    for tier, result in stats.items():
        print(f"{field}/{trial}/{tier}: " + " ".join(f"{k}={v}" for k, v in result.items()))
    return not any(s["mismatch"] or s["rng_mismatch"] for s in stats.values())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["prepare", "check"])
    parser.add_argument("vectors", type=Path)
    parser.add_argument("target", type=Path)
    parser.add_argument("--require-stress-parity", action="store_true",
                        help="fail also on any GPU/CPU stress proxy or pick drift")
    parser.add_argument("--ratio", choices=["native", "strict", "scaled"], default="native")
    parser.add_argument("--proxy-dot", choices=DOT_TRIALS, default="intrinsic")
    parser.add_argument("--receipt-field", choices=["proxy", "denominator", "numerator"], default="proxy",
                        help="replace tail proxy bits with stage diagnostic bits; use the same setting to check")
    parser.add_argument("--stress-proxy-ulp", type=int, choices=[0, 1], default=0,
                        help="report but permit 1 ULP of stress proxy drift; selection and exact mass still must match")
    args = parser.parse_args()
    rigs, queries = vectors(args.vectors)
    if args.command == "check":
        if args.receipt_field != "proxy":
            return 0 if diagnose(rigs, queries, args.target, args.receipt_field, args.proxy_dot) else 1
        return 0 if check(queries, args.target, require_stress_parity=args.require_stress_parity, stress_proxy_ulp=args.stress_proxy_ulp) else 1
    args.target.mkdir(parents=True, exist_ok=True)
    (args.target / "replay.wgsl").write_text(shader(args.proxy_dot, args.receipt_field, args.ratio))
    (args.target / "studios.bin").write_bytes(b"".join(raw for _, _, raw in rigs))
    (args.target / "queries.bin").write_bytes(b"".join(struct.pack("<8I", *q) for _, q, _, _ in queries))
    groups = (len(queries) + 63) // 64
    print(f"{len(queries)} queries, {groups} workgroups, {len(queries) * RECEIPT.size} receipt bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main())

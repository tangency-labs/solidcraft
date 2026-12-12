#!/usr/bin/env python3
"""SPIKE, read-only: what App Store Connect already has for an iPad build of SolidCraft.
Only GET requests; prints identifiers, platforms, types and states, never keys or profile bodies."""
import sys, pathlib, json, urllib.error
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "packaging" / "macos"))
from mas_profiles import API, token, get  # noqa: E402

key, key_id, issuer = sys.argv[1:4]
jwt = token(key, key_id, issuer)

def show(title, url, pick):
    print(f"== {title}")
    try:
        page = get(url, jwt)
    except urllib.error.HTTPError as e:
        print(f"   HTTP {e.code}: {e.read()[:300].decode(errors='replace')}")
        return []
    rows = page.get("data", [])
    for d in rows:
        print("  ", json.dumps(pick(d)))
    if not rows:
        print("   (none)")
    return rows

bids = show("bundle ids io.tangencylabs.solidcraft*", f"{API}/bundleIds?filter[identifier]=io.tangencylabs.solidcraft&limit=50",
            lambda d: {k: d["attributes"].get(k) for k in ("identifier", "platform", "name")})
apps = show("apps", f"{API}/apps?filter[bundleId]=io.tangencylabs.solidcraft",
            lambda d: {"id": d["id"], **{k: d["attributes"].get(k) for k in ("name", "bundleId", "sku", "primaryLocale")}})
for a in apps:
    show("  app store versions (platforms)", f"{API}/apps/{a['id']}/appStoreVersions?limit=20",
         lambda d: {k: d["attributes"].get(k) for k in ("platform", "versionString", "appStoreState")})
    show("  builds (latest 5)", f"{API}/builds?filter[app]={a['id']}&sort=-uploadedDate&limit=5",
         lambda d: {k: d["attributes"].get(k) for k in ("version", "uploadedDate", "processingState", "minOsVersion")})
    show("  beta groups", f"{API}/apps/{a['id']}/betaGroups?limit=20",
         lambda d: {k: d["attributes"].get(k) for k in ("name", "isInternalGroup", "publicLinkEnabled")})
show("certificates (types)", f"{API}/certificates?limit=50",
     lambda d: {k: d["attributes"].get(k) for k in ("certificateType", "displayName", "expirationDate", "platform")})
show("profiles (types)", f"{API}/profiles?limit=50",
     lambda d: {k: d["attributes"].get(k) for k in ("name", "profileType", "profileState", "platform", "expirationDate")})
show("devices", f"{API}/devices?limit=50", lambda d: {k: d["attributes"].get(k) for k in ("deviceClass", "model", "status")})

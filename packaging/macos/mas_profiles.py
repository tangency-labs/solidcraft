#!/usr/bin/env python3
"""Download the Mac App Store provisioning profiles for the given bundle ids from App Store Connect
(issue #26091; packaging/macos/mas-signing.sh). Each active MAC_APP_STORE profile of a bundle id is
written as <bundle id>.provisionprofile in --out; a bundle id without one fails, naming it.

The API key signs a short-lived token (ES256 through /usr/bin/openssl, so no Python packages are
needed). Nothing secret is printed."""

import argparse
import base64
import json
import pathlib
import subprocess
import sys
import time
import urllib.request

API = "https://api.appstoreconnect.apple.com/v1"


def b64url(data: bytes) -> str:
    # JWT (RFC 7519) encodes its parts as unpadded base64url; the API takes nothing else.
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def der_to_raw(der: bytes) -> bytes:
    """An ECDSA signature as openssl writes it (DER SEQUENCE of two INTEGERs) as JWT wants it
    (r and s, 32 bytes each)."""
    if len(der) < 8 or der[0] != 0x30:
        raise ValueError("not a DER signature")
    i = 3 if der[1] & 0x80 else 2
    parts = []
    for _ in range(2):
        if der[i] != 0x02:
            raise ValueError("not a DER integer")
        n = der[i + 1]
        parts.append(der[i + 2 : i + 2 + n].lstrip(b"\x00").rjust(32, b"\x00"))
        i += 2 + n
    return b"".join(parts)


def token(key: str, key_id: str, issuer: str) -> str:
    now = int(time.time())
    header = b64url(json.dumps({"alg": "ES256", "kid": key_id, "typ": "JWT"}).encode())
    payload = b64url(json.dumps({"iss": issuer, "iat": now, "exp": now + 600, "aud": "appstoreconnect-v1"}).encode())
    signing = f"{header}.{payload}".encode()
    der = subprocess.run(["/usr/bin/openssl", "dgst", "-sha256", "-sign", key], input=signing, capture_output=True, check=True).stdout
    return f"{header}.{payload}.{b64url(der_to_raw(der))}"


def get(url: str, jwt: str) -> dict:
    req = urllib.request.Request(url, headers={"Authorization": f"Bearer {jwt}"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--key", required=True)
    ap.add_argument("--key-id", required=True)
    ap.add_argument("--issuer", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("bundle_ids", nargs="+")
    a = ap.parse_args()
    jwt = token(a.key, a.key_id, a.issuer)
    url = f"{API}/profiles?filter[profileType]=MAC_APP_STORE&filter[profileState]=ACTIVE&include=bundleId&limit=200"
    found = {}
    while url:
        page = get(url, jwt)
        ids = {i["id"]: i["attributes"]["identifier"] for i in page.get("included", []) if i.get("type") == "bundleIds"}
        for p in page.get("data", []):
            bundle = ids.get(p.get("relationships", {}).get("bundleId", {}).get("data", {}).get("id"))
            if bundle in a.bundle_ids and bundle not in found:
                found[bundle] = p["attributes"]["profileContent"]
        url = page.get("links", {}).get("next")
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    missing = [b for b in a.bundle_ids if b not in found]
    for bundle, content in found.items():
        # The API hands the profile over base64-encoded; it is written as the profile's own bytes.
        (out / f"{bundle}.provisionprofile").write_bytes(base64.b64decode(content))
        print(f"profile for {bundle}")
    if missing:
        print(f"::error::no active Mac App Store provisioning profile for {', '.join(missing)}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

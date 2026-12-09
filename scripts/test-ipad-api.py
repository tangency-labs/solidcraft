#!/usr/bin/env python3
"""Exercise the real iOS HTTP transport/Keychain in a disposable Simulator.

No build, account, provider key, upload, or existing Simulator trust store is used.
Build the aarch64-apple-ios-sim solidcraft-ios unit-test executable with
SOLIDCRAFT_IOS_SIMULATOR_BUNDLE_ID=io.solidcraft.ipad.securitytests and pass it here.
The one explicitly ignored TLS test requires the temporary trust store made here.
"""

import argparse
import hashlib
import http.server
import json
import os
from pathlib import Path
import plistlib
import shutil
import ssl
import subprocess
import sys
import tempfile
import threading


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-binary", required=True, type=Path)
    parser.add_argument("--results", required=True, type=Path)
    parser.add_argument("--runtime", default="com.apple.CoreSimulator.SimRuntime.iOS-27-0")
    parser.add_argument("--include-files", action="store_true", help="also run the seven native private-file/save-guard tests")
    args = parser.parse_args()
    binary = args.test_binary.resolve(strict=True)
    args.results.mkdir(parents=True, exist_ok=True)
    simulator = None
    servers = []
    outcome = {}
    log_path = args.results / "native-api-security.log"

    with log_path.open("w") as log, tempfile.TemporaryDirectory(prefix="api-security-", dir=args.results) as tmp:
        root = Path(tmp)

        def run(*command, env=None, capture=False, timeout=180):
            result = subprocess.run(command, env=env, stdout=subprocess.PIPE if capture else log, stderr=log, text=True, timeout=timeout, check=False)
            if capture and result.returncode:
                log.write(result.stdout)
            log.flush()
            result.check_returncode()
            return result.stdout.strip() if capture else None

        def certificate(name, ca=None, san=None):
            key, csr, cert = (root / f"{name}.{suffix}" for suffix in ("key", "csr", "pem"))
            run("/usr/bin/openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-keyout", str(key), "-out", str(csr), "-subj", f"/CN=SolidCraft ephemeral {name}")
            config = root / f"{name}.ext"
            if ca is None:
                config.write_text("basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n")
                issuer = ["-signkey", str(key)]
            else:
                config.write_text(f"basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName={san}\n")
                issuer = ["-CA", str(ca[0]), "-CAkey", str(ca[1]), "-CAcreateserial"]
            run("/usr/bin/openssl", "x509", "-req", "-in", str(csr), "-out", str(cert), "-days", "1", "-sha256", "-extfile", str(config), *issuer)
            return cert, key

        def endpoint(name, cert, key):
            stats = {"requests": 0, "ephemeral_authorization": 0}

            class Handler(http.server.BaseHTTPRequestHandler):
                def do_GET(self):
                    stats["requests"] += 1
                    stats["ephemeral_authorization"] += self.headers.get("Authorization") == "Bearer ephemeral-tls-test-only"
                    body = b'{"tls":true}'
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)

                def log_message(self, *_):
                    pass  # Never log HTTP headers, bodies, or credentials.

            server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
            tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            tls.minimum_version = ssl.TLSVersion.TLSv1_2
            tls.load_cert_chain(cert, key)
            server.socket = tls.wrap_socket(server.socket, server_side=True)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            servers.append((server, thread))
            outcome[name] = stats
            return f"https://127.0.0.1:{server.server_port}/v1/models"

        try:
            print("Creating disposable API-security Simulator", flush=True)
            simulator = run("xcrun", "simctl", "create", "SolidCraft API Security Tests", "com.apple.CoreSimulator.SimDeviceType.iPad-Pro-13-inch-M5-12GB", args.runtime, capture=True)
            outcome["simulator"] = simulator
            with binary.open("rb") as source:
                outcome["binary_sha256"] = hashlib.file_digest(source, "sha256").hexdigest()
            run("xcrun", "simctl", "boot", simulator)
            run("xcrun", "simctl", "bootstatus", simulator, "-b", timeout=300)
            ca = certificate("trusted-ca")
            other_ca = certificate("untrusted-ca")
            endpoints = {
                "trusted": endpoint("trusted", *certificate("trusted", ca, "IP:127.0.0.1")),
                "wrong_host": endpoint("wrong_host", *certificate("wrong-host", ca, "DNS:wrong-host.invalid")),
                "untrusted": endpoint("untrusted", *certificate("untrusted", other_ca, "IP:127.0.0.1")),
            }
            run("xcrun", "simctl", "keychain", simulator, "add-root-cert", str(ca[0]))
            # Use the app's signer so this installed test bundle exercises the same
            # Simulator Keychain entitlement policy without sharing the app's keys.
            test_bundle = root / "SolidCraftAPITests.app"
            test_bundle.mkdir()
            test_binary = test_bundle / "solidcraft-ios-api-tests"
            shutil.copyfile(binary, test_binary)
            test_binary.chmod(0o755)
            (test_bundle / "Info.plist").write_bytes(plistlib.dumps({"CFBundleIdentifier": "io.solidcraft.ipad.securitytests", "CFBundleExecutable": test_binary.name, "CFBundleName": "SolidCraft API Tests", "CFBundlePackageType": "APPL", "CFBundleVersion": "1", "CFBundleShortVersionString": "1.0", "MinimumOSVersion": "17.0", "LSRequiresIPhoneOS": True, "UIDeviceFamily": [2], "CFBundleSupportedPlatforms": ["iPhoneSimulator"]}))
            package = Path(__file__).resolve().parents[1] / "packaging/ios/package.py"
            run(sys.executable, str(package), "sign-simulator", str(test_bundle))
            run("xcrun", "simctl", "install", simulator, str(test_bundle))
            installed = run("xcrun", "simctl", "get_app_container", simulator, "io.solidcraft.ipad.securitytests", "app", capture=True)
            test_binary = Path(installed) / test_binary.name
            outcome["test_bundle_signing"] = "production Simulator signer; private LOCAL00000.io.solidcraft.ipad.securitytests Keychain group"
            env = dict(os.environ, SIMCTL_CHILD_SOLIDCRAFT_API_TEST_TLS=json.dumps(endpoints), SIMCTL_CHILD_NO_PROXY="127.0.0.1,localhost", SIMCTL_CHILD_no_proxy="127.0.0.1,localhost")
            # The Simulator reads the identity embedded by the production build
            # script. Run one ordinary Rust test process, without a UIKit lifecycle.
            launch = ("xcrun", "simctl", "spawn", simulator, str(test_binary))
            listing = run(*launch, "--list", env=env, capture=True)
            names = [line.removesuffix(": test") for line in listing.splitlines() if line.startswith("agent::tests::") and line.endswith(": test")]
            if len(names) != 8:
                raise RuntimeError(f"Expected eight current native agent tests, found {len(names)}")
            if args.include_files:
                files = [line.removesuffix(": test") for line in listing.splitlines() if line.startswith("files::tests::") and line.endswith(": test")]
                if len(files) != 7:
                    raise RuntimeError(f"Expected seven current native file tests, found {len(files)}")
                names.extend(files)
            outcome["tests"] = []
            for name in names:
                print(f"Running {name}", flush=True)
                # Each test has its own process. --include-ignored explicitly opts into the
                # single TLS fixture test; it cannot silently skip when its setup is absent.
                output = run(*launch, "--exact", name, "--include-ignored", "--test-threads=1", env=env, capture=True, timeout=90)
                log.write(output + "\n")
                log.flush()
                if "test result: ok. 1 passed; 0 failed;" not in output:
                    raise RuntimeError(f"Native test did not report one successful case: {name}")
                outcome["tests"].append(name)
            if outcome["trusted"] != {"requests": 1, "ephemeral_authorization": 1}:
                raise RuntimeError("The trusted endpoint did not receive exactly one authenticated request")
            if any(outcome[name]["requests"] != 0 for name in ("wrong_host", "untrusted")):
                raise RuntimeError("HTTP reached a server with a rejected certificate")
            outcome["passed"] = True
            print(f"{len(names)} native API/Keychain/consent/file tests passed", flush=True)
        finally:
            for server, thread in servers:
                server.shutdown()
                server.server_close()
                thread.join(timeout=5)
            if simulator:
                print("Removing only the disposable API-security Simulator", flush=True)
                subprocess.run(["xcrun", "simctl", "shutdown", simulator], stdout=log, stderr=log, check=False)
                subprocess.run(["xcrun", "simctl", "delete", simulator], stdout=log, stderr=log, check=True)
            (args.results / "native-api-security.json").write_text(json.dumps(outcome, indent=2) + "\n")


if __name__ == "__main__":
    main()

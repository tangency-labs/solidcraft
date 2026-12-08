#!/usr/bin/env python3
"""Build a local Android tablet APK with Rust and the official Android SDK tools.

No Gradle, external build plugin, publishing or production signing is involved.
The debug key and intermediate files stay in the selected Cargo target directory.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tomllib
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[2]
ANDROID = "{http://schemas.android.com/apk/res/android}"
STOCK_TARGET = "aarch64-linux-android"
# Keep the filename/triple for dependencies using exact Cargo target tables.
# Passing the absolute JSON path still selects our rebuilt TLS configuration.
TARGET = STOCK_TARGET
MIN_SDK = 28


def run(args, *, env=None, cwd=ROOT):
    subprocess.run([str(arg) for arg in args], cwd=cwd, env=env, check=True)


def latest(directory, expected):
    candidates = [p for p in directory.iterdir() if (p / expected).is_file()]
    if not candidates:
        raise ValueError(f"No installed {expected} in {directory}")
    return max(candidates, key=lambda p: tuple(int(n) for n in re.findall(r"\d+", p.name)))


def configuration(args):
    sdk = Path(args.sdk or os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or Path.home() / "Library/Android/sdk")
    ndk = Path(args.ndk or os.environ.get("ANDROID_NDK_HOME") or latest(sdk / "ndk", "source.properties"))
    tools = latest(sdk / "build-tools", "apksigner")
    java = Path(args.java_home or os.environ.get("JAVA_HOME") or "/Applications/Android Studio.app/Contents/jbr/Contents/Home")
    android_jar = sdk / "platforms/android-36/android.jar"
    hosts = [p for p in (ndk / "toolchains/llvm/prebuilt").iterdir() if (p / "bin/aarch64-linux-android28-clang").is_file()]
    if len(hosts) != 1 or not android_jar.is_file() or not (java / "bin/javac").is_file():
        raise ValueError("Install Android SDK platform 36, NDK 28+, and JDK 17+; or pass their paths")
    host = hosts[0]
    builtins = Path(subprocess.check_output([host / "bin/aarch64-linux-android28-clang", "--print-libgcc-file-name"], text=True).strip())
    if not builtins.is_file():
        raise ValueError("The Android NDK compiler-rt builtins archive is missing")
    target_dir = Path(args.target_dir or os.environ.get("CARGO_TARGET_DIR") or ROOT / "target").resolve()
    env = os.environ.copy()
    env.update({
        "ANDROID_HOME": str(sdk), "ANDROID_NDK_HOME": str(ndk), "JAVA_HOME": str(java),
        "CARGO_TARGET_DIR": str(target_dir),
        "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER": str(host / "bin/aarch64-linux-android28-clang"),
        "CC_aarch64_linux_android": str(host / "bin/aarch64-linux-android28-clang"),
        "CXX_aarch64_linux_android": str(host / "bin/aarch64-linux-android28-clang++"),
        "AR_aarch64_linux_android": str(host / "bin/llvm-ar"),
        # Encoded flags preserve SDK paths containing spaces. Rust's nodefaultlibs
        # otherwise omits the compiler-rt implementation of __emutls_get_address.
        "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(["-C", "link-arg=-Wl,-z,max-page-size=16384", "-C", f"link-arg={builtins}"]),
        "PATH": str(java / "bin") + os.pathsep + os.environ.get("PATH", ""),
    })
    return sdk, tools, java, android_jar, host, target_dir, env


def android_rust_target(rustc, target_dir, env):
    # Stock Android std spends one of bionic's 128 pthread keys per TLS static.
    # The CAD engine exceeds that limit. LLVM emulated TLS uses one key for all
    # statics in our single Rust cdylib; std must be rebuilt for that target too.
    # Pin to the repository compiler: custom-target JSON/build-std are unstable.
    env["RUSTC_BOOTSTRAP"] = "1"
    spec = json.loads(subprocess.check_output(
        [rustc, "-Zunstable-options", "--print", "target-spec-json", "--target", STOCK_TARGET], env=env, text=True))
    spec["has-thread-local"] = True
    spec["tls-model"] = "emulated"
    target = target_dir / "android" / f"{TARGET}.json"
    target.parent.mkdir(parents=True, exist_ok=True)
    data = json.dumps(spec, indent=2) + "\n"
    if not target.is_file() or target.read_text() != data:
        target.write_text(data)
    return target


def manifest(version, build):
    if not re.fullmatch(r"\d+\.\d+(?:\.\d+)?", version) or not 1 <= build <= 2_100_000_000:
        raise ValueError("Use a numeric version and a positive Android versionCode below 2100000001")
    ET.register_namespace("android", ANDROID[1:-1])
    root = ET.parse(ROOT / "packaging/android/AndroidManifest.xml").getroot()
    root.set(ANDROID + "versionName", version)
    root.set(ANDROID + "versionCode", str(build))
    return ET.tostring(root, encoding="utf-8", xml_declaration=True)


def package(args, config):
    _sdk, tools, java, android_jar, host, target_dir, env = config
    output = target_dir / "android" / f"{args.version}-{args.build}"
    output.mkdir(parents=True, exist_ok=True)
    profile_dir = "debug" if args.profile == "dev" else args.profile
    library = target_dir / TARGET / profile_dir / "libsolidcraft_android.so"
    if not library.is_file():
        raise ValueError(f"Build the native library first: {library}")
    java_sources = sorted((ROOT / "packaging/android/java").rglob("*.java"))
    if not java_sources:
        raise ValueError("The Android NativeActivity bridge is missing")
    classes = output / "classes"
    classes.mkdir(exist_ok=True)
    run([java / "bin/javac", "-encoding", "UTF-8", "-source", "8", "-target", "8", "-classpath", android_jar,
         "-d", classes, *java_sources], env=env)
    class_files = sorted(classes.rglob("*.class"))
    run([tools / "d8", "--min-api", MIN_SDK, "--lib", android_jar, "--output", output, *class_files], env=env)
    res = output / "res/drawable"
    res.mkdir(parents=True, exist_ok=True)
    icon = ROOT / "assets/icons/app/linux/exports/hicolor/512x512/apps/io.tangencylabs.solidcraft.png"
    shutil.copyfile(icon, res / "solidcraft.png")
    compiled = output / "resources.zip"
    run([tools / "aapt2", "compile", "--dir", res.parent, "-o", compiled], env=env)
    manifest_path = output / "AndroidManifest.xml"
    manifest_path.write_bytes(manifest(args.version, args.build))
    unaligned = output / "unaligned.apk"
    run([tools / "aapt2", "link", "-I", android_jar, "--manifest", manifest_path, "-o", unaligned, compiled], env=env)
    stripped = output / "libsolidcraft_android.so"
    shutil.copyfile(library, stripped)
    run([host / "bin/llvm-strip", "--strip-debug", stripped], env=env)
    with zipfile.ZipFile(unaligned, "a") as apk:
        apk.write(output / "classes.dex", "classes.dex", compress_type=zipfile.ZIP_DEFLATED)
        apk.write(stripped, "lib/arm64-v8a/libsolidcraft_android.so", compress_type=zipfile.ZIP_STORED)
    aligned = output / "aligned.apk"
    run([tools / "zipalign", "-P", "16", "-f", "4", unaligned, aligned], env=env)
    keystore = target_dir / "android/debug.keystore"
    if not keystore.exists():
        run([java / "bin/keytool", "-genkeypair", "-keystore", keystore, "-storepass", "android", "-keypass", "android",
             "-alias", "androiddebugkey", "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000",
             "-dname", "CN=Android Debug,O=SolidCraft,C=DE"], env=env)
    apk = output / f"SolidCraft-{args.version}-{args.build}-android-arm64.apk"
    run([tools / "apksigner", "sign", "--ks", keystore, "--ks-key-alias", "androiddebugkey", "--ks-pass", "pass:android",
         "--key-pass", "pass:android", "--out", apk, aligned], env=env)
    run([tools / "apksigner", "verify", "--verbose", apk], env=env)
    run([tools / "zipalign", "-c", "-P", "16", "4", apk], env=env)
    record = {"apk": str(apk), "sha256": hashlib.file_digest(apk.open("rb"), "sha256").hexdigest(),
              "version": args.version, "build": args.build, "package": "com.solidcraft.app", "abi": "arm64-v8a",
              "min_sdk": MIN_SDK, "target_sdk": 36, "signing": "local development key", "profile": args.profile,
              "rust_target": TARGET, "tls": "LLVM emulated TLS; rebuilt std; one Rust cdylib",
              "source_commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
              "source_dirty": bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, text=True))}
    (output / "build-record.json").write_text(json.dumps(record, indent=2) + "\n")
    print(json.dumps(record, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["check", "build", "package"], nargs="?", default="build")
    parser.add_argument("--sdk")
    parser.add_argument("--ndk")
    parser.add_argument("--java-home")
    parser.add_argument("--target-dir")
    parser.add_argument("--profile", choices=["dev", "ci", "release"], default="ci")
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--version", default="0.54.0")
    parser.add_argument("--build", type=int, default=1)
    args = parser.parse_args()
    manifest(args.version, args.build)
    config = configuration(args)
    if args.command != "package":
        toolchain = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
        # A system/Homebrew cargo may precede rustup on PATH and cannot see its
        # Android stdlib. Use the repository toolchain for both cargo and rustc.
        config[-1]["RUSTC"] = subprocess.check_output(["rustup", "which", "--toolchain", toolchain, "rustc"], text=True).strip()
        target = android_rust_target(config[-1]["RUSTC"], config[-2], config[-1])
        run(["nice", "rustup", "run", toolchain, "cargo", "check" if args.command == "check" else "build", "-p", "solidcraft-android", "--lib",
             "-Zbuild-std=std,panic_unwind", "-Zjson-target-spec", "--target", target, "--profile", args.profile, "-j", args.jobs], env=config[-1])
    if args.command != "check":
        package(args, config)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        print(f"Android build failed: {error}", file=sys.stderr)
        sys.exit(1)

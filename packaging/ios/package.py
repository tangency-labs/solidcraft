#!/usr/bin/env python3
"""Local iPad metadata, archive and signing validation. No network or credentials."""

import datetime
import hashlib
import mmap
import plistlib
import re
import struct
import subprocess
import sys
import tempfile
import uuid as uuidlib
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]


def require(condition, message):
    if not condition:
        raise ValueError(message)


def run(*args):
    return subprocess.check_output(args, text=True).strip()


def read(path):
    with Path(path).open("rb") as source:
        return plistlib.load(source)


def write(path, value):
    with Path(path).open("wb") as destination:
        plistlib.dump(value, destination, sort_keys=True)


def versions(identifier, version, build, minimum):
    require(re.fullmatch(r"[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", identifier), "Invalid explicit bundle identifier")
    require(re.fullmatch(r"\d+\.\d+\.\d+", version), "Marketing version must be three integers, for example 0.54.0")
    require(re.fullmatch(r"[1-9]\d{0,3}(?:\.\d{1,2}){0,2}", build), "Build needs a positive 1-4 digit first component and up to two 1-2 digit components")
    require(re.fullmatch(r"\d+\.\d+(?:\.\d+)?", minimum), "Invalid deployment target")


def configure_bundle(bundle, icons, sdk, identifier, version, build, minimum):
    versions(identifier, version, build, minimum)
    require(sdk in ("iphoneos", "iphonesimulator"), "Unsupported SDK")
    info = read(ROOT / "packaging/ios/Info.plist")
    info.update(read(icons))
    sdk_version = run("xcrun", "--sdk", sdk, "--show-sdk-version")
    sdk_build = run("xcrun", "--sdk", sdk, "--show-sdk-build-version")
    platform = read(Path(run("xcrun", "--sdk", sdk, "--show-sdk-platform-path")) / "Info.plist")
    xcode = run("xcodebuild", "-version").splitlines()
    numbers = xcode[0].split()[1].split(".")
    xcode_version = int(numbers[0]) * 100 + int(numbers[1] if len(numbers) > 1 else 0) * 10 + int(numbers[2] if len(numbers) > 2 else 0)
    info.update({
        "CFBundleIdentifier": identifier,
        "CFBundleShortVersionString": version,
        "CFBundleVersion": build,
        "MinimumOSVersion": minimum,
        "CFBundleSupportedPlatforms": ["iPhoneOS" if sdk == "iphoneos" else "iPhoneSimulator"],
        "BuildMachineOSBuild": run("sw_vers", "-buildVersion"),
        "DTCompiler": platform["DefaultProperties"]["DEFAULT_COMPILER"],
        "DTPlatformName": sdk,
        "DTPlatformVersion": platform["AdditionalInfo"]["DTPlatformVersion"],
        "DTPlatformBuild": sdk_build,
        "DTSDKName": sdk + sdk_version,
        "DTSDKBuild": sdk_build,
        "DTXcode": str(xcode_version),
        "DTXcodeBuild": xcode[1].split()[-1],
    })
    write(Path(bundle) / "Info.plist", info)


def uuid(path):
    result = re.findall(r"UUID: ([0-9A-Fa-f-]+) \(([^)]+)\)", run("xcrun", "dwarfdump", "--uuid", str(path)))
    require(bool(result), "Missing Mach-O UUID: " + str(path))
    return sorted(result)


def verify_bundle(bundle, sdk):
    bundle = Path(bundle)
    info = read(bundle / "Info.plist")
    versions(info["CFBundleIdentifier"], info["CFBundleShortVersionString"], info["CFBundleVersion"], info["MinimumOSVersion"])
    require(info["UIDeviceFamily"] == [2], "Bundle must target iPad only")
    require(info["CFBundleSupportedPlatforms"] == ["iPhoneOS" if sdk == "iphoneos" else "iPhoneSimulator"], "Wrong bundle platform")
    require(info["DTPlatformName"] == sdk, "Wrong SDK metadata")
    require(info.get("DTXcodeBuild") and info.get("DTSDKBuild"), "Missing Xcode/SDK provenance")
    require((bundle / "Assets.car").is_file(), "Compiled app icon is missing")
    for license_name in ("BIZ-UDPGothic-OFL.txt", "THIRD-PARTY-LICENSES.txt"):
        require((bundle / license_name).is_file(), "Missing license notice: " + license_name)
    require(info.get("CFBundleIcons~ipad", {}).get("CFBundlePrimaryIcon", {}).get("CFBundleIconName") == "SolidCraft", "Missing iPad app icon declaration")
    privacy = read(bundle / "PrivacyInfo.xcprivacy")
    require(privacy.get("NSPrivacyTracking") is False, "Unexpected tracking declaration")
    require(privacy == read(Path(__file__).with_name("PrivacyInfo.xcprivacy")), "Bundled privacy manifest differs from the audited source")
    reasons = {entry["NSPrivacyAccessedAPIType"]: entry["NSPrivacyAccessedAPITypeReasons"] for entry in privacy.get("NSPrivacyAccessedAPITypes", [])}
    require("C617.1" in reasons.get("NSPrivacyAccessedAPICategoryFileTimestamp", []), "Missing file timestamp reason")
    require("3B52.1" in reasons.get("NSPrivacyAccessedAPICategoryFileTimestamp", []), "Missing document picker metadata reason")
    require("35F9.1" in reasons.get("NSPrivacyAccessedAPICategorySystemBootTime", []), "Missing elapsed-time reason")
    binary = bundle / info["CFBundleExecutable"]
    require(run("xcrun", "lipo", "-archs", str(binary)) == "arm64", "Bundle executable must contain only arm64")
    load = run("xcrun", "vtool", "-show-build", str(binary))
    expected = "IOS" if sdk == "iphoneos" else "IOSSIMULATOR"
    require(re.search(r"platform\s+" + expected + r"\s", load), "Executable was built for the wrong platform")
    minimum = re.search(r"minos\s+(\S+)", load)
    numeric = lambda text: tuple(int(part) for part in text.split(".")) + (0,) * (3 - len(text.split(".")))
    require(minimum and numeric(minimum[1]) == numeric(info["MinimumOSVersion"]), "Executable deployment target disagrees with Info.plist")
    binary_sdk = re.search(r"sdk\s+(\S+)", load)
    require(binary_sdk and numeric(binary_sdk[1]) == numeric(info["DTPlatformVersion"]), "Executable SDK disagrees with Info.plist")
    uuid(binary)
    return info


def archive_metadata(archive):
    archive = Path(archive)
    info = verify_bundle(archive / "Products/Applications/SolidCraft.app", "iphoneos")
    binary = archive / "Products/Applications/SolidCraft.app" / info["CFBundleExecutable"]
    require(uuid(binary) == uuid(archive / "dSYMs/solidcraft-ios.dSYM"), "dSYM does not match executable")
    write(archive / "Info.plist", {
        "ArchiveVersion": 2,
        "CreationDate": datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None),
        "Name": "SolidCraft", "SchemeName": "solidcraft-ios",
        "ApplicationProperties": {
            "ApplicationPath": "Applications/SolidCraft.app",
            "CFBundleIdentifier": info["CFBundleIdentifier"],
            "CFBundleShortVersionString": info["CFBundleShortVersionString"],
            "CFBundleVersion": info["CFBundleVersion"],
            "Architectures": ["arm64"],
        },
    })


def simulator_identity(identifier):
    require(re.fullmatch(r"[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", identifier), "Invalid explicit bundle identifier")
    # A local Simulator prefix, not an Apple team or a distribution entitlement.
    app_id = "LOCAL00000." + identifier
    return {"application-identifier": app_id, "keychain-access-groups": [app_id]}


def simulator_entitlements(output, identifier):
    output = Path(output)
    write(output / "Simulator.plist", simulator_identity(identifier))
    subprocess.run(["xcrun", "derq", "query", "-f", "xml", "-i", str(output / "Simulator.plist"),
                    "-o", str(output / "Simulator.der"), "--raw"], check=True)


def macho_simulator_sections(binary):
    """Read only the two linked entitlement sections of a thin arm64 Mach-O."""
    with Path(binary).open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as data:
        require(len(data) >= 32 and data[:4] == b"\xcf\xfa\xed\xfe", "Expected a thin little-endian 64-bit Mach-O")
        count, size = struct.unpack_from("<II", data, 16)
        end = 32 + size
        require(end <= len(data) and count <= size // 8, "Invalid Mach-O load commands")
        cursor, sections = 32, {}
        for _ in range(count):
            require(cursor + 8 <= end, "Truncated Mach-O command")
            command, length = struct.unpack_from("<II", data, cursor)
            require(length >= 8 and cursor + length <= end, "Invalid Mach-O command size")
            if command == 0x19:  # LC_SEGMENT_64
                require(length >= 72, "Truncated Mach-O segment")
                section_count = struct.unpack_from("<I", data, cursor + 64)[0]
                require(section_count <= (length - 72) // 80, "Invalid Mach-O sections")
                for index in range(section_count):
                    section = cursor + 72 + 80 * index
                    name = data[section:section + 16].rstrip(b"\0")
                    segment = data[section + 16:section + 32].rstrip(b"\0")
                    if segment == b"__TEXT" and name in (b"__entitlements", b"__ents_der"):
                        size, offset = struct.unpack_from("<QI", data, section + 40)
                        require(offset + size <= len(data) and name not in sections, "Invalid or repeated entitlement section")
                        sections[name] = bytes(data[offset:offset + size])
            cursor += length
        return sections


def sign_simulator(bundle):
    """Verify linked Simulator identity, then apply a plain host ad-hoc signature."""
    bundle = Path(bundle)
    info = read(bundle / "Info.plist")
    expected = simulator_identity(info["CFBundleIdentifier"])
    require(info.get("CFBundleSupportedPlatforms") == ["iPhoneSimulator"], "Simulator signing requires Simulator metadata")
    executable = info["CFBundleExecutable"]
    require(executable and Path(executable).name == executable, "Invalid bundle executable")
    binary = bundle / executable
    load = run("xcrun", "vtool", "-show-build", str(binary))
    require(re.search(r"platform\s+IOSSIMULATOR\s", load), "Simulator signing refuses device executables")
    sections = macho_simulator_sections(binary)
    require(set(sections) == {b"__entitlements", b"__ents_der"}, "Missing linked Simulator entitlements; rebuild with the selected bundle ID")
    require(plistlib.loads(sections[b"__entitlements"]) == expected, "Linked Simulator identity differs from bundle metadata")
    with tempfile.TemporaryDirectory(prefix="solidcraft-simulator-sign-") as directory:
        root = Path(directory)
        (root / "Simulator.der").write_bytes(sections[b"__ents_der"])
        decoded = run("xcrun", "derq", "query", "-i", str(root / "Simulator.der"), "-x")
        require(plistlib.loads(decoded.encode()) == expected, "Linked DER Simulator identity differs from bundle metadata")
        # iOS entitlements in the host signature prevent macOS from launching the
        # Simulator binary. Xcode embeds them in __TEXT instead. Clear old signatures.
        write(root / "Host.plist", {})
        subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", "--entitlements", str(root / "Host.plist"),
                        "--generate-entitlement-der", str(bundle)], check=True)
    subprocess.run(["codesign", "--verify", "--strict", str(bundle)], check=True)
    signed = subprocess.check_output(["codesign", "--display", "--entitlements", "-", "--xml", str(bundle)], stderr=subprocess.DEVNULL)
    require(not signed.strip() or plistlib.loads(signed) == {}, "Unexpected host entitlements in Simulator signature")


def validate_profile(profile, identifier, team, identity, now=None):
    require(re.fullmatch(r"[A-Z0-9]{10}", team), "Set IPAD_TEAM_ID to the Apple Developer team")
    require(re.fullmatch(r"[0-9A-Fa-f]{40}", identity), "Set IPAD_SIGNING_IDENTITY to the distribution certificate SHA-1")
    require(profile.get("TeamIdentifier") == [team], "Provisioning profile belongs to a different team")
    require("iOS" in profile.get("Platform", []), "Provisioning profile is not for iOS")
    require(not profile.get("ProvisionsAllDevices") and "ProvisionedDevices" not in profile, "Use an App Store distribution profile, not development/ad-hoc/enterprise")
    expiration = profile.get("ExpirationDate")
    require(isinstance(expiration, datetime.datetime), "Provisioning profile has no expiry")
    require(expiration.replace(tzinfo=datetime.timezone.utc) > (now or datetime.datetime.now(datetime.timezone.utc)), "Provisioning profile has expired")
    entitlements = profile.get("Entitlements", {})
    require(entitlements.get("get-task-allow") is False, "Distribution profile must disable get-task-allow")
    require(entitlements.get("beta-reports-active") is True, "Profile must support App Store/TestFlight distribution")
    require(entitlements.get("com.apple.developer.team-identifier") == team, "Profile entitlement team does not match")
    prefixes = profile.get("ApplicationIdentifierPrefix", [])
    app_id = entitlements.get("application-identifier", "")
    require("*" not in app_id and any(app_id == prefix + "." + identifier for prefix in prefixes), "Profile must match the explicit bundle identifier")
    hashes = [hashlib.sha1(cert).hexdigest().upper() for cert in profile.get("DeveloperCertificates", [])]
    require(identity.upper() in hashes, "Signing certificate is not allowed by the provisioning profile")
    profile_uuid = profile.get("UUID", "")
    require(str(uuidlib.UUID(profile_uuid)) == profile_uuid.lower(), "Invalid provisioning profile UUID")
    return {
        "application-identifier": app_id,
        "com.apple.developer.team-identifier": team,
        "get-task-allow": False,
        "beta-reports-active": True,
    }


def signing_files(archive, profile_file, team, identity, output):
    archive, output = Path(archive), Path(output)
    info = verify_bundle(archive / "Products/Applications/SolidCraft.app", "iphoneos")
    binary = archive / "Products/Applications/SolidCraft.app" / info["CFBundleExecutable"]
    require(uuid(binary) == uuid(archive / "dSYMs/solidcraft-ios.dSYM"), "Archive dSYM does not match executable")
    decoded = subprocess.check_output(["security", "cms", "-D", "-i", str(profile_file)])
    profile = plistlib.loads(decoded)
    entitlements = validate_profile(profile, info["CFBundleIdentifier"], team, identity)
    write(output / "Entitlements.plist", entitlements)
    write(output / "ExportOptions.plist", {
        "method": "app-store-connect", "destination": "export", "signingStyle": "manual",
        "teamID": team, "signingCertificate": identity,
        "provisioningProfiles": {info["CFBundleIdentifier"]: profile["UUID"]},
        "manageAppVersionAndBuildNumber": False, "testFlightInternalTestingOnly": False,
        "uploadSymbols": True,
    })
    archive_info = read(archive / "Info.plist")
    for key in ("CFBundleIdentifier", "CFBundleShortVersionString", "CFBundleVersion"):
        require(archive_info["ApplicationProperties"][key] == info[key], "Archive metadata mismatch: " + key)
    archive_info["ApplicationProperties"].update({"SigningIdentity": identity, "Team": team})
    write(archive / "Info.plist", archive_info)
    print(profile["UUID"])


def verify_signed(bundle, team, identity):
    info = verify_bundle(bundle, "iphoneos")
    profile = plistlib.loads(subprocess.check_output(["security", "cms", "-D", "-i", str(Path(bundle) / "embedded.mobileprovision")]))
    wanted = validate_profile(profile, info["CFBundleIdentifier"], team, identity)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
    signed = plistlib.loads(subprocess.check_output(["codesign", "--display", "--entitlements", "-", "--xml", str(bundle)], stderr=subprocess.DEVNULL))
    for key, value in wanted.items():
        require(signed.get(key) == value, "Signed entitlement mismatch: " + key)
    with tempfile.TemporaryDirectory(prefix="solidcraft-signature-") as directory:
        prefix = str(Path(directory) / "certificate")
        subprocess.run(["codesign", "--display", "--extract-certificates=" + prefix, str(bundle)], check=True)
        certificate = Path(prefix + "0").read_bytes()
        require(hashlib.sha1(certificate).hexdigest().upper() == identity.upper(), "Bundle was signed with a different certificate")


def main(args):
    command, *args = args
    actions = {"versions": versions, "bundle": configure_bundle, "verify": verify_bundle, "archive": archive_metadata,
               "signing-files": signing_files, "verify-signed": verify_signed, "sign-simulator": sign_simulator, "simulator-entitlements": simulator_entitlements}
    require(command in actions, "Unknown packaging command")
    actions[command](*args)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        sys.exit("iPad packaging: " + str(error))

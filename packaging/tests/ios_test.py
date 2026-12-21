"""Validate iPad package metadata and refuse unsuitable distribution profiles without signing."""

import copy
import datetime
import hashlib
import importlib.util
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
SCRIPT = Path(__file__).resolve().parents[1] / "ios/package.py"
SPEC = importlib.util.spec_from_file_location("ipad_package", SCRIPT)
PACKAGE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PACKAGE)


class IpadPackage(unittest.TestCase):
    def setUp(self):
        self.team = "ABCDE12345"
        self.identifier = "com.example.solidcraft"
        self.identity = hashlib.sha1(b"test certificate").hexdigest().upper()
        self.now = datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc)
        self.profile = {
            "UUID": "12345678-1234-1234-1234-123456789012",
            "TeamIdentifier": [self.team], "Platform": ["iOS"],
            "ApplicationIdentifierPrefix": [self.team],
            "ExpirationDate": datetime.datetime(2027, 1, 1),
            "DeveloperCertificates": [b"test certificate"],
            "Entitlements": {
                "application-identifier": self.team + "." + self.identifier,
                "com.apple.developer.team-identifier": self.team,
                "get-task-allow": False, "beta-reports-active": True,
            },
        }

    def validate(self, profile):
        return PACKAGE.validate_profile(profile, self.identifier, self.team, self.identity, self.now)

    def test_explicit_store_profile_keeps_only_the_apps_signing_entitlements(self):
        self.profile["Entitlements"]["unrequested-capability"] = True
        signed = self.validate(self.profile)
        self.assertEqual(signed["application-identifier"], self.team + "." + self.identifier)
        self.assertFalse(signed["get-task-allow"])
        self.assertNotIn("unrequested-capability", signed)

    def test_foreign_expired_and_non_store_profiles_are_rejected(self):
        for key, value in [
            ("TeamIdentifier", ["OTHER12345"]), ("Platform", ["OSX"]),
            ("ExpirationDate", datetime.datetime(2025, 1, 1)),
            ("ProvisionedDevices", []), ("ProvisionsAllDevices", True),
            ("DeveloperCertificates", [b"other certificate"]), ("UUID", "../profile"),
        ]:
            with self.subTest(key=key):
                profile = copy.deepcopy(self.profile)
                profile[key] = value
                with self.assertRaises(ValueError):
                    self.validate(profile)
        for key, value in [
            ("application-identifier", self.team + ".*"),
            ("application-identifier", self.team + ".com.example.other"),
            ("com.apple.developer.team-identifier", "OTHER12345"),
            ("get-task-allow", True), ("beta-reports-active", False),
        ]:
            with self.subTest(entitlement=key, value=value):
                profile = copy.deepcopy(self.profile)
                profile["Entitlements"][key] = value
                with self.assertRaises(ValueError):
                    self.validate(profile)

    def test_versions_reject_prereleases_and_path_characters(self):
        PACKAGE.versions(self.identifier, "0.54.0", "12.3", "17.0")
        for values in [
            ("com.example/other", "0.54.0", "1", "17.0"),
            (self.identifier, "0.54.0-beta.1", "1", "17.0"),
            (self.identifier, "0.54.0", "0", "17.0"),
            (self.identifier, "0.54.0", "../../other", "17.0"),
            (self.identifier, "0.54.0", "1", "invalid"),
        ]:
            with self.assertRaises(ValueError):
                PACKAGE.versions(*values)

    def test_device_packaging_rejects_development_plugins_before_building(self):
        for mode, value in (("device", "1"), ("archive", "1"), ("simulator", "yes")):
            with self.subTest(mode=mode, value=value):
                result = subprocess.run(
                    ["bash", str(SCRIPT.with_name("build.sh")), mode],
                    env={**os.environ, "IPAD_DEVELOPMENT_PLUGINS": value},
                    capture_output=True, text=True, check=False,
                )
                self.assertEqual(result.returncode, 2)
                self.assertIn("plugins" if value == "1" else "IPAD_DEVELOPMENT_PLUGINS", result.stderr)

    def test_simulator_signing_verifies_linked_identity_without_host_ios_entitlements(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            groups = []
            for identifier in ("io.solidcraft.ipad.dev", "io.solidcraft.ipad.uitest", "io.solidcraft.ipad.securitytests"):
                info = {"CFBundleIdentifier": identifier, "CFBundleExecutable": "solidcraft-ios",
                        "CFBundleSupportedPlatforms": ["iPhoneSimulator"]}
                PACKAGE.write(root / "Info.plist", info)
                expected = PACKAGE.simulator_identity(identifier)
                captured = {"not-yet-signed": True}
                def sign(command, **_kwargs):
                    if "--entitlements" in command:
                        captured.clear()
                        captured.update(PACKAGE.read(command[command.index("--entitlements") + 1]))
                def command(*args):
                    return "platform IOSSIMULATOR\nminos 17.0" if args[1] == "vtool" else plistlib.dumps(expected).decode()
                sections = {b"__entitlements": plistlib.dumps(expected), b"__ents_der": b"test DER fixture"}
                with patch.object(PACKAGE, "run", side_effect=command), \
                     patch.object(PACKAGE, "macho_simulator_sections", return_value=sections), \
                     patch.object(PACKAGE.subprocess, "run", side_effect=sign), \
                     patch.object(PACKAGE.subprocess, "check_output", return_value=plistlib.dumps({})):
                    PACKAGE.sign_simulator(root)
                self.assertEqual(captured, {}, "iOS entitlements must not restrict the macOS host signature")
                groups.append(expected["application-identifier"])
                with patch.object(PACKAGE, "run", return_value="platform IOSSIMULATOR\nminos 17.0"), \
                     patch.object(PACKAGE, "macho_simulator_sections", return_value={}), \
                     patch.object(PACKAGE.subprocess, "run") as codesign:
                    with self.assertRaisesRegex(ValueError, "Missing linked"):
                        PACKAGE.sign_simulator(root)
                    codesign.assert_not_called()
                with patch.object(PACKAGE, "run", return_value="platform IOS\nminos 17.0"), \
                     patch.object(PACKAGE.subprocess, "run") as codesign:
                    with self.assertRaisesRegex(ValueError, "refuses device"):
                        PACKAGE.sign_simulator(root)
                    codesign.assert_not_called()
                info["CFBundleSupportedPlatforms"] = ["iPhoneOS"]
                PACKAGE.write(root / "Info.plist", info)
                with patch.object(PACKAGE.subprocess, "run") as codesign:
                    with self.assertRaisesRegex(ValueError, "Simulator metadata"):
                        PACKAGE.sign_simulator(root)
                    codesign.assert_not_called()
            self.assertEqual(len(set(groups)), 3)

    def test_bundle_uses_selected_xcode_metadata_and_icon_compiler_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            PACKAGE.write(root / "Info.plist", {
                "DefaultProperties": {"DEFAULT_COMPILER": "test-compiler"},
                "AdditionalInfo": {"DTPlatformVersion": "27.2"},
            })
            icons = {"CFBundleIcons~ipad": {"CFBundlePrimaryIcon": {"CFBundleIconName": "SolidCraft"}}}
            PACKAGE.write(root / "icons.plist", icons)
            binary = str(root / "solidcraft-ios")
            def command(*args):
                return {
                    ("xcrun", "--sdk", "iphoneos", "--show-sdk-version"): "27.2",
                    ("xcrun", "--sdk", "iphoneos", "--show-sdk-build-version"): "SDKBUILD",
                    ("xcrun", "--sdk", "iphoneos", "--show-sdk-platform-path"): str(root),
                    ("xcodebuild", "-version"): "Xcode 27.2\nBuild version XCODEBUILD",
                    ("sw_vers", "-buildVersion"): "OSBUILD",
                    ("xcrun", "lipo", "-archs", binary): "arm64",
                    ("xcrun", "vtool", "-show-build", binary): "platform IOS\nminos 17.0\nsdk 27.2\n",
                    ("xcrun", "dwarfdump", "--uuid", binary): "UUID: 12345678-1234-1234-1234-123456789012 (arm64)",
                }[args]
            with patch.object(PACKAGE, "run", command):
                PACKAGE.configure_bundle(root, root / "icons.plist", "iphoneos", self.identifier, "0.54.0", "12", "17.0")
            info = PACKAGE.read(root / "Info.plist")
            self.assertEqual(info["DTXcode"], "2720")
            self.assertEqual(info["DTSDKName"], "iphoneos27.2")
            self.assertEqual(info["DTSDKBuild"], "SDKBUILD")
            self.assertEqual(info["DTXcodeBuild"], "XCODEBUILD")
            self.assertEqual(info["CFBundleVersion"], "12")
            self.assertEqual(info["CFBundleIcons~ipad"], icons["CFBundleIcons~ipad"])
            self.assertEqual(info["UIDeviceFamily"], [2])
            scenes = info["UIApplicationSceneManifest"]
            self.assertTrue(scenes["UIApplicationSupportsMultipleScenes"])
            self.assertEqual(scenes["UISceneConfigurations"]["UIWindowSceneSessionRoleApplication"][0]["UISceneClassName"], "UIWindowScene")
            self.assertTrue(info["NSLocalNetworkUsageDescription"].strip())
            self.assertTrue(info["UIFileSharingEnabled"])
            self.assertTrue(info["LSSupportsOpeningDocumentsInPlace"])
            self.assertIs(info["ITSAppUsesNonExemptEncryption"], False)
            for name in ("Assets.car", "BIZ-UDPGothic-OFL.txt", "THIRD-PARTY-LICENSES.txt"):
                (root / name).touch()
            privacy = PACKAGE.read(SCRIPT.with_name("PrivacyInfo.xcprivacy"))
            types = {entry["NSPrivacyCollectedDataType"]: entry for entry in privacy["NSPrivacyCollectedDataTypes"]}
            for kind in ("OtherUserContent", "PhotosorVideos", "UserID", "CustomerSupport", "OtherDiagnosticData"):
                entry = types["NSPrivacyCollectedDataType" + kind]
                self.assertTrue(entry["NSPrivacyCollectedDataTypeLinked"])
                self.assertFalse(entry["NSPrivacyCollectedDataTypeTracking"])
                self.assertEqual(entry["NSPrivacyCollectedDataTypePurposes"], ["NSPrivacyCollectedDataTypePurposeAppFunctionality"])
            PACKAGE.write(root / "PrivacyInfo.xcprivacy", privacy)
            with patch.object(PACKAGE, "run", command):
                self.assertEqual(PACKAGE.verify_bundle(root, "iphoneos"), info)
                for category in privacy["NSPrivacyAccessedAPITypes"]:
                    if category["NSPrivacyAccessedAPIType"] == "NSPrivacyAccessedAPICategoryFileTimestamp":
                        category["NSPrivacyAccessedAPITypeReasons"].remove("3B52.1")
                PACKAGE.write(root / "PrivacyInfo.xcprivacy", privacy)
                # Even if the source manifest regresses along with the bundle, validation
                # must reject the missing reason for metadata of user-selected files.
                with patch.object(PACKAGE, "__file__", str(root / "package.py")):
                    with self.assertRaisesRegex(ValueError, "document picker metadata reason"):
                        PACKAGE.verify_bundle(root, "iphoneos")


if __name__ == "__main__":
    unittest.main()

"""Validate iPad package metadata and refuse unsuitable distribution profiles without signing."""

import copy
import datetime
import hashlib
import importlib.util
from pathlib import Path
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

    def test_bundle_uses_selected_xcode_metadata_and_icon_compiler_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            PACKAGE.write(root / "Info.plist", {
                "DefaultProperties": {"DEFAULT_COMPILER": "test-compiler"},
                "AdditionalInfo": {"DTPlatformVersion": "27.2"},
            })
            icons = {"CFBundleIcons~ipad": {"CFBundlePrimaryIcon": {"CFBundleIconName": "SolidCraft"}}}
            PACKAGE.write(root / "icons.plist", icons)
            def command(*args):
                return {
                    ("xcrun", "--sdk", "iphoneos", "--show-sdk-version"): "27.2",
                    ("xcrun", "--sdk", "iphoneos", "--show-sdk-build-version"): "SDKBUILD",
                    ("xcrun", "--sdk", "iphoneos", "--show-sdk-platform-path"): str(root),
                    ("xcodebuild", "-version"): "Xcode 27.2\nBuild version XCODEBUILD",
                    ("sw_vers", "-buildVersion"): "OSBUILD",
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
            self.assertNotIn("ITSAppUsesNonExemptEncryption", info)


if __name__ == "__main__":
    unittest.main()

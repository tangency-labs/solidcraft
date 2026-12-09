"""Android package policy and version metadata, without invoking the toolchain."""

import importlib.util
from pathlib import Path
import unittest
import xml.etree.ElementTree as ET

SOURCE = Path(__file__).resolve().parents[1] / "android/build.py"
SPEC = importlib.util.spec_from_file_location("android_package", SOURCE)
PACKAGE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PACKAGE)
A = PACKAGE.ANDROID


class AndroidPackageTests(unittest.TestCase):
    def setUp(self):
        self.root = ET.fromstring(PACKAGE.manifest("0.54.0", 1))

    def test_native_tablet_host_and_existing_app_identity(self):
        self.assertEqual(self.root.get("package"), "com.solidcraft.app")
        app = self.root.find("application")
        activity = app.find("activity")
        self.assertEqual(activity.get(A + "name"), "com.solidcraft.app.SolidCraftActivity")
        self.assertEqual(activity.find("meta-data").get(A + "value"), "solidcraft_android")
        self.assertEqual(activity.get(A + "resizeableActivity"), "true")
        screens = self.root.find("supports-screens")
        self.assertEqual(screens.get(A + "largeScreens"), "true")
        self.assertEqual(screens.get(A + "xlargeScreens"), "true")
        self.assertEqual(screens.get(A + "smallScreens"), "false")
        self.assertEqual(screens.get(A + "normalScreens"), "false")

    def test_documents_are_shared_only_by_explicit_uri_grants(self):
        provider = self.root.find("application/provider")
        self.assertEqual(provider.get(A + "exported"), "false")
        self.assertEqual(provider.get(A + "grantUriPermissions"), "true")
        permissions = {entry.get(A + "name") for entry in self.root.findall("uses-permission")}
        self.assertFalse(permissions.intersection({"android.permission.READ_EXTERNAL_STORAGE", "android.permission.WRITE_EXTERNAL_STORAGE", "android.permission.MANAGE_EXTERNAL_STORAGE"}))
        self.assertEqual(self.root.find("application").get(A + "allowBackup"), "false")

    def test_each_local_build_has_explicit_android_version_metadata(self):
        self.assertEqual(self.root.get(A + "versionName"), "0.54.0")
        self.assertEqual(self.root.get(A + "versionCode"), "1")
        changed = ET.fromstring(PACKAGE.manifest("0.54.0", 2))
        self.assertEqual(changed.get(A + "versionCode"), "2")
        for version in ["", "../output", "beta", "0.54.0\n"]:
            with self.assertRaises(ValueError):
                PACKAGE.manifest(version, 1)
        for build in [0, -1, 2_100_000_001]:
            with self.assertRaises(ValueError):
                PACKAGE.manifest("0.54.0", build)

    def test_native_library_can_be_mapped_from_a_16k_aligned_apk(self):
        self.assertEqual(self.root.find("application").get(A + "extractNativeLibs"), "false")
        self.assertEqual(self.root.find("uses-sdk").get(A + "minSdkVersion"), "28")
        self.assertEqual(self.root.find("uses-sdk").get(A + "targetSdkVersion"), "36")


if __name__ == "__main__":
    unittest.main()

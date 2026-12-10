"""Check Debian shared library dependency constraints."""
from pathlib import Path
import subprocess
import unittest


def check(required, declared):
    helper = Path(__file__).resolve().parents[1] / "tools/check_debian_dependencies.pl"
    return subprocess.run(["perl", helper, required, declared], capture_output=True, text=True)


class PackageMetadata(unittest.TestCase):
    def test_accepts_equal_or_stronger_dependencies(self):
        required = "libadwaita-1-0 (>= 1.5~beta), libgtk-4-1 (>= 4.12.0), libudev1"
        for declared in (
                required,
                "libadwaita-1-0 (>= 1.5), libgtk-4-1 (>= 4.14), libudev1",
                "libadwaita-1-0 (= 1.5-1), libgtk-4-1 (>> 4.12.0), libudev1 (>= 1)",
                "libadwaita-1-0 (>= 1.5), "
                "libgtk-4-1 (>= 4.14) | libgtk-4-1 (= 4.12.0), libudev1",
                "libadwaita-1-0 (>= 1.5), "
                "libgtk-4-1 (>= 4.14) | alternative, libgtk-4-1 (>= 4.12.0), libudev1"):
            with self.subTest(declared=declared):
                result = check(required, declared)
                self.assertEqual(result.returncode, 0, result.stderr)
        for minimum, declared in (("library (>= 1:1.0-2)", "library (>= 2:0.1-1)"),
                                  ("library (>> 1.5)", "library (>> 1.5)")):
            with self.subTest(minimum=minimum, declared=declared):
                result = check(minimum, declared)
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_missing_or_weaker_dependencies(self):
        minimum = "libgtk-4-1 (>= 4.12.0)"
        for declared in ("", "other (>= 4.14)", "libgtk-4-1", "libgtk-4-1 (>= 4.11)",
                         "libgtk-4-1 (= 4.11)", "libgtk-4-1 (<= 4.14)",
                         "libgtk-4-1 (>= 4.14) | alternative",
                         "libgtk-4-1 (>= 4.14) | libgtk-4-1 (>= 4.11)"):
            with self.subTest(declared=declared):
                result = check(minimum, declared)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"Missing or too weak package dependency: {minimum}", result.stderr)
        for minimum, declared in (("libadwaita-1-0 (>= 1.5)", "libadwaita-1-0 (>= 1.5~beta)"),
                                  ("library (>> 1.5)", "library (>= 1.5)")):
            with self.subTest(minimum=minimum, declared=declared):
                result = check(minimum, declared)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"Missing or too weak package dependency: {minimum}", result.stderr)

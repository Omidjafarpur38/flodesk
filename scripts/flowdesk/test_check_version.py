import shutil, subprocess, sys, tempfile, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
FILES = ["Cargo.toml", "libs/portable/Cargo.toml", "flutter/pubspec.yaml", ".github/workflows/flutter-build.yml"]

def run(root, *extra):
    return subprocess.run([sys.executable, "-I", str(HERE / "check_version.py"), "--root", str(root), *extra], capture_output=True, text=True)

class T(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        for f in FILES:
            (self.d / f).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(REPO / f, self.d / f)
    def tearDown(self):
        shutil.rmtree(self.d)
    def test_ok_and_matching_tag(self):
        v = run(self.d).stdout.split()[-1]
        self.assertEqual(run(self.d, "--tag", f"v{v}").returncode, 0)
    def test_tag_mismatch_fails(self):
        self.assertNotEqual(run(self.d, "--tag", "v9.9.9").returncode, 0)
    def test_file_mismatch_fails(self):
        p = self.d / "libs/portable/Cargo.toml"
        p.write_text(p.read_text().replace('version = "', 'version = "9.', 1))
        self.assertNotEqual(run(self.d).returncode, 0)

if __name__ == "__main__":
    unittest.main()

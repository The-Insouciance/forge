"""Native, isolated installer contract tests. Pass --candidate for a CLI smoke."""

import argparse
import contextlib
import gzip
import hashlib
import io
import os
from pathlib import Path
import platform
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
import warnings
import zipfile


ROOT = Path(__file__).resolve().parent.parent
WINDOWS = platform.system() == "Windows"
PACKAGE = "insouciance-forge"
BINARY = "forge.exe" if WINDOWS else "forge"
COMMAND = PACKAGE + (".exe" if WINDOWS else "")
EXTENSION = ".zip" if WINDOWS else ".tar.gz"
CANDIDATE = None


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def native_target():
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "x86_64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}[machine]
    suffix = {"Windows": "pc-windows-msvc", "Linux": "unknown-linux-musl", "Darwin": "apple-darwin"}
    return f"{arch}-{suffix[platform.system()]}"


class InstallerTests(unittest.TestCase):
    def setUp(self):
        # Windows requires local NTFS under the real profile; HOME on Unix is isolated.
        base = Path.home() if WINDOWS else None
        temporary = tempfile.TemporaryDirectory(prefix="forge installer ", dir=base)
        self.addCleanup(temporary.cleanup)
        self.scratch = Path(temporary.name).resolve()
        self.root = self.scratch / "private root"
        self.foundry = self.scratch / "Foundry"
        self.foundry.mkdir()
        self.env = dict(os.environ, NO_COLOR="1", PATH=str(self.foundry) + os.pathsep + os.environ["PATH"])
        if not WINDOWS:
            self.env["HOME"] = str(self.scratch)
        self.command = self.root / "bin" / COMMAND
        self.launcher = (["pwsh", "-NoProfile", "-NonInteractive", "-File", str(ROOT / "installers/install.ps1")]
                         if WINDOWS else ["sh", str(ROOT / "installers/install.sh")])

    def fixture(self, version, data=b"native installer fixture", *, label="good", extra=(), target=None):
        target = target or native_target()
        folder = self.scratch / label
        folder.mkdir(exist_ok=True)
        path = folder / f"{PACKAGE}-{version}-{native_target()}{EXTENSION}"
        metadata = (f"Package: {PACKAGE}\nVersion: {version}\nTarget: {target}\n"
                    f"Executable SHA-256: {hashlib.sha256(data).hexdigest()}\n").encode()
        members = [(BINARY, data, "file"), ("BUILD-INFO.txt", metadata, "file"),
                   ("LICENSE", b"license", "file"), ("licenses/rust/license.txt", b"notice", "file"),
                   ("licenses/toml-1.2.3+spec-1.1.0/LICENSE-MIT", b"MIT", "file")]
        members.extend(extra)
        if WINDOWS:
            with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zip_file:
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore", UserWarning)  # Intentional duplicates.
                    for name, value, kind in members:
                        info = zipfile.ZipInfo(name)
                        # ZipInfo normalizes Windows separators on construction.
                        # Preserve deliberately malformed fixture names on disk.
                        info.filename = name
                        mode = stat.S_IFLNK if kind == "link" else stat.S_IFREG
                        info.create_system = 3
                        info.external_attr = (mode | 0o600) << 16
                        info.compress_type = zipfile.ZIP_DEFLATED
                        zip_file.writestr(info, value)
        else:
            with tarfile.open(path, "w:gz") as tar:
                for name, value, kind in members:
                    info = tarfile.TarInfo(name)
                    if kind == "link":
                        info.type = tarfile.SYMTYPE
                        info.linkname = value.decode()
                        tar.addfile(info)
                    else:
                        info.size = len(value)
                        tar.addfile(info, io.BytesIO(value))
        return path

    def run_installer(self, action, version=None, asset=None, pin=None, *, success=True, message=None):
        arguments = [*self.launcher, action]
        names = ("-Root", "-Version", "-Archive", "-Sha256") if WINDOWS else (
            "--root", "--version", "--archive", "--sha256")
        if asset is not None and pin is None:
            pin = sha256(asset)
        for name, value in zip(names, [self.root, version, asset, pin]):
            if value is not None:
                arguments.extend((name, str(value)))
        result = subprocess.run(arguments, env=self.env, cwd=self.scratch,
                                capture_output=True, text=True, errors="replace", timeout=40)
        output = result.stdout + result.stderr
        if success:
            self.assertEqual(result.returncode, 0, output)
        else:
            self.assertNotEqual(result.returncode, 0, output)
        if message:
            self.assertIn(message.lower(), output.lower())

    def test_lifecycle_leaves_foundry_in_place(self):
        foundry = self.foundry / BINARY
        foundry.write_bytes(b"unrelated Foundry")
        foundry.chmod(0o700)
        first = self.fixture("1.0.0", b"first")
        second = self.fixture("1.1.0", b"second")
        self.run_installer("install", "1.0.0", first)
        self.assertEqual(self.command.read_bytes(), b"first")
        self.run_installer("update", "1.1.0", second)
        self.assertEqual(self.command.read_bytes(), b"second")
        self.run_installer("rollback", "1.0.0")
        self.assertEqual(self.command.read_bytes(), b"first")
        self.run_installer("reinstall", "1.1.0")
        self.assertEqual(self.command.read_bytes(), b"second")
        path = self.env["PATH"] + os.pathsep + str(self.command.parent)
        self.assertEqual(Path(shutil.which(BINARY, path=path)).resolve(), foundry)
        self.assertEqual(Path(shutil.which(COMMAND, path=path)).resolve(), self.command)
        self.assertFalse((self.command.parent / BINARY).exists())
        # Even an unrelated sibling inside the bin directory survives uninstall.
        sibling = self.command.parent / BINARY
        sibling.write_bytes(b"do not remove")
        self.run_installer("uninstall")
        self.run_installer("uninstall")
        self.assertFalse(self.command.exists())
        self.assertEqual(list((self.root / "versions").iterdir()), [])
        self.assertEqual(foundry.read_bytes(), b"unrelated Foundry")
        self.assertEqual(sibling.read_bytes(), b"do not remove")

    def test_bad_checksums_and_architectures_preserve_installation(self):
        first = self.fixture("1.0.0", b"good")
        self.run_installer("install", "1.0.0", first)
        damaged = self.fixture("1.1.0")
        original = sha256(damaged)
        with damaged.open("ab") as stream:
            stream.write(b"changed after signing")
        self.run_installer("update", "1.1.0", damaged, original, success=False, message="SHA-256 mismatch")
        self.run_installer("update", "1.1.0", damaged, "", success=False, message="trusted")
        wrong_target = self.fixture("1.1.0", target="unsupported-target")
        self.run_installer("update", "1.1.0", wrong_target, success=False, message="Target")
        different = self.fixture("1.0.0", b"different bytes", label="different")
        self.run_installer("reinstall", "1.0.0", different, success=False, message="pinned")
        self.assertEqual(self.command.read_bytes(), b"good")
        self.assertEqual(len(list((self.root / "versions").iterdir())), 1)

    def test_archive_rejections(self):
        for label, member in {
            "traversal": ("../escaped", b"x", "file"),
            "absolute": ("/escaped", b"x", "file"),
            "backslash": ("licenses/a\\b", b"x", "file"),
            "device": ("licenses/AUX.txt", b"x", "file"),
            "stream": ("licenses/file:alternate", b"x", "file"),
            "symlink": ("licenses/link", b"../../escaped", "link"),
            "duplicate": (BINARY, b"x", "file"),
            "case-folded": ("licenses/RUST/else.txt", b"x", "file"),
            "path-conflict": ("licenses/rust", b"x", "file"),
        }.items():
            with self.subTest(label=label):
                self.root = self.scratch / f"root-{label}"
                asset = self.fixture("2.0.0", label=label, extra=(member,))
                if label == "symlink":
                    expected = "not a regular ZIP member" if WINDOWS else "invalid archive member type"
                elif label in {"duplicate", "case-folded", "path-conflict"}:
                    expected = "duplicate member"
                else:
                    expected = "unsafe archive member path"
                self.run_installer("install", "2.0.0", asset, success=False, message=expected)
                self.assertFalse((self.root / "bin" / COMMAND).exists())
                self.assertFalse((self.scratch / "escaped").exists())

    def test_size_and_member_count_limits(self):
        asset = self.fixture("2.0.0", label="count", extra=tuple(
            (f"licenses/test-{i}", b"x", "file") for i in range(508)))
        self.run_installer("install", "2.0.0", asset, success=False, message="limit")
        asset = self.fixture("2.0.0", label="oversized")
        with asset.open("r+b") as stream:
            stream.truncate(64 * 1024 * 1024 + 1)
        self.run_installer("install", "2.0.0", asset, "0" * 64, success=False, message="size limit")
        if not WINDOWS:
            # Include bytes hidden outside the logical member list, not just a large member.
            with gzip.open(asset, "wb") as stream:
                block = bytes(1024 * 1024)
                for _ in range(129):
                    stream.write(block)
            self.run_installer("install", "2.0.0", asset, success=False, message="size limit")
        else:
            self.fixture("2.0.0", label="oversized", extra=(
                ("licenses/too-large", bytes(128 * 1024 * 1024), "file"),))
            self.run_installer("install", "2.0.0", asset, success=False, message="size limit")
        self.assertFalse(self.command.exists())

    def test_interruption_lock_and_cache_recovery(self):
        first = self.fixture("1.0.0", b"good")
        second = self.fixture("1.1.0", b"new")
        self.run_installer("install", "1.0.0", first)
        stage = self.root / ".insouciance-forge-stage"
        stage.mkdir(mode=0o700)
        (stage / "asset").write_bytes(b"partial download from interrupted process")
        with self.lock_held():
            self.run_installer("update", "1.1.0", second, success=False, message="another Forge installer")
            self.assertTrue((stage / "asset").exists())
            self.assertEqual(self.command.read_bytes(), b"good")
        self.run_installer("update", "1.1.0", second)
        self.assertFalse(stage.exists())
        cache = next((self.root / "versions").glob("1.0.0-*"))
        cache.write_bytes(b"corrupted cached archive")
        self.run_installer("rollback", "1.0.0", success=False, message="SHA-256 mismatch")
        self.assertEqual(self.command.read_bytes(), b"new")
        self.run_installer("reinstall", "1.0.0", first)
        self.assertEqual(self.command.read_bytes(), b"good")
        self.run_installer("rollback", "1.0.0")

    @unittest.skipUnless(WINDOWS, "Windows file-sharing semantics")
    def test_in_use_windows_command_survives_failed_activation(self):
        first = self.fixture("1.0.0", b"good")
        second = self.fixture("1.1.0", b"replacement")
        self.run_installer("install", "1.0.0", first)
        # The CRT read handle allows hashing but does not share deletion.
        with self.command.open("rb"):
            self.run_installer("update", "1.1.0", second, success=False, message="could not activate Forge")
            self.assertEqual(self.command.read_bytes(), b"good")
        self.run_installer("reinstall", "1.1.0")
        self.assertEqual(self.command.read_bytes(), b"replacement")

    @contextlib.contextmanager
    def lock_held(self):
        with (self.root / ".insouciance-forge-install-v1.lock").open("rb") as file:
            if not WINDOWS:
                import fcntl
                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            # Even a read handle conflicts with FileShare.None on Windows.
            yield

    def test_does_not_adopt_unrelated_files(self):
        asset = self.fixture("1.0.0")
        self.root.mkdir(mode=0o700)
        sentinel = self.root / "unrelated"
        sentinel.write_bytes(b"untouched")
        self.run_installer("install", "1.0.0", asset, success=False, message="not empty")
        self.assertEqual(sentinel.read_bytes(), b"untouched")
        sentinel.unlink()
        self.run_installer("install", "1.0.0", asset)
        self.command.write_bytes(b"unrelated replacement")
        self.run_installer("uninstall", success=False, message="unrelated command")
        self.assertEqual(self.command.read_bytes(), b"unrelated replacement")

    def test_does_not_follow_install_links(self):
        asset = self.fixture("1.0.0")
        victim = self.scratch / "victim"
        victim.mkdir(mode=0o700)
        if WINDOWS:
            # Junction creation needs no Developer Mode or symlink privilege.
            subprocess.run(["cmd", "/c", "mklink", "/J", str(self.root), str(victim)],
                           check=True, capture_output=True)
        else:
            self.root.symlink_to(victim)
        self.run_installer("install", "1.0.0", asset, success=False, message="unsafe")
        self.assertEqual(list(victim.iterdir()), [])

    def test_unsupported_machine(self):
        if WINDOWS:
            script = str(ROOT / "installers/install.ps1").replace("'", "''")
            source = f"""
            $ErrorActionPreference = 'Stop'
            $ast = [Management.Automation.Language.Parser]::ParseFile('{script}', [ref]$null, [ref]$null)
            $function = $ast.Find({{ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Get-Target' }}, $false)
            . ([scriptblock]::Create($function.Extent.Text))
            Get-Target -Architecture X86
            """
            command = ["pwsh", "-NoProfile", "-NonInteractive", "-Command", source]
        else:
            script = str(ROOT / "installers/install-unix.py")
            source = f"""
import os, runpy
from types import SimpleNamespace
os.uname = lambda: SimpleNamespace(sysname='Linux', machine='riscv64')
runpy.run_path({script!r})['target']()
"""
            command = [sys.executable, "-I", "-c", source]
        result = subprocess.run(command, capture_output=True, text=True, timeout=20)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsupported", result.stderr.lower())

    def test_download_mark_survives_reinstall_and_rollback(self):
        if not WINDOWS and sys.platform != "darwin":
            self.skipTest("Linux has no platform download marking in this installer")
        asset = self.fixture("1.0.0")
        if WINDOWS:
            mark = b"[ZoneTransfer]\r\nZoneId=3\r\n"
            Path(f"{asset}:Zone.Identifier").write_bytes(mark)
            get_mark = lambda: Path(f"{self.command}:Zone.Identifier").read_bytes()
        else:
            mark = "0081;12345678;Installer test;".encode().hex().upper().encode()
            subprocess.run(["/usr/bin/xattr", "-wx", "com.apple.quarantine", mark.decode(), asset], check=True)
            get_mark = lambda: b"".join(subprocess.check_output(
                ["/usr/bin/xattr", "-px", "com.apple.quarantine", self.command]).split()).upper()
        self.run_installer("install", "1.0.0", asset)
        self.assertEqual(get_mark(), mark)
        # A fresh, unmarked copy of the same bytes must not downgrade the cache.
        unmarked = self.scratch / asset.name
        shutil.copyfile(asset, unmarked)
        self.run_installer("reinstall", "1.0.0", unmarked)
        self.assertEqual(get_mark(), mark)
        self.run_installer("rollback", "1.0.0")
        self.assertEqual(get_mark(), mark)

    @unittest.skipUnless(platform.system() in {"Windows", "Darwin", "Linux"}, "native hosts only")
    def test_candidate_smoke(self):
        if CANDIDATE is None:
            self.skipTest("no native release archive supplied")
        tag = CANDIDATE.name.removeprefix(f"{PACKAGE}-").split("-", 1)[0]
        sidecar = CANDIDATE.with_name(CANDIDATE.name + ".sha256")
        pin, filename = sidecar.read_text(encoding="ascii").rstrip("\n").split("  ")
        self.assertEqual(filename, CANDIDATE.name)
        self.run_installer("install", tag, CANDIDATE, pin)
        result = subprocess.run([str(self.command), "--version"], cwd=self.scratch,
                                env=dict(self.env, PATH=""), capture_output=True, text=True, timeout=20)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), f"forge {tag}")
        self.run_installer("uninstall")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=lambda value: Path(value).resolve(strict=True))
    args = parser.parse_args()
    CANDIDATE = args.candidate
    unittest.main(argv=[sys.argv[0]], verbosity=2)

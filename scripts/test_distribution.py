"""Regression checks for archive identity before any candidate is executed."""

import contextlib
import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import unittest

from package_release import checksum_line
from verify_distribution import verify_archive


class DistributionArchiveTests(unittest.TestCase):
    source = "a" * 40
    target = "aarch64-unknown-linux-musl"
    executable_bytes = b"synthetic executable, never run"
    fingerprint = hashlib.sha256(executable_bytes).hexdigest()

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.archive = root / f"insouciance-forge-0.1.0-{self.target}.tar.gz"
        self.binary = root / "forge"

    def make_archive(self, *, duplicate=False, bad_fingerprint=False, version="0.1.0"):
        digest = "0" * 64 if bad_fingerprint else self.fingerprint
        info = (f"Package: insouciance-forge\nVersion: {version}\nSource: {self.source}\n"
                f"Target: {self.target}\nExecutable SHA-256: {digest}\n").encode("ascii")
        members = [("BUILD-INFO.txt", info), ("forge", self.executable_bytes)]
        if duplicate:
            members.append(members[-1])
        with tarfile.open(self.archive, "w:gz") as archive:
            for name, content in members:
                member = tarfile.TarInfo(name)
                member.mode = 0o755 if name == "forge" else 0o644
                member.size = len(content)
                archive.addfile(member, io.BytesIO(content))
        checksum = self.archive.with_name(self.archive.name + ".sha256")
        checksum.write_text(checksum_line(self.archive), encoding="ascii")

    def test_verify_beta_archive(self):
        version = "0.1.0-beta.3"
        self.archive = self.archive.with_name(self.archive.name.replace("0.1.0", version))
        self.make_archive(version=version)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(verify_archive(self.archive, self.source, self.target,
                                            self.binary, extract=True)[0], version)

    def test_verify_extract_and_reject_modified_executable(self):
        self.make_archive()
        with contextlib.redirect_stdout(io.StringIO()):
            version, digest, _ = verify_archive(self.archive, self.source, self.target,
                                                self.binary, extract=True)
        self.assertEqual((version, digest), ("0.1.0", self.fingerprint))
        self.binary.write_bytes(b"not the extracted binary")
        with self.assertRaisesRegex(ValueError, "extracted executable SHA-256"):
            verify_archive(self.archive, self.source, self.target, self.binary, extract=False)

    def test_wrong_source_or_duplicate_member_fails_before_extraction(self):
        self.make_archive()
        with self.assertRaisesRegex(ValueError, "expected Source"):
            verify_archive(self.archive, "b" * 40, self.target, self.binary, extract=True)
        self.make_archive(duplicate=True)
        with self.assertRaisesRegex(ValueError, "exactly one regular archive member: forge"):
            verify_archive(self.archive, self.source, self.target, self.binary, extract=True)
        self.assertFalse(self.binary.exists())

    def test_reject_archive_member_with_wrong_digest_even_when_archive_checksum_matches(self):
        self.make_archive(bad_fingerprint=True)
        with self.assertRaisesRegex(ValueError, "archive member SHA-256"):
            verify_archive(self.archive, self.source, self.target, self.binary, extract=False)


if __name__ == "__main__":
    unittest.main()

"""Offline package metadata and immutable release contract tests."""

from copy import copy
from dataclasses import replace
from hashlib import sha256
import os
from pathlib import Path
import re
from subprocess import CalledProcessError
import tempfile
import unittest
from unittest.mock import patch
import zipfile

from package_managers import BREW_LINUX, BREW_MAC, HOMEPAGE, WINGET_ID, WINGET_TARGETS, render, write_metadata
from package_release import PACKAGE, checksum_line, create_archive
from promote_release import verify_published
from release_inventory import (
    COMMON_LICENSES, INVENTORY, REPOSITORY, REQUIRED_LICENSES, TARGETS, Selection,
    asset_digests, inventory_bytes, make_inventory, verify_inventory,
)

STABLE = Selection("stable", "1.2.3", "a" * 40, "2026-12-28T23:55:00Z", 42, 2, 41, 1)


def candidate(directory: Path, target: str) -> Path:
    windows = target.endswith("-windows-msvc")
    binary = "forge.exe" if windows else "forge"
    licenses = REQUIRED_LICENSES if target in BREW_LINUX.values() else COMMON_LICENSES
    with tempfile.TemporaryDirectory() as temporary:
        stage = Path(temporary)
        payload = target.encode("ascii")
        (stage / binary).write_bytes(payload)
        (stage / "BUILD-INFO.txt").write_text(
            f"Package: {PACKAGE}\nVersion: {STABLE.version}\nSource: {STABLE.source}\nTarget: {target}\n"
            f"Executable SHA-256: {sha256(payload).hexdigest()}\nGitHub Actions run: 42, attempt: 2\n",
            encoding="ascii",
        )
        for name in licenses:
            material = stage / name
            material.parent.mkdir(parents=True, exist_ok=True)
            material.write_text(name, encoding="ascii")
        names = [binary, "BUILD-INFO.txt", *licenses]
        archive = directory / STABLE.archive(target)
        create_archive(archive, stage, names, windows)
    archive.with_name(archive.name + ".sha256").write_bytes(checksum_line(archive).encode("ascii"))
    return archive


class PackageManagerTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.assets = self.root / "assets"
        self.assets.mkdir()
        for target in TARGETS:
            candidate(self.assets, target)

    def future_inventory(self):
        # Simulate a future reviewed policy, not production permission or native evidence.
        additional = {target: (f"Candidate / {target}", "test-image", ("test-gate",))
                      for target in (BREW_MAC, *WINGET_TARGETS.values())}
        for target in additional:
            candidate(self.assets, target)
        with patch.dict(TARGETS, additional):
            data = inventory_bytes(make_inventory(self.assets, STABLE))
            (self.assets / INVENTORY).write_bytes(data)
            return verify_inventory(self.assets, STABLE, data)

    def test_exact_archive_urls_checksums_and_native_commands(self):
        inventory = self.future_inventory()
        records = {asset["target"]: asset for asset in inventory["artifacts"]}
        files = render("homebrew", STABLE, inventory)
        self.assertEqual(list(files), [Path("Formula", "insouciance-forge.rb")])
        formula, = files.values()
        self.assertIn('  version "1.2.3"', formula)
        self.assertIn('bin.install_symlink libexec/"forge" => "insouciance-forge"', formula)
        self.assertNotIn("x86_64-apple-darwin", formula)
        self.assertRegex(formula, r"on_macos do\n +depends_on arch: :arm64")
        for arch, target in BREW_LINUX.items():
            asset = records[target]
            cpu = "arm64" if arch == "arm" else "x86_64"
            self.assertIn(f'on_{arch} do\n      depends_on arch: :{cpu}\n'
                          f'      url "{HOMEPAGE}/releases/download/v1.2.3/{asset["filename"]}"\n'
                          f'      sha256 "{asset["sha256"]}"', formula)

        files = render("winget", STABLE, inventory)
        base = Path("manifests", "t", "TheInsouciance", "Forge", "1.2.3")
        self.assertEqual(set(files), {base / f"{WINGET_ID}{suffix}.yaml"
                                     for suffix in ("", ".installer", ".locale.en-US")})
        for data in files.values():
            self.assertIn(f'PackageIdentifier: {WINGET_ID}\nPackageVersion: "1.2.3"\n', data)
            self.assertNotIn("Channel:", data)
        installer = files[base / f"{WINGET_ID}.installer.yaml"]
        self.assertIn("InstallerType: zip\nNestedInstallerType: portable\nNestedInstallerFiles:\n"
                      "  - RelativeFilePath: forge.exe\n    PortableCommandAlias: insouciance-forge\n", installer)
        self.assertIn("ArchiveBinariesDependOnPath: false\nScope: user\nUpgradeBehavior: install\n", installer)
        self.assertEqual(re.findall(r"^  - Architecture: (.*)$", installer, re.M), ["x64", "arm64"])
        for arch, target in WINGET_TARGETS.items():
            asset = records[target]
            self.assertTrue(asset["filename"].endswith(".zip"))
            self.assertIn(f'  - Architecture: {arch}\n'
                          f'    InstallerUrl: "{HOMEPAGE}/releases/download/v1.2.3/{asset["filename"]}"\n'
                          f'    InstallerSha256: "{asset["sha256"].upper()}"', installer)
        self.assertEqual(files, render("winget", STABLE, inventory))

    def test_release_policy_rejects_prereleases_missing_architectures_and_malformed_asset_fields(self):
        inventory = make_inventory(self.assets, STABLE)
        formula, = render("homebrew", STABLE, inventory).values()
        self.assertIn("depends_on :linux", formula)
        self.assertNotIn("apple-darwin", formula)
        with self.assertRaisesRegex(ValueError, "targets are not in the verified release"):
            render("winget", STABLE, inventory)
        for release in (replace(STABLE, channel="beta", version="1.2.3-beta.1"),
                        replace(STABLE, channel="nightly")):
            for manager in ("homebrew", "winget"):
                with self.subTest(channel=release.channel, manager=manager), self.assertRaisesRegex(ValueError, "stable"):
                    render(manager, release, inventory)
        inventory = self.future_inventory()
        target = WINGET_TARGETS["arm64"]
        for key, invalid, error in (("target", "i686-pc-windows-msvc", "verified release"),
                                     ("filename", "../evil.zip", "filename"), ("sha256", "0" * 63, "SHA-256")):
            rows = [dict(item, **{key: invalid}) if item["target"] == target else item
                    for item in inventory["artifacts"]]
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, error):
                render("winget", STABLE, dict(inventory, artifacts=rows))

    def test_malformed_windows_archive_rejected_before_it_can_enter_inventory(self):
        target = WINGET_TARGETS["arm64"]
        canonical = candidate(self.root, target)
        archive = self.assets / canonical.name
        with patch.dict(TARGETS, {target: ("Test", "test-image", ("test-gate",))}):
            for source, replacement, error in (
                ("forge.exe", "wrong.exe", "unexpected archive member"),
                ("LICENSE", "licenses/AUX.txt", "unsafe ZIP member"),
                ("LICENSE", "licenses/compiler-builtins/license.txt", "conflicting archive"),
                ("LICENSE", "licenses/../evil", "unexpected archive member"),
            ):
                with zipfile.ZipFile(canonical) as original, zipfile.ZipFile(archive, "w") as malformed:
                    for entry in original.infolist():
                        modified = copy(entry)
                        if entry.filename == source:
                            modified.filename = replacement
                        malformed.writestr(modified, original.read(entry))
                archive.with_name(archive.name + ".sha256").write_bytes(checksum_line(archive).encode("ascii"))
                with self.subTest(replacement=replacement), self.assertRaisesRegex(ValueError, error):
                    make_inventory(self.assets, STABLE)

    def test_interrupted_metadata_generation_keeps_existing_output_and_exposes_no_partial_set(self):
        inventory = self.future_inventory()
        files = render("winget", STABLE, inventory)
        destination = self.root / "metadata"
        original_open = Path.open

        def stop_on_second_manifest(path, *args, **kwargs):
            if path.name.endswith(".installer.yaml"):
                raise InterruptedError("write interrupted")
            return original_open(path, *args, **kwargs)

        with patch.object(Path, "open", stop_on_second_manifest):
            with self.assertRaises(InterruptedError):
                write_metadata(destination, files)
        self.assertFalse(destination.exists())
        self.assertFalse(list(self.root.glob(".forge-metadata-*")))
        write_metadata(destination, files)
        with self.assertRaisesRegex(ValueError, "already exist"):
            write_metadata(destination, {})
        for name, data in files.items():
            self.assertEqual((destination / name).read_bytes(), data.encode("utf-8"))

    @unittest.skipUnless(os.environ.get("FORGE_WINGET_SCHEMA_DIR"), "optional upstream WinGet JSON schemas")
    def test_upstream_winget_schemas_reject_malformed_manifests(self):
        import json
        from jsonschema import Draft7Validator, ValidationError
        import yaml

        schemas = Path(os.environ["FORGE_WINGET_SCHEMA_DIR"])
        for name, manifest in render("winget", STABLE, self.future_inventory()).items():
            data = yaml.safe_load(manifest)
            variant = data["ManifestType"]
            for version in ("1.12.0", "1.28.0"):
                with self.subTest(name=name, schema=version):
                    schema = schemas / f"manifest.{variant}.{version}.json"
                    validator = Draft7Validator(json.loads(schema.read_text(encoding="utf-8")))
                    validator.validate(data)
                    if variant == "installer":
                        for field, bad_value in (("Architecture", "aarch64"), ("InstallerSha256", "0" * 63),
                                                 ("InstallerUrl", "file:///forge.zip")):
                            invalid = dict(data, Installers=[dict(data["Installers"][0], **{field: bad_value})])
                            with self.assertRaises(ValidationError, msg=field):
                                validator.validate(invalid)
            with self.assertRaises(yaml.YAMLError):
                yaml.safe_load(manifest + "Broken: [\n")

    def test_verify_exact_published_assets_and_both_kinds_of_provenance(self):
        inventory = self.future_inventory()
        data = (self.assets / INVENTORY).read_bytes()
        digest = sha256(data).hexdigest()
        hashes = asset_digests(inventory, digest)
        rows = [{"name": name, "digest": f"sha256:{value}", "state": "uploaded"}
                for name, value in hashes.items()]
        statement = {"subject": [{"name": name, "digest": {"sha256": value}} for name, value in hashes.items()]}
        published = {"id": 123, "tag_name": STABLE.tag, "prerelease": False, "draft": False, "immutable": True}
        added = {target: (f"Candidate / {target}", "test-image", ("test-gate",))
                 for target in (BREW_MAC, *WINGET_TARGETS.values())}
        with (patch.dict(TARGETS, added),
              patch("promote_release.api", return_value=published) as release,
              patch("promote_release.tag_commit", return_value=STABLE.source),
              patch("promote_release.validate_ci") as ci,
              patch("promote_release.validate_candidate") as source,
              patch("promote_release.validate_run"),
              patch("promote_release.verify_attestation", return_value=[statement]) as build,
              patch("promote_release.pages", return_value=rows) as uploaded,
              patch("promote_release.gh") as gh):
            self.assertEqual(verify_published(STABLE, self.assets, 123, digest), inventory)
            release.assert_called_once_with("releases/123")
            ci.assert_called_once_with(STABLE)
            source.assert_called_once_with(STABLE)
            build.assert_called_once_with(self.assets / INVENTORY, STABLE)
            uploaded.assert_called_once_with("releases/123/assets?per_page=100")
            self.assertEqual(gh.call_args.args, ("release", "verify-asset", STABLE.tag,
                                                str((self.assets / INVENTORY).resolve()),
                                                "--repo", f"github.com/{REPOSITORY}"))
            for key, wrong in (("id", 124), ("immutable", False), ("draft", True),
                               ("tag_name", "nightly-2026-12-28"), ("prerelease", True)):
                release.return_value = dict(published, **{key: wrong})
                with self.subTest(key=key), self.assertRaisesRegex(ValueError, "wrong release"):
                    verify_published(STABLE, self.assets, 123, digest)
            release.return_value = published
            with self.assertRaisesRegex(ValueError, "approved SHA-256"):
                verify_published(STABLE, self.assets, 123, "0" * 64)
            uploaded.return_value = [dict(rows[0], digest="sha256:" + "0" * 64), *rows[1:]]
            with self.assertRaisesRegex(ValueError, "wrong SHA-256"):
                verify_published(STABLE, self.assets, 123, digest)
            uploaded.return_value = rows[:-1]
            with self.assertRaisesRegex(ValueError, "incomplete"):
                verify_published(STABLE, self.assets, 123, digest)
            uploaded.return_value = rows
            gh.side_effect = CalledProcessError(1, "gh release verify-asset")
            with self.assertRaises(CalledProcessError):
                verify_published(STABLE, self.assets, 123, digest)
            archive = self.assets / STABLE.archive(WINGET_TARGETS["x64"])
            with archive.open("ab") as output:
                output.write(b"tampered")
            with self.assertRaisesRegex(ValueError, "archive SHA-256 differs"):
                verify_published(STABLE, self.assets, 123, digest)


if __name__ == "__main__":
    unittest.main()

"""Rehearse promotion using synthetic bytes and simulated GitHub responses only."""

from dataclasses import replace
import hashlib
import json
import os
from pathlib import Path
import shutil
from subprocess import CompletedProcess
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import warnings
import zipfile

from package_release import checksum_line, create_archive
from promote_release import (
    check_draft, prepare, seal, unpack_bundle, validate_jobs, validate_run, verify_attestation,
    verify_subjects,
)
from release_inventory import (
    INVENTORY, NATIVE_GATES, REPOSITORY, REQUIRED_LICENSES, TARGETS, WORKFLOW, Selection,
    asset_digests, channel_tag, inventory_bytes, make_inventory, native_job, run_url, verify_inventory,
)


class ArchiveRepeatabilityTests(unittest.TestCase):
    def test_tar_and_zip_ignore_staging_and_archive_metadata(self):
        for windows in (False, True):
            with self.subTest(windows=windows), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                first, second = root / "first", root / "second"
                binary = "forge.exe" if windows else "forge"
                names = [binary, "licenses/a/NOTICE", "BUILD-INFO.txt"]
                archives = []
                for index, stage in enumerate((first, second)):
                    for name in (names if not index else reversed(names)):
                        staged = stage / name
                        staged.parent.mkdir(parents=True, exist_ok=True)
                        staged.write_bytes(name.encode("ascii"))
                        staged.chmod(0o700 if index else 0o644)
                        os.utime(staged, (1_700_000_000 + 1000 * index,) * 2)
                    archive = root / f"asset-{index}"
                    create_archive(archive, stage, list(reversed(names)) if index else names, windows)
                    archives.append(archive)
                self.assertEqual(archives[0].read_bytes(), archives[1].read_bytes())
                if windows:
                    with zipfile.ZipFile(archives[0]) as package:
                        self.assertEqual(package.namelist(), sorted(names))
                        self.assertEqual(package.getinfo(binary).date_time, (1980, 1, 1, 0, 0, 0))
                        self.assertEqual(package.getinfo(binary).external_attr >> 16 & 0o777, 0o755)
                        self.assertEqual(package.getinfo("BUILD-INFO.txt").external_attr >> 16 & 0o777, 0o644)
                        self.assertEqual(package.comment, b"")
                else:
                    self.assertEqual(archives[0].read_bytes()[3:8], b"\0" * 5)
                    with tarfile.open(archives[0]) as package:
                        self.assertEqual(package.getnames(), sorted(names))
                        for member in package.getmembers():
                            self.assertEqual((member.uid, member.gid, member.uname, member.gname, member.mtime),
                                             (0, 0, "", "", 0))
                            self.assertEqual(member.mode, 0o755 if member.name == binary else 0o644)
                            self.assertEqual(member.pax_headers, {})


class PromotionTests(unittest.TestCase):
    selection = Selection("beta", "1.2.3-beta.2", "a" * 40, "2026-12-28T23:55:00Z", 42, 2, 41, 1)

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        incoming = self.root / "incoming"
        incoming.mkdir()
        for target in TARGETS:
            self.create_candidate(incoming, target)
        self.assets = self.root / "assets"
        self.subjects = self.root / "subjects.sha256"
        with patch("promote_release.validate_ci") as ci:
            seal(self.selection, incoming, self.assets, self.subjects)
            ci.assert_called_once_with(self.selection)
        self.data = (self.assets / INVENTORY).read_bytes()
        self.digest = hashlib.sha256(self.data).hexdigest()
        self.inventory = json.loads(self.data)
        self.expected = asset_digests(self.inventory, self.digest)
        self.statement = {"subject": [{"name": name, "digest": {"sha256": value}}
                                      for name, value in self.expected.items()]}
        self.target = next(iter(TARGETS))
        self.archive = self.assets / self.selection.archive(self.target)

    def create_candidate(self, incoming, target):
        stage = self.root / target
        stage.mkdir()
        binary = f"never execute this synthetic {target} payload".encode("ascii")
        (stage / "forge").write_bytes(binary)
        digest = hashlib.sha256(binary).hexdigest()
        picked = self.selection
        (stage / "BUILD-INFO.txt").write_text(
            f"Package: insouciance-forge\nTarget: {target}\nSource: {picked.source}\n"
            f"Version: {picked.version}\nExecutable SHA-256: {digest}\n"
            f"GitHub Actions run: {picked.run}, attempt: {picked.attempt}\n", encoding="ascii",
        )
        for name in REQUIRED_LICENSES:
            path = stage / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(f"synthetic material: {name}", encoding="ascii")
        destination = incoming / f"native-{target}-attempt-{picked.attempt}"
        destination.mkdir()
        archive = destination / picked.archive(target)
        create_archive(archive, stage, ["forge", "BUILD-INFO.txt", *REQUIRED_LICENSES], windows=False)
        archive.with_name(archive.name + ".sha256").write_bytes(checksum_line(archive).encode("ascii"))

    def test_valid_inventory_and_subjects_bind_every_asset(self):
        self.assertEqual(verify_inventory(self.assets, self.selection, self.data), self.inventory)
        verify_subjects([self.statement], self.expected)
        for filename, digest in self.expected.items():
            self.assertIn(f"{digest}  {filename}\n", self.subjects.read_text(encoding="ascii"))
        self.assertEqual(self.inventory["release"]["tag"], "v1.2.3-beta.2")
        self.assertEqual(self.inventory["artifacts"][0]["licensing"]["forge_spdx"], "Apache-2.0")

    def test_stable_beta_and_nightly_identity(self):
        selected = self.selection
        self.assertEqual(replace(selected, channel="stable", version="1.2.3").tag, "v1.2.3")
        self.assertEqual(replace(selected, channel="nightly", committed_at="2026-12-29T00:55:00+01:00").tag,
                         f"nightly-2026-12-28-{selected.source}")
        for channel, version in (("beta", "1.2.3"), ("stable", "1.2.3-beta.2"), ("beta", "1.2.3-beta.02"),
                                 ("stable", "01.2.3"), ("nightly", "1.2.3+local")):
            with self.subTest(channel=channel, version=version), self.assertRaises(ValueError):
                channel_tag(channel, version, selected.source, selected.committed_at)

    def test_missing_unsupported_and_duplicate_inventory_targets(self):
        first, second = self.inventory["artifacts"]
        for rows in ([first], [first, first], [first, dict(second, target="x86_64-apple-darwin")]):
            self.inventory["artifacts"] = rows
            with self.subTest(rows=len(rows)), self.assertRaisesRegex(ValueError, "release target set"):
                verify_inventory(self.assets, self.selection, inventory_bytes(self.inventory))
        self.archive.unlink()
        with self.assertRaisesRegex(ValueError, "missing, extra"):
            verify_inventory(self.assets, self.selection, self.data)

    def test_tampered_archive_rejected_even_with_recomputed_sidecar(self):
        with self.archive.open("ab") as stream:
            stream.write(b"tampered")
        sidecar = self.archive.with_name(self.archive.name + ".sha256")
        sidecar.write_bytes(checksum_line(self.archive).encode("ascii"))
        with self.assertRaisesRegex(ValueError, "archive SHA-256 differs"):
            verify_inventory(self.assets, self.selection, self.data)

    def test_checksum_filename_and_digest_checked(self):
        sidecar = self.archive.with_name(self.archive.name + ".sha256")
        sidecar.write_bytes(checksum_line(self.archive).replace(self.archive.name, "wrong-name").encode("ascii"))
        with self.assertRaisesRegex(ValueError, "checksum or filename mismatch"):
            verify_inventory(self.assets, self.selection, self.data)

    def test_wrong_version_commit_and_attempt_rejected_inside_archive(self):
        stage = self.root / self.target
        path = stage / "BUILD-INFO.txt"
        original = path.read_text(encoding="ascii")
        for key, old, new in (("Version", "1.2.3-beta.2", "1.2.3-beta.3"),
                              ("Source", self.selection.source, "b" * 40),
                              ("GitHub Actions run", "attempt: 2", "attempt: 1"),
                              ("Executable SHA-256", "Executable SHA-256: ", "Executable SHA-256: f")):
            path.write_text(original.replace(old, new), encoding="ascii")
            self.archive.unlink()
            create_archive(self.archive, stage, ["forge", "BUILD-INFO.txt", *REQUIRED_LICENSES], windows=False)
            self.archive.with_name(self.archive.name + ".sha256").write_bytes(
                checksum_line(self.archive).encode("ascii"),
            )
            contents = self.root / "unsealed"
            contents.mkdir(exist_ok=True)
            for file in self.assets.iterdir():
                if file.name != INVENTORY:
                    shutil.copyfile(file, contents / file.name)
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, f"BUILD-INFO disagrees on {key}"):
                make_inventory(contents, self.selection)

    def test_duplicate_json_key_rejected(self):
        data = self.data.replace(b'"schema_version": 1', b'"schema_version": 2, "schema_version": 1')
        with self.assertRaisesRegex(ValueError, "differs from verified"):
            verify_inventory(self.assets, self.selection, data)

    def test_incomplete_or_duplicate_attestation_subjects(self):
        subjects = self.statement["subject"]
        for rows in (subjects[1:], [subjects[1], *subjects[1:]]):
            with self.assertRaisesRegex(ValueError, "complete exact release asset set"):
                verify_subjects([{"subject": rows}], self.expected)

    def test_verified_certificate_must_match_run_attempt_and_exact_main_ref(self):
        selection = self.selection
        output = {"verificationResult": {"signature": {"certificate": {}}, "statement": self.statement}}
        certificate = output["verificationResult"]["signature"]["certificate"]
        for attempt, ref in ((1, "refs/heads/main"), (2, "refs/heads/MAIN"), (2, "refs/heads/main")):
            certificate.update(runInvocationURI=run_url(selection.run, attempt), sourceRepositoryRef=ref)
            response = CompletedProcess([], 0, stdout=json.dumps([output]).encode())
            with self.subTest(attempt=attempt, ref=ref), patch("promote_release.gh", return_value=response) as gh:
                if (attempt, ref) == (2, "refs/heads/main"):
                    self.assertEqual(verify_attestation(self.assets / INVENTORY, selection), [self.statement])
                    arguments = gh.call_args.args
                    for flag, value in (
                        ("--hostname", "github.com"), ("--repo", REPOSITORY),
                        ("--signer-workflow", f"github.com/{REPOSITORY}/{WORKFLOW}"),
                        ("--signer-digest", selection.source), ("--source-digest", selection.source),
                        ("--source-ref", "refs/heads/main"),
                    ):
                        self.assertEqual(arguments[arguments.index(flag) + 1], value)
                    self.assertIn("--deny-self-hosted-runners", arguments)
                else:
                    with self.assertRaisesRegex(ValueError, "exact source ref, run and attempt"):
                        verify_attestation(self.assets / INVENTORY, selection)

    def test_stale_failed_or_unavailable_github_evidence(self):
        selection = self.selection
        run = {"id": selection.run, "run_attempt": selection.attempt, "head_sha": selection.source,
               "head_branch": "main", "path": WORKFLOW, "event": "workflow_dispatch",
               "status": "completed", "conclusion": "success", "repository": {"full_name": REPOSITORY},
               "head_repository": {"full_name": REPOSITORY}}
        with patch("promote_release.api", return_value=run):
            validate_run(selection.run, selection.attempt, selection.source, WORKFLOW, "workflow_dispatch")
        for key, value in (("run_attempt", 3), ("head_sha", "b" * 40), ("status", "in_progress"),
                           ("conclusion", "failure"), ("event", "pull_request")):
            with self.subTest(key=key), patch("promote_release.api", return_value=dict(run, **{key: value})):
                with self.assertRaisesRegex(ValueError, key):
                    validate_run(selection.run, selection.attempt, selection.source, WORKFLOW, "workflow_dispatch")
        name = native_job(self.target)
        success = {"status": "completed", "conclusion": "success"}
        steps = [{"name": step, **success} for step in NATIVE_GATES]
        job = {"name": name, "head_sha": selection.source, "run_attempt": selection.attempt,
               "steps": steps, **success}
        for jobs in ([], [job, job], [dict(job, run_attempt=1)], [dict(job, steps=steps[1:])],
                     [dict(job, steps=[dict(steps[0], conclusion="skipped"), *steps[1:]])]):
            with patch("promote_release.pages", return_value=jobs), self.assertRaises(ValueError):
                validate_jobs(selection.run, selection.attempt, selection.source, {name: NATIVE_GATES})

    def test_interrupted_local_prepare_never_exposes_a_partial_set(self):
        output = self.root / "ready"

        def interrupted(_, scratch, staged):
            staged.mkdir()
            (staged / INVENTORY).write_bytes(b"partial")
            raise InterruptedError("simulated interrupted download")

        with patch("promote_release.download_candidate", side_effect=interrupted):
            with self.assertRaises(InterruptedError):
                prepare(self.selection, output)
        self.assertFalse(output.exists())
        self.assertEqual(list(self.root.glob(".forge-promotion-*")), [])

        def download(_, scratch, staged):
            shutil.copytree(self.assets, staged)

        with (patch("promote_release.download_candidate", side_effect=download),
              patch("promote_release.verify_attestation", return_value=[self.statement]),
              patch("promote_release.validate_run")):
            self.assertEqual(prepare(self.selection, output), self.digest)
            with self.assertRaisesRegex(ValueError, "already exist"):
                prepare(self.selection, output)
        self.assertEqual((output / INVENTORY).read_bytes(), self.data)

    def test_duplicate_transport_zip_entries_rejected_before_any_extraction(self):
        bundle = self.root / "duplicate.zip"
        with warnings.catch_warnings(), zipfile.ZipFile(bundle, "w") as package:
            warnings.simplefilter("ignore", UserWarning)
            package.writestr("wanted", b"okay")
            package.writestr("wanted", b"replacement")
        destination = self.root / "unpacked"
        with self.assertRaisesRegex(ValueError, "duplicate"):
            unpack_bundle(bundle, destination, {"wanted"})
        self.assertFalse(destination.exists())

    def test_interrupted_duplicate_or_replaced_draft_is_not_ready(self):
        release = {"id": 123, "draft": True, "tag_name": self.selection.tag, "prerelease": True}
        tag = {"object": {"type": "commit", "sha": self.selection.source}}
        assets = [{"name": name, "digest": f"sha256:{digest}", "state": "uploaded"}
                  for name, digest in self.expected.items()]
        responses = [{"enabled": True}, release, tag]
        for rows, error in ((assets[:-1], "incomplete"), ([*assets, assets[0]], "duplicate"),
                            ([dict(assets[0], state="starter"), *assets[1:]], "not fully uploaded"),
                            ([dict(assets[0], digest=None), *assets[1:]], "wrong SHA-256"),
                            (assets, None)):
            with (patch("promote_release.verify_bundle", return_value=(self.inventory, self.digest)),
                  patch("promote_release.api", side_effect=responses),
                  patch("promote_release.candidate_artifact"),
                  patch("promote_release.pages", return_value=rows)):
                if error:
                    with self.assertRaisesRegex(ValueError, error):
                        check_draft(self.selection, self.assets, 123, self.digest)
                else:
                    check_draft(self.selection, self.assets, 123, self.digest)

    def test_prepared_copy_does_not_override_expired_or_deleted_candidate(self):
        release = {"id": 123, "draft": True, "tag_name": self.selection.tag, "prerelease": True}
        tag = {"object": {"type": "commit", "sha": self.selection.source}}
        assets = [{"name": name, "digest": f"sha256:{digest}", "state": "uploaded"}
                  for name, digest in self.expected.items()]
        expired = {"id": 456, "name": self.selection.artifact, "expired": True}
        for artifacts in ([], [expired]):
            with (patch("promote_release.verify_bundle", return_value=(self.inventory, self.digest)),
                  patch("promote_release.api", side_effect=[{"enabled": True}, release, tag]),
                  patch("promote_release.pages", side_effect=[assets, artifacts]),
                  self.assertRaisesRegex(ValueError, "missing, expired, or duplicated")):
                check_draft(self.selection, self.assets, 123, self.digest)

    def test_mutable_repository_or_wrong_tag_rejected(self):
        release = {"id": 123, "draft": True, "tag_name": self.selection.tag, "prerelease": True}
        wrong = {"object": {"type": "commit", "sha": "b" * 40}}
        for responses, error in (([{"enabled": False}], "immutable releases"),
                                 ([{"enabled": True}, release, wrong], "tag does not resolve")):
            with (patch("promote_release.verify_bundle", return_value=(self.inventory, self.digest)),
                  patch("promote_release.api", side_effect=responses), self.assertRaisesRegex(ValueError, error)):
                check_draft(self.selection, self.assets, 123, self.digest)


if __name__ == "__main__":
    unittest.main()

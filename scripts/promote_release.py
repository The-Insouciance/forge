"""Seal, rehearse, and check a Forge release without building or publishing it."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile

from package_release import PACKAGE, sha256
from release_inventory import (
    CI_JOBS, CI_WORKFLOW, INVENTORY, REPOSITORY, SEAL_GATES, SEAL_JOB, TARGETS,
    WORKFLOW, Selection, asset_digests, filenames, inventory_bytes, make_inventory,
    require, require_digest, require_files, run_url, verify_inventory,
)


API = f"repos/{REPOSITORY}"


def gh(*args: str, **kwargs):
    return subprocess.run(["gh", *args], check=True, timeout=300, **kwargs)


def api(endpoint: str, *flags: str, json_response=True):
    response = gh("api", "--hostname", "github.com", f"{API}/{endpoint}", *flags, stdout=subprocess.PIPE)
    return json.loads(response.stdout) if json_response else response.stdout


def pages(endpoint: str, key: str | None = None) -> list:
    return [
        entry for page in api(endpoint, "--paginate", "--slurp")
        for entry in (page[key] if key else page)
    ]


def validate_source(source: str) -> tuple[str, str]:
    require_digest(source, 40, "source commit SHA")
    require(api("branches/main")["protected"] is True, "main is not protected")
    comparison = api(f"compare/{source}...main?per_page=1")
    require(comparison["status"] in {"ahead", "identical"} and comparison["merge_base_commit"]["sha"] == source,
            "source is not reachable from protected main")
    commit = api(f"git/commits/{source}")
    raw = api(f"contents/Cargo.toml?ref={source}", "-H", "Accept: application/vnd.github.raw+json",
              json_response=False)
    package = tomllib.loads(raw.decode("utf-8"))["package"]
    require(package["name"] == PACKAGE and package["license"] == "Apache-2.0", "unexpected Forge package or license")
    return package["version"], commit["committer"]["date"]


def validate_run(run: int, attempt: int, source: str, workflow: str, event: str) -> None:
    result = api(f"actions/runs/{run}")
    for field, expected in (
        ("id", run), ("run_attempt", attempt), ("head_sha", source), ("head_branch", "main"),
        ("path", workflow), ("event", event), ("status", "completed"), ("conclusion", "success"),
    ):
        require(result.get(field) == expected, f"run {run}: unexpected {field} (missing, failed or stale evidence)")
    for field in ("repository", "head_repository"):
        require(result[field]["full_name"] == REPOSITORY, f"run {run}: unexpected {field}")


def successful(item: dict) -> bool:
    return item.get("status") == "completed" and item.get("conclusion") == "success"


def validate_jobs(run: int, attempt: int, source: str, required: dict[str, tuple]) -> None:
    jobs = pages(f"actions/runs/{run}/attempts/{attempt}/jobs?per_page=100", "jobs")
    for name, required_steps in required.items():
        found = [job for job in jobs if job["name"] == name]
        require(len(found) == 1, f"run {run}: missing or duplicate job {name}")
        job = found[0]
        require(successful(job) and job["head_sha"] == source and job["run_attempt"] == attempt,
                f"run {run}: job {name} failed, unavailable or from another attempt")
        for step in required_steps:
            matches = [item for item in (job.get("steps") or []) if item["name"] == step]
            require(len(matches) == 1 and successful(matches[0]),
                    f"run {run}: {name}: step {step} failed or unavailable")


def validate_ci(selection: Selection) -> None:
    validate_run(selection.ci_run, selection.ci_attempt, selection.source, CI_WORKFLOW, "push")
    validate_jobs(selection.ci_run, selection.ci_attempt, selection.source, dict.fromkeys(CI_JOBS, ()))


def validate_candidate(selection: Selection) -> None:
    validate_run(selection.run, selection.attempt, selection.source, WORKFLOW, "workflow_dispatch")
    jobs = {job: gates for job, _, gates in TARGETS.values()}
    jobs[SEAL_JOB] = SEAL_GATES
    validate_jobs(selection.run, selection.attempt, selection.source, jobs)


def unpack_bundle(bundle: Path, destination: Path, names: set[str]) -> None:
    with zipfile.ZipFile(bundle) as package:
        entries = package.infolist()
        require(len(entries) == len(names) and {entry.filename for entry in entries} == names and
                not any(entry.is_dir() for entry in entries), "incomplete, duplicate or unexpected artifact files")
        destination.mkdir()
        for entry in entries:
            # Names must already be in the exact allowlist. Never extract attributes, paths, or links.
            with package.open(entry) as stream, (destination / entry.filename).open("xb") as output:
                shutil.copyfileobj(stream, output)


def candidate_artifact(selection: Selection) -> dict:
    artifacts = pages(f"actions/runs/{selection.run}/artifacts?per_page=100", "artifacts")
    found = [item for item in artifacts if item["name"] == selection.artifact]
    require(len(found) == 1 and found[0]["expired"] is False, "sealed candidate missing, expired, or duplicated")
    item = found[0]
    require(type(item["id"]) is int and item["id"] > 0, "invalid artifact ID")
    return item


def download_candidate(selection: Selection, temporary: Path, destination: Path) -> None:
    item = candidate_artifact(selection)
    bundle = temporary / "candidate.zip"
    with bundle.open("xb") as output:
        gh("api", "--hostname", "github.com", f"{API}/actions/artifacts/{item['id']}/zip", stdout=output)
    require(item.get("digest") == f"sha256:{sha256(bundle)}", "GitHub Actions artifact digest mismatch")
    unpack_bundle(bundle, destination, filenames(selection) | {INVENTORY})


def verify_attestation(path: Path, selection: Selection) -> list:
    result = gh(
        "attestation", "verify", str(path.resolve()), "--hostname", "github.com", "--repo", REPOSITORY,
        "--signer-workflow", f"github.com/{REPOSITORY}/{WORKFLOW}", "--signer-digest", selection.source,
        "--source-digest", selection.source, "--source-ref", "refs/heads/main", "--deny-self-hosted-runners",
        "--format", "json", stdout=subprocess.PIPE,
    )
    expected = run_url(selection.run, selection.attempt)
    statements = []
    for item in json.loads(result.stdout):
        verification = item["verificationResult"]
        cert = verification["signature"]["certificate"]
        if cert.get("runInvocationURI") == expected and cert.get("sourceRepositoryRef") == "refs/heads/main":
            statements.append(verification["statement"])
    require(statements, "no verified GitHub certificate for the exact source ref, run and attempt")
    return statements


def verify_subjects(statements: list, assets: dict) -> None:
    expected = {name: {"sha256": digest} for name, digest in assets.items()}
    for statement in statements:
        subjects = statement["subject"]
        if len(subjects) == len(expected) and {item["name"]: item["digest"] for item in subjects} == expected:
            return
    raise ValueError("attestation does not name the complete exact release asset set")


def verify_bundle(directory: Path, selection: Selection) -> tuple[dict, str]:
    path = directory / INVENTORY
    require_files(directory, filenames(selection) | {INVENTORY})
    require(path.stat().st_size <= 256 * 1024, "release inventory too large")
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    statements = verify_attestation(path, selection)
    inventory = verify_inventory(directory, selection, data)
    verify_subjects(statements, asset_digests(inventory, digest))
    # Catch a rerun started during download/verification. Do not accept old attempt evidence.
    validate_run(selection.run, selection.attempt, selection.source, WORKFLOW, "workflow_dispatch")
    validate_run(selection.ci_run, selection.ci_attempt, selection.source, CI_WORKFLOW, "push")
    return inventory, digest


def prepare(selection: Selection, destination: Path) -> str:
    require(not destination.exists() and not destination.is_symlink(), "destination must not already exist")
    with tempfile.TemporaryDirectory(prefix=".forge-promotion-", dir=destination.parent) as temporary:
        scratch = Path(temporary)
        staged = scratch / "assets"
        download_candidate(selection, scratch, staged)
        _, digest = verify_bundle(staged, selection)
        staged.rename(destination)
    return digest


def validate_release_assets(assets: list, expected: dict[str, str]) -> None:
    names = [asset["name"] for asset in assets]
    require(len(names) == len(set(names)), "release contains duplicate assets")
    require(set(names) == expected.keys(), "release is incomplete or contains unexpected assets")
    for asset in assets:
        name = asset["name"]
        require(asset["state"] == "uploaded" and asset.get("digest") == f"sha256:{expected[name]}",
                f"release asset not fully uploaded or wrong SHA-256: {name}")


def tag_commit(tag: str) -> str:
    pointing = api(f"git/ref/tags/{tag}")["object"]
    # Resolve lightweight tags and annotated tag chains, never a similarly named branch.
    for _ in range(10):
        require_digest(pointing["sha"], 40, "tag object SHA")
        if pointing["type"] == "commit":
            return pointing["sha"]
        require(pointing["type"] == "tag", "release tag must point to a commit")
        pointing = api(f"git/tags/{pointing['sha']}")["object"]
    raise ValueError("too many nested annotated tags")


def check_draft(selection: Selection, directory: Path, draft_id: int, approved_digest: str) -> None:
    require_digest(approved_digest, 64, "approved inventory SHA-256")
    inventory, digest = verify_bundle(directory, selection)
    require(digest == approved_digest, "inventory differs from approved SHA-256")
    require(api("immutable-releases")["enabled"] is True, "immutable releases are not enabled")
    release = api(f"releases/{draft_id}")
    require(release["id"] == draft_id and release["draft"] is True and
            release["tag_name"] == selection.tag and release["prerelease"] is (selection.channel != "stable"),
            "wrong draft ID, tag, state or prerelease flag")
    require(tag_commit(selection.tag) == selection.source, "tag does not resolve to the approved source commit")
    assets = pages(f"releases/{draft_id}/assets?per_page=100")
    validate_release_assets(assets, asset_digests(inventory, digest))
    candidate_artifact(selection)


def verify_published(selection: Selection, directory: Path, release_id: int, approved_digest: str) -> dict:
    """Bind the verified build bytes to an exact immutable published release."""
    require_digest(approved_digest, 64, "approved inventory SHA-256")
    release = api(f"releases/{release_id}")
    require(release["id"] == release_id and release["draft"] is False and release["immutable"] is True and
            release["tag_name"] == selection.tag and release["prerelease"] is (selection.channel != "stable"),
            "wrong release ID, tag, prerelease flag, or release is not published and immutable")
    require(tag_commit(selection.tag) == selection.source, "tag does not resolve to the approved source commit")
    validate_ci(selection)
    validate_candidate(selection)
    inventory, digest = verify_bundle(directory, selection)
    require(digest == approved_digest, "inventory differs from approved SHA-256")
    assets = pages(f"releases/{release_id}/assets?per_page=100")
    validate_release_assets(assets, asset_digests(inventory, digest))
    # The release attestation independently binds this exact inventory to the published tag.
    gh("release", "verify-asset", selection.tag, str((directory / INVENTORY).resolve()),
       "--repo", f"github.com/{REPOSITORY}", stdout=subprocess.DEVNULL)
    return inventory


def seal(selection: Selection, incoming: Path, destination: Path, subjects: Path) -> None:
    validate_ci(selection)
    expected_dirs = {f"native-{target}-attempt-{selection.attempt}" for target in TARGETS}
    require({entry.name for entry in incoming.iterdir()} == expected_dirs,
            "incomplete or unexpected native candidate target set")
    destination.mkdir()
    for target in TARGETS:
        folder = incoming / f"native-{target}-attempt-{selection.attempt}"
        archive = selection.archive(target)
        names = {archive, archive + ".sha256"}
        require_files(folder, names)
        for name in names:
            shutil.copyfile(folder / name, destination / name)
    inventory = make_inventory(destination, selection)
    data = inventory_bytes(inventory)
    (destination / INVENTORY).write_bytes(data)
    assets = asset_digests(inventory, hashlib.sha256(data).hexdigest())
    subjects.write_text("".join(f"{digest}  {name}\n" for name, digest in sorted(assets.items())),
                        encoding="ascii", newline="\n")


def positive_int(value: str) -> int:
    if not value.isascii() or not value.isdecimal() or not 0 < int(value) < 10**20:
        raise argparse.ArgumentTypeError("expected a positive numeric GitHub ID or attempt")
    return int(value)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("seal", "prepare", "check-draft"))
    parser.add_argument("--channel", choices=("stable", "beta", "nightly"), required=True)
    parser.add_argument("--source", required=True)
    parser.add_argument("--run", type=positive_int, required=True)
    parser.add_argument("--attempt", type=positive_int, required=True)
    parser.add_argument("--ci-run", type=positive_int, required=True)
    parser.add_argument("--ci-attempt", type=positive_int, required=True)
    parser.add_argument("--assets", type=Path, required=True)
    parser.add_argument("--draft", type=positive_int)
    parser.add_argument("--approved-sha256")
    args = parser.parse_args()
    if args.mode == "check-draft":
        require(args.draft is not None and args.approved_sha256 is not None,
                "check-draft requires an exact draft ID and approved inventory SHA-256")
    else:
        require(args.draft is None and args.approved_sha256 is None, "draft options require check-draft")

    version, committed_at = validate_source(args.source)
    selection = Selection(args.channel, version, args.source, committed_at, args.run,
                          args.attempt, args.ci_run, args.ci_attempt)
    if args.mode == "seal":
        require(os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("GITHUB_REF") == "refs/heads/main"
                and os.environ.get("GITHUB_WORKFLOW_REF") == f"{REPOSITORY}/{WORKFLOW}@refs/heads/main"
                and os.environ.get("GITHUB_SHA") == args.source
                and os.environ.get("GITHUB_RUN_ID") == str(args.run)
                and os.environ.get("GITHUB_RUN_ATTEMPT") == str(args.attempt),
                "sealing is only allowed for the current official candidate workflow on main")
        seal(selection, Path("incoming"), args.assets, Path("subjects.sha256"))
        return

    validate_ci(selection)
    validate_candidate(selection)
    if args.mode == "prepare":
        digest = prepare(selection, args.assets)
        print(f"Prepared validated assets for {selection.tag}; inventory SHA-256: {digest}")
    else:
        check_draft(selection, args.assets, args.draft, args.approved_sha256)
        print(f"Draft {args.draft} passed pre-publication checks for {selection.tag}. Not published.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, tarfile.TarError, zipfile.BadZipFile,
            subprocess.SubprocessError) as error:
        sys.exit(f"Release promotion refused: {error}")

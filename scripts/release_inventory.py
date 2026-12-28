"""Format and validate the sealed Forge release inventory. Never execute its payload."""

from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import tarfile

from package_release import PACKAGE, RUST_LICENSES, sha256
from release_version import release_version


REPOSITORY = "The-Insouciance/forge"
WORKFLOW = ".github/workflows/release-candidate.yml"
CI_WORKFLOW = ".github/workflows/ci.yml"
INVENTORY = "release-inventory.json"
TARGETS = {
    "x86_64-unknown-linux-musl": ("x64", "ubuntu-24.04"),
    "aarch64-unknown-linux-musl": ("ARM64", "ubuntu-24.04-arm"),
}
NATIVE_GATES = (
    "Test, package and verify native candidate",
    "Verify native Linux distributions without rebuilding",
    "Upload verified archive and checksum",
)
SEAL_JOB = "Seal release inventory"
SEAL_GATES = ("Seal inventory", "Attest exact release assets", "Upload sealed candidate")
CI_JOBS = (
    "Formatting", "Native / Linux x64", "Native / Linux ARM64",
    "Native / Windows x64", "Native / Windows ARM64",
)
REQUIRED_LICENSES = {
    "LICENSE", "licenses/rust/COPYRIGHT-library.html", "licenses/compiler-builtins/LICENSE.txt",
    "licenses/musl-1.2.5/COPYRIGHT", "licenses/gcc-crt/NOTICE.txt",
    "licenses/llvm-libunwind/LICENSE.TXT",
    *(f"licenses/rust/licenses/{name}" for name in RUST_LICENSES),
}
SAFE_LICENSE_PATH = re.compile(r"licenses/(?:[a-zA-Z0-9_+.-]+/)*[a-zA-Z0-9_+.-]+")


def require(condition, message: str) -> None:
    if not condition:
        raise ValueError(message)


def require_digest(value: str, size: int, label: str) -> None:
    require(isinstance(value, str) and re.fullmatch(rf"[0-9a-f]{{{size}}}", value),
            f"expected full lowercase {label}")


def native_job(target: str) -> str:
    return f"Candidate / Linux {TARGETS[target][0]}"


def run_url(run: int, attempt: int) -> str:
    return f"https://github.com/{REPOSITORY}/actions/runs/{run}/attempts/{attempt}"


def channel_tag(channel: str, version: str, source: str, committed_at: str) -> str:
    release_version(version)
    require_digest(source, 40, "source commit SHA")
    if channel == "nightly":
        commit = datetime.fromisoformat(committed_at)
        require(commit.utcoffset() is not None, "commit timestamp must include timezone")
        return f"nightly-{commit.astimezone(timezone.utc):%Y-%m-%d}-{source}"
    require(channel in {"stable", "beta"}, "unknown release channel")
    require(("-beta." in version) == (channel == "beta"), "Cargo version does not match channel")
    return f"v{version}"


@dataclass(frozen=True)
class Selection:
    channel: str
    version: str
    source: str
    committed_at: str
    run: int
    attempt: int
    ci_run: int
    ci_attempt: int

    def __post_init__(self):
        for number in (self.run, self.attempt, self.ci_run, self.ci_attempt):
            require(type(number) is int and number > 0, "invalid run or attempt number")
        channel_tag(self.channel, self.version, self.source, self.committed_at)

    @property
    def tag(self) -> str:
        return channel_tag(self.channel, self.version, self.source, self.committed_at)

    @property
    def artifact(self) -> str:
        return f"release-inventory-{self.source}-attempt-{self.attempt}"

    def archive(self, target: str) -> str:
        return f"{PACKAGE}-{self.version}-{target}.tar.gz"


def require_files(directory: Path, filenames: set[str]) -> None:
    require(directory.is_dir() and not directory.is_symlink(), "expected a real asset directory")
    entries = list(directory.iterdir())
    require({entry.name for entry in entries} == filenames and
            all(entry.is_file() and not entry.is_symlink() for entry in entries),
            f"missing, extra, or unsafe files in {directory.name}")


def filenames(selection: Selection) -> set[str]:
    archives = {selection.archive(target) for target in TARGETS}
    return archives | {name + ".sha256" for name in archives}


def read_archive(archive: Path, selection: Selection, target: str, signed_digest: str | None) -> dict:
    digest = sha256(archive)
    require(signed_digest is None or digest == signed_digest, f"{target}: archive SHA-256 differs from inventory")
    sidecar = archive.with_name(archive.name + ".sha256")
    expected = f"{digest}  {archive.name}\n".encode("ascii")
    require(sidecar.stat().st_size == len(expected) and sidecar.read_bytes() == expected,
            f"{target}: archive SHA-256 checksum or filename mismatch")
    with tarfile.open(archive, "r:gz") as package:
        members = {}
        for member in package:
            name = member.name
            require(name not in members, f"{target}: duplicate archive member {name!r}")
            require(member.isfile() and (name in {"forge", "BUILD-INFO.txt", "LICENSE"} or
                    (SAFE_LICENSE_PATH.fullmatch(name) and not {".", ".."}.intersection(name.split("/")))),
                    f"{target}: unexpected archive member {name!r}")
            mode = 0o755 if name == "forge" else 0o644
            require(member.mode == mode and member.size > 0, f"{target}: invalid mode or size for {name!r}")
            members[name] = member
        require((REQUIRED_LICENSES | {"forge", "BUILD-INFO.txt"}) <= members.keys(),
                f"{target}: missing binary, build metadata or required licenses")
        require(members["BUILD-INFO.txt"].size <= 16384, f"{target}: BUILD-INFO is too large")
        with package.extractfile(members["BUILD-INFO.txt"]) as stream:
            info = stream.read().decode("ascii").splitlines()
        with package.extractfile(members["forge"]) as stream:
            executable = hashlib.file_digest(stream, "sha256").hexdigest()
        for key, value in (
            ("Package", PACKAGE), ("Version", selection.version), ("Source", selection.source),
            ("Target", target), ("Executable SHA-256", executable),
            ("GitHub Actions run", f"{selection.run}, attempt: {selection.attempt}"),
        ):
            require([line for line in info if line.startswith(f"{key}:")] == [f"{key}: {value}"],
                    f"{target}: BUILD-INFO disagrees on {key}")
        materials = []
        for name in sorted(members.keys() - {"forge", "BUILD-INFO.txt"}):
            with package.extractfile(members[name]) as stream:
                materials.append({"path": name, "sha256": hashlib.file_digest(stream, "sha256").hexdigest()})
    return {
        "filename": archive.name,
        "sha256": digest,
        "checksum_filename": sidecar.name,
        "checksum_sha256": hashlib.sha256(expected).hexdigest(),
        "executable_sha256": executable,
        "target": target,
        "architecture": target.split("-", 1)[0],
        "version": selection.version,
        "source_commit": selection.source,
        "producer": {
            "workflow": WORKFLOW, "run_id": selection.run, "attempt": selection.attempt,
            "url": run_url(selection.run, selection.attempt),
        },
        "verification": {
            "result": "success", "native_job": native_job(target), "runner_image": TARGETS[target][1],
            "required_steps": list(NATIVE_GATES),
        },
        "licensing": {"forge_spdx": "Apache-2.0", "materials": materials},
    }


def make_inventory(directory: Path, selection: Selection, signed: dict | None = None) -> dict:
    expected_files = filenames(selection)
    if signed is not None:
        expected_files.add(INVENTORY)
        rows = signed.get("artifacts")
        require(isinstance(rows, list) and all(isinstance(row, dict) for row in rows),
                "invalid inventory artifacts")
        require([row.get("target") for row in rows] == sorted(TARGETS),
                "release target set is missing, unsupported, out of order, or duplicated")
        for row in rows:
            require(row.get("filename") == selection.archive(row["target"]), "incorrect inventory asset filename")
            require_digest(row.get("sha256"), 64, "archive SHA-256")
        digests = {row["target"]: row["sha256"] for row in rows}
    else:
        digests = {}

    require_files(directory, expected_files)
    return {
        "schema_version": 1,
        "repository": REPOSITORY,
        "release": {
            "channel": selection.channel, "tag": selection.tag,
            "version": selection.version, "source_commit": selection.source,
        },
        "main_ci": {
            "workflow": CI_WORKFLOW, "run_id": selection.ci_run, "attempt": selection.ci_attempt,
            "url": run_url(selection.ci_run, selection.ci_attempt), "required_jobs": list(CI_JOBS),
        },
        "artifacts": [
            read_archive(directory / selection.archive(target), selection, target, digests.get(target))
            for target in sorted(TARGETS)
        ],
    }


def inventory_bytes(inventory: dict) -> bytes:
    return (json.dumps(inventory, indent=2, sort_keys=True) + "\n").encode("ascii")


def verify_inventory(directory: Path, selection: Selection, data: bytes) -> dict:
    signed = json.loads(data)
    require(isinstance(signed, dict), "inventory must be a JSON object")
    inventory = make_inventory(directory, selection, signed)
    # Exact canonical bytes also reject duplicate keys, unknown fields, or incorrect field types.
    require(data == inventory_bytes(inventory), "inventory differs from verified candidate evidence")
    return inventory


def asset_digests(inventory: dict, inventory_sha256: str) -> dict[str, str]:
    assets = {INVENTORY: inventory_sha256}
    for item in inventory["artifacts"]:
        for name, digest in ((item["filename"], item["sha256"]),
                             (item["checksum_filename"], item["checksum_sha256"])):
            require(name not in assets, "duplicate release asset")
            assets[name] = digest
    return assets

"""Format and validate the sealed Forge release inventory. Never execute its payload."""

from contextlib import contextmanager
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import stat
import tarfile
import zipfile

from package_release import PACKAGE, RUST_LICENSES, archive_name, sha256
from release_version import release_version


REPOSITORY = "The-Insouciance/forge"
WORKFLOW = ".github/workflows/release-candidate.yml"
CI_WORKFLOW = ".github/workflows/ci.yml"
INVENTORY = "release-inventory.json"
NATIVE_GATES = (
    "Test, package and verify native candidate",
    "Verify native Linux distributions without rebuilding",
    "Upload verified archive and checksum",
)
# Only these exact targets may enter the canonical inventory today. Archive reader
# support for additional formats is not evidence that a target may be promoted.
TARGETS = {
    "x86_64-unknown-linux-musl": ("Candidate / Linux x64", "ubuntu-24.04", NATIVE_GATES),
    "aarch64-unknown-linux-musl": ("Candidate / Linux ARM64", "ubuntu-24.04-arm", NATIVE_GATES),
}
SEAL_JOB = "Seal release inventory"
SEAL_GATES = ("Seal inventory", "Attest exact release assets", "Upload sealed candidate")
CI_JOBS = (
    "Formatting", "Native / Linux x64", "Native / Linux ARM64",
    "Native / Windows x64", "Native / Windows ARM64",
)
COMMON_LICENSES = {
    "LICENSE", "licenses/rust/COPYRIGHT-library.html", "licenses/compiler-builtins/LICENSE.txt",
    *(f"licenses/rust/licenses/{name}" for name in RUST_LICENSES),
}
REQUIRED_LICENSES = COMMON_LICENSES | {
    "licenses/musl-1.2.5/COPYRIGHT", "licenses/gcc-crt/NOTICE.txt", "licenses/llvm-libunwind/LICENSE.TXT",
}
SAFE_LICENSE_PATH = re.compile(r"licenses/(?:[a-zA-Z0-9_+.-]+/)*[a-zA-Z0-9_+.-]+")
WINDOWS_DEVICE = re.compile(r"(?:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])(?:\..*)?", re.IGNORECASE)


def require(condition, message: str) -> None:
    if not condition:
        raise ValueError(message)


def require_digest(value: str, size: int, label: str) -> None:
    require(isinstance(value, str) and re.fullmatch(rf"[0-9a-f]{{{size}}}", value),
            f"expected full lowercase {label}")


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
        return archive_name(self.version, target)


def require_files(directory: Path, filenames: set[str]) -> None:
    require(directory.is_dir() and not directory.is_symlink(), "expected a real asset directory")
    entries = list(directory.iterdir())
    require({entry.name for entry in entries} == filenames and
            all(entry.is_file() and not entry.is_symlink() for entry in entries),
            f"missing, extra, or unsafe files in {directory.name}")


def filenames(selection: Selection) -> set[str]:
    archives = {selection.archive(target) for target in TARGETS}
    return archives | {name + ".sha256" for name in archives}


@contextmanager
def archive_members(archive: Path, windows: bool):
    if windows:
        with zipfile.ZipFile(archive) as package:
            entries = ((entry.orig_filename, entry, entry.external_attr >> 16, entry.file_size)
                       for entry in package.infolist())
            yield entries, package.open
    else:
        with tarfile.open(archive, "r:gz") as package:
            entries = ((entry.name, entry, stat.S_IFREG | entry.mode if entry.isfile() else 0, entry.size)
                       for entry in package)
            yield entries, package.extractfile


def read_archive(archive: Path, selection: Selection, target: str, signed_digest: str | None) -> dict:
    digest = sha256(archive)
    require(signed_digest is None or digest == signed_digest, f"{target}: archive SHA-256 differs from inventory")
    sidecar = archive.with_name(archive.name + ".sha256")
    expected = f"{digest}  {archive.name}\n".encode("ascii")
    require(sidecar.stat().st_size == len(expected) and sidecar.read_bytes() == expected,
            f"{target}: archive SHA-256 checksum or filename mismatch")
    windows = target.endswith("-windows-msvc")
    binary = "forge.exe" if windows else "forge"
    required_licenses = REQUIRED_LICENSES if target.endswith("-linux-musl") else COMMON_LICENSES
    with archive_members(archive, windows) as (entries, open_member):
        members = {}
        for name, member, mode, size in entries:
            require(name not in members, f"{target}: duplicate archive member {name!r}")
            require(name in {binary, "BUILD-INFO.txt", "LICENSE"} or
                    (SAFE_LICENSE_PATH.fullmatch(name) and not {".", ".."}.intersection(name.split("/"))),
                    f"{target}: unexpected archive member {name!r}")
            expected_mode = stat.S_IFREG | (0o755 if name == binary else 0o644)
            require(mode == expected_mode and size > 0, f"{target}: invalid mode or size for {name!r}")
            if windows:
                require(not any(part.endswith(".") or WINDOWS_DEVICE.fullmatch(part)
                                for part in name.split("/")), f"{target}: unsafe ZIP member {name!r}")
            members[name] = (member, size)
        paths = set()
        files = set()
        for name in members:
            path = name.casefold() if windows else name
            require(path not in files, f"{target}: conflicting archive members for {name!r}")
            files.add(path)
            while "/" in path:
                path = path.rsplit("/", 1)[0]
                paths.add(path)
        require(not paths & files, f"{target}: archive file conflicts with a directory")
        require((required_licenses | {binary, "BUILD-INFO.txt"}) <= members.keys(),
                f"{target}: missing binary, build metadata or required licenses")
        require(members["BUILD-INFO.txt"][1] <= 16384, f"{target}: BUILD-INFO is too large")
        with open_member(members["BUILD-INFO.txt"][0]) as stream:
            info = stream.read().decode("ascii").splitlines()
        with open_member(members[binary][0]) as stream:
            executable = hashlib.file_digest(stream, "sha256").hexdigest()
        for key, value in (
            ("Package", PACKAGE), ("Version", selection.version), ("Source", selection.source),
            ("Target", target), ("Executable SHA-256", executable),
            ("GitHub Actions run", f"{selection.run}, attempt: {selection.attempt}"),
        ):
            require([line for line in info if line.startswith(f"{key}:")] == [f"{key}: {value}"],
                    f"{target}: BUILD-INFO disagrees on {key}")
        materials = []
        for name in sorted(members.keys() - {binary, "BUILD-INFO.txt"}):
            with open_member(members[name][0]) as stream:
                materials.append({"path": name, "sha256": hashlib.file_digest(stream, "sha256").hexdigest()})
    job, image, gates = TARGETS[target]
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
            "result": "success", "native_job": job, "runner_image": image,
            "required_steps": list(gates),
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

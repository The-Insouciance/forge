"""Build and verify an unpublished native release candidate from a clean checkout."""

from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

from smoke_release import smoke


ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "insouciance-forge"
TARGETS = {
    "Darwin": {"arm64": "aarch64-apple-darwin", "x86_64": "x86_64-apple-darwin"},
    "Linux": {"aarch64": "aarch64-unknown-linux-gnu", "x86_64": "x86_64-unknown-linux-gnu"},
    "Windows": {"arm64": "aarch64-pc-windows-msvc", "amd64": "x86_64-pc-windows-msvc"},
}

# Reviewed files in the exact registry packages used by the release build.
DUAL_LICENSE = ("LICENSE-APACHE", "LICENSE-MIT")
WINDOWS_LICENSE = ("license-apache-2.0", "license-mit")
RUSTIX_LICENSE = (*DUAL_LICENSE, "COPYRIGHT", "LICENSE-Apache-2.0_WITH_LLVM-exception")
CRATE_FILES = {
    "aligned@0.4.3": DUAL_LICENSE,
    "as-slice@0.2.1": DUAL_LICENSE,
    "bitflags@2.13.2": DUAL_LICENSE,
    "cfg-if@1.0.5": DUAL_LICENSE,
    "cvt@0.1.2": ("LICENSE",),
    "errno@0.3.15": DUAL_LICENSE,
    "fs_at@0.2.1": (),  # See FS_AT_NOTICE; missing in both crate and upstream.
    "libc@0.2.192": DUAL_LICENSE,
    "linux-raw-sys@0.12.1": RUSTIX_LICENSE,
    "rustix@1.1.7": RUSTIX_LICENSE,
    "semver@1.0.28": DUAL_LICENSE,
    "serde_spanned@1.1.3": DUAL_LICENSE,
    "stable_deref_trait@1.2.1": DUAL_LICENSE,
    "toml@1.2.3+spec-1.1.0": DUAL_LICENSE,
    "toml_datetime@1.1.3+spec-1.1.0": DUAL_LICENSE,
    "toml_parser@1.1.7+spec-1.1.0": DUAL_LICENSE,
    "winapi-util@0.1.11": ("COPYING", "LICENSE-MIT", "UNLICENSE"),
    "windows-link@0.2.1": WINDOWS_LICENSE,
    "windows-sys@0.52.0": WINDOWS_LICENSE,
    "windows-sys@0.61.2": WINDOWS_LICENSE,
    "windows-targets@0.52.6": WINDOWS_LICENSE,
    "windows_aarch64_msvc@0.52.6": WINDOWS_LICENSE,
    "windows_x86_64_msvc@0.52.6": WINDOWS_LICENSE,
    "winnow@1.0.5": ("LICENSE-MIT",),
}
FS_AT_NOTICE = """The locked fs_at 0.2.1 package names Robert Collins as author and
declares Apache-2.0. Neither the registry package nor the matching upstream
tree contains a standalone license or NOTICE file:
https://github.com/rbtcollins/fs_at/tree/e8b58a0682496a0c6ddc9eae80942a2f29a5a7e4
Apache-2.0.txt is the full standard license text from the pinned Rust toolchain,
not a file from fs_at. Confirm upstream attribution/notice completeness before
publishing a Windows release.
"""
RUST_LICENSES = (
    "Apache-2.0.txt", "BSD-2-Clause.txt", "CC-BY-SA-4.0.txt",
    "GCC-exception-3.1.txt", "GPL-2.0-only.txt", "GPL-3.0-or-later.txt",
    "ISC.txt", "LLVM-exception.txt", "MIT.txt", "NCSA.txt", "OFL-1.1.txt",
    "Unicode-3.0.txt",
)


def output(*command: str) -> str:
    return subprocess.check_output(command, cwd=ROOT, encoding="utf-8").strip()


def source_sha() -> str:
    if output("git", "status", "--porcelain"):
        raise RuntimeError("release rehearsal requires a clean checkout")
    source = output("git", "rev-parse", "HEAD")
    if os.environ.get("GITHUB_ACTIONS") == "true":
        if os.environ["GITHUB_REF"] != "refs/heads/main" or source != os.environ["GITHUB_SHA"]:
            raise RuntimeError("expected the workflow's exact main commit")
    return source


def build(target: str) -> tuple[dict, Path, list[dict]]:
    # Build output identifies the exact package IDs compiled, including build units.
    messages = output("cargo", "build", "--locked", "--release", "--target", target,
                      "--message-format=json-render-diagnostics")
    artifacts = [
        item for line in messages.splitlines()
        if (item := json.loads(line))["reason"] == "compiler-artifact"
    ]
    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1",
                                 "--filter-platform", target))
    packages = {package["id"]: package for package in metadata["packages"]}
    forge = packages[metadata["resolve"]["root"]]
    if forge["name"] != PACKAGE or not re.fullmatch(r"\d+\.\d+\.\d+", forge["version"]):
        raise RuntimeError("expected the Forge package with a stable Cargo version")
    executable, = (
        Path(item["executable"]) for item in artifacts
        if item["package_id"] == forge["id"] and item["target"]["name"] == "forge"
        and item["target"]["kind"] == ["bin"] and item["executable"]
    )
    dependencies = sorted({item["package_id"] for item in artifacts} - {forge["id"]})
    return forge, executable, [packages[identity] for identity in dependencies]


def copy_material(source: Path, destination: Path) -> None:
    if not source.is_file() or not source.stat().st_size:
        raise RuntimeError(f"missing license material: {source}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)


def collect_materials(stage: Path, dependencies: list[dict]) -> list[str]:
    copy_material(ROOT / "LICENSE", stage / "LICENSE")
    rust_docs = Path(output("rustc", "--print", "sysroot")) / "share" / "doc" / "rust"
    rust = stage / "licenses" / "rust"
    copy_material(rust_docs / "COPYRIGHT-library.html", rust / "COPYRIGHT-library.html")
    for name in RUST_LICENSES:
        copy_material(rust_docs / "licenses" / name, rust / "licenses" / name)

    identities = []
    for package in dependencies:
        identity = f'{package["name"]}@{package["version"]}'
        if package["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise RuntimeError(f"unreviewed dependency source: {identity}")
        if identity not in CRATE_FILES:
            raise RuntimeError(f"license inventory needs review for {identity}")
        identities.append(identity)
        destination = stage / "licenses" / identity.replace("@", "-")
        if identity == "fs_at@0.2.1":
            print("License review gap: fs_at@0.2.1 (see licenses/fs_at-0.2.1/REVIEW-NOTE.txt)")
            copy_material(rust_docs / "licenses" / "Apache-2.0.txt",
                          destination / "Apache-2.0.txt")
            (destination / "REVIEW-NOTE.txt").write_text(FS_AT_NOTICE, encoding="utf-8")
            continue
        root = Path(package["manifest_path"]).parent
        for name in CRATE_FILES[identity]:
            copy_material(root / name, destination / name)
    return sorted(identities)


def runtime_imports(system: str, binary: Path) -> str:
    if system == "Darwin":
        return output("otool", "-L", str(binary))
    if system == "Linux":
        return output("readelf", "--program-headers", "--dynamic", str(binary))

    # Use the Visual Studio tools already installed for Rust's MSVC linker.
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio" / "Installer" / "vswhere.exe"
    locations = output(str(vswhere), "-latest", "-products", "*", "-utf8",
                       "-find", r"VC\Tools\MSVC\**\dumpbin.exe")
    for location in locations.splitlines():
        dumpbin = Path(location)
        if (dumpbin.parent.name, dumpbin.parent.parent.name.lower()) in {
            ("arm64", "hostarm64"), ("x64", "hostx64")
        }:
            # dumpbin may use the Windows console code page for localized output.
            return subprocess.check_output([dumpbin, "/DEPENDENTS", binary],
                                           cwd=ROOT, text=True, errors="replace").strip()
    raise RuntimeError("could not find a runnable Visual Studio dumpbin.exe")


def create_archive(archive: Path, stage: Path, names: list[str], windows: bool) -> None:
    if windows:
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as package:
            for name in names:
                package.write(stage / name, name)
    else:
        with tarfile.open(archive, "w:gz") as package:
            for name in names:
                package.add(stage / name, arcname=name, recursive=False)


def extract_archive(archive: Path, destination: Path, names: list[str], windows: bool) -> None:
    # Compare exact member names (including duplicate detection) before any writes.
    # Copy file streams rather than delegating path handling to an archive extractor.
    if windows:
        with zipfile.ZipFile(archive) as package:
            members = package.infolist()
            if Counter(item.filename for item in members) != Counter(names):
                raise RuntimeError("unexpected ZIP archive contents")
            for member in members:
                mode = member.external_attr >> 16
                if member.is_dir() or stat.S_IFMT(mode) not in (0, stat.S_IFREG):
                    raise RuntimeError(f"not a regular ZIP member: {member.filename}")
                extract_file(package.open(member), destination / member.filename)
    else:
        with tarfile.open(archive, "r:gz") as package:
            members = package.getmembers()
            if Counter(item.name for item in members) != Counter(names):
                raise RuntimeError("unexpected tar archive contents")
            for member in members:
                if not member.isfile():
                    raise RuntimeError(f"not a regular tar member: {member.name}")
                path = destination / member.name
                extract_file(package.extractfile(member), path)
                path.chmod(member.mode & 0o777)


def extract_file(stream, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with stream, path.open("xb") as destination:
        shutil.copyfileobj(stream, destination)


def checksum_line(archive: Path) -> str:
    with archive.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return f"{digest}  {archive.name}\n"


def verify_checksum(archive: Path, checksum: Path) -> None:
    if checksum.read_text(encoding="ascii") != checksum_line(archive):
        raise ValueError("archive SHA-256 checksum mismatch")


def verify(archive: Path, checksum: Path, stage: Path, names: list[str],
           binary_name: str, version: str, scratch: Path, windows: bool) -> None:
    verify_checksum(archive, checksum)
    corrupt_dir = scratch / "corrupt"
    corrupt_dir.mkdir()
    corrupt = corrupt_dir / archive.name
    shutil.copyfile(archive, corrupt)
    with corrupt.open("ab") as stream:
        stream.write(b"corruption")
    try:
        verify_checksum(corrupt, checksum)
    except ValueError:
        print("Corruption test: modified archive rejected by SHA-256 check")
    else:
        raise RuntimeError("corruption test did not reject the modified archive")

    extracted = scratch / "extracted"
    extracted.mkdir()
    extract_archive(archive, extracted, names, windows)
    for name in names:
        if (extracted / name).read_bytes() != (stage / name).read_bytes():
            raise RuntimeError(f"extracted file does not match staged file: {name}")
    binary = extracted / binary_name
    if not windows and not binary.stat().st_mode & stat.S_IXUSR:
        raise RuntimeError("archive did not preserve the executable bit")
    smoke(binary, version)


def main() -> None:
    source = source_sha()
    system = platform.system()
    target = TARGETS[system][platform.machine().lower()]
    if os.environ.get("GITHUB_ACTIONS") == "true" and target != os.environ["RUST_TARGET"]:
        raise RuntimeError(f"runner platform {target} does not match the matrix target")
    toolchain = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))
    rust = dict(line.split(": ", 1) for line in output("rustc", "-vV").splitlines()[1:])
    if rust["release"] != toolchain["toolchain"]["channel"] or rust["host"] != target:
        raise RuntimeError(f"expected pinned Rust on {target}, got {rust['release']} on {rust['host']}")
    print(f"Source: {source}\nNative target: {target}\nRust: {rust['release']}", flush=True)
    forge, built_binary, dependencies = build(target)
    version = forge["version"]
    windows = system == "Windows"
    binary_name = "forge.exe" if windows else "forge"
    extension = "zip" if windows else "tar.gz"
    name = f"{PACKAGE}-{version}-{target}.{extension}"

    temp_base = os.environ.get("RUNNER_TEMP")
    with tempfile.TemporaryDirectory(prefix="forge-candidate-", dir=temp_base) as temporary:
        scratch = Path(temporary).resolve()
        archive = scratch / name
        checksum = scratch / f"{name}.sha256"
        stage = scratch / "stage"
        stage.mkdir()
        shutil.copy2(built_binary, stage / binary_name)
        (stage / "BUILD-INFO.txt").write_text(
            f"Package: {PACKAGE}\nVersion: {version}\nSource: {source}\n"
            f"Target: {target}\nRust: {rust['release']}\n",
            encoding="ascii",
            newline="\n",
        )
        identities = collect_materials(stage, dependencies)
        print("Locked build packages: " + ", ".join(identities))
        print("Native loader inventory:\n" + runtime_imports(system, stage / binary_name))
        names = sorted(path.relative_to(stage).as_posix() for path in stage.rglob("*")
                       if path.is_file())
        create_archive(archive, stage, names, windows)
        checksum.write_text(checksum_line(archive), encoding="ascii", newline="\n")
        verify(archive, checksum, stage, names, binary_name, version, scratch, windows)
        if source_sha() != source:
            raise RuntimeError("source changed during rehearsal")
        verified = Path(tempfile.mkdtemp(prefix="forge-verified-", dir=temp_base)).resolve()
        archive = Path(shutil.move(archive, verified))
        checksum = Path(shutil.move(checksum, verified))

    print(f"Verified: {archive}\n{checksum.read_text(encoding='ascii').strip()}")
    if os.environ.get("GITHUB_ACTIONS") == "true":
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as outputs:
            outputs.write(f"archive={archive.as_posix()}\nchecksum={checksum.as_posix()}\n")


if __name__ == "__main__":
    main()

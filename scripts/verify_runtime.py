"""Inspect native release binaries with the platform's installed tools."""

import hashlib
import os
from pathlib import Path
import re
import subprocess


WINDOWS_IMPORTS = {"kernel32.dll", "ntdll.dll", "api-ms-win-core-synch-l1-2-0.dll"}


def output(*command: str, **kwargs) -> str:
    return subprocess.check_output(command, encoding="utf-8", **kwargs).strip()


def linux_linkage(binary: Path, target: str) -> str:
    machine = {"x86_64": "Advanced Micro Devices X86-64", "aarch64": "AArch64"}
    elf = output("readelf", "-h", "-l", "-d", "-W", str(binary),
                 env=dict(os.environ, LC_ALL="C"))
    print(elf)
    arch = target.split("-")[0]
    if not re.search(rf"^\s*Machine:\s+{machine[arch]}$", elf, re.MULTILINE):
        raise RuntimeError(f"wrong ELF machine for {target}")
    if not re.search(r"^\s*Class:\s+ELF64$", elf, re.MULTILINE):
        raise RuntimeError("expected ELF64")
    if re.search(r"^\s*INTERP\s|\(NEEDED\)", elf, re.MULTILINE):
        raise RuntimeError("Linux candidate depends on a loader or shared libraries")
    return f"ELF64 {machine[arch]}; no PT_INTERP or DT_NEEDED"


def macos_linkage(binary: Path, target: str) -> str:
    arch = {"aarch64-apple-darwin": "arm64", "x86_64-apple-darwin": "x86_64"}[target]
    if output("lipo", "-archs", str(binary)) != arch:
        raise RuntimeError(f"expected a thin {arch} Mach-O")
    if output("sysctl", "-in", "sysctl.proc_translated") not in ("", "0"):
        raise RuntimeError("Rosetta does not count as native execution")

    libraries = output("otool", "-L", str(binary))
    print(libraries)
    imports = [line.split(" (compatibility version", 1)[0].strip()
               for line in libraries.splitlines()[1:]]
    if not imports or any(not name.startswith(("/usr/lib/", "/System/Library/"))
                          for name in imports):
        raise RuntimeError(f"expected only macOS system libraries, got {imports}")

    deployment = output("rustc", "--print=deployment-target", "--target", target).split("=")[1]
    build = output("vtool", "-show-build", str(binary))
    print(build)
    # LC_BUILD_VERSION uses "minos" and can also list a linker version.
    field = "minos" if "LC_BUILD_VERSION" in build else "version"
    minimum, = re.findall(rf"^\s*{field}\s+([\d.]+)$", build, re.MULTILINE)
    if minimum != deployment:
        raise RuntimeError(f"Mach-O minimum {minimum} differs from compiler target {deployment}")
    if "LC_CODE_SIGNATURE" in output("otool", "-l", str(binary)):
        signature = subprocess.check_output(
            ["codesign", "-dv", "--verbose=2", binary], stderr=subprocess.STDOUT,
            encoding="utf-8",
        )
        print(signature)
        if "Signature=adhoc" not in signature.splitlines():
            raise RuntimeError("expected only an ad-hoc signature in a rehearsal")
        subprocess.run(["codesign", "--verify", "--strict", binary], check=True)
        state = "ad-hoc signature verified (not Developer ID or notarized)"
    elif arch == "arm64":
        raise RuntimeError("Apple Silicon candidate is missing its required ad-hoc signature")
    else:
        state = "unsigned"
    tested_os = output("sw_vers", "-productVersion")
    return (f"Mach-O {arch}; compiler target {deployment}; embedded minimum {minimum}; "
            f"native test OS {tested_os}; {state}; imports: {', '.join(imports)}")


def msvc_environment(target: str) -> tuple[dict[str, str], Path, str]:
    """Select the native MSVC/SDK environment and explicitly use its linker."""
    arm = target.startswith("aarch64-")
    arch = "arm64" if arm else "x64"
    component = "Microsoft.VisualStudio.Component.VC.Tools." + ("ARM64" if arm else "x86.x64")
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    installation = Path(output(str(vswhere), "-latest", "-products", "*", "-requires",
                               component, "-utf8", "-property", "installationPath"))
    setup = installation / "VC/Auxiliary/Build/vcvarsall.bat"
    if not setup.is_file():
        raise RuntimeError(f"missing Visual Studio developer tools: {setup}")
    cmd = os.environ["ComSpec"]
    command = f'"{cmd}" /D /C call "{setup}" {arch} >nul && set'
    variables = subprocess.check_output(command, text=True, errors="replace")
    env = {key.upper(): value for line in variables.splitlines() if not line.startswith("=")
           for key, sep, value in [line.partition("=")] if sep}
    # Rust must not fall back to a different VS instance or the wrong SDK.
    toolset = Path(env["VCTOOLSINSTALLDIR"])
    linker = toolset / f"bin/Host{arch}/{arch}/link.exe"
    dumpbin = linker.with_name("dumpbin.exe")
    if not linker.is_file() or not dumpbin.is_file():
        raise RuntimeError(f"missing native MSVC linker or dumpbin: {linker.parent}")
    env[f"CARGO_TARGET_{target.upper().replace('-', '_')}_LINKER"] = str(linker)
    sdk = env["WINDOWSSDKVERSION"].rstrip("\\")
    ucrt = env["UCRTVERSION"].rstrip("\\")
    ucrt_dir = Path(env["UNIVERSALCRTSDKDIR"]) / "Lib" / ucrt / "ucrt" / arch
    lib_dirs = [Path(directory) for directory in env["LIB"].split(";") if directory]
    fingerprints = []
    for name, expected in (("libcmt.lib", toolset / "lib" / arch),
                           ("libvcruntime.lib", toolset / "lib" / arch),
                           ("libucrt.lib", ucrt_dir)):
        first = next((directory for directory in lib_dirs if (directory / name).is_file()), None)
        if first is None or first.resolve() != expected.resolve():
            raise RuntimeError(f"unexpected library search path for {name}: {first}")
        with (first / name).open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        fingerprints.append(f"{name} SHA-256: {digest}")
    edition = installation.name
    vs_version = env["VISUALSTUDIOVERSION"]
    toolset_info = (f"Visual Studio {vs_version} {edition}; MSVC {toolset.name}; "
                    f"Windows SDK {sdk}; UCRT {ucrt}")
    return env, dumpbin, "\n".join([toolset_info, *fingerprints])


def windows_linkage(binary: Path, target: str, dumpbin: Path, link_map: Path) -> str:
    # Keep the dumps separate: grouping flags interleaves section headers
    # with dependency lists, before the Summary terminator on recent MSVC.
    pe = subprocess.check_output([dumpbin, "/HEADERS", binary], text=True, errors="replace")
    machine = "AA64" if target.startswith("aarch64-") else "8664"
    if not re.search(rf"^\s*{machine} machine \(", pe, re.MULTILINE | re.IGNORECASE):
        raise RuntimeError(f"wrong PE machine for {target}")
    if not re.search(r"^\s*20B magic # \(PE32\+\)", pe, re.MULTILINE | re.IGNORECASE):
        raise RuntimeError("expected PE32+")
    delay_rva, = re.findall(r"^\s*([\da-f]+)\s+\[\s*[\da-f]+\]\s+RVA.*Delay Import Directory",
                            pe, re.MULTILINE | re.IGNORECASE)
    dependencies = subprocess.check_output([dumpbin, "/DEPENDENTS", binary],
                                           text=True, errors="replace")
    eager_imports, delay_imports = pe_imports(dependencies, int(delay_rva, 16))
    unreviewed = (eager_imports | delay_imports) - WINDOWS_IMPORTS
    if unreviewed:
        raise RuntimeError(f"non-system or unreviewed PE imports: {', '.join(sorted(unreviewed))}")

    # The map identifies the archives that actually supplied retained code,
    # rather than just the default library directives in the link command.
    libraries = set(re.findall(r"\b([\w-]+)(?:\.lib)?:\S+\.obj\b",
                               link_map.read_text(errors="replace").lower()))
    crt = {"libcmt", "libvcruntime", "libucrt"}
    if not crt.issubset(libraries):
        raise RuntimeError(f"expected MSVC static CRT objects in linker map, found {sorted(libraries)}")
    return (f"PE32+ {machine}; imports: {', '.join(sorted(eager_imports))}; "
            f"delay imports: {', '.join(sorted(delay_imports)) or 'none'}; "
            f"link-map libraries: {', '.join(sorted(libraries))}")


def pe_imports(dump: str, delay_rva: int) -> tuple[set[str], set[str]]:
    # Match section boundaries, not extensions: a PE can import a module with
    # spaces in its name or with an extension other than .dll.
    _, normal, imports = dump.lower().partition("image has the following dependencies:")
    imports, summary, _ = imports.partition("\n  summary")
    eager, delay_header, delay = imports.partition("image has the following delay load dependencies:")
    eager_names = {name.strip() for name in eager.splitlines() if name.strip()}
    delay_names = {name.strip() for name in delay.splitlines() if name.strip()}
    if not normal or not summary or not eager_names:
        raise RuntimeError("dumpbin did not enumerate the PE imports")
    if bool(delay_header) != bool(delay_rva) or bool(delay_names) != bool(delay_rva):
        raise RuntimeError("dumpbin did not enumerate the PE imports")
    return eager_names, delay_names

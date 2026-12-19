"""Cross-compile AT2 dependencies for Mach-O validation on Windows, without an SDK."""
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

from rust_env import TARGET, VERSION
from p0 import ARCHIVE, BASE, COMMIT, LOCK, ROOT, require, sha, verify

BUILD = ROOT / "build/p4"
OUT = BUILD / "darwin"
ZIG = "zig-windows-x86_64-0.13.0"
INPUTS = {
    ZIG + ".zip": "d859994725ef9402381e557c60bb57497215682e355204d754ee3df75ee3c158",
    "cmake-3.31.6-py3-none-win_amd64.whl": "bbaed969cef3c427f4f17591feb28db4ae595e3a4bbd45cb35522cee14df6a32",
    "ninja-1.11.1.4-py3-none-win_amd64.whl": "4617b3c12ff64b611a7d93fd9e378275512bb36eff8babff7c83f5116b4f8d66",
}
SODIUM = ROOT / "third_party/libsodium-1.0.20.tar.gz"
SODIUM_HASH = "ebb65ef6ca439333c2bb41a0c1990587288da07f6c7fd07cb3a18cc18d30ce19"


def run(folder, *args):
    print("$", *args, flush=True)
    env = dict(os.environ, ZIG_GLOBAL_CACHE_DIR=str(OUT / "cache"))
    subprocess.run(args, cwd=folder, env=env, check=True, timeout=420)


def unpack(work, archive, expected):
    require(sha(archive) == expected, f"archive differs: {archive.name}")
    with tarfile.open(archive) as source:
        source.extractall(work, filter="data")


def pqmagic(work, arch, dest):
    # CMake's Darwin rules normally call Apple ar/ranlib. Use the LLVM
    # archiver bundled with the same compiler for the cross build.
    cmake = work / "cmake/data/bin/cmake.exe"
    ninja = work / "ninja-1.11.1.4.data/scripts/ninja.exe"
    zig = work / ZIG / "zig.exe"
    override = work / "archive.cmake"
    override.write_text(
        'set(CMAKE_C_ARCHIVE_CREATE "<CMAKE_AR> ar qc <TARGET> <OBJECTS>")\n'
        'set(CMAKE_C_ARCHIVE_FINISH "<CMAKE_AR> ranlib <TARGET>")\n', encoding="ascii")
    switches = dict(BASE, ENABLE_TEST="OFF", ENABLE_KAT="OFF")
    build = work / arch
    run(work, cmake, "-G", "Ninja", "-S", "pq", "-B", build,
        "-DCMAKE_MAKE_PROGRAM=" + ninja.as_posix(),
        "-DCMAKE_SYSTEM_NAME=Darwin", "-DCMAKE_SYSTEM_PROCESSOR=" + arch,
        "-DCMAKE_C_COMPILER=" + zig.as_posix(), "-DCMAKE_C_COMPILER_ARG1=cc",
        "-DCMAKE_C_FLAGS=-target " + arch + "-macos",
        "-DCMAKE_AR=" + zig.as_posix(), "-DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY",
        "-DCMAKE_USER_MAKE_RULES_OVERRIDE=" + override.as_posix(),
        *[f"-D{k}={v}" for k, v in switches.items()])
    rules = (build / "build.ninja").read_text("utf8")
    for mode in ("ENC_MODE=3", "SIG_MODE=2"):
        require(f"-DAIGIS_{mode}" in rules and "-DUSE_SHAKE" in rules and "-DUSE_SM3" not in rules, mode)
    run(work, cmake, "--build", build, "--target", "pqmagic_static_target", "-j", "4")
    shutil.copyfile(build / "libpqmagic_std.a", dest / "libpqmagic_std.a")


def build():
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="at2-cross-") as folder:
        work = Path(folder)
        for name, digest in INPUTS.items():
            archive = ROOT / "third_party" / name
            require(sha(archive) == digest, f"archive differs: {name}")
            run(work, "tar", "-xf", archive)
        unpack(work, ARCHIVE, LOCK[ARCHIVE])
        verify()
        (work / ("PQMagic-" + COMMIT)).rename(work / "pq")
        cmake = work / "pq/CMakeLists.txt"
        original = cmake.read_bytes()
        # No ELF stack flag on Mach-O and no native Windows CPU tuning.
        for flag in (b"-Wa,--noexecstack", b"-mtune=native", b"-march=native"):
            require(flag in original, "unexpected CPU flags")
            original = original.replace(flag, b"")
        cmake.write_bytes(original)
        unpack(work, SODIUM, SODIUM_HASH)
        sodium = work / "libsodium-1.0.20"
        for arch in ("aarch64", "x86_64"):
            dest = OUT / arch
            dest.mkdir(exist_ok=True)
            pqmagic(work, arch, dest)
            run(sodium, work / ZIG / "zig.exe", "build", "-j4", "-Dtest=false", "-Dshared=false",
                "-Dtarget=" + arch + "-macos", "-Doptimize=ReleaseFast")
            shutil.copyfile(sodium / "zig-out/lib/libsodium.a", dest / "libsodium.a")


def llvm_tools():
    name = f"llvm-tools-{VERSION}-{TARGET}"
    archive = ROOT / "third_party" / (name + ".tar.xz")
    require(sha(archive) == "e3852ea07a1d5c01f090d435a6688f04ebcb379ccd4af1ac13d75041655ae1d8",
            "LLVM tools SHA-256 mismatch")
    folder = OUT / "llvm"
    folder.mkdir(parents=True, exist_ok=True)
    prefix = f"{name}/llvm-tools-preview/lib/rustlib/{TARGET}/bin"
    run(folder, "tar", "-xJf", archive, "--strip-components", "6",
        prefix + "/llvm-nm.exe", prefix + "/llvm-readobj.exe")


def inspect(folder):
    """Reject mixed architectures and unresolved PQMagic/libsodium imports."""
    def llvm(tool, *args):
        result = subprocess.run([OUT / "llvm" / f"llvm-{tool}.exe", *args],
                                capture_output=True, check=True, timeout=90)
        return result.stdout.decode("utf8", "replace").splitlines()

    objects = [folder / (name + ".o") for name in (
        "aigis_native", "at_platform", "at_protocol", "at_store",
        "aigis_native-tests", "at_platform-tests", "at_protocol-tests", "at_store-tests",
        "at_peer", "at_profile")]
    pq, sodium, combined = (folder / name for name in ("libpqmagic_std.a", "libsodium.a", "libat_store.a"))
    counts = {}
    for file in [*objects, pq, sodium, combined]:
        header = llvm("readobj", "--file-header", file)
        arches = [line[6:] for line in header if line.startswith("Arch: ")]
        require(set(arches) == {folder.name} and
                sum(line.startswith("Format: Mach-O ") for line in header) == len(arches),
                f"unexpected or missing architecture in {file.name}")
        counts[file.name] = len(arches)

    def symbols(option, *files):
        lines = llvm("nm", "--extern-only", option, "--just-symbol-name", *files)
        return {name for name in lines if name.startswith("_") and not name.endswith(":")}

    imports = symbols("--undefined-only", *objects)
    require(not any(re.match(r"_(?:_imp_|CryptProtectData|CryptUnprotectData|BCryptGenRandom|LoadLibraryExW|GetProcAddress)", name)
                    for name in imports), "unexpected Windows dependency")
    require({"_SecRandomCopyBytes", "_SecItemAdd", "_SecItemCopyMatching", "_sqlite3_open_v2"} <= imports,
            "missing Darwin platform imports")
    bundled = symbols("--defined-only", combined)
    interfaces = {}
    for lib, prefixes, count in [(pq, ("_pqmagic_",), 6),
                                 (sodium, ("_crypto_", "_sodium_", "_randombytes_"), 9)]:
        used = {s for s in imports if s.startswith(prefixes)}
        require(len(used) == count, f"unexpected {lib.name} import set: {sorted(used)}")
        missing = used - (symbols("--defined-only", lib) & bundled)
        require(not missing, f"unresolved in {lib.name} or Rust bundle: {sorted(missing)}")
        interfaces[lib.name] = sorted(used)
    record = dict(arch=folder.name, rust=VERSION, zig=ZIG, pqmagic=COMMIT,
                  objects=counts, imports=interfaces, sha256={f.name: sha(f) for f in (pq, sodium, combined)},
                  linked_executable=False, executed=False)
    (folder / "checked.json").write_text(json.dumps(record, indent=2), encoding="utf8")
    print("PASS", folder.name, "10 Rust Mach-O objects, 6 PQMagic + 9 libsodium imports,",
          counts[combined.name], "members in libat_store.a; platform linking and execution pending")

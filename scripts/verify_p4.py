"""Build and test AT2 from public, digest-locked inputs on Windows GNU and macOS."""
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path
from urllib.request import urlopen

from p0 import ARCHIVE, BASE, COMMIT, LOCK, ROOT, VECTORS, require, sha, verify

WIN = sys.platform == "win32"
OUT = ROOT / "build/p4"
NATIVE = OUT / "native"
TARGET = OUT / "cargo"
RELEASE = TARGET / "release"
EXE = ".exe" if WIN else ""
SODIUM = "libsodium-1.0.20" + ("-mingw" if WIN else "") + ".tar.gz"
SODIUM_HASH = ("01fb81c10ae3d249bfe5890ce59544571469e16691994ab6702a531533c6d726" if WIN else
               "ebb65ef6ca439333c2bb41a0c1990587288da07f6c7fd07cb3a18cc18d30ce19")


def run(*args, cwd=ROOT):
    print("$", *args, flush=True)
    subprocess.run(args, cwd=cwd, check=True, timeout=600)


def fetch(path, url, expected):
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=path.parent) as folder:
            tmp = Path(folder) / path.name
            with urlopen(url, timeout=90) as source, tmp.open("wb") as dst:
                shutil.copyfileobj(source, dst)
            require(sha(tmp) == expected, f"download digest differs: {path.name}")
            tmp.replace(path)
    require(sha(path) == expected, f"archive digest differs: {path.name}")
    print(path.name, expected)


def pqmagic(work):
    fetch(ARCHIVE, f"https://codeload.github.com/pqcrypto-cn/PQMagic/tar.gz/{COMMIT}", LOCK[ARCHIVE])
    verify()
    with tarfile.open(ARCHIVE) as archive:
        archive.extractall(work, filter="data")
    src = work / ("PQMagic-" + COMMIT)
    vectors = src / "test_vectors"
    for file, digest in VECTORS.items():
        require(sha(vectors / file) == digest, file)
    if not WIN:
        # Mach-O does not support the ELF noexecstack assembler flag.
        cmake = src / "CMakeLists.txt"
        original = cmake.read_bytes()
        require(original.count(b"-Wa,--noexecstack") == 1, "unexpected Darwin build flags")
        cmake.write_bytes(original.replace(b"-Wa,--noexecstack", b""))
    dest = work / "pq"
    flags = dict(BASE, ENABLE_TEST="OFF", ENABLE_KAT="OFF")
    run("cmake", "-S", src, "-B", dest, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_C_COMPILER=" + ("gcc" if WIN else "clang"),
        *[f"-D{k}={v}" for k, v in flags.items()])
    cache = (dest / "CMakeCache.txt").read_text("utf8")
    for key, value in flags.items():
        require(re.search(rf"^{key}:\w+={value}$", cache, re.M), key)
    rules = (dest / "build.ninja").read_text("utf8")
    for mode in ("ENC_MODE=3", "SIG_MODE=2"):
        require(f"-DAIGIS_{mode}" in rules and "-DUSE_SHAKE" in rules and "-DUSE_SM3" not in rules, mode)
    run("cmake", "--build", dest, "--target", "pqmagic_target", "pqmagic_static_target", "-j", "4")
    dynamic = dest / ("libpqmagic_std.dll" if WIN else "libpqmagic_std.dylib")
    run(sys.executable, "tests/kat_library.py", dynamic, vectors)
    shutil.copyfile(dest / "libpqmagic_std.a", NATIVE / "libpqmagic_std.a")


def sodium(work):
    path = ROOT / "third_party" / SODIUM
    fetch(path, "https://download.libsodium.org/libsodium/releases/" + SODIUM, SODIUM_HASH)
    with tarfile.open(path) as archive:
        if WIN:
            dll = RELEASE / "libsodium.dll"
            dll.write_bytes(archive.extractfile("libsodium-win64/bin/libsodium-26.dll").read())
            require(sha(dll) == "1c930944e46a7efa3aba4a9a908cff55c0398a2661d57e3dc26db3083746e911",
                    "libsodium DLL digest differs")
            deps = TARGET / "debug/deps"
            deps.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(dll, deps / dll.name)
            return dll
        archive.extractall(work, filter="data")
    src = work / "libsodium-1.0.20"
    run("./configure", "--disable-dependency-tracking", "--enable-static", "--enable-shared", cwd=src)
    run("make", "-s", "-j4", cwd=src)
    libs = src / "src/libsodium/.libs"
    shutil.copyfile(libs / "libsodium.a", NATIVE / "libsodium.a")
    return libs / "libsodium.dylib"


def main():
    require(WIN or sys.platform == "darwin", "unsupported host")
    require(__debug__, "enable Python assertions")
    print(platform.platform(), platform.machine(), sys.version)
    for tool in ("cmake", "ninja", "gcc" if WIN else "clang", "rustc", "cargo"):
        run(tool, "--version")
    NATIVE.mkdir(parents=True, exist_ok=True)
    RELEASE.mkdir(parents=True, exist_ok=True)
    os.environ.update(CARGO_TARGET_DIR=str(TARGET), AT_PQMAGIC_LIB_DIR=str(NATIVE))
    run("cargo", "test", "--locked", "--offline", "-p", "at-protocol", "--no-default-features")
    with tempfile.TemporaryDirectory(dir=OUT) as temp:
        work = Path(temp)
        pqmagic(work)
        lib = sodium(work)
        sys.path.insert(0, str(ROOT / "tests"))
        from spec_vectors_v2 import run_vectors
        run_vectors(lib, sha(lib))
    flags = ["--locked", "--offline", "--workspace", "--features", "at-protocol/native"]
    run("cargo", "fmt", "--all", "--", "--check")
    run("cargo", "clippy", *flags, "--all-targets", "--", "-D", "warnings")
    run("cargo", "test", *flags)
    run("cargo", "build", *flags, "--release")
    peer = RELEASE / ("at-peer" + EXE)
    run(sys.executable, "tests/at2_two_processes.py", peer)
    outputs = [peer, NATIVE / "libpqmagic_std.a", RELEASE / "libsodium.dll" if WIN else NATIVE / "libsodium.a"]
    result = dict(system=platform.platform(), arch=platform.machine(), pqmagic=COMMIT,
                  sodium=SODIUM_HASH, flags=BASE, vectors=VECTORS,
                  sha256={file.name: sha(file) for file in outputs})
    (OUT / "verified.json").write_text(json.dumps(result, indent=2), encoding="utf8")
    print("PASS AT2 native and two-process tests", result)


if __name__ == "__main__":
    main()

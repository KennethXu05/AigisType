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
        for option in (b"-Wa,--noexecstack", b"-march=native", b"-mtune=native"):
            original = original.replace(option, b"")
        cmake.write_bytes(original)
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
            # The upstream DLL also needs a compiler runtime DLL. Relink the
            # same distribution's static library with a self-contained runtime.
            lib = work / "libsodium.a"
            lib.write_bytes(archive.extractfile("libsodium-win64/lib/libsodium.a").read())
            require(sha(lib) == "b8e7168c9f7f8b9890c2b3b1d528ce0d4178ce91f80c8a11ab9989b8e1f495da",
                    "libsodium static archive digest differs")
            run("gcc", "-shared", "-static-libgcc", "-Wl,--export-all-symbols",
                "-Wl,--whole-archive", lib, "-Wl,--no-whole-archive", "-ladvapi32",
                "-o", "libsodium.dll", cwd=work)
            shutil.copyfile(work / "libsodium.dll", dll)
            return dll
        archive.extractall(work, filter="data")
    src = work / "libsodium-1.0.20"
    run("./configure", "--disable-dependency-tracking", "--enable-static", "--enable-shared", cwd=src)
    run("make", "-s", "-j4", cwd=src)
    libs = src / "src/libsodium/.libs"
    shutil.copyfile(libs / "libsodium.a", NATIVE / "libsodium.a")
    return libs / "libsodium.dylib"


def windows_compiler(work):
    name = "w64devkit-x64-2.12.1.7z.exe"
    archive = ROOT / "third_party" / name
    fetch(archive, "https://github.com/skeeto/w64devkit/releases/download/v2.12.1/" + name,
          "4b83a2d99084cd47a63d7845cfcf6cb21423a2b941ef59f7b17d152d82e3333a")
    run("tar", "-xf", archive, "-C", work)
    gcc = work / "w64devkit/bin/gcc.exe"
    require(gcc.is_file(), "missing w64devkit compiler")
    os.environ["PATH"] = os.pathsep.join((str(gcc.parent), os.environ["PATH"]))
    require(subprocess.check_output(["gcc", "-dumpmachine"]).strip() == b"x86_64-w64-mingw32",
            "expected MinGW x64")
    run("gcc", "--version")


def test(*flags):
    if WIN:
        # Cargo test executables do not always live in debug/deps. Stage the DLL
        # only beside the artifacts Cargo reports for this exact feature set.
        raw = subprocess.check_output(["cargo", "test", *flags, "--no-run", "--message-format=json"],
                                      cwd=ROOT, timeout=300)
        dirs = {Path(event["executable"]).resolve().parent
                for event in map(json.loads, raw.splitlines())
                if event["reason"] == "compiler-artifact" and event.get("executable")}
        require(dirs and all(d.is_relative_to(TARGET.resolve()) for d in dirs), "test locations")
        for folder in dirs:
            shutil.copyfile(RELEASE / "libsodium.dll", folder / "libsodium.dll")
    run("cargo", "test", *flags)


def package(binaries):
    # Deliberate allowlist: no test directories, databases, toolchain or logs.
    with tarfile.open(OUT / "headless.tar.gz", "w:gz") as output:
        for file in [*binaries, OUT / "verified.json", ROOT / "LICENSE",
                     ROOT / "third_party/libsodium-1.0.20-LICENSE.txt"]:
            output.add(file, arcname=file.name, recursive=False)
        with tarfile.open(ARCHIVE) as source:
            license_file = source.getmember(f"PQMagic-{COMMIT}/LICENSE")
            stream = source.extractfile(license_file)
            license_file.name = "PQMagic-LICENSE"
            output.addfile(license_file, stream)


def main():
    require(WIN or sys.platform == "darwin", "unsupported host")
    require(__debug__, "enable Python assertions")
    if WIN and not shutil.which("cargo"):
        # Optional project-local Rust distribution on the development machine.
        from rust_env import prepare
        os.environ.update(prepare())
    if WIN and not shutil.which("cmake"):
        tools = OUT / "tools"
        os.environ["PATH"] = os.pathsep.join((str(tools / "cmake/data/bin"), str(tools / "bin"),
                                              os.environ["PATH"]))
    print(platform.platform(), platform.machine(), sys.version)
    rust = subprocess.check_output(["rustc", "-Vv"], encoding="utf8")
    require("release: 1.100.1\n" in rust, "expected Rust 1.100.1")
    if WIN:
        require("host: x86_64-pc-windows-gnu" in rust, "expected GNU x64 Rust")
    for tool in ("cmake", "ninja", "rustc", "cargo"):
        run(tool, "--version")
    NATIVE.mkdir(parents=True, exist_ok=True)
    RELEASE.mkdir(parents=True, exist_ok=True)
    os.environ.update(CARGO_TARGET_DIR=str(TARGET), AT_PQMAGIC_LIB_DIR=str(NATIVE))
    if WIN:
        libdir = Path(subprocess.check_output(["rustc", "--print", "target-libdir"],
                                              encoding="utf8").strip())
        os.environ["PATH"] = os.pathsep.join((str(libdir.parent / "bin"), os.environ["PATH"]))
        os.environ["RUSTFLAGS"] = "-C linker=rust-lld -C linker-flavor=ld.lld"
    run("cargo", "test", "--locked", "--offline", "-p", "at-protocol", "--no-default-features")
    # Native tools may not support non-ASCII source paths on Windows.
    with tempfile.TemporaryDirectory(dir=None if WIN else OUT, prefix="at2-") as temp:
        work = Path(temp)
        if WIN:
            windows_compiler(work)
        else:
            run("clang", "--version")
        pqmagic(work)
        lib = sodium(work)
        sys.path.insert(0, str(ROOT / "tests"))
        from spec_vectors_v2 import run_vectors
        print("libsodium vector library SHA-256", sha(lib))
        run_vectors(lib)
    flags = ["--locked", "--offline", "--workspace", "--features", "at-store/profiles"]
    test("--locked", "--offline", "-p", "at-protocol", "--features", "native")
    run("cargo", "fmt", "--all", "--", "--check")
    run("cargo", "clippy", *flags, "--all-targets", "--", "-D", "warnings")
    test(*flags)
    run("cargo", "build", *flags, "--release")
    peer = RELEASE / ("at-peer" + EXE)
    run(sys.executable, "tests/at2_two_processes.py", peer)
    (ROOT / "build/p2").mkdir(exist_ok=True)
    profile = RELEASE / ("at-profile" + EXE)
    run(sys.executable, "tests/at2_profiles.py", profile)
    run(sys.executable, "tests/at2_exchange.py", profile)
    outputs = [peer, profile, NATIVE / "libpqmagic_std.a", RELEASE / "libsodium.dll" if WIN else NATIVE / "libsodium.a"]
    result = dict(compiler=rust.splitlines()[0], system=platform.platform(), arch=platform.machine(), pqmagic=COMMIT,
                  sodium=SODIUM_HASH, flags=BASE, vectors=VECTORS,
                  sha256={file.name: sha(file) for file in outputs})
    (OUT / "verified.json").write_text(json.dumps(result, indent=2), encoding="utf8")
    package([peer, profile, RELEASE / "libsodium.dll"] if WIN else [peer, profile])
    print("PASS AT2 native and two-process tests", result)


if __name__ == "__main__":
    main()

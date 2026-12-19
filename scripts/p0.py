"""Windows x64 offline build. Run from any directory using Python 3.11.9+."""
import hashlib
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
from verify_source import verify, COMMIT, TREE, ARCHIVE

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "build/p0"
KIT = ROOT / "build/packages/at1-native-win64.zip"
KIT_HASH = "43a747d00b70da7f34fbc35e6388ed4c7cb177b97898f4727470a2b94dd6fe3e"
GCC = Path("mingw/bin")
CMAKE = Path("cmake/bin")
RC = Path("library")
Z = Path("zlib")
STAGE = Path(os.getenv("AT_STAGE", "C:/workspace"))
LOCK = {
    ARCHIVE: "bc04cf826f0b847687808847e5b75d33b98cbdbe3261b1410e9e19581c5e8034",
    GCC / "gcc.exe": "8db127c431e1dace569e1db067489c2c83fc8456a30ffe0ebe69ecc2910dc4b8",
    RC / "bin/libsodium.dll": "fb07f569fffab802f5636cbcb34744ff99e6d797abdcb2ce1ed66dbf894e3268",
    RC / "bin/libcrypto-3-x64.dll": "0e26afa64ec95e1505b067d3e26287cb98d8dc96343e024961b40347a2185ce5",
    RC / "lib/libcrypto.lib": "8ea61b3d80ee9601fc3af9ecc9f29f568838691c59826922e9e783b78529f444",
    Z / "lib/libz.a": "dcba850e9f8e3fa9955caffa25b66dd3d99d5b1f012f9760f8474315437ef26f",
}
VECTORS = {
    "aigis-enc/fips202-3.txt": "1b77caa7e89136a48a7b6df5fed093bb0414999dd658bf916e80582eb6006539",
    "aigis-sig/fips202-2.txt": "3754c17a4544489e20e7b9976ada070f6035016ddfaaa7e73207c08277e75ee4",
}
DISABLE = "KYBER ML_KEM DILITHIUM ML_DSA SLH_DSA SPHINCS_A NEV NEV_AKE QIMEN_PIKE RESOLVED_ALPHA AIGIS_ENC_PLUS AIGIS_SIG_PLUS BENCH"
BASE = {"USE_SHAKE": "ON", "USE_SM3": "OFF", "ENABLE_AIGIS_ENC": "ON", "ENABLE_AIGIS_SIG": "ON",
        "AIGIS_ENC_MODES": "3", "AIGIS_SIG_MODES": "2",
        **{"ENABLE_" + name: "OFF" for name in DISABLE.split()}}
CAPTURE = '''    char at_capture[MAX_PATH];
    CLI_CHECK(GetTempFileNameA(".", "at1", 0, at_capture) != 0, "cannot create temporary file");
    capture = fopen(at_capture, "w+bD");'''


def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def execute(*args, quiet=False):
    args = list(map(str, args))
    command = subprocess.list2cmdline(args)
    result = subprocess.run(args, cwd=work, capture_output=True, timeout=240)
    raw = (result.stdout + result.stderr).decode("utf-8", "replace").replace(chr(13), "")
    with log.open("a", encoding="utf-8") as f:
        f.write(f"\n$ {command}\n{raw}\n[exit {result.returncode}]\n")
    if not quiet or result.returncode:
        print(raw.strip() if not result.returncode else raw[-2500:], flush=True)
    require(result.returncode == 0, command)
    return raw


def configure(name, tests):
    switches = dict(BASE, ENABLE_TEST=tests, ENABLE_KAT=tests)
    options = [f"-D{k}={v}" for k, v in switches.items()]
    if tests == "ON":
        options.extend([f"-DPython3_EXECUTABLE={Path(sys.executable).as_posix()}",
                        f"-DOPENSSL_ROOT_DIR={(kit / RC).as_posix()}", f"-DZLIB_LIBRARY={(kit / Z).as_posix()}/lib/libz.a",
                        f"-DZLIB_INCLUDE_DIR={(kit / Z).as_posix()}/include"])
    print("Building", name, flush=True)
    config = execute("cmake", "-S", "src", "-B", name, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
                     "-DCMAKE_SUPPRESS_REGENERATION=ON", *options, quiet=True)
    require("not used by the project" not in config and "Hash Component: SHAKE" in config, "CMake switches")
    dest = work / name
    cache = (dest / "CMakeCache.txt").read_text("utf-8")
    for key, value in switches.items():
        require(re.search(rf"^{key}:\w+={value}$", cache, re.M), f"unexpected {key}")
    rules = (dest / "build.ninja").read_text("utf-8")
    for mode in ("ENC_MODE=3", "SIG_MODE=2"):
        require(f"-DAIGIS_{mode} -DUSE_SHAKE" in rules and "-DUSE_SM3" not in rules, mode)
    if tests == "ON":
        require((kit / RC / "lib/libcrypto.lib").as_posix() in rules, "unexpected OpenSSL library")
    execute("cmake", "--build", name, "-j", "6", quiet=True)
    return dest


def build():
    for file, digest in LOCK.items():
        require(sha(kit / file) == digest, "dependency differs: " + str(file))
    verify()
    require(execute("gcc", "-dumpmachine").strip() == "x86_64-w64-mingw32", "compiler architecture")
    for tool in ("gcc", "cmake", "ninja", "git"):
        execute(tool, "--version")
    with tarfile.open(ARCHIVE) as archive:
        archive.extractall(work, filter="data")
    src = work / "src"
    (work / ("PQMagic-" + COMMIT)).rename(src)
    vectors = src / "test_vectors"
    sums = (vectors / "SHA256SUMS").read_text("ascii").splitlines()
    for file, digest in VECTORS.items():
        require(sha(vectors / file) == digest and f"{digest}  {file}" in sums, file)
    # Only the Windows CLI diagnostic capture changes. Build the library from pristine sources first.
    library = configure("library", "OFF")
    static = library / "libpqmagic_std.a"
    dll = library / "libpqmagic_std.dll"
    symbols = execute("nm", "-g", static, quiet=True)
    require(" T randombytes" in symbols and "drbg" not in symbols and "pqcli_" not in symbols, "RNG separation")
    execute(sys.executable, ROOT / "tests/kat_library.py", dll, vectors)
    shutil.copyfile(ROOT / "tests/native.c", work / "native.c")
    shutil.copyfile(kit / RC / "bin/libsodium.dll", work / "libsodium.dll")
    execute("gcc", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-Isrc/include",
            "-I" + str(kit / RC / "include"), "native.c", static, "libsodium.dll", "-ladvapi32", "-o", "native.exe")
    execute(work / "native.exe")
    cli = src / "tools/cli/main.c"
    require(sha(cli) == "b3a73cfae605b9c2c814f4e67024ee8fd7aff2e117606420dc49d18c89d7e122", "CLI mismatch")
    original = cli.read_bytes()
    old = b"    capture = tmpfile();"
    require(original.count(old) == 1, "CLI temporary file call")
    cli.write_bytes(original.replace(old, CAPTURE.encode("ascii")))
    check = configure("check", "ON")
    runner = check / "pqmagic_test.exe"
    listing = execute(runner, "--list")
    require([x.split() for x in listing.splitlines()[1:] if x and not x.startswith("common")] ==
            [["aigis-enc", "3"], ["aigis-sig", "2"]], "algorithm list")
    for kind in ("kat", "correctness"):
        report = execute(runner, "--kind", kind)
        for alg in ("aigis-enc", "aigis-sig"):
            require(re.search(rf"^{alg}\s+.*1/1.*PASS\s*$", report, re.M), f"{alg}: missing {kind}")
    result = execute("ctest", "--test-dir", "check", "--output-on-failure", "--no-tests=error", "-j", "3")
    require("100% tests passed, 0 tests failed out of 9" in result, "CTest count")
    for file in (static, dll, work / "native.exe", runner):
        shutil.copyfile(file, OUT / file.name)
    info = dict(pqmagic=COMMIT, git_tree=TREE, kit_sha256=KIT_HASH, host=platform.platform(), python=sys.version, vectors=VECTORS,
                dependencies={(k.relative_to(ROOT) if k.is_absolute() else k).as_posix(): v
                              for k, v in LOCK.items()}, flags=BASE, cli_patched_sha256=sha(cli),
                outputs={file.name: sha(OUT / file.name) for file in (static, dll, work / "native.exe", runner)},
                scripts={p.relative_to(ROOT).as_posix(): sha(p) for folder, pattern in
                         [("scripts", "*.py"), ("tests", "*.py"), ("tests", "*.c"), ("crates", "**/*.rs")]
                         for p in sorted((ROOT / folder).glob(pattern))})
    (OUT / "manifest.json").write_text(json.dumps(info, indent=2), encoding="utf-8")
    print("PASS P0 native dependencies (Rust workspace checked separately)")


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True, parents=True)
    log = OUT / "native.log"
    log.write_text(f"PQMagic {COMMIT}\n", encoding="utf-8")
    (OUT / "manifest.json").unlink(missing_ok=True)
    require(STAGE.is_absolute() and str(STAGE).isascii(), "AT_STAGE must be an absolute ASCII path")
    STAGE.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="at1-", dir=STAGE) as folder:
        work = Path(folder)
        require(sha(KIT) == KIT_HASH, "native build kit SHA-256 mismatch")
        kit = work / "kit"
        kit.mkdir()
        subprocess.run(["tar", "-xf", KIT, "-C", kit], check=True)
        # No dependency on global C toolchain directories or development suites.
        paths = [kit / GCC, kit / CMAKE, kit / RC / "bin", Path(sys.executable).parent,
                 Path(shutil.which("git")).parent, Path(os.environ["SystemRoot"]) / "System32"]
        os.environ["PATH"] = os.pathsep.join(map(str, paths))
        build()

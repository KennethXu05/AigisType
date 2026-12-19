"""Prepare a private, offline Windows C build kit from installed tools."""
import sys
from hashlib import file_digest
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

root = Path(__file__).resolve().parents[1]
dest = root / "build/packages/at1-native-win64.zip"
if len(sys.argv) != 5:
    raise SystemExit("usage: python scripts/pack_native.py MINGW_ROOT CMAKE_ROOT ZLIB_ROOT LIBRARY_ROOT")
dest.parent.mkdir(parents=True, exist_ok=True)
mg, cm, z, rc = map(Path, sys.argv[1:])
groups = {
    "mingw": (mg, ["bin/*.dll", "bin/gcc.exe", "bin/ninja.exe", "bin/ar.exe", "bin/as.exe",
                   "bin/ld.exe", "bin/nm.exe", "bin/ranlib.exe", "bin/windres.exe", "bin/objdump.exe",
                   "bin/dlltool.exe", "bin/strip.exe", "bin/gcc-ar.exe", "bin/gcc-ranlib.exe",
                   "include/**/*", "lib/gcc/**/*", "libexec/gcc/**/*", "x86_64-w64-mingw32/**/*"]),
    "cmake": (cm, ["bin/cmake.exe", "bin/ctest.exe", "bin/*.dll", "share/**/*"]),
    "zlib": (z, ["include/zlib.h", "include/zconf.h", "lib/libz.a"]),
    "library": (rc, ["bin/libsodium.dll", "bin/libcrypto-3-x64.dll", "lib/libcrypto.lib",
                      "include/openssl/**/*", "include/sodium.h", "include/sodium/**/*"]),
}
with ZipFile(dest, "x", compression=ZIP_DEFLATED, compresslevel=1) as archive:
    for name, (base, patterns) in groups.items():
        for p in sorted({p for pat in patterns for p in base.glob(pat) if p.is_file()}):
            rel = p.relative_to(base)
            if "c++" in rel.parts or p.name in {"cc1plus.exe", "f951.exe", "lto1.exe"}:
                continue
            archive.write(p, (Path(name) / rel).as_posix())
    archive.write(mg / "lib/libgcc_s.a", "mingw/lib/libgcc_s.a")
with dest.open("rb") as f:
    print(dest.name, dest.stat().st_size, file_digest(f, "sha256").hexdigest())

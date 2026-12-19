"""Check Darwin metadata or compile AT2 objects and static archives on Windows."""
import argparse
import subprocess
import tarfile

from p0 import ROOT, require, sha
from rust_env import TOOLS, VERSION, prepare

STD = {
    "aarch64-apple-darwin": "8095a1b29a4ea8cc9233515a47aacc7708c2ff79a5b9b914242ce4dff1627b84",
    "x86_64-apple-darwin": "c3e882195d02fc6af0444a67e2929431f041d867ca1018a853acb61052108c4c",
}


def check(target, env, native=None):
    package = f"rust-std-{VERSION}-{target}"
    archive = ROOT / "third_party" / f"{package}.tar.xz"
    require(sha(archive) == STD[target], "rust-std SHA-256 mismatch")
    out = ROOT / "build/p4/check" / target
    out.mkdir(parents=True, exist_ok=True)
    with tarfile.open(archive) as source:
        source.extractall(out, filter="data")
    sysroot = out / package / ("rust-std-" + target)

    def compile(crate, features, deps, binary=None, test=False):
        folder = ROOT / "crates" / crate
        name = (binary or crate).replace("-", "_")
        src = folder / "src" / (f"bin/{binary}.rs" if binary else "lib.rs")
        args = [TOOLS / "bin/rustc.exe", "--edition=2021", "-Dwarnings", "--target", target,
                "--sysroot", sysroot, "--crate-name", name, src,
                "-L", f"dependency={native or out}"]
        suffix = "rlib" if native else "rmeta"
        if native:
            args.extend(["-C", "codegen-units=1", "-C", "opt-level=2",
                         "-L", f"native={native}"])
            if test or binary:
                args.extend(["--emit=obj", "-o", native / (name + ("-tests.o" if test else ".o"))])
                if test:
                    args.append("--test")
            else:
                kind = "rlib,staticlib" if crate == "at-store" else "rlib"
                args.extend(["--emit=obj,link", "--crate-type", kind, "--out-dir", native])
        elif test:
            args.extend(["--emit=metadata", "--test", "-o", out / (name + "-tests.rmeta")])
        else:
            args.extend(["--emit=metadata", "--out-dir", out, "--crate-type", "bin" if binary else "lib"])
        for feature in features:
            args.extend(["--cfg", f'feature="{feature}"'])
        for dep in deps:
            args.extend(["--extern", f"{dep}={(native or out) / ('lib' + dep + '.' + suffix)}"])
        subprocess.run(args, check=True, env=dict(env, CARGO_MANIFEST_DIR=str(folder)))

    for crate, features, deps in [
        ("aigis-native", ["native", "storage"], []),
        ("at-platform", ["protection"], []),
        ("at-protocol", ["native", "persistence"], ["aigis_native"]),
        ("at-store", ["profiles"], ["aigis_native", "at_platform", "at_protocol"]),
    ]:
        compile(crate, features, deps)
        compile(crate, features, deps, test=True)
    compile("at-protocol", ["native"], ["at_protocol", "aigis_native"], "at-peer")
    compile("at-store", ["profiles"], ["at_store", "at_protocol", "aigis_native"], "at-profile")
    print("PASS rustc", "Mach-O objects" if native else "metadata only", target,
          "libraries, unit tests, at-peer, at-profile")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native", action="store_true", help="build both C libraries and Rust objects")
    args = parser.parse_args()
    environment = prepare()
    if args.native:
        import darwin_native
        darwin_native.llvm_tools()
        darwin_native.build()
    for triple in STD:
        folder = darwin_native.OUT / triple.split("-")[0] if args.native else None
        check(triple, environment, folder)
        if args.native:
            darwin_native.inspect(folder)

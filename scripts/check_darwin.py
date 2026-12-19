"""Type-check both Darwin targets on Windows. No C link, SDK or macOS execution."""
import subprocess
import tarfile

from p0 import ROOT, require, sha
from rust_env import TOOLS, VERSION, prepare

STD = {
    "aarch64-apple-darwin": "8095a1b29a4ea8cc9233515a47aacc7708c2ff79a5b9b914242ce4dff1627b84",
    "x86_64-apple-darwin": "c3e882195d02fc6af0444a67e2929431f041d867ca1018a853acb61052108c4c",
}


def check(target, env):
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
                "--sysroot", sysroot, "--emit=metadata", "--crate-name", name, src,
                "-L", f"dependency={out}"]
        if test:
            args.extend(["--test", "-o", out / (name + "-tests.rmeta")])
        else:
            args.extend(["--out-dir", out, "--crate-type", "bin" if binary else "lib"])
        for feature in features:
            args.extend(["--cfg", f'feature="{feature}"'])
        for dep in deps:
            args.extend(["--extern", f"{dep}={out / ('lib' + dep + '.rmeta')}"])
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
    print("PASS rustc metadata only:", target, "libraries, unit tests, at-peer, at-profile")


if __name__ == "__main__":
    environment = prepare()
    for triple in STD:
        check(triple, environment)

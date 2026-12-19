"""Reconstruct the complete Git tree from the locked GitHub tarball, without checkout."""
import hashlib
import tarfile
from pathlib import Path, PurePosixPath

COMMIT = "6e92df46f7fcc4332e5be53f44a0ef53e49c493b"
TREE = "52f6f0ef4aa8f275cddf2f97e3ae434de514bec9"
ARCHIVE = Path(__file__).resolve().parents[1] / f"third_party/pqmagic-{COMMIT[:12]}.tgz"


def git_object(kind, body):
    return hashlib.sha1(kind + b" " + str(len(body)).encode() + b"\0" + body).digest()


def git_tree(entries):
    items = []
    for name, value in entries.items():
        if isinstance(value, dict):
            if not value:
                continue
            mode, digest = b"40000", git_tree(value)
        else:
            mode, digest = value
        key = name + (b"/" if mode == b"40000" else b"")
        items.append((key, mode + b" " + name + b"\0" + digest))
    return git_object(b"tree", b"".join(item for _, item in sorted(items)))


def verify():
    tree = {}
    count = 0
    with tarfile.open(ARCHIVE, "r|gz") as archive:
        for member in archive:
            root, *parts = PurePosixPath(member.name).parts
            if root != "PQMagic-" + COMMIT or ".." in parts:
                raise ValueError("unexpected archive path")
            if member.isdir():
                continue
            if member.isfile():
                mode = b"100755" if member.mode & 0o111 else b"100644"
                data = archive.extractfile(member).read()
            elif member.issym():
                mode, data = b"120000", member.linkname.encode()
            else:
                raise ValueError("unsupported entry")
            node = tree
            for part in parts[:-1]:
                node = node.setdefault(part.encode(), {})
            name = parts[-1].encode()
            if name in node:
                raise ValueError("duplicate file")
            node[name] = mode, git_object(b"blob", data)
            count += 1
    digest = git_tree(tree).hex()
    if digest != TREE:
        raise ValueError(f"unexpected Git tree {digest}")
    print(f"PASS PQMagic {COMMIT} tree {digest} ({count} files)")


if __name__ == "__main__":
    verify()

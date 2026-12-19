"""Generate the original AigisType tray and Windows resource icon."""
import struct
from pathlib import Path
import zlib


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def icon(size):
    rows = bytearray()
    for y in range(size):
        rows.append(0)
        for x in range(size):
            px, py = (x + .5) / size, (y + .5) / size
            rounded = max(.17 - px, px - .83, 0) ** 2 + max(.17 - py, py - .83, 0) ** 2 < .155 ** 2
            stroke = abs(abs(px - .5) - .49 * (py - .25)) < .044 and .25 <= py <= .74
            bar = abs(px - .5) < .115 and .54 < py < .602
            if rounded and (stroke or bar):
                rows.extend((235, 247, 243, 255))
            elif rounded:
                rows.extend((16, 71, 62, 255))
            else:
                rows.extend((0, 0, 0, 0))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    sizes = (16, 32, 48, 64, 128)
    frames = [icon(size) for size in sizes]
    offset = 6 + 16 * len(sizes)
    directory = bytearray(struct.pack("<HHH", 0, 1, len(sizes)))
    for size, data in zip(sizes, frames):
        directory.extend(struct.pack("<BBBBHHII", size, size, 0, 0, 1, 32, len(data), offset))
        offset += len(data)
    folder = Path(__file__).resolve().parents[1] / "crates/at-desktop/icons"
    folder.mkdir(exist_ok=True)
    (folder / "icon.ico").write_bytes(directory + b"".join(frames))
    (folder / "icon.png").write_bytes(frames[-1])

"""Generate deterministic VoiceClip app icons without external image dependencies."""
from pathlib import Path
import struct
import zlib

ROOT = Path(__file__).resolve().parents[1] / "src-tauri" / "icons"
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
def png(size):
    pixels = bytearray()
    for y in range(size):
        pixels.append(0)
        for x in range(size):
            nx, ny = x / size, y / size
            left = .23 + (ny - .25) * .46
            right = .77 - (ny - .25) * .46
            mark = .24 < ny < .78 and (abs(nx - left) < .045 or abs(nx - right) < .045)
            pixels.extend((100, 223, 206, 255) if mark else (12, 20, 35, 255))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(bytes(pixels))) + chunk(b"IEND", b"")
def main():
    ROOT.mkdir(parents=True, exist_ok=True)
    for size, name in [(32, "32x32.png"), (128, "128x128.png"), (256, "128x128@2x.png")]:
        (ROOT / name).write_bytes(png(size))
    image = png(256)
    (ROOT / "icon.ico").write_bytes(struct.pack("<HHH", 0, 1, 1) + struct.pack("<BBBBHHII", 0, 0, 0, 0, 1, 32, len(image), 22) + image)
if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Build the package icons from facterm's logo (assets/icon.png, 1024 px):
icon.icns (macOS) and icon.ico (Windows), plus icon-256.png for Linux.
macOS only (uses sips and iconutil); the outputs are committed."""
import os, struct, subprocess, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, "icon.png")

def resized(size, out):
    subprocess.run(["sips", "-z", str(size), str(size), SRC, "--out", out], check=True, capture_output=True)
    return open(out, "rb").read()

def main():
    with tempfile.TemporaryDirectory() as t:
        pngs = {s: resized(s, os.path.join(t, f"{s}.png")) for s in [16, 32, 48, 64, 128, 256, 512, 1024]}
        open(os.path.join(HERE, "icon-256.png"), "wb").write(pngs[256])
        sizes = [16, 32, 48, 64, 128, 256]
        offset = 6 + 16 * len(sizes)
        entries, data = b"", b""
        for s in sizes:
            entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(pngs[s]), offset + len(data))
            data += pngs[s]
        open(os.path.join(HERE, "icon.ico"), "wb").write(struct.pack("<HHH", 0, 1, len(sizes)) + entries + data)
        iconset = os.path.join(t, "icon.iconset")
        os.mkdir(iconset)
        for s in [16, 32, 128, 256, 512]:
            open(os.path.join(iconset, f"icon_{s}x{s}.png"), "wb").write(pngs[s])
            open(os.path.join(iconset, f"icon_{s}x{s}@2x.png"), "wb").write(pngs[s * 2])
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(HERE, "icon.icns")], check=True)

if __name__ == "__main__":
    main()

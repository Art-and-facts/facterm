#!/usr/bin/env python3
"""Build the app icons from facterm's logo, assets/icon.svg:
icon.png (1024 px, full-bleed), icon-256.png (Linux and the window icon),
icon.ico (Windows), and icon-macos-512.png (Apple's icon grid, the macOS window
icon) with icon.icns (macOS). macOS 14+ only (uses swift, sips and iconutil); the
outputs are committed."""
import os, struct, subprocess, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SVG = os.path.join(HERE, "icon.svg")
SQUARE = os.path.join(HERE, "icon.png")

def render(style, out):
    subprocess.run(["swift", os.path.join(HERE, "svg_to_png.swift"), SVG, out, style], check=True)

def resized(src, size, out):
    subprocess.run(["sips", "-z", str(size), str(size), src, "--out", out], check=True, capture_output=True)
    return open(out, "rb").read()

def main():
    render("square", SQUARE)
    with tempfile.TemporaryDirectory() as t:
        MACOS = os.path.join(t, "macos.png")
        render("macos", MACOS)
        sq = {s: resized(SQUARE, s, os.path.join(t, f"sq{s}.png")) for s in [16, 32, 48, 64, 128, 256]}
        open(os.path.join(HERE, "icon-256.png"), "wb").write(sq[256])
        sizes = [16, 32, 48, 64, 128, 256]
        offset = 6 + 16 * len(sizes)
        entries, data = b"", b""
        for s in sizes:
            entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(sq[s]), offset + len(data))
            data += sq[s]
        open(os.path.join(HERE, "icon.ico"), "wb").write(struct.pack("<HHH", 0, 1, len(sizes)) + entries + data)
        mac = {s: resized(MACOS, s, os.path.join(t, f"mac{s}.png")) for s in [16, 32, 64, 128, 256, 512, 1024]}
        open(os.path.join(HERE, "icon-macos-512.png"), "wb").write(mac[512])
        iconset = os.path.join(t, "icon.iconset")
        os.mkdir(iconset)
        for s in [16, 32, 128, 256, 512]:
            open(os.path.join(iconset, f"icon_{s}x{s}.png"), "wb").write(mac[s])
            open(os.path.join(iconset, f"icon_{s}x{s}@2x.png"), "wb").write(mac[s * 2])
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(HERE, "icon.icns")], check=True)

if __name__ == "__main__":
    main()

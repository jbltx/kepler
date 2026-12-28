"""Makes the pictures inside a GLB at most 1024 pixels wide, for a smaller web page.

    python3 shrink.py <in.glb> <out.glb>

Needs ImageMagick's `magick`. A PNG stays PNG, because JPEG blocks show in a normal map, and a
JPEG stays JPEG at quality 90. Everything else in the file stays as it was.
"""

import json
import struct
import subprocess
import sys

SIDE = 1024


def smaller(data: bytes, mime: str) -> bytes:
    kind = "png" if mime == "image/png" else "jpg"
    extra = [] if kind == "png" else ["-quality", "90"]
    resize = ["-resize", f"{SIDE}x{SIDE}>", "-strip", *extra]
    done = subprocess.run(
        ["magick", f"{kind}:-", *resize, f"{kind}:-"], input=data, capture_output=True, check=True
    )
    return done.stdout


def chunks(glb: bytes):
    magic, version, _ = struct.unpack_from("<III", glb, 0)
    assert magic == 0x46546C67 and version == 2, "a GLB of glTF 2"
    at, found = 12, {}
    while at < len(glb):
        length, kind = struct.unpack_from("<II", glb, at)
        found[kind] = glb[at + 8 : at + 8 + length]
        at += 8 + length
    return json.loads(found[0x4E4F534A]), found.get(0x004E4942, b"")


def pad(data: bytes, byte: bytes) -> bytes:
    return data + byte * (-len(data) % 4)


def main(source: str, target: str) -> None:
    root, bin_chunk = chunks(open(source, "rb").read())
    pictures = {image["bufferView"]: image["mimeType"] for image in root.get("images", [])}
    out = b""
    for i, view in enumerate(root["bufferViews"]):
        start = view.get("byteOffset", 0)
        data = bin_chunk[start : start + view["byteLength"]]
        if i in pictures:
            data = smaller(data, pictures[i])
        out = pad(out, b"\0")
        view["byteOffset"], view["byteLength"] = len(out), len(data)
        out += data
    out = pad(out, b"\0")
    root["buffers"] = [{"byteLength": len(out)}]
    text = pad(json.dumps(root, separators=(",", ":")).encode(), b" ")
    total = 12 + 8 + len(text) + 8 + len(out)
    with open(target, "wb") as file:
        file.write(struct.pack("<III", 0x46546C67, 2, total))
        file.write(struct.pack("<II", len(text), 0x4E4F534A) + text)
        file.write(struct.pack("<II", len(out), 0x004E4942) + out)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])

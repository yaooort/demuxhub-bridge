"""Check the actual installed executables, including frpc, even on emulation-capable hosts."""
import argparse
from pathlib import Path


def architecture(path):
    with path.open("rb") as binary:
        header = binary.read(64)
        if header[:6] == b"\x7fELF\x02\x01":  # ELF64, little endian
            machine = int.from_bytes(header[18:20], "little")
            return {62: "x64", 183: "arm64"}.get(machine)
        if header[:2] == b"MZ":
            binary.seek(int.from_bytes(header[60:64], "little"))
            if binary.read(4) == b"PE\0\0":
                machine = int.from_bytes(binary.read(2), "little")
                return {0x8664: "x64", 0xAA64: "arm64"}.get(machine)
    return None


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("arch", choices=("arm64", "x64"))
    parser.add_argument("paths", type=Path, nargs="+")
    args = parser.parse_args()
    for path in args.paths:
        actual = architecture(path)
        if actual != args.arch:
            raise SystemExit(f"{path}: expected {args.arch}, got {actual or 'unknown'}")
        print(f"{path.name}: native {actual}")

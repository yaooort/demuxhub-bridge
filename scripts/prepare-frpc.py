"""Fetch only frpc from the pinned upstream release. No downloaded code runs here."""
import argparse
import concurrent.futures
import hashlib
import io
import os
from pathlib import Path
import subprocess
import tarfile
import zipfile

VERSION = "0.61.1"
# https://github.com/fatedier/frp/releases/download/v0.61.1/frp_sha256_checksums.txt
ASSETS = {
    "x86_64-apple-darwin": ("darwin_amd64", "403a0ee5e92f083a863d984b7af1e9d70ba2aaa28e87f42f1fe085adf76b8491"),
    "aarch64-apple-darwin": ("darwin_arm64", "3e65f13a17a284bd6013e6bb6856bc2720074cea6094cc446c1f4c3932154c2d"),
    "x86_64-unknown-linux-gnu": ("linux_amd64", "bff260b68ca7b1461182a46c4f34e9709ba32764eed30a15dd94ac97f50a2c40"),
    "aarch64-unknown-linux-gnu": ("linux_arm64", "af6366f2b43920ebfe6235dba6060770399ed1fb18601e5818552bd46a7621f8"),
    "aarch64-pc-windows-msvc": ("windows_arm64", "099914b6f66b1d983a9402e3a9a116bccc683c877f6dbfbbb5c0f171b584675f"),
    "x86_64-pc-windows-msvc": ("windows_amd64", "e0094cd0baf03d5ff9ce9739199406871ad8788cf51e766f00ad3a9e7a836f3a"),
}
OUT = Path(__file__).resolve().parents[1] / "src-tauri" / "binaries"
UNIVERSAL = "universal-apple-darwin"


def prepare(target):
    os_arch, digest = ASSETS[target]
    windows = os_arch.startswith("windows_")
    prefix = f"frp_{VERSION}_{os_arch}"
    archive = prefix + (".zip" if windows else ".tar.gz")
    url = f"https://github.com/fatedier/frp/releases/download/v{VERSION}/{archive}"
    curl = "curl.exe" if os.name == "nt" else "curl"
    raw = subprocess.check_output([curl, "-q", "--fail", "--silent", "--show-error", "--location",
                                   "--proto", "=https", "--retry", "3", "--max-time", "180", url])
    if hashlib.sha256(raw).hexdigest() != digest:
        raise RuntimeError(f"SHA-256 mismatch for {archive}")
    if windows:
        with zipfile.ZipFile(io.BytesIO(raw)) as bundle:
            payload = bundle.read(f"{prefix}/frpc.exe")
    else:
        with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as bundle:
            payload = bundle.extractfile(f"{prefix}/frpc").read()
    dest = OUT / (f"demuxhub-frpc-{target}" + (".exe" if windows else ""))
    dest.write_bytes(payload)
    dest.chmod(0o755)
    print(f"Verified {archive} -> {dest.name}")
    return dest


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("target", nargs="?", choices=[*ASSETS, UNIVERSAL])
    target = parser.parse_args().target
    if not target:
        target = next(l.split()[1] for l in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
                      if l.startswith("host:"))
    OUT.mkdir(parents=True, exist_ok=True)
    if target == UNIVERSAL:
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            parts = list(pool.map(prepare, ("x86_64-apple-darwin", "aarch64-apple-darwin")))
        out = OUT / f"demuxhub-frpc-{UNIVERSAL}"
        subprocess.run(["lipo", "-create", *parts, "-output", out], check=True)
        subprocess.run(["lipo", out, "-verify_arch", "arm64", "x86_64"], check=True)
        out.chmod(0o755)
    else:
        prepare(target)

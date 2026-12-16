"""Sign the universal app and use the Xcode developer account to submit or export it."""
import argparse
import datetime
import hashlib
import os
from pathlib import Path
import plistlib
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
build = root / "src-tauri/target/universal-apple-darwin/release/bundle/macos"
name = "DemuxHUB Bridge.app"
app = build / name
info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
version = info["CFBundleShortVersionString"]
output = root / "artifacts" / f"macOS-{version}"
archive = output / f"DemuxHUB-Bridge-{version}.xcarchive"
options = output / "ExportOptions.plist"
binaries = ("demuxhub-frpc", info["CFBundleExecutable"])


def run(*args):
    subprocess.run(args, check=True)


def verify(bundle):
    run("codesign", "--verify", "--strict", "--all-architectures", "--deep", bundle)
    for executable in binaries:
        run("lipo", bundle / "Contents/MacOS" / executable, "-verify_arch", "x86_64", "arm64")
    run(bundle / "Contents/MacOS" / binaries[1], "--check-install")


def submit():
    team = os.environ["APPLE_TEAM_ID"]
    identity = os.environ["APPLE_SIGNING_IDENTITY"]
    if not identity.startswith("Developer ID Application: ") or not identity.endswith(f"({team})"):
        raise SystemExit("Expected a matching Developer ID Application identity and team.")
    apps = archive / "Products/Applications"
    apps.mkdir(parents=True, exist_ok=False)
    signed = apps / name
    run("ditto", app, signed)
    for target in (signed / "Contents/MacOS/demuxhub-frpc", signed):
        run("codesign", "--force", "--sign", identity, "--timestamp", "--options", "runtime", target)
    verify(signed)
    props = {k: info[k] for k in ["CFBundleIdentifier", "CFBundleShortVersionString", "CFBundleVersion"]}
    props.update(ApplicationPath=f"Applications/{name}", SigningIdentity=identity, Team=team)
    (archive / "Info.plist").write_bytes(plistlib.dumps(dict(
        ArchiveVersion=2, CreationDate=datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None),
        Name="DemuxHUB Bridge", SchemeName="DemuxHUB Bridge", ApplicationProperties=props)))
    options.write_bytes(plistlib.dumps(dict(
        method="developer-id", destination="upload", signingStyle="manual", signingCertificate=identity,
        teamID=team, manageAppVersionAndBuildNumber=False, stripSwiftSymbols=False)))
    run("xcodebuild", "-exportArchive", "-archivePath", archive, "-exportOptionsPlist", options,
        "-exportPath", output / "submission")


def export():
    dest = output / "notarized"
    if not (dest / name).is_dir():
        run("xcodebuild", "-exportNotarizedApp", "-archivePath", archive, "-exportPath", dest)
    signed = dest / name
    verify(signed)
    run("xcrun", "stapler", "validate", signed)
    run("xcrun", "syspolicy_check", "distribution", signed)
    image = output / f"DemuxHUB-Bridge-{version}-macOS-universal.dmg"
    with tempfile.TemporaryDirectory(dir=output) as tmp:
        staging = Path(tmp)
        run("ditto", signed, staging / name)
        (staging / "Applications").symlink_to("/Applications")
        run("hdiutil", "create", "-volname", "DemuxHUB Bridge", "-srcfolder", staging,
            "-fs", "HFS+", "-format", "UDZO", image)
    run("hdiutil", "verify", image)
    with tempfile.TemporaryDirectory() as mount:
        run("hdiutil", "attach", "-nobrowse", "-noautoopen", "-readonly", "-mountpoint", mount, image)
        try:
            mounted = Path(mount) / name
            verify(mounted)
            run("xcrun", "stapler", "validate", mounted)
            run("xcrun", "syspolicy_check", "distribution", mounted)
        finally:
            run("hdiutil", "detach", mount)
    print(hashlib.sha256(image.read_bytes()).hexdigest(), image.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=("submit", "export"))
    if parser.parse_args().action == "submit":
        submit()
    else:
        export()

<div align="center">
  <img src="docs/logo.svg" alt="DemuxHUB" width="68" />
  <h1>DemuxHUB Bridge</h1>
  <p><strong>Connect a local model server to your own DemuxHUB API endpoint.</strong></p>
  <p><a href="https://yaooort.github.io/demuxhub-bridge/?lang=en"><strong>Download the desktop app</strong></a> · <a href="https://github.com/yaooort/demuxhub-bridge/releases/tag/v0.2.0">v0.2.0 release notes</a> · <a href="https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/SHA256SUMS.txt">SHA-256</a> · <a href="README.md">简体中文</a></p>
  <img src="docs/bridge.svg" width="460" alt="Local model connected to DemuxHUB" />
</div>

DemuxHUB Bridge is a tray app that discovers local model servers, reports the available models to DemuxHUB and handles incoming requests over QUIC or WSS. Inference runs on your computer. Requests and responses travel through DemuxHUB. Your computer does not need a public IP address.

## Downloads

| Platform | Installer | Installation |
| --- | --- | --- |
| macOS 12+ · Intel or Apple Silicon | [Universal DMG](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-macOS-universal.dmg) | Drag the app to Applications. The app inside the image is Developer ID signed and notarized by Apple. |
| Windows 10 / 11 · x64 | [EXE installer](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Windows-x64-setup.exe) | Run the installer. Windows may report an unknown publisher because the package is unsigned. |
| Windows 11 · ARM64 | [ARM64 EXE](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Windows-arm64-setup.exe) | The unsigned x86 NSIS installer installs a native ARM64 client and ARM64 frpc. |
| Linux desktop · x86_64 | [DEB](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-amd64.deb) · [AppImage](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-x86_64.AppImage) | Install the DEB on Debian or Ubuntu, or give the AppImage execute permission and run it. |
| Linux desktop · ARM64 | [ARM64 DEB](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-arm64.deb) · [ARM64 AppImage](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-aarch64.AppImage) | Choose the DEB on an [NVIDIA DGX Spark](https://docs.nvidia.com/dgx/dgx-spark-porting-guide/latest/dgx-spark-porting-guide.pdf#page=8) with an Ubuntu desktop. |

**Choosing an architecture.** On Windows, look for System type in Settings → System → About. On Linux, run `uname -m`. Choose ARM64 for `aarch64` or `arm64`, and x64 for `x86_64` or `amd64`. Check the CPU type even if you have an NVIDIA GPU.

On Ubuntu or Debian, install the DEB for your system from your downloads folder.

```bash
sudo apt install "./DemuxHUB-Bridge-0.2.0-Linux-$(dpkg --print-architecture).deb"
```

Compare the SHA-256 digest of your download with [SHA256SUMS.txt](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/SHA256SUMS.txt). Linux builds use Ubuntu 22.04. The DEB requires WebKitGTK 4.1, GTK 3 and Ayatana AppIndicator. All packages include frpc. Install your own inference engine and models separately.

## First connection

The desktop interface is in Simplified Chinese.

1. Start an OpenAI-compatible model server such as oMLX, Ollama or LM Studio. Under **本机模型** (Local models), scan for your service or enter its host, port and optional local key.
2. New nodes allow other authorized users to send requests by default. For private use, turn off public access in the [console](https://api.demuxhub.com/local-llm) before connecting. An existing configuration may reconnect on launch.
3. Create a **user Access Token** under Security & Access. Enter it under **账号与节点** (Account & node). The default service URL is `https://api.demuxhub.com`. Click **上线** (Go online) to retrieve or create your node.
4. Copy the API base URL, which looks like `https://api.demuxhub.com/u/<suffix>/v1`. Configure the caller with a **DemuxHUB API key**. Use the following command with the variables set in your environment.

```bash
curl --fail --show-error "$DEMUXHUB_BASE_URL/models" \
  -H "Authorization: Bearer $DEMUXHUB_API_KEY"
```

## Operation and privacy

- If UDP is restricted or the server has FRP disabled, switch from QUIC to WSS and connect again. Reconnection limits and optional protocol switching are available in the connection settings.
- Closing the window keeps the client running. On Linux the window minimizes so you can recover it without a tray. Click **下线** to disconnect or quit from the tray.
- The account token manages the node, the bridge token establishes the tunnel and the optional local API key authenticates requests to the model. They are stored as plain text in the user's `demuxhub-bridge/config.json`. Keep that file private and out of support tickets.

## Build

Install the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/), stable Rust, Node.js 22, Python 3.9+ and curl. On Windows use `python` if appropriate.

```sh
npm ci
python3 scripts/prepare-frpc.py
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm run tauri dev
```

The preparation script checks the pinned SHA-256 of the appropriate [frp 0.61.1 archive](https://github.com/fatedier/frp/releases/tag/v0.61.1) and extracts just the client. The script selects a client matching the Rust host by default. On ARM64, verify that `rustc -vV` reports a host starting with `aarch64-`. For native x64 or ARM64 builds, use `npm run tauri -- build --bundles nsis -- --locked` on Windows or `npm run tauri -- build --bundles deb,appimage -- --locked` on Linux.

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
python3 scripts/prepare-frpc.py universal-apple-darwin
npm run tauri -- build --target universal-apple-darwin --bundles app --no-sign -- --locked
```

Mac maintainers can set `APPLE_TEAM_ID` and `APPLE_SIGNING_IDENTITY` locally, then run `python3 scripts/sign-macos.py submit` to sign and submit the app to Apple. After approval, run `python3 scripts/sign-macos.py export` to create and validate the disk image. The [Windows and Linux workflow](.github/workflows/desktop.yml) runs the Rust tests and checks the installed client and frpc architecture on x64 and ARM64. Run the installed executable with `--check-install` to verify the bundled frpc offline.

## Attribution

This standalone release builds on DemuxHUB Bridge 0.1.11 and adds cross-platform packaging, process handling, access visibility guidance and the download site. The server is maintained separately. See the original [AGPL v3 license](LICENSE), [NOTICE](NOTICE), [third-party notices](THIRD-PARTY-LICENSES.md) and the [Apache 2.0 license for frpc](licenses/frp-LICENSE).

[Frontend design and development by New API contributors.](https://github.com/QuantumNous/new-api)

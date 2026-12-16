<div align="center">
  <img src="docs/logo.svg" width="68" alt="DemuxHUB" />
  <h1>DemuxHUB Bridge</h1>
  <p><strong>把本地模型接到自己的 DemuxHUB API 地址。</strong></p>
  <p><a href="https://yaooort.github.io/demuxhub-bridge/"><strong>下载桌面客户端</strong></a> · <a href="https://github.com/yaooort/demuxhub-bridge/releases/tag/v0.2.0">v0.2.0 版本说明</a> · <a href="https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/SHA256SUMS.txt">SHA-256</a> · <a href="README.en.md">English</a></p>
  <img src="docs/bridge.svg" width="460" alt="本机模型通过隧道连接 DemuxHUB" />
</div>

DemuxHUB Bridge 是一个托盘客户端。它发现本机运行的模型服务，向 DemuxHUB 同步模型列表，再通过 QUIC 或 WSS 接收请求。模型推理在你的电脑上完成，请求和响应经过 DemuxHUB。电脑无需公网 IP。

## 下载与安装

| 系统 | 安装包 | 安装方式 |
| --- | --- | --- |
| macOS 12+ · Apple Silicon / Intel | [通用 DMG](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-macOS-universal.dmg) | 把应用拖到「应用程序」。镜像内的应用已通过 Developer ID 签名和 Apple 公证。 |
| Windows 10 / 11 · x64 | [EXE 安装程序](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Windows-x64-setup.exe) | 运行安装向导。当前版本无 Windows 代码签名，系统可能提示未知发布者。 |
| Windows 11 · ARM64 | [ARM64 EXE](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Windows-arm64-setup.exe) | 安装向导为未签名的 x86 NSIS 程序。安装后的客户端和 frpc 均为原生 ARM64。 |
| Linux 桌面 · x86_64 | [DEB](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-amd64.deb) · [AppImage](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-x86_64.AppImage) | Debian / Ubuntu 可用 DEB。使用 AppImage 时先赋予执行权限。 |
| Linux 桌面 · ARM64 | [ARM64 DEB](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-arm64.deb) · [ARM64 AppImage](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/DemuxHUB-Bridge-0.2.0-Linux-aarch64.AppImage) | 使用 Ubuntu 桌面的 [NVIDIA DGX Spark](https://docs.nvidia.com/dgx/dgx-spark-porting-guide/latest/dgx-spark-porting-guide.pdf#page=8) 建议选 DEB。 |

**选择架构时，请查看 CPU 类型。** Windows 在「设置 → 系统 → 系统信息」中查看「系统类型」。Linux 运行 `uname -m`，`aarch64` 或 `arm64` 对应 ARM64，`x86_64` 或 `amd64` 对应 x64。显卡型号不能用来判断 CPU 架构。

各安装包均内置对应平台的 frpc。客户端不包含模型文件或推理引擎。

<details>
<summary>Linux 安装命令与文件校验</summary>

Linux 版需要图形桌面，在 Ubuntu 22.04 上构建。DEB 依赖 WebKitGTK 4.1、GTK 3 和 Ayatana AppIndicator。可在下载目录中按系统架构安装对应的 DEB。

```bash
sudo apt install "./DemuxHUB-Bridge-0.2.0-Linux-$(dpkg --print-architecture).deb"
```

选择 AppImage 时，按架构选用以下一组命令。

```bash
# ARM64
chmod +x DemuxHUB-Bridge-0.2.0-Linux-aarch64.AppImage
./DemuxHUB-Bridge-0.2.0-Linux-aarch64.AppImage

# x64
chmod +x DemuxHUB-Bridge-0.2.0-Linux-x86_64.AppImage
./DemuxHUB-Bridge-0.2.0-Linux-x86_64.AppImage
```

将下载文件的 SHA-256 与 [SHA256SUMS.txt](https://github.com/yaooort/demuxhub-bridge/releases/download/v0.2.0/SHA256SUMS.txt) 对照。macOS 可用 `shasum -a 256`，Linux 可用 `sha256sum`，Windows PowerShell 可用 `Get-FileHash -Algorithm SHA256`，在命令末尾加上文件名。

</details>

## 第一次连接

1. **启动本机模型服务。** 在 oMLX、Ollama、LM Studio 等软件中启动兼容 OpenAI API 的服务。在 Bridge 的「本机模型」里扫描，或填写服务地址和端口。若本机服务要求认证，再填写本机 API Key。
2. **设置访问范围。** 新节点默认允许其他获授权的用户调用。若仅供自己使用，请先在[本地大模型控制台](https://api.demuxhub.com/local-llm)关闭公开访问。
3. **关联账号。** 在控制台「安全与访问」生成用户 Access Token，粘贴到「账号与节点」。默认 API Base 为 `https://api.demuxhub.com`。点击「上线」会获取或创建节点，生成专属地址。
4. **调用模型。** 把 `https://api.demuxhub.com/u/<你的后缀>/v1` 填入调用端。调用方使用 DemuxHUB API Key。以下命令使用你设置的环境变量查询模型列表。

```bash
curl --fail --show-error "$DEMUXHUB_BASE_URL/models" \
  -H "Authorization: Bearer $DEMUXHUB_API_KEY"
```

## 连接和隐私

- 客户端默认尝试 QUIC。若服务器未启用 FRP 或网络限制 UDP，可切换到 WSS 再上线。重连次数和重连失败后切换协议可以在「连接设置」中调整。
- 关闭窗口后应用在后台运行。Linux 会最小化，方便没有托盘的桌面恢复窗口。停止服务请点击「下线」或从托盘退出。
- Access Token 用于管理节点，Bridge Token 用于建立隧道，本机 API Key 用于访问本机模型。它们以明文保存在用户配置目录的 `demuxhub-bridge/config.json` 中。请保护此文件，不要将其附在问题报告中。
- 已有旧版配置时，应用可能在启动后自动上线。升级前请确认节点访问范围。操作日志、延迟和收益统计可以在客户端内查看。

## 从源码构建

准备 [Tauri 系统依赖](https://v2.tauri.app/start/prerequisites/)、Rust stable、Node.js 22、Python 3.9+ 和 curl。以下命令在仓库根目录运行。Windows 上可将 `python3` 改为 `python`。

```sh
npm ci
python3 scripts/prepare-frpc.py
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm run tauri dev
```

准备脚本默认根据 Rust 的宿主架构下载 [frp 0.61.1](https://github.com/fatedier/frp/releases/tag/v0.61.1)，校验预置 SHA-256 后只提取客户端。在相应架构的原生环境构建，先用 `rustc -vV` 确认 ARM64 主机的 `host` 以 `aarch64-` 开头。结束开发进程后，根据当前系统选用以下构建命令。

| 平台 | 构建命令 |
| --- | --- |
| Windows x64 / ARM64 | `npm run tauri -- build --bundles nsis -- --locked` |
| Linux x86_64 / ARM64 | `npm run tauri -- build --bundles deb,appimage -- --locked` |
| macOS 通用版 | 见下方步骤 |

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
python3 scripts/prepare-frpc.py universal-apple-darwin
npm run tauri -- build --target universal-apple-darwin --bundles app --no-sign -- --locked
```

维护者可以在本机配置 `APPLE_TEAM_ID` 和 `APPLE_SIGNING_IDENTITY`，通过 `python3 scripts/sign-macos.py submit` 签名并提交 Apple 公证。公证通过后运行 `python3 scripts/sign-macos.py export` 生成并验证 DMG。签名材料不随源码分发。

[Windows 和 Linux 自动构建](.github/workflows/desktop.yml)在 x64 和 ARM64 环境中执行 Rust 测试，并检查安装后的客户端和 frpc 的二进制架构。已安装的应用可用 `--check-install` 验证内置 frpc，无需连接真实账号。下载站为 [docs](docs) 目录下的静态页面。

## 来源与许可

0.2.0 从 DemuxHUB 客户端 0.1.11 独立维护，新增桌面平台打包、进程管理、访问范围提示和下载页面。服务端由 DemuxHUB 单独维护。保留原项目的 [GNU AGPL v3](LICENSE)、[NOTICE](NOTICE) 和[第三方声明](THIRD-PARTY-LICENSES.md)。内置的 [frpc](https://github.com/fatedier/frp) 使用 [Apache 2.0](licenses/frp-LICENSE)。

[Frontend design and development by New API contributors.](https://github.com/QuantumNous/new-api)

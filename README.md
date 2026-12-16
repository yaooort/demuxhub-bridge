# DemuxHUB Bridge

让本机的模型服务通过 DemuxHUB 接收 API 请求。桌面端使用 Tauri 2、Rust 和 TypeScript，支持 macOS、Windows 及 Linux。客户端可选 FRP（QUIC）或 WSS，通过托盘管理连接、查看模型列表、诊断信息和调用统计。

## 使用

1. 在本机启动兼容 OpenAI API 的服务，例如 oMLX、Ollama 或 LM Studio。在「本机模型」里扫描或填写地址和端口。模型及推理引擎需要自行安装。
2. 在 DemuxHUB 控制台的「安全与访问」生成用户 Access Token，填入「账号与节点」。密钥保存在当前用户的本地配置文件中，请勿分享该文件。
3. 若只希望自己调用，先在控制台的「本地大模型」中关闭公开访问。新节点默认允许其他有权限的用户请求模型。
4. 点击「上线」后复制专属 API 地址。调用方使用平台 API Key，节点的 Access Token 仅用于管理。

## 源码构建

安装 [Tauri 开发依赖](https://v2.tauri.app/start/prerequisites/)、Rust stable、Node.js 22、Python 3.9+ 和 curl。以下命令在仓库根目录运行。

```sh
npm ci
python3 scripts/prepare-frpc.py
npm run tauri dev
```

Windows 可使用 `python`。准备脚本从 [frp v0.61.1](https://github.com/fatedier/frp/releases/tag/v0.61.1) 下载对应平台的客户端，核对预置 SHA-256 后仅提取 frpc。

## 来源与许可

此版本从 DemuxHUB 的桌面客户端 0.1.11 独立维护，新增跨平台打包、进程管理和下载页面。适用 [GNU AGPL v3](LICENSE) 和 [NOTICE](NOTICE) 中的附加条款。包含 [frp](https://github.com/fatedier/frp) 的 frpc 客户端，遵循 [Apache 2.0](licenses/frp-LICENSE)。

[Frontend design and development by New API contributors.](https://github.com/QuantumNous/new-api)

<div align="center">
  <img src="docs/banner.png" alt="Toku" width="100%" />
</div>

<div align="center">

![Rust](https://img.shields.io/badge/Rust-1.77%2B-000000?logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black)
![License](https://img.shields.io/badge/License-MIT-3DA639?logo=opensourceinitiative&logoColor=white)
[![CI](https://github.com/pokojovtemnote-rgb/toku/actions/workflows/ci.yml/badge.svg)](https://github.com/pokojovtemnote-rgb/toku/actions/workflows/ci.yml)

[![Download v0.3.0](https://img.shields.io/badge/Download-v0.3.0-5e6ad2?logo=github&logoColor=white)](https://github.com/pokojovtemnote-rgb/toku/releases/tag/v0.3.0)

**A local-first AI desktop app. Your models, your machine, your data.**

[English](README.md) · [Русский](README.ru.md)

</div>

Toku is a desktop AI studio: it runs GGUF models locally with zero-config hardware tuning, streams chat with visible reasoning, and gives the model agent tools for files, terminal, web and MCP — all without sending prompts or data to a cloud you did not choose.

## Why Toku

- **Zero-config hardware tuning.** Toku probes CPU, RAM and GPU (CUDA, Vulkan, Metal, ROCm), then picks the backend, context size, KV-cache type and quantization that actually fit your machine. For MoE models it offloads experts to system RAM, so a modest GPU can run a model far larger than its VRAM.
- **Small native core.** Rust + Tauri v2 using the OS WebView instead of a bundled Chromium. The result is a single lightweight binary with a fraction of the installer size and idle memory of an Electron app.
- **Agent tools that show their work.** File edits render inline diffs with one-click rollback, terminal commands and MCP calls wait for explicit approval, and web fetches are SSRF-checked against private address ranges.
- **Local GGUF and BYOK cloud.** Import models by file or folder, resume downloads with SHA-256 verification, or connect OpenAI- and Anthropic-compatible providers. Cloud API keys are stored in the OS keyring — never in the database, config files or logs.
- **MCP ready.** Attach stdio or HTTP MCP servers, allow-list the tools you trust, and approve each call before it runs.

- **Desktop workflow.** Two-column English and Russian settings, dark dialogs, a global shortcut with alternative presets, and a system tray.
- **Skills and MCP.** Use global or workspace SKILL.md instructions alongside approval-gated MCP tools.
- **Offline PDF.** Attach or drag a PDF into chat, preview locally extracted text, and confirm before sending it to a cloud provider.
- **Existing models.** Find local GGUF models in LM Studio, Ollama or a selected folder. External files are linked and are not deleted by Toku.
- **Web and inference.** Search images with a lightbox and SSRF checks. Windows GPU telemetry shows adapter usage, and the hybrid MoE planner can use up to 16K context. Stop generation and inspect saved tool cards.
- **Updates.** Optional background checks report stable GitHub Releases without installing them.
## Screenshots

| Chat with reasoning | Model Hub |
|---|---|
| ![Chat](docs/screenshots/01-chat.png) | ![Model Hub](docs/screenshots/02-model-hub.png) |

**Agent tools** — inline diffs with rollback and approval-gated terminal commands.

![Agent tools](docs/screenshots/04-agent-tools.png)

**Command palette (`Ctrl+K`)** — jump to chats, models, settings and workspace actions.

![Command palette](docs/screenshots/03-command-palette.png)

## Download

Grab the latest Windows build from [Releases](https://github.com/pokojovtemnote-rgb/toku/releases/tag/v0.3.0):

| Platform | Package |
|---|---|
| Windows 10/11 x64 | [Toku_0.3.0_x64-setup.exe](https://github.com/pokojovtemnote-rgb/toku/releases/download/v0.3.0/Toku_0.3.0_x64-setup.exe) — recommended installer |
| Windows 10/11 x64 | [Toku_0.3.0_x64_en-US.msi](https://github.com/pokojovtemnote-rgb/toku/releases/download/v0.3.0/Toku_0.3.0_x64_en-US.msi) — MSI for managed deployments |

Windows installers are published for this release. macOS and Linux source builds are checked in CI. On Windows, the installer is unsigned, so SmartScreen may show "Windows protected your PC" — click **More info → Run anyway**. The source is here if you prefer to build it yourself.

## Build from source

### Prerequisites

- **Windows 10/11 x64** — [Rust](https://rustup.rs) with the MSVC toolchain, [Node.js 22+](https://nodejs.org), and the WebView2 runtime (preinstalled on Windows 11).
- **macOS 12+** — Xcode Command Line Tools (`xcode-select --install`), Rust and Node.js.
- **Linux x64/arm64** — Rust, Node.js and the Tauri system libraries:

  ```bash
  sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
    libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
  ```

### Commands

```bash
npm install
npm run tauri dev     # development window with hot reload
npm run tauri build   # optimized release build and installer
```

Release artifacts are written to `src-tauri/target/release/` (binary) and `src-tauri/target/release/bundle/` (`.msi`, `.exe`/NSIS, `.dmg`, `.AppImage`, `.deb`).

On Windows, run npm commands through `npm.cmd` if PowerShell blocks `npm.ps1`.

## Security & Privacy

- **100% local by default.** Models, chats, settings and workspace files stay on disk. No usage telemetry or account. Optional update checks contact GitHub.
- **Secrets in the OS keyring.** Provider and Hugging Face tokens go to the platform credential store (Windows Credential Manager, macOS Keychain, Secret Service), not to SQLite.
- **Sandboxed workspace.** File tools are scoped to the folder you explicitly open; path traversal, symlink swaps and writes outside it are refused.
- **Explicit approvals.** Every terminal command and MCP tool call is shown before execution and must be approved; file edits can be rolled back.
- **SSRF protection.** Web fetches reject loopback, link-local and private IP ranges, and HTTP redirects are re-validated.

## License

MIT — see [LICENSE](LICENSE).

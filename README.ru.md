<div align="center">
  <img src="docs/banner.png" alt="Toku" width="100%" />
</div>

<div align="center">

![Rust](https://img.shields.io/badge/Rust-1.77%2B-000000?logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black)
![License](https://img.shields.io/badge/License-MIT-3DA639?logo=opensourceinitiative&logoColor=white)
[![CI](https://github.com/pokojovtemnote-rgb/toku/actions/workflows/ci.yml/badge.svg)](https://github.com/pokojovtemnote-rgb/toku/actions/workflows/ci.yml)

[![Скачать v0.2.1](https://img.shields.io/badge/%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-v0.2.1-5e6ad2?logo=github&logoColor=white)](https://github.com/pokojovtemnote-rgb/toku/releases/tag/v0.2.1)

**Локальный AI-десктоп. Ваши модели, ваша машина, ваши данные.**

[English](README.md) · [Русский](README.ru.md)

</div>

Toku — это десктопная AI-студия: запускает GGUF-модели локально с автоматической настройкой под железо, стримит чат с видимыми рассуждениями и даёт модели агентские инструменты для файлов, терминала, веба и MCP — без отправки промптов и данных в облако, которое вы не выбирали.

## Почему Toku

- **Автонастройка под железо.** Toku определяет CPU, RAM и GPU (CUDA, Vulkan, Metal, ROCm) и сам подбирает бэкенд, размер контекста, тип KV-кэша и квантование под вашу машину. Для MoE-моделей эксперты выгружаются в системную RAM, поэтому скромная видеокарта тянет модель намного больше своего объёма VRAM.
- **Компактное нативное ядро.** Rust + Tauri v2 используют системный WebView вместо встроенного Chromium: один лёгкий бинарник, установщик и потребление памяти в idle — в разы меньше, чем у Electron.
- **Агентские инструменты с прозрачностью.** Правки файлов показываются inline-diff'ом с откатом в один клик, команды терминала и вызовы MCP ждут явного подтверждения, а веб-запросы проверяются на SSRF и приватные диапазоны адресов.
- **Локальный GGUF и BYOK-облако.** Импортируйте модели файлом или папкой, докачивайте с проверкой SHA-256 или подключайте OpenAI- и Anthropic-совместимых провайдеров. Ключи облачных API хранятся в системном keyring — не в базе, конфигах и логах.
- **Готов к MCP.** Подключайте stdio- и HTTP-серверы MCP, добавляйте доверенные инструменты в allow-list и подтверждайте каждый вызов перед запуском.

## Скриншоты

| Чат с рассуждениями | Model Hub |
|---|---|
| ![Чат](docs/screenshots/ru/01-chat.png) | ![Model Hub](docs/screenshots/ru/02-model-hub.png) |

**Агентские инструменты** — inline-diff с откатом и подтверждение команд терминала.

![Агентские инструменты](docs/screenshots/ru/04-agent-tools.png)

**Палитра команд (`Ctrl+K`)** — быстрый переход к чатам, моделям, настройкам и действиям в workspace.

![Палитра команд](docs/screenshots/ru/03-command-palette.png)

## Скачать

Готовые сборки для Windows — в разделе [Releases](https://github.com/pokojovtemnote-rgb/toku/releases/tag/v0.2.1):

| Платформа | Пакет |
|---|---|
| Windows 10/11 x64 | [Toku_0.2.1_x64-setup.exe](https://github.com/pokojovtemnote-rgb/toku/releases/download/v0.2.1/Toku_0.2.1_x64-setup.exe) — рекомендуемый установщик |
| Windows 10/11 x64 | [Toku_0.2.1_x64_en-US.msi](https://github.com/pokojovtemnote-rgb/toku/releases/download/v0.2.1/Toku_0.2.1_x64_en-US.msi) — MSI для централизованной установки |

Сборок под macOS и Linux пока нет. Установщик для Windows не подписан, поэтому SmartScreen может показать «Windows защитила ваш компьютер» — нажмите **Подробнее → Выполнить в любом случае**. Если не доверяете готовым бинарникам, соберите приложение из исходников.

## Сборка из исходников

### Требования

- **Windows 10/11 x64** — [Rust](https://rustup.rs) с тулчейном MSVC, [Node.js 22+](https://nodejs.org) и runtime WebView2 (в Windows 11 уже установлен).
- **macOS 12+** — Xcode Command Line Tools (`xcode-select --install`), Rust и Node.js.
- **Linux x64/arm64** — Rust, Node.js и системные библиотеки Tauri:

  ```bash
  sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
    libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
  ```

### Команды

```bash
npm install
npm run tauri dev     # окно разработки с hot reload
npm run tauri build   # оптимизированная релизная сборка и установщик
```

Артефакты сборки: `src-tauri/target/release/` (бинарник) и `src-tauri/target/release/bundle/` (`.msi`, `.exe`/NSIS, `.dmg`, `.AppImage`, `.deb`).

В Windows запускайте npm-команды через `npm.cmd`, если PowerShell блокирует `npm.ps1`.

## Безопасность и приватность

- **100% локально по умолчанию.** Модели, чаты, настройки и файлы workspace остаются на диске. Никакой телеметрии, аккаунта и фоновой отправки данных.
- **Секреты в системном keyring.** Токены провайдеров и Hugging Face попадают в системное хранилище (Windows Credential Manager, macOS Keychain, Secret Service), а не в SQLite.
- **Изолированный workspace.** Файловые инструменты ограничены папкой, которую вы явно открыли; обход путей, подмена симлинков и запись наружу отклоняются.
- **Явные подтверждения.** Каждая команда терминала и каждый вызов MCP показываются до выполнения и требуют подтверждения; правки файлов можно откатить.
- **Защита от SSRF.** Веб-запросы отклоняют loopback, link-local и приватные диапазоны IP, а редиректы проверяются повторно.

## Лицензия

MIT — см. [LICENSE](LICENSE).

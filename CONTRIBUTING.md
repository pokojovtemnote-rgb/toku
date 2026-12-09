# Contributing

## Before you start

- Node.js 22+, Rust 1.77+, C++ Build Tools.
- On Windows use `npm.cmd` (PowerShell may block `npm.ps1`).
- Never commit keys, tokens or machine-specific paths.

## Rules

1. **Tests first** for the core: auto-tuner, GGUF parser, downloader, sandbox.
   Watch the test fail before the implementation exists — otherwise it proves
   nothing.
2. **Types are mandatory.** Rust passes `cargo clippy -- -D warnings`,
   TypeScript passes `npm run build` (which runs `tsc --noEmit`).
3. **IPC contracts change together with the frontend:** camelCase DTOs,
   `{ code, message, retryable }` errors, streams through `tauri::ipc::Channel`.
4. **Do not grow SQLite "for later".** A table ships together with the code
   that reads and writes it.
5. **UI** — animate only `transform` and `opacity`, respect
   `prefers-reduced-motion`, and check screens with screenshots.
6. **Commit before large scene or schema changes.** Use Conventional Commits:
   `feat:`, `fix:`, `docs:`, `test:`, `chore:`.

## Pre-PR checks

```bash
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

A PR describes what changed, how it was verified, and which risks remain.

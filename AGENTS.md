# Toku repository instructions

## Public repository

- Never commit or mention developer-specific local paths, specific hardware models, credentials, tokens, keys, or personal data in repository content, Git messages, issues, pull requests, logs, screenshots, or shared QA evidence. This includes this file. Use repository-relative paths, generic hardware descriptions, and synthetic fixtures.

## QA isolation

- For every live run, dev check, and Playwright run, set `TOKU_DATA_DIR` to a new temporary directory before starting the app, backend, or browser harness. Verify that child processes inherit it. Use a temporary WebView2 or browser profile for native or browser QA. Never open, read, modify, or migrate a real user profile during QA.
- Use isolated fixtures for workspace files, PDFs, models, and external services. A `TOKU_DATA_DIR` override also selects a separate system keyring service for that directory. Use synthetic credentials and keep real keyring entries out of QA.

## Localization and design

- Add every user-visible UI and error string to both English and Russian in the same change. The dictionaries are assembled by `src/i18n/en.ts` and `src/i18n/ru.ts`. Add matching entries to their existing domain modules under `src/i18n/` where appropriate. Map backend error codes to translated messages. Keep hardcoded Cyrillic out of frontend source outside `src/i18n/`; Rust may retain language detection and Russian agent instructions.
- Follow `docs/DESIGN.md` and reuse shared design tokens and components. Preserve the obsidian canvas `#09090B`, thin borders, and violet accent `#8B5CF6`. Use the app's dialog and confirmation components. Never use native `window.confirm` or `window.alert`. Respect `prefers-reduced-motion`.

## Required checks before every commit

1. From the repository root, run `npx tsc --noEmit` and `npm run build`. Check the emitted JavaScript chunks. Every minified JavaScript chunk must be at most 500,000 bytes before compression. The build runs the chunk check.
2. From `src-tauri/`, run `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`. Build the frontend first so Tauri has the current assets.
3. For UI changes, exercise the affected flow in Playwright. For agent changes, run the affected flow through the app and check the resulting state and side effects. For performance changes, take real before-and-after measurements under comparable conditions. Apply QA isolation to all these runs. Report what you ran, the observed result, and any unverified behavior.

## Git and releases

- Preserve Git history. Do not rewrite it or use `--force` or `--force-with-lease`.
- Change versions or create, move, or delete release tags only on explicit instruction.

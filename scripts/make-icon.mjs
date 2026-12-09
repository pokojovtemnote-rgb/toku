/**
 * Renders the Toku app icon from the companion vector.
 * Output: src-tauri/icons/icon-source.png at 1024×1024.
 * Then run `npx tauri icon src-tauri/icons/icon-source.png`.
 */
import { mkdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const target = resolve(root, "src-tauri/icons/icon-source.png");

const svg = `
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <rect width="1024" height="1024" fill="#09090B"/>
  <g transform="translate(218 240) scale(6)">
    <path d="M 50 8 C 80 8 99 22 99 48 C 99 74 82 92 50 92 C 18 92 1 74 1 48 C 1 22 20 8 50 8 Z" fill="#FAFAFA"/>
    <rect x="29" y="39" width="10" height="20" rx="5" fill="#09090B"/>
    <rect x="61" y="39" width="10" height="20" rx="5" fill="#09090B"/>
  </g>
  <circle cx="690" cy="390" r="26" fill="#8B5CF6"/>
</svg>`.trim();

mkdirSync(dirname(target), { recursive: true });

const browser = await chromium.launch({ channel: "msedge" });
const page = await browser.newPage({
  viewport: { width: 1024, height: 1024 },
  deviceScaleFactor: 1,
});
await page.setContent(
  `<html><body style="margin:0;background:#09090B;overflow:hidden">${svg}</body></html>`,
  { waitUntil: "load" },
);
await page.screenshot({ path: target, omitBackground: false });
await browser.close();
console.log(`icon source written to ${target}`);

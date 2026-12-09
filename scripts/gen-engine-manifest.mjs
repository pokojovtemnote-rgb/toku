// Generates src-tauri/engine-manifest.json from a pinned llama.cpp release.
// Usage: node scripts/gen-engine-manifest.mjs [tag]
// Network access is only needed when refreshing the pin.

import { writeFile } from "node:fs/promises";

const TAG = process.argv[2] ?? "b13077";
const REPO = "ggml-org/llama.cpp";
const OUT = new URL("../src-tauri/engine-manifest.json", import.meta.url);

const SPECS = [
  {
    id: "win-x64-cuda-13.5",
    platform: "windows",
    arch: "x86_64",
    backend: "cuda",
    minDriver: "580.65",
    priority: 10,
    assets: [
      `llama-${TAG}-bin-win-cuda-13.5-x64.zip`,
      `cudart-llama-bin-win-cuda-13.5-x64.zip`,
    ],
  },
  {
    id: "win-x64-cuda-12.4",
    platform: "windows",
    arch: "x86_64",
    backend: "cuda",
    minDriver: "551.61",
    priority: 15,
    assets: [
      `llama-${TAG}-bin-win-cuda-12.4-x64.zip`,
      `cudart-llama-bin-win-cuda-12.4-x64.zip`,
    ],
  },
  {
    id: "win-x64-vulkan",
    platform: "windows",
    arch: "x86_64",
    backend: "vulkan",
    minDriver: null,
    priority: 30,
    assets: [`llama-${TAG}-bin-win-vulkan-x64.zip`],
  },
  {
    id: "win-x64-cpu",
    platform: "windows",
    arch: "x86_64",
    backend: "cpu",
    minDriver: null,
    priority: 90,
    assets: [`llama-${TAG}-bin-win-cpu-x64.zip`],
  },
  {
    id: "win-arm64-cuda-13.5",
    platform: "windows",
    arch: "aarch64",
    backend: "cuda",
    minDriver: "580.65",
    priority: 10,
    assets: [
      `llama-${TAG}-bin-win-cuda-13.5-arm64.zip`,
      `cudart-llama-bin-win-cuda-13.5-arm64.zip`,
    ],
  },
  {
    id: "win-arm64-vulkan",
    platform: "windows",
    arch: "aarch64",
    backend: "vulkan",
    minDriver: null,
    priority: 30,
    assets: [`llama-${TAG}-bin-win-vulkan-arm64.zip`],
  },
  {
    id: "win-arm64-cpu",
    platform: "windows",
    arch: "aarch64",
    backend: "cpu",
    minDriver: null,
    priority: 90,
    assets: [`llama-${TAG}-bin-win-cpu-arm64.zip`],
  },
  {
    id: "linux-x64-cuda-13.5",
    platform: "linux",
    arch: "x86_64",
    backend: "cuda",
    minDriver: "580.65",
    priority: 10,
    assets: [
      `llama-${TAG}-bin-ubuntu-cuda-13.5-x64.tar.gz`,
      `cudart-llama-${TAG}-bin-ubuntu-cuda-13.5-x64.tar.gz`,
    ],
  },
  {
    id: "linux-x64-cuda-12.8",
    platform: "linux",
    arch: "x86_64",
    backend: "cuda",
    minDriver: "525.60",
    priority: 15,
    assets: [
      `llama-${TAG}-bin-ubuntu-cuda-12.8-x64.tar.gz`,
      `cudart-llama-${TAG}-bin-ubuntu-cuda-12.8-x64.tar.gz`,
    ],
  },
  {
    id: "linux-x64-vulkan",
    platform: "linux",
    arch: "x86_64",
    backend: "vulkan",
    minDriver: null,
    priority: 30,
    assets: [`llama-${TAG}-bin-ubuntu-vulkan-x64.tar.gz`],
  },
  {
    id: "linux-x64-cpu",
    platform: "linux",
    arch: "x86_64",
    backend: "cpu",
    minDriver: null,
    priority: 90,
    assets: [`llama-${TAG}-bin-ubuntu-x64.tar.gz`],
  },
  {
    id: "linux-arm64-cuda-13.5",
    platform: "linux",
    arch: "aarch64",
    backend: "cuda",
    minDriver: "580.65",
    priority: 10,
    assets: [
      `llama-${TAG}-bin-ubuntu-cuda-13.5-arm64.tar.gz`,
      `cudart-llama-${TAG}-bin-ubuntu-cuda-13.5-arm64.tar.gz`,
    ],
  },
  {
    id: "linux-arm64-vulkan",
    platform: "linux",
    arch: "aarch64",
    backend: "vulkan",
    minDriver: null,
    priority: 30,
    assets: [`llama-${TAG}-bin-ubuntu-vulkan-arm64.tar.gz`],
  },
  {
    id: "linux-arm64-cpu",
    platform: "linux",
    arch: "aarch64",
    backend: "cpu",
    minDriver: null,
    priority: 90,
    assets: [`llama-${TAG}-bin-ubuntu-arm64.tar.gz`],
  },
  {
    id: "macos-arm64-metal",
    platform: "macos",
    arch: "aarch64",
    backend: "metal",
    minDriver: null,
    priority: 10,
    assets: [`llama-${TAG}-bin-macos-arm64.tar.gz`],
  },
  {
    id: "macos-x64-metal",
    platform: "macos",
    arch: "x86_64",
    backend: "metal",
    minDriver: null,
    priority: 10,
    assets: [`llama-${TAG}-bin-macos-x64.tar.gz`],
  },
];

const response = await fetch(
  `https://api.github.com/repos/${REPO}/releases/tags/${TAG}`,
  { headers: { "User-Agent": "Toku-manifest" } },
);
if (!response.ok) throw new Error(`GitHub API ${response.status}`);
const release = await response.json();
const assets = new Map(release.assets.map((asset) => [asset.name, asset]));

const engines = SPECS.map((spec) => ({
  ...spec,
  executable: spec.platform === "windows" ? "llama-server.exe" : "llama-server",
  assets: spec.assets.map((name) => {
    const asset = assets.get(name);
    if (!asset) throw new Error(`missing asset ${name} in ${TAG}`);
    if (!asset.digest?.startsWith("sha256:")) {
      throw new Error(`no sha256 digest for ${name}`);
    }
    return {
      name,
      kind: name.startsWith("cudart") ? "runtime" : "engine",
      size: asset.size,
      sha256: asset.digest.slice("sha256:".length),
    };
  }),
}));

const manifest = {
  tag: TAG,
  version: "1.1.1-dev",
  releaseUrl: `https://github.com/${REPO}/releases/tag/${TAG}`,
  publishedAt: release.published_at,
  executable: "llama-server",
  engines,
};

await writeFile(OUT, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");
console.log(`wrote ${OUT.pathname || "engine-manifest.json"} (${engines.length} engines)`);


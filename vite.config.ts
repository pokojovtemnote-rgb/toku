import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: "es2022",
    sourcemap: false,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              name: "markdown",
              test: /[\\/]node_modules[\\/](?:react-markdown|highlight\.js|lowlight|(?:remark|rehype|micromark|mdast|hast|unist)(?:-[^\\/]+)?|unified)[\\/]/,
            },
            {
              name: "motion",
              test: /[\\/]node_modules[\\/](?:framer-motion|motion-dom|motion-utils)[\\/]/,
            },
            {
              name: "icons",
              test: /[\\/]node_modules[\\/](?:lucide-react|@lobehub[\\/]icons(?:-static-svg)?)[\\/]/,
            },
          ],
        },
      },
    },
  },
});

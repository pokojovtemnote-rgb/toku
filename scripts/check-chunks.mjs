import { readdir, stat } from "node:fs/promises";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const limit = 500_000;
const dist = fileURLToPath(new URL("../dist/", import.meta.url));
const files = await readdir(dist, { recursive: true, withFileTypes: true });
const chunks = await Promise.all(
  files.filter((file) => file.isFile() && /\.m?js$/.test(file.name)).map(async (file) => {
    const path = join(file.parentPath, file.name);
    return { name: relative(dist, path), size: (await stat(path)).size };
  }),
);
if (chunks.length === 0) throw new Error("No JavaScript chunks found in dist");
for (const { name, size } of chunks.sort((a, b) => b.size - a.size)) {
  const message = `${name} ${size} bytes`;
  if (size > limit) {
    console.error(`${message} exceeds the ${limit}-byte limit`);
    process.exitCode = 1;
  } else {
    console.log(message);
  }
}

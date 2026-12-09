import { createInterface } from "node:readline";

const TOOLS = [
  {
    name: "echo",
    description: "Return the provided text unchanged.",
    inputSchema: {
      type: "object",
      properties: { text: { type: "string" } },
      required: ["text"],
    },
  },
  {
    name: "add",
    description: "Add two integers.",
    inputSchema: {
      type: "object",
      properties: { a: { type: "number" }, b: { type: "number" } },
      required: ["a", "b"],
    },
  },
];

const read = createInterface({ input: process.stdin, crlfDelay: Infinity });

let initialized = false;

function reply(id, result) {
  process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, result })}\n`);
}

function fail(id, code, message) {
  process.stdout.write(
    `${JSON.stringify({ jsonrpc: "2.0", id, error: { code, message } })}\n`,
  );
}

read.on("line", (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  let message;
  try {
    message = JSON.parse(trimmed);
  } catch {
    return;
  }
  const { id, method, params } = message;
  if (method === "initialize") {
    initialized = true;
    reply(id, {
      protocolVersion: params?.protocolVersion ?? "2024-11-05",
      capabilities: { tools: {} },
      serverInfo: { name: "toku-qa-echo", version: "1.0.0" },
    });
    return;
  }
  if (method === "notifications/initialized" || id === undefined) return;
  if (!initialized && method !== "ping") {
    fail(id, -32002, "Server not initialized");
    return;
  }
  if (method === "ping") {
    reply(id, {});
    return;
  }
  if (method === "tools/list") {
    reply(id, { tools: TOOLS });
    return;
  }
  if (method === "tools/call") {
    const name = params?.name;
    const args = params?.arguments ?? {};
    if (name === "echo") {
      reply(id, {
        content: [{ type: "text", text: String(args.text ?? "") }],
      });
      return;
    }
    if (name === "add") {
      const value = Number(args.a) + Number(args.b);
      reply(id, {
        content: [{ type: "text", text: String(value) }],
      });
      return;
    }
    fail(id, -32602, `Unknown tool: ${name}`);
    return;
  }
  fail(id, -32601, `Method not found: ${method}`);
});

read.on("close", () => process.exit(0));

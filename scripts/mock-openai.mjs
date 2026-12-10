import { createServer } from "node:http";

const PORT = Number(process.env.MOCK_PORT ?? 18080);

function json(res, status, value) {
  const body = JSON.stringify(value);
  res.writeHead(status, {
    "content-type": "application/json",
    "content-length": Buffer.byteLength(body),
  });
  res.end(body);
}

const server = createServer(async (req, res) => {
  if (req.method === "GET" && req.url?.startsWith("/v1/models")) {
    json(res, 200, {
      object: "list",
      data: [
        { id: "mock-gpt", object: "model", owned_by: "toku-test" },
        { id: "mock-reasoner", object: "model", owned_by: "toku-test" },
        { id: "mock-vision", object: "model", owned_by: "toku-test" },
      ],
    });
    return;
  }

  if (req.method === "POST" && req.url?.startsWith("/v1/chat/completions")) {
    let raw = "";
    for await (const chunk of req) raw += chunk;
    let body = {};
    try {
      body = JSON.parse(raw);
    } catch {
      json(res, 400, { error: { message: "bad json" } });
      return;
    }
    const messages = Array.isArray(body.messages) ? body.messages : [];
    const last = messages[messages.length - 1] ?? {};
    const hasImage = Array.isArray(last.content)
      ? last.content.some((part) => part?.type === "image_url")
      : false;
    const scenario = [...messages]
      .reverse()
      .filter((message) => message.role === "user")
      .map((message) =>
        typeof message.content === "string"
          ? message.content
          : Array.isArray(message.content)
            ? message.content
                .filter((part) => part?.type === "text")
                .map((part) => part.text)
                .join(" ")
            : "",
      )
      .find((content) => content.includes("QA:"));

    res.writeHead(200, {
      "content-type": "text/event-stream",
      "cache-control": "no-cache",
      connection: "keep-alive",
    });

    let closed = false;
    req.on("close", () => {
      closed = true;
    });

    const send = (payload) => {
      if (!closed) res.write(`data: ${JSON.stringify(payload)}\n\n`);
    };
    const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const usage = { prompt_tokens: 128, completion_tokens: 64, total_tokens: 192 };

    if (scenario) {
      send({
        id: "chatcmpl-mock",
        object: "chat.completion.chunk",
        choices: [{ index: 0, delta: { role: "assistant" } }],
      });
      const toolMessages = messages.filter((message) => message.role === "tool");
      const tools = Array.isArray(body.tools)
        ? body.tools
            .map((tool) => tool?.function?.name)
            .filter((name) => typeof name === "string")
        : [];
      let call = null;
      if (scenario.includes("QA:file")) {
        if (toolMessages.length === 0) {
          call = { name: "fs_read", arguments: { path: "note.txt" } };
        } else if (toolMessages.length === 1) {
          call = {
            name: "fs_propose_edit",
            arguments: { path: "note.txt", content: "Phase 6 QA edited note.\n" },
          };
        }
      } else if (scenario.includes("QA:create") && toolMessages.length === 0) {
        call = {
          name: "fs_write",
          arguments: {
            path: "notebook.txt",
            content: "Toku notebook\nsecond line\n",
          },
        };
      } else if (scenario.includes("QA:terminal") && toolMessages.length === 0) {
        call = {
          name: "terminal_run",
          arguments: {
            command: "ping -n 3 127.0.0.1 >nul & echo TOKU_TERMINAL_OK",
          },
        };
      } else if (scenario.includes("QA:web") && toolMessages.length === 0) {
        call = { name: "web_search", arguments: { query: "фото хосты район сочи" } };
      } else if (scenario.includes("QA:mcp") && toolMessages.length === 0) {
        const name = tools.find((tool) => tool.startsWith("mcp_"));
        if (name) {
          call = { name, arguments: { text: "hello from mcp" } };
        }
      }

      if (call) {
        send({
          id: "chatcmpl-mock",
          choices: [
            {
              index: 0,
              delta: {
                tool_calls: [
                  {
                    index: 0,
                    id: `call-${Date.now()}`,
                    type: "function",
                    function: { name: call.name, arguments: JSON.stringify(call.arguments) },
                  },
                ],
              },
            },
          ],
        });
        await sleep(30);
        send({
          id: "chatcmpl-mock",
          choices: [{ index: 0, delta: {}, finish_reason: "tool_calls" }],
        });
      } else {
        const answer = scenario.includes("QA:file")
          ? "I read the note and prepared an edit. Approve it to write the file."
          : scenario.includes("QA:create")
            ? "I created notebook.txt in your workspace."
          : scenario.includes("QA:terminal")
            ? "I proposed a command. Approve it to run in the workspace."
            : scenario.includes("QA:web")
              ? "Here is what I found on the web."
              : "The MCP server replied.";
        for (const word of answer.split(/(?<=\s)/)) {
          if (closed) break;
          send({
            id: "chatcmpl-mock",
            choices: [{ index: 0, delta: { content: word } }],
          });
          await sleep(30);
        }
        send({
          id: "chatcmpl-mock",
          choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
        });
      }
      send({ id: "chatcmpl-mock", choices: [], usage });
      if (!closed) res.write("data: [DONE]\n\n");
      res.end();
      return;
    }

    const answer = hasImage
      ? "I can see the attached image. It looks like a clean screenshot of Toku."
      : "Hello! I am a deterministic mock model used by the Toku QA scripts. Answer: 7, 42, 2026.";
    send({
      id: "chatcmpl-mock",
      object: "chat.completion.chunk",
      choices: [{ index: 0, delta: { role: "assistant" } }],
    });
    if (body.stream_options?.include_usage) {
      // usage arrives at the end
    }
    for (const piece of ["Сначала ", "короткая ", "мысль. "]) {
      if (closed) break;
      send({
        id: "chatcmpl-mock",
        choices: [{ index: 0, delta: { reasoning_content: piece } }],
      });
      await sleep(45);
    }
    for (const word of answer.split(/(?<=\s)/)) {
      if (closed) break;
      send({
        id: "chatcmpl-mock",
        choices: [{ index: 0, delta: { content: word } }],
      });
      await sleep(40);
    }
    send({
      id: "chatcmpl-mock",
      choices: [],
      usage,
    });
    if (!closed) res.write("data: [DONE]\n\n");
    res.end();
    return;
  }

  json(res, 404, { error: { message: "not found" } });
});

server.listen(PORT, "127.0.0.1", () => {
  console.log(`mock-openai listening on http://127.0.0.1:${PORT}/v1`);
});

// Run the installed Pi CLI with a private HOME and a loopback-only model.
import assert from "node:assert/strict";
import { test } from "node:test";
import { once } from "node:events";
import { createServer } from "node:http";
import { join } from "node:path";
import { mkdir, writeFile, readFile, realpath } from "node:fs/promises";
import { login, post } from "./fixture.mjs";
import { setup } from "./agent-fixture.mjs";
import { connect, until, send } from "./tasks-client.mjs";

test("Pi CLI: local SSE, imported session has consecutive persisted turns", async (t) => {
  const fx = await setup(t);
  const calls = [];
  const api = createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    calls.push(JSON.parse(body));
    res.writeHead(200, { "content-type": "text/event-stream" });
    for (const [delta, finish_reason] of [
      [{ role: "assistant", content: "answer " + calls.length }, null],
      [{}, "stop"],
    ]) {
      const frame = {
        id: "fixture",
        object: "chat.completion.chunk",
        created: 1700000000,
        model: "fixture",
        choices: [{ index: 0, delta, finish_reason }],
      };
      res.write("data: " + JSON.stringify(frame) + "\n\n");
    }
    res.end("data: [DONE]\n\n");
  });
  api.listen(0, "127.0.0.1");
  await once(api, "listening");
  t.after(() => api.close());
  const p = fx.entries.find((x) => x.driver === "pi");
  p.executable = await realpath(process.env.LUMO_PI_BINARY);
  p.args = [
    "--offline",
    "--no-tools",
    "--no-skills",
    "--no-prompt-templates",
    "--provider",
    "local",
    "--model",
    "fixture",
  ];
  await fx.save();
  fx.opts.env.PATH = process.env.PATH;
  const project = join(fx.home, "project"),
    root = join(p.home, ".pi", "agent"),
    dir = join(root, "sessions", "--project--");
  await mkdir(project);
  await mkdir(dir, { recursive: true });
  await writeFile(
    join(root, "models.json"),
    JSON.stringify({
      providers: {
        local: {
          baseUrl: "http://127.0.0.1:" + api.address().port + "/v1",
          api: "openai-completions",
          apiKey: "loopback",
          models: [
            {
              id: "fixture",
              name: "fixture",
              contextWindow: 64000,
              maxTokens: 2048,
            },
          ],
        },
      },
    }),
  );
  const id = crypto.randomUUID(),
    file = join(dir, id + ".jsonl"),
    timestamp = new Date().toISOString();
  const rows = [
    { type: "session", version: 3, id, cwd: project, timestamp },
    {
      type: "message",
      id: "11111111",
      parentId: null,
      timestamp,
      message: {
        role: "user",
        content: [{ type: "text", text: "imported question" }],
        timestamp: Date.now(),
      },
    },
    {
      type: "message",
      id: "22222222",
      parentId: "11111111",
      timestamp,
      message: {
        role: "assistant",
        api: "openai-completions",
        provider: "local",
        model: "fixture",
        content: [{ type: "text", text: "imported answer" }],
        stopReason: "stop",
        timestamp: Date.now(),
        usage: {
          input: 12,
          output: 8,
          totalTokens: 20,
          cacheRead: 0,
          cacheWrite: 0,
          cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
        },
      },
    },
  ];
  const original = rows.map((row) => JSON.stringify(row)).join("\n") + "\n";
  await writeFile(file, original);
  const server = await fx.start(),
    c = await connect(server);
  const { url, headers, hello } = await login(server);
  const { serverId, epoch, bootId } = hello;
  const probe = await post(
    url + "agent-models",
    { serverId, epoch, bootId, instance: "pi" },
    headers,
  );
  assert.equal(probe.status, 200);
  assert.deepEqual(
    (await probe.json()).models.map((m) => m.id),
    ["local/fixture"],
  );
  assert.ok((await c.add(project)).ok);
  const page = await c.read(
    "native-history?" + new URLSearchParams({ instance: "pi", project }),
  );
  const item = page.items[0];
  assert.equal(item.resumable, true);
  await c.issue(
    c.command({
      kind: "importHistory",
      instance: "pi",
      model: "local/fixture",
      project,
      preview: item.preview,
      session: id,
    }),
  );
  assert.equal(calls.length, 0);
  assert.equal(await readFile(file, "utf8"), original);
  const row = await c.thread();
  const { fingerprint, boot } = await c.read("recipient?instance=pi");
  await c.issue(
    c.command({
      kind: "control",
      threadId: row.id,
      boundary: row.boundary,
      operation: {
        kind: "confirmRecipient",
        fingerprint,
        boot,
        version: row.version,
        queueVersion: row.queue.version,
      },
    }),
  );
  for (const prompt of ["first question", "second question"]) {
    const receipt = await c.issue(c.command(send(await c.thread(), prompt)));
    const result = await until(async () => {
      const v = (await c.read("tasks?imports=true&rewind=true")).threads[0];
      const r = v.runs.at(-1);
      return (
        r?.id === receipt.runId &&
        ["failed", "interrupted", "completed", "unknown"].includes(r.phase) &&
        v
      );
    });
    const run = result.runs.at(-1);
    assert.equal(run.phase, "completed", run.output);
    assert.equal(result.history.needsSession, false);
    assert.equal(run.output, "answer " + calls.length);
    assert.equal(result.imported.messages.length, 2);
  }
  assert.equal(calls.length, 2);
  assert.match(
    JSON.stringify(calls[1].messages),
    /imported question.*imported answer.*first question.*answer 1.*second question/,
  );
  assert.ok((await readFile(file, "utf8")).startsWith(original));
});

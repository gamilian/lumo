import { request } from "node:http";
import { once } from "node:events";
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { join, resolve } from "node:path";
import {
  access,
  chmod,
  mkdir,
  writeFile,
  readFile,
  rm,
} from "node:fs/promises";
import { fixture, login, post } from "./fixture.mjs";
import { DatabaseSync } from "node:sqlite";
import { connect, send, until, stop } from "./tasks-client.mjs";
const png = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
  "base64",
);
async function api(s) {
  const c = await connect(s),
    {
      headers,
      url,
      hello: { serverId, epoch, bootId },
    } = await login(s);
  const target = { serverId, epoch, bootId };
  const upload = async (threadId, name, bytes, status = 200, extra = {}) => {
    const query = new URLSearchParams({
      ...target,
      threadId,
      name,
      size: String(bytes.length),
      digest: createHash("sha256").update(bytes).digest("hex"),
      ...extra,
    });
    const r = await fetch(url + "attachments?" + query, {
      headers,
      method: "POST",
      body: bytes,
    });
    assert.equal(r.status, status);
    return r.json();
  };
  const preview = (threadId, file) =>
    post(url + "attachments/preview", { ...target, threadId, file }, headers);
  const thread = async () =>
    (await c.read("tasks?files=true&diff=true&attachments=true")).threads[0];
  const control = async (operation, status) => {
    const { id: threadId, boundary } = await thread();
    return c.issue(
      c.command({ kind: "control", threadId, boundary, operation }),
      status,
    );
  };
  return { ...c, upload, preview, thread, control };
}
test("attachments: shutdown cancels a partial upload without publishing it", async (t) => {
  const x = await fixture(t, ["--demo-agent", "--disable-codex"], true),
    s = await x.start(),
    c = await api(s);
  const { threadId } = await c.create();
  const {
    url,
    headers,
    hello: { serverId, bootId, epoch },
  } = await login(s);
  const query = new URLSearchParams({
    serverId,
    bootId,
    epoch,
    threadId,
    name: "a.txt",
    size: "10",
    digest: "0".repeat(64),
  });
  const pending = request(url + "attachments?" + query, {
    method: "POST",
    headers: { ...headers, "content-length": "10", expect: "100-continue" },
  });
  pending.on("error", () => {});
  t.after(() => pending.destroy());
  pending.flushHeaders();
  await once(pending, "continue");
  pending.write("a");
  const exit = once(s.p, "exit");
  s.p.kill("SIGTERM");
  assert.equal((await exit)[0], 0);
  await assert.rejects(access(join(x.db, "attachments")));
});
test("attachments: unavailable replacement leaves active run intact and a valid image can take its place", async (t) => {
  const x = await fixture(t, ["--demo-agent", "--disable-codex"], true),
    c = await api(await x.start());
  const { threadId } = await c.create();
  const file = await c.upload(threadId, "one.png", png);
  await writeFile(join(x.home, "started.pause"), "");
  await c.issue(c.command(send(await c.thread(), "active")));
  await until(() =>
    access(join(x.home, "started.ready")).then(
      () => true,
      () => false,
    ),
  );
  const active = await c.thread();
  const run = {
    runId: active.runs[0].id,
    target: active.runs[0].target,
    version: active.version,
  };
  await c.control(
    {
      kind: "stopAndSend",
      run,
      prompt: "",
      files: [{ ...file, digest: "a".repeat(64) }],
    },
    409,
  );
  assert.equal((await c.thread()).runs[0].phase, "marked");
  await c.control({ kind: "stopAndSend", run, prompt: "", files: [file] });
  await rm(join(x.home, "started.pause"));
  const v = await until(async () => {
    const v = await c.thread();
    return v.runs[1]?.phase === "completed" && v;
  });
  assert.equal(v.runs[0].phase, "stopped");
  assert.deepEqual(v.runs[1].files, [file]);
  assert.equal(v.queue.pending, null);
});
test("attachments: exact bytes, invalid input, thread scope and idempotent recovery", async (t) => {
  const x = await fixture(t, ["--demo-agent", "--disable-codex"], true),
    s = await x.start(),
    c = await api(s);
  await c.create();
  const a = await c.thread();
  const data = Buffer.from("保留原始内容\n");
  const file = await c.upload(a.id, "报告.txt", data);
  assert.equal(file.attachment.mime, "text/plain");
  assert.deepEqual(await c.upload(a.id, "报告.txt", data), file);
  assert.deepEqual(
    Buffer.from(await (await c.preview(a.id, file)).arrayBuffer()),
    data,
  );
  for (const [name, b] of [
    ["../a.txt", data],
    ["坏.png", data],
    ["bad.txt", Buffer.of(255)],
    ["a.pdf", data],
    ["big.md", Buffer.alloc(32769, 65)],
  ])
    await c.upload(a.id, name, b, 400);
  await c.upload(a.id, "x.txt", data, 400, { digest: "a".repeat(64) });
  await c.upload(a.id, "x.txt", data, 400, { size: "1" });
  await c.upload(a.id, "x.txt", data, 409, { bootId: "old" });
  await c.create();
  const b = await c.thread();
  assert.equal((await c.preview(b.id, file)).status, 409);
  await c.issue(c.command({ ...send(b), files: [file] }), 409);
  await c.issue(
    c.command({ ...send(a), files: [{ ...file, path: "other.txt" }] }),
    409,
  );
  const cmd = c.command({ ...send(a, "检查"), files: [file] });
  const accepted = await c.issue(cmd);
  assert.deepEqual(await c.issue(cmd), accepted);
  const done = await until(async () => {
    const v = (await c.read("tasks?files=true&attachments=true")).threads.find(
      (v) => v.id === a.id,
    );
    return v.runs[0]?.phase === "completed" && v.runs[0];
  });
  assert.deepEqual(done.files, [file]);
  assert.ok(!JSON.stringify(done).includes("保留原始内容"));
  await s.stop();
  const d = await api(await x.start());
  assert.deepEqual(await d.issue(cmd), accepted);
  assert.equal(await (await d.preview(a.id, file)).text(), data.toString());
});
test("attachments: paused queue, old editors, corruption and explicit removal", async (t) => {
  const x = await fixture(t, ["--demo-agent", "--disable-codex"], true),
    s = await x.start(),
    c = await api(s);
  const { threadId } = await c.create();
  const file = await c.upload(threadId, "one.png", png);
  await c.control({ kind: "pause", queueVersion: "0" });
  await c.control({ kind: "enqueue", prompt: "", files: [file] });
  await s.stop();
  const d = await api(await x.start());
  const q = (await d.thread()).queue;
  assert.deepEqual(q.items[0].files, [file]);
  const item = {
    id: q.items[0].id,
    version: q.items[0].version,
    queueVersion: q.version,
  };
  const edit = {
    kind: "edit",
    withDiff: true,
    item,
    files: [],
    prompt: "changed",
  };
  await d.control(edit, 409);
  assert.equal(
    (await d.read("tasks?files=true&diff=true")).threads[0].queue.items[0]
      .files,
    undefined,
  );
  const path = join(x.db, "attachments", file.version);
  await chmod(path, 0o600);
  assert.equal((await d.preview(threadId, file)).status, 409);
  await writeFile(path, Buffer.alloc(png.length));
  await chmod(path, 0o400);
  assert.equal((await d.preview(threadId, file)).status, 409);
  await d.control({ kind: "release", queueVersion: q.version });
  const failed = await until(async () => {
    const v = await d.thread();
    return v.runs.at(-1)?.phase === "failed" && v;
  });
  assert.match(failed.runs.at(-1).output, /one.png/);
  assert.deepEqual(failed.queue.items[0].files, [file]);
  await assert.rejects(access(join(x.home, "agent.jsonl")));
  await d.control({
    ...edit,
    withAttachments: true,
    item: {
      ...item,
      version: failed.queue.items[0].version,
      queueVersion: failed.queue.version,
    },
  });
  assert.ok(!(await d.thread()).queue.items[0].files);
});
test("attachments: change after mark preserves an attachment-only draft without dispatch", async (t) => {
  const x = await fixture(t, ["--demo-agent", "--disable-codex"], true),
    c = await api(await x.start());
  const { threadId } = await c.create();
  const file = await c.upload(threadId, "one.png", png);
  await writeFile(join(x.home, "marked.pause"), "");
  await c.issue(c.command({ ...send(await c.thread(), ""), files: [file] }));
  await until(() =>
    access(join(x.home, "marked.ready")).then(
      () => true,
      () => false,
    ),
  );
  await rm(join(x.db, "attachments", file.version));
  await rm(join(x.home, "marked.pause"));
  const q = await until(async () => {
    const v = await c.thread();
    return v.queue.drafts.length && v.queue;
  });
  const take = {
    kind: "take",
    id: q.drafts[0].id,
    queueVersion: q.version,
    withDiff: true,
  };
  await c.control(take, 409);
  const result = await c.control({ ...take, withAttachments: true });
  assert.deepEqual(result.files, [file]);
  assert.equal(result.draft, "");
  await assert.rejects(access(join(x.home, "agent.jsonl")));
});
async function native(t, program) {
  const x = await fixture(t, ["--codex-agent"], true);
  x.opts.env.SCENARIO = "attachments";
  await mkdir(join(x.home, "bin"));
  await writeFile(
    join(x.home, "bin/codex"),
    '#!/bin/sh\nexec "' +
      process.execPath +
      '" "' +
      resolve("tools/fixtures/codex.mjs") +
      '"\n',
    { mode: 0o700 },
  );
  const server = await x.start(program),
    c = await api(server);
  const { threadId } = await c.issue(
    c.command({ kind: "createCodex", model: "fixture", supervised: true }),
  );
  await c.confirmRecipient();
  const image = await c.upload(threadId, "截图.png", png),
    text = await c.upload(threadId, "notes.md", Buffer.from("说明内容"));
  const flag = join(x.home, "text-only");
  return { c, x, server, threadId, image, text, flag };
}
if (process.env.LUMO_ATTACHMENTS_BINARY)
  for (const evidence of ["preparing", "marked", "missing"])
    test(
      "upgrade: v15 frozen item with " + evidence + " evidence",
      async (t) => {
        const old = resolve(process.env.LUMO_ATTACHMENTS_BINARY);
        const { c, x, server, image } = await native(t, old);
        await writeFile(join(x.home, "hold"), "");
        await c.control({ kind: "enqueue", prompt: "A", files: [image] });
        await until(() =>
          access(join(x.home, "held")).then(
            () => true,
            () => false,
          ),
        );
        await c.issue(c.command(stop(await c.thread())));
        await server.stop();
        const restarted = await x.start(old);
        const stuck = await (await api(restarted)).thread();
        assert.equal(stuck.runs[0].phase, "unknown");
        assert.ok(stuck.queue.items[0].frozen);
        await restarted.stop();
        const db = new DatabaseSync(join(x.db, "lumo.sqlite3"));
        try {
          if (evidence === "marked")
            db.exec("UPDATE attempts SET evidence='marked',effect='sent'");
          if (evidence === "missing")
            db.exec("UPDATE attempts SET prep='other-attempt'");
        } finally {
          db.close();
        }
        const after = await (await api(await x.start())).thread();
        assert.ok(after.workspaceRestricted);
        assert.ok(after.queue.paused);
        assert.equal(
          after.runs[0].phase,
          evidence === "preparing" ? "interrupted" : "unknown",
        );
        assert.equal(after.queue.items[0].frozen, evidence !== "preparing");
        assert.deepEqual(after.queue.items[0].files, [image]);
        assert.equal(after.queue.drafts.length, 0);
      },
    );
for (const queued of [true, false]) {
  test("review: stop crash before dispatch, queued=" + queued, async (t) => {
    const { c, x, server, image } = await native(t);
    await writeFile(join(x.home, "hold"), "");
    if (queued)
      await c.control({ kind: "enqueue", prompt: "A", files: [image] });
    else
      await c.issue(
        c.command({ ...send(await c.thread(), "A"), files: [image] }),
      );
    await until(() =>
      access(join(x.home, "held")).then(
        () => true,
        () => false,
      ),
    );
    const v = await c.thread();
    await c.issue(c.command(stop(v)));
    assert.equal((await c.thread()).runs[0].phase, "stopping");
    await server.stop();
    for (let i = 0; i < 2; i++) {
      const s = await x.start(),
        d = await api(s),
        w = await d.thread();
      assert.equal(w.runs[0].phase, "interrupted");
      assert.ok(w.workspaceRestricted);
      assert.ok(w.queue.paused);
      const list = queued ? w.queue.items : w.queue.drafts;
      assert.equal(list.length, 1);
      assert.deepEqual(list[0].files, [image]);
      assert.ok(!list[0].frozen);
      await s.stop();
    }
    await assert.rejects(access(join(x.home, "input.json")));
  });
  test(
    "review: changed recipient cannot stop original, queued=" + queued,
    async (t) => {
      const { c, x, image } = await native(t);
      await writeFile(join(x.home, "keep-running"), "");
      await c.issue(c.command(send(await c.thread(), "A")));
      await until(async () => (await c.thread()).runs[0]?.phase === "running");
      if (queued)
        await c.control({ kind: "enqueue", prompt: "D", files: [image] });
      const v = await c.thread();
      const { runId, target, version } = stop(v),
        run = { runId, target, version };
      await writeFile(join(x.home, "changed-url"), "");
      const row = v.queue.items[0];
      await c.control(
        queued
          ? {
              kind: "stopAndStart",
              run,
              item: {
                id: row.id,
                version: row.version,
                queueVersion: v.queue.version,
              },
            }
          : { kind: "stopAndSend", run, prompt: "D", files: [image] },
        409,
      );
      const w = await c.thread();
      assert.equal(w.runs[0].phase, "running");
      assert.equal(w.queue.pending, null);
      if (queued) assert.deepEqual(w.queue.items[0].files, [image]);
    },
  );
}
test("review: queued revisions survive edit and restart", async (t) => {
  const { c, x, image, text, server } = await native(t);
  await c.control({
    kind: "pause",
    queueVersion: (await c.thread()).queue.version,
  });
  await c.control({ kind: "enqueue", prompt: "first", files: [image] });
  const q = (await c.thread()).queue;
  const { id, version } = q.items[0];
  await c.control({
    kind: "edit",
    item: { id, version, queueVersion: q.version },
    withAttachments: true,
    prompt: "second",
    files: [text],
  });
  await server.stop();
  const d = await api(await x.start());
  assert.deepEqual((await d.thread()).queue.items[0].files, [text]);
  const db = new DatabaseSync(join(x.db, "lumo.sqlite3"), { readOnly: true });
  try {
    const rows = db
      .prepare(
        "select body from input_revisions where item_id=? order by version",
      )
      .all(id);
    assert.deepEqual(
      rows.map((r) => JSON.parse(r.body).files[0].path),
      [image.path, text.path],
    );
  } finally {
    db.close();
  }
});
test("attachments: capability loss after admission keeps the paused queue item", async (t) => {
  const { x, c, image, flag } = await native(t);
  await c.control({
    kind: "pause",
    queueVersion: (await c.thread()).queue.version,
  });
  await c.control({ kind: "enqueue", prompt: "", files: [image] });
  await writeFile(flag, "");
  await c.control({
    kind: "release",
    queueVersion: (await c.thread()).queue.version,
  });
  const v = await until(async () => {
    const v = await c.thread();
    return v.runs[0]?.phase === "failed" && v;
  });
  assert.match(v.runs[0].output, /截图.png/);
  assert.ok(v.queue.paused);
  assert.deepEqual(v.queue.items[0].files, [image]);
  await assert.rejects(access(join(x.home, "input.json")));
});
test("attachments: Codex rejects unsupported images before queueing, delivers text and image as native input", async (t) => {
  const { c, x, image, text, flag } = await native(t);
  await writeFile(flag, "");
  const rejected = await c.control(
    { kind: "enqueue", prompt: "检查", files: [image] },
    409,
  );
  assert.match(rejected.message, /截图.png/);
  assert.equal((await c.thread()).queue.items.length, 0);
  await rm(flag);
  await c.issue(c.command({ ...send(await c.thread()), files: [text, image] }));
  const input = await until(() =>
    readFile(join(x.home, "input.json"), "utf8").then(JSON.parse, () => false),
  );
  assert.match(JSON.stringify(input), /说明内容/);
  assert.equal(input.at(-1).type, "image");
  assert.equal(
    input.at(-1).url,
    "data:image/png;base64," + png.toString("base64"),
  );
  assert.ok(!JSON.stringify(input).includes(x.home));
});

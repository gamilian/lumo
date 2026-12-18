import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import {
  mkdir,
  readFile,
  writeFile,
  access,
  symlink,
  appendFile,
  unlink,
} from "node:fs/promises";
import { setup, piHistory } from "./agent-fixture.mjs";
import { connect, send, until } from "./tasks-client.mjs";
import { login, post } from "./fixture.mjs";
import { repo } from "./git-fixture.mjs";
async function fixture(t, git = false) {
  const fx = await setup(t);
  fx.opts.env.PATH = process.env.PATH;
  fx.opts.env.LUMO_TEST_STEPS = fx.home;
  const project = git
    ? await repo(fx.home, "project")
    : join(fx.home, "project");
  if (!git) await mkdir(project);
  const source = await piHistory(fx, project);
  const server = await fx.start();
  const c = await connect(server);
  assert.ok((await c.add(project)).ok);
  const list = () =>
    c.read(
      "native-history?" + new URLSearchParams({ instance: "pi", project }),
    );
  const state = async () =>
    (await c.read("tasks?instances=true&imports=true&rewind=true")).threads[0];
  const importTask = (x) =>
    c.command({
      kind: "importHistory",
      instance: "pi",
      model: "local/fixture",
      project,
      preview: x.preview,
      session: x.session,
    });
  const control = async (operation) => {
    const v = await state();
    return c.command({
      kind: "control",
      threadId: v.id,
      boundary: v.boundary,
      operation,
    });
  };
  const confirm = async () => {
    const v = await state();
    const { fingerprint, boot } = await c.read("recipient?instance=pi");
    await c.issue(
      await control({
        kind: "confirmRecipient",
        fingerprint,
        boot,
        version: v.version,
        queueVersion: v.queue.version,
      }),
    );
  };
  const fresh = async () => {
    const v = await state(),
      target = {
        instance: "pi",
        model: "local/fixture",
        supervised: false,
        fresh: true,
      };
    const p = await c.read(
      "handoff?" + new URLSearchParams({ threadId: v.id, ...target }),
    );
    return {
      ...p,
      send: async (prompt) =>
        control({
          kind: "handoff",
          ...target,
          preview: p.preview,
          authorize: true,
          prompt,
          fingerprint: p.recipient.fingerprint,
          boot: p.recipient.boot,
        }),
    };
  };
  return {
    fx,
    project,
    source,
    server,
    c,
    list,
    state,
    importTask,
    confirm,
    fresh,
    log: join(fx.home, "pi", "operations"),
  };
}
test("native import: active branch only, duplicate acceptance and immutable evidence, same directory resume", async (t) => {
  const {
    fx,
    project,
    source,
    server,
    c,
    list,
    state,
    importTask,
    confirm,
    log,
  } = await fixture(t);
  const bytes = await readFile(source, "utf8");
  const page = await list();
  assert.equal(page.items.length, 1);
  const first = page.items[0];
  assert.equal(first.resumable, true);
  assert.equal(first.title, "Original");
  assert.equal(first.directory, project);
  assert.equal(first.session, "from-pi");
  assert.deepEqual(
    first.messages.map((m) => m.text),
    ["visible user", "visible answer"],
  );
  assert.doesNotMatch(JSON.stringify(page), /internal|abandoned|hidden/);
  const a = importTask(first),
    b = importTask(first),
    peer = await connect(server);
  const [one, two] = await Promise.all([c.issue(a), peer.issue(b)]);
  assert.equal(one.threadId, two.threadId);
  assert.equal((await c.board()).threads.length, 1);
  assert.equal((await list()).items[0].threadId, one.threadId);
  assert.equal(await readFile(source, "utf8"), bytes);
  await assert.rejects(access(log));
  const v = await state();
  assert.deepEqual(v.runs, []);
  assert.deepEqual(v.imported.messages, first.messages);
  assert.equal((await c.thread()).imported, undefined);
  await c.issue(c.command(send(v, "unconfirmed")), 409);
  await confirm();
  await c.issue(c.command(send(await state(), "continue")));
  await until(async () => (await state()).runs[0]?.phase === "completed");
  const record = JSON.parse(await readFile(log, "utf8"));
  assert.equal(record.session, "from-pi");
  assert.equal(record.file, source);
  assert.equal(record.message, "continue");
  await server.stop();
  await unlink(source);
  const after = await connect(await fx.start());
  assert.deepEqual(await after.issue(a), one);
  assert.deepEqual(
    (await after.read("tasks?imports=true")).threads[0].imported.messages,
    first.messages,
  );
});
test("native import: verified appends survive subsequent turns, compaction and restart", async (t) => {
  const { fx, server, source, c, list, importTask, confirm, state, log } =
    await fixture(t);
  const first = (await list()).items[0];
  await c.issue(importTask(first));
  await confirm();
  const round = async (client, cmd) => {
    const receipt = await client.issue(client.command(cmd));
    const run = await until(async () => {
      const v = (await client.read("tasks?imports=true&rewind=true"))
        .threads[0];
      const r = v.runs.find((r) => r.id === receipt.runId);
      return (
        r &&
        ["failed", "completed", "interrupted", "unknown"].includes(r.phase) &&
        r
      );
    });
    assert.equal(run.phase, "completed", run.output);
  };
  for (const prompt of ["first", "second"])
    await round(c, send(await state(), prompt));
  const v = await state();
  await round(c, {
    kind: "control",
    threadId: v.id,
    boundary: v.boundary,
    operation: { kind: "compact", version: v.version },
  });
  await server.stop();
  const peer = await connect(await fx.start());
  const row = await peer.thread();
  const { fingerprint, boot } = await peer.read("recipient?instance=pi");
  await peer.issue(
    peer.command({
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
  await round(peer, send(await peer.thread(), "after restart"));
  assert.deepEqual(
    (await peer.read("tasks?imports=true")).threads[0].imported.messages,
    first.messages,
  );
  const evidence = (await readFile(log, "utf8"))
    .trim()
    .split("\n")
    .map((x) => JSON.parse(x));
  assert.deepEqual(
    evidence.map((r) => r.message),
    ["first", "second", undefined, "after restart"],
  );
  assert.ok(
    evidence.every((r) => r.file === source && r.session === first.session),
  );
});
for (const flag of ["wrong-file", "drift"])
  test("native import: no prompt on " + flag + " during opening", async (t) => {
    const { fx, c, list, importTask, confirm, state, log } = await fixture(t);
    await c.issue(importTask((await list()).items[0]));
    await confirm();
    await writeFile(join(fx.home, "pi", flag), "");
    await c.issue(c.command(send(await state(), "protect")));
    const end = await until(async () => {
      const v = await state();
      return (
        ["completed", "failed", "interrupted"].includes(v.runs[0]?.phase) && v
      );
    });
    assert.equal(end.queue.drafts[0]?.prompt, "protect");
    assert.equal(end.history.needsSession, true);
    await assert.rejects(access(log));
  });
test("native import: concurrent append does not invalidate the delivered answer or authorize future resume", async (t) => {
  const { c, list, importTask, confirm, state, log } = await fixture(t);
  await c.issue(importTask((await list()).items[0]));
  await confirm();
  await c.issue(c.command(send(await state(), "concurrent edit")));
  const running = await until(async () => {
    const v = await state();
    return v.runs[0]?.phase === "running" && v;
  });
  const control = (operation) =>
    c.command({
      kind: "control",
      threadId: running.id,
      boundary: running.boundary,
      operation,
    });
  await c.issue(control({ kind: "compact", version: running.version }));
  await c.issue(control({ kind: "enqueue", prompt: "held in queue" }));
  const v = await until(async () => {
    const v = await state();
    return v.runs[0]?.phase === "completed" && v;
  });
  assert.equal(v.history.needsSession, true);
  assert.deepEqual(v.queue.drafts, []);
  assert.deepEqual(
    v.queue.items.map((i) => i.prompt),
    ["held in queue"],
  );
  assert.ok(v.queue.paused);
  assert.equal(v.runs.length, 1);
  await c.issue(c.command(send(v, "blocked")), 409);
  await c.issue(
    c.command({
      kind: "control",
      threadId: v.id,
      boundary: v.boundary,
      operation: { kind: "release", queueVersion: v.queue.version },
    }),
    409,
  );
  assert.equal(
    JSON.parse(await readFile(log, "utf8")).message,
    "concurrent edit",
  );
});
test("native import: restart after durable terminal but before file checkpoint keeps answer and fences resume", async (t) => {
  const { fx, c, server, list, importTask, confirm, state, log } =
    await fixture(t);
  await c.issue(importTask((await list()).items[0]));
  await confirm();
  await writeFile(join(fx.home, "finished.pause"), "");
  await c.issue(c.command(send(await state(), "last confirmed")));
  await until(() =>
    access(join(fx.home, "finished.ready")).then(
      () => true,
      () => false,
    ),
  );
  await server.stop();
  const peer = await connect(await fx.start());
  const v = (await peer.read("tasks?rewind=true&imports=true")).threads[0];
  assert.equal(v.runs[0].phase, "completed");
  assert.equal(v.runs[0].output, "pi last confirmed");
  assert.equal(v.history.needsSession, true);
  assert.equal(v.queue.drafts.length, 0);
  assert.ok(v.queue.paused);
  assert.equal(
    JSON.parse(await readFile(log, "utf8")).message,
    "last confirmed",
  );
});
test("native import: source change invalidates preview and prevents resume, no implicit new session", async (t) => {
  const { source, c, list, importTask, confirm, state, log, fresh } =
    await fixture(t);
  const first = (await list()).items[0];
  await appendFile(source, "\n");
  await c.issue(importTask(first), 409);
  assert.deepEqual((await c.board()).threads, []);
  await c.issue(importTask((await list()).items[0]));
  await confirm();
  await appendFile(source, "{bad");
  await c.issue(c.command(send(await state(), "not sent")));
  const failed = await until(async () => {
    const v = await state();
    return v.runs[0]?.phase === "failed" && v;
  });
  assert.equal(failed.queue.drafts[0].prompt, "not sent");
  await assert.rejects(access(log));
  const p = await fresh();
  assert.match(p.history, /visible answer/);
  assert.doesNotMatch(p.history, /not sent/);
  await c.issue(await p.send("restart"));
  await until(async () => (await state()).runs.at(-1)?.phase === "completed");
  assert.notEqual(JSON.parse(await readFile(log, "utf8")).session, "from-pi");
});
test("native import: Git history is read-only and requires fresh consent in an isolated tree", async (t) => {
  const { source, project, c, list, state, importTask, fresh, log } =
    await fixture(t, true);
  const first = (await list()).items[0];
  assert.equal(first.resumable, false);
  const bytes = await readFile(source, "utf8");
  await c.issue(importTask(first));
  const v = await state();
  assert.notEqual(v.workspace, project);
  assert.equal(v.history.needsSession, true);
  await c.issue(c.command(send(v, "blocked")), 409);
  const p = await fresh();
  assert.match(p.history, /visible user/);
  assert.deepEqual(p.imports, { included: "2", omitted: "0" });
  assert.doesNotMatch(p.history, /abandoned|hidden|internal/);
  await c.issue(await p.send("in worktree"));
  await until(async () => (await state()).runs[0]?.phase === "completed");
  const record = JSON.parse(await readFile(log, "utf8"));
  assert.equal(record.cwd, v.workspace);
  assert.notEqual(record.session, first.session);
  assert.match(record.message, /visible user/);
  assert.equal(await readFile(source, "utf8"), bytes);
});
test("native import: explicitly fill missing history once without changing later turns or reactivating the import", async (t) => {
  const { source, c, list, importTask, state, fresh } = await fixture(t);
  const original = await readFile(source, "utf8");
  await appendFile(source, "broken\n");
  const metadata = (await list()).items[0];
  assert.deepEqual(metadata.messages, []);
  const receipt = await c.issue(importTask(metadata));
  const v = await state();
  assert.equal(v.history.needsSession, true);
  const first = await fresh();
  await c.issue(await first.send("later work"));
  await until(async () => (await state()).runs[0]?.phase === "completed");
  const before = await state();
  await writeFile(source, original);
  const recovered = (await list()).items[0];
  assert.equal(recovered.threadId, receipt.threadId);
  await c.issue(importTask(recovered));
  assert.deepEqual((await state()).imported.messages, []);
  const retry = (target) => {
    const cmd = importTask(recovered);
    cmd.action.fillThread = target;
    return cmd;
  };
  await c.issue(retry(crypto.randomUUID()), 409);
  const cmd = retry(v.id);
  const result = await c.issue(cmd);
  assert.deepEqual(await c.issue(cmd), result);
  const after = await state();
  assert.deepEqual(after.runs, before.runs);
  assert.deepEqual(after.imported.messages, recovered.messages);
  assert.equal(after.imported.resumable, false);
  assert.equal(after.history.needsSession, false);
  await c.issue(retry(v.id), 409);
  assert.equal((await c.board()).threads.length, 1);
  assert.match((await fresh()).history, /visible answer/);
});
test("native import: Claude active ancestry excludes tools, sidechains, private and abandoned records", async (t) => {
  const { project, c, fx } = await fixture(t);
  const dir = join(fx.home, "claude", ".claude", "projects", "--test--");
  await mkdir(dir, { recursive: true });
  const session = crypto.randomUUID();
  const file = join(dir, session + ".jsonl");
  const row = (uuid, parentUuid, role, content, extra = {}) => ({
    type: role,
    uuid,
    parentUuid,
    sessionId: session,
    cwd: project,
    timestamp: "2026-01-02T00:00:00Z",
    message: { role, content },
    ...extra,
  });
  const body =
    [
      { type: "file-history-snapshot", snapshot: "internal" },
      row("a", null, "user", "first"),
      row("b", "a", "assistant", "abandoned"),
      row("c", "a", "assistant", [
        { type: "thinking", thinking: "hidden" },
        { type: "text", text: "second" },
      ]),
      row("d", "c", "user", [{ type: "tool_result", content: "internal" }]),
      row("e", "d", "user", "internal", { isMeta: true }),
      row("f", "e", "assistant", [{ type: "text", text: "answer" }]),
      row("g", "e", "assistant", "private", { isSidechain: true }),
    ]
      .map((x) => JSON.stringify(x))
      .join("\n") + "\n";
  await writeFile(file, body);
  const list = () =>
    c.read(
      "native-history?" + new URLSearchParams({ instance: "claude", project }),
    );
  const page = await list();
  assert.equal(page.items.length, 1);
  const first = page.items[0];
  assert.equal(first.resumable, false);
  assert.deepEqual(
    first.messages.map((x) => x.text),
    ["first", "second", "answer"],
  );
  assert.doesNotMatch(
    JSON.stringify(page),
    /private"|internal|abandoned|hidden/,
  );
  const action = c.command({
    kind: "importHistory",
    project,
    instance: "claude",
    model: "fixture",
    session,
    preview: first.preview,
  });
  const receipt = await c.issue(action);
  assert.equal((await list()).items[0].threadId, receipt.threadId);
  assert.deepEqual((await c.thread()).runs, []);
  assert.equal(await readFile(file, "utf8"), body);
  await c.issue(c.command(send(await c.thread(), "guarded")), 409);
  await appendFile(
    file,
    JSON.stringify(row("h", "absent", "user", "orphan")) + "\n",
  );
  assert.deepEqual((await list()).items[0].messages, []);
});
for (const instance of ["dsh", "antigravity", "acp"])
  test(
    "native catalog: " +
      instance +
      " explicit query only, metadata pagination, drift and duplicate receipts",
    async (t) => {
      const fx = await setup(t);
      const project = join(fx.home, "project");
      await mkdir(project);
      const home = join(fx.home, instance);
      if (instance === "acp") {
        await mkdir(home, { mode: 0o700 });
        const dsh = fx.entries.find((x) => x.driver === "dsh");
        fx.entries.push({
          ...dsh,
          id: instance,
          driver: instance,
          home,
          args: [dsh.args[0], instance],
        });
        await fx.save();
      }
      const put = async (name, loop = false) =>
        writeFile(join(home, "catalog"), JSON.stringify({ name, loop }));
      await put("Original");
      const server = await fx.start(),
        c = await connect(server);
      assert.ok((await c.add(project)).ok);
      const { hello, headers, url } = await login(server);
      const { serverId, epoch, bootId } = hello;
      const list = async (status = 200, overrides = {}) => {
        const res = await post(
          url + "native-history",
          { serverId, epoch, bootId, instance, project, ...overrides },
          headers,
        );
        assert.equal(res.status, status);
        return res.json();
      };
      const calls = join(home, "calls");
      assert.equal(
        (
          await fetch(
            url +
              "native-history?" +
              new URLSearchParams({ project, instance }),
            { headers },
          )
        ).ok,
        false,
      );
      await list(409, { bootId: crypto.randomUUID() });
      await assert.rejects(access(calls));
      const page = await list();
      assert.equal(page.items.length, 2);
      assert.doesNotMatch(
        JSON.stringify(page),
        /INTERNAL|OTHER_DIRECTORY|opaque/,
      );
      const item = page.items.find((x) => x.session === "second");
      assert.equal(item.title, "Original");
      assert.deepEqual(item.messages, []);
      assert.equal(item.resumable, false);
      const cmd = c.command({
        kind: "importHistory",
        instance,
        project,
        session: item.session,
        model: "fixture",
        preview: item.preview,
      });
      await put("Changed");
      await c.issue(cmd, 409);
      assert.deepEqual((await c.board()).threads, []);
      await put("Original");
      const receipt = await c.issue(cmd);
      const log = () => readFile(calls, "utf8");
      const before = await log();
      assert.deepEqual(await c.issue(cmd), receipt);
      assert.equal(await log(), before);
      const v = (await c.read("tasks?imports=true&rewind=true")).threads[0];
      assert.equal(v.history.needsSession, true);
      assert.deepEqual(v.runs, []);
      assert.equal(v.imported.title, "Original");
      assert.ok(
        before
          .trim()
          .split("\n")
          .map((x) => JSON.parse(x))
          .every(
            (x) =>
              ["initialize", "session/list"].includes(x.method) &&
              x.cwd === home,
          ),
      );
      await put("Original", true);
      await list(409);
      if (instance !== "acp") {
        await writeFile(join(home, "unsupported"), "");
        await list(409);
        assert.equal(
          JSON.parse((await log()).trim().split("\n").at(-1)).method,
          "initialize",
        );
      }
    },
  );
test("native import: both previews and completed handoff count skipped private message pairs separately", async (t) => {
  const { source, c, list, state, importTask, confirm, fresh } =
    await fixture(t);
  const extra = [
    {
      type: "message",
      id: "new",
      parentId: "e",
      message: { role: "user", content: "password=EXAMPLE" },
    },
    {
      type: "message",
      id: "reply",
      parentId: "new",
      message: {
        role: "assistant",
        stopReason: "stop",
        content: "sensitive echo",
      },
    },
  ];
  await appendFile(
    source,
    extra.map((x) => JSON.stringify(x)).join("\n") + "\n",
  );
  await c.issue(importTask((await list()).items[0]));
  await confirm();
  await c.issue(c.command(send(await state(), "normal")));
  await until(async () => (await state()).runs[0]?.phase === "completed");
  const v = await state();
  const fork = await c.read(
    "fork?" +
      new URLSearchParams({ source: v.id, anchor: v.runs[0].id, side: false }),
  );
  const p = await fresh();
  for (const preview of [fork, p]) {
    assert.deepEqual(preview.imports, { included: "2", omitted: "2" });
    assert.match(preview.history, /visible answer/);
    assert.doesNotMatch(preview.history, /EXAMPLE|sensitive echo/);
    assert.equal(preview.included.length, 1);
  }
  await c.issue(await p.send("restart"));
  await until(async () => (await state()).runs[1]?.phase === "completed");
  assert.deepEqual(
    (await c.read("tasks?handoff=true&imports=true")).threads[0].runs[1].handoff
      .imports,
    p.imports,
  );
});
test("native import: malformed ancestry, duplicate sessions, links, private records", async (t) => {
  const { source, c, list, importTask } = await fixture(t);
  const copy = join(source, "..", "copy.jsonl");
  await symlink(source, copy);
  let rows = await list();
  assert.equal(rows.items.length, 1);
  await unlink(copy);
  await writeFile(copy, await readFile(source));
  await c.issue(importTask(rows.items[0]), 409);
  rows = await list();
  assert.equal(rows.items.length, 0);
  assert.ok(rows.warnings.length);
  await unlink(copy);
  await appendFile(
    source,
    JSON.stringify({
      type: "message",
      id: "bad",
      parentId: "bad",
      message: { role: "user", content: "untrusted" },
    }) + "\n",
  );
  rows = await list();
  assert.equal(rows.items[0].resumable, false);
  assert.deepEqual(rows.items[0].messages, []);
  assert.doesNotMatch(JSON.stringify(rows), /untrusted/);
});

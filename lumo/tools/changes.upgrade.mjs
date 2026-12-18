import { test } from "node:test";
import assert from "node:assert/strict";
import { resolve, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { spawnSync } from "node:child_process";
import { writeFile } from "node:fs/promises";
import { fixture, login, post } from "./fixture.mjs";
import { connect, until, send } from "./tasks-client.mjs";
import { repo } from "./git-fixture.mjs";

test("v7 file references, edits and receipts survive upgrade and a v7 writer cannot open v25", async (t) => {
  const previous = resolve(process.env.LUMO_FILES_BINARY);
  const args = ["--demo-agent", "--disable-codex"];
  const { home, opts, db, start } = await fixture(t, args);
  opts.env.PATH = process.env.PATH;
  const project = await repo(home, "project");
  const old = await start(previous),
    a = await connect(old);
  assert.equal((await a.add(project)).status, 200);
  const { threadId } = await a.create(project);
  await a.issue(a.command(send(await a.thread())));
  await until(async () => (await a.thread()).runs[0]?.phase === "completed");
  const v = await a.thread();
  const {
    headers,
    url,
    hello: { serverId, epoch, bootId },
  } = await login(old);
  const read = async (path, version) => {
    const res = await post(
      url + "files",
      {
        serverId,
        epoch,
        bootId,
        threadId,
        repository: project,
        original: false,
        path,
        offset: "0",
        version,
      },
      headers,
    );
    assert.equal(res.status, 200);
    return res.json();
  };
  const path = "README.md";
  const { version } = (await read("", null)).entries.find(
    (e) => e.name === path,
  );
  const { digest } = await read(path, version);
  const files = [
    { original: false, repository: project, path, version, digest },
  ];
  const command = (operation) =>
    a.command({ kind: "control", threadId, boundary: v.boundary, operation });
  await a.issue(command({ kind: "pause", queueVersion: v.queue.version }));
  const enqueue = command({ kind: "enqueue", prompt: "排队", files });
  const queued = await a.issue(enqueue);
  const q = (await a.thread()).queue;
  const edit = command({
    kind: "edit",
    prompt: "保留引用",
    files,
    item: {
      id: queued.itemId,
      queueVersion: q.version,
      version: q.items[0].version,
    },
  });
  const edited = await a.issue(edit);
  await writeFile(join(v.workspace, "untracked"), "kept");
  await old.stop();
  function schema() {
    const sql = new DatabaseSync(join(db, "lumo.sqlite3"), { readOnly: true });
    try {
      return sql.prepare("PRAGMA user_version").get().user_version;
    } finally {
      sql.close();
    }
  }
  assert.equal(schema(), 7);
  const current = await start(),
    b = await connect(current);
  assert.equal(schema(), 25);
  assert.deepEqual(await b.issue(enqueue), queued);
  assert.deepEqual(await b.issue(edit), edited);
  const auth = await login(current);
  const saved = (
    await (
      await fetch(auth.url + "tasks?files=true&diff=true", {
        headers: auth.headers,
      })
    ).json()
  ).threads[0];
  assert.ok(saved.queue.paused);
  assert.equal(saved.queue.items[0].prompt, "保留引用");
  assert.deepEqual(saved.queue.items[0].files, files);
  await current.stop();
  const result = spawnSync(
    previous,
    ["--data-dir", db, "--port", "0", ...args],
    { ...opts, timeout: 3000, encoding: "utf8" },
  );
  assert.ok(!result.error && result.status > 0);
  assert.match(result.stderr, /不支持的数据库版本 25/);
  const final = await start(),
    c = await connect(final);
  const ready = await c.thread();
  await c.issue(
    c.command({
      kind: "control",
      threadId,
      boundary: ready.boundary,
      operation: { kind: "release", queueVersion: ready.queue.version },
    }),
  );
  await until(async () => (await c.thread()).runs[1]?.phase === "completed");
  const runs = (await c.thread()).runs;
  assert.equal(runs.length, 2);
  assert.match(runs[1].output, /保留引用[\s\S]+README.md/);
});

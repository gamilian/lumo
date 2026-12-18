import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { writeFile, readFile } from "node:fs/promises";
import { fixture, login, post } from "./fixture.mjs";
import { connect, send, until } from "./tasks-client.mjs";
import { repo, git } from "./git-fixture.mjs";
const week = 7 * 86400000;
async function setup(t, project = false) {
  const x = await fixture(t, ["--demo-agent", "--disable-codex", "--terminal"]);
  x.opts.env.PATH = process.env.PATH;
  const server = await x.start(),
    c = await connect(server);
  const dir = project ? await repo(x.home, "source") : null;
  if (dir) await c.add(dir);
  await c.create(dir);
  return { x, server, c };
}
async function view(c) {
  const v = (await c.read("tasks?settlement=true")).threads[0];
  assert.ok(v.settlement);
  return v;
}
function control(c, v, operation) {
  return c.command({
    kind: "control",
    threadId: v.id,
    boundary: v.boundary,
    operation,
  });
}
function settle(c, v) {
  return control(c, v, {
    kind: "settle",
    version: v.version,
    queueVersion: v.queue.version,
    revision: v.settlement.revision,
  });
}
test("library: archive and restore preserve settlement, queue and history, new admission wakes both", async (t) => {
  const { c, server, x } = await setup(t);
  const read = async (client = c) =>
    (await client.read("tasks?library=true&settlement=true")).threads[0];
  let v = await read();
  assert.equal(v.library.archived, false);
  assert.equal((await view(c)).library, undefined);
  const edit = (thread, field, value) =>
    control(c, thread, {
      kind: "organize",
      revision: thread.library.revision,
      field,
      value,
    });
  await c.issue(edit(v, "title", "  第一条对话  "));
  await c.issue(edit(v, "pin", "yes"), 409);
  v = await read();
  assert.equal(v.library.title, "第一条对话");
  await c.issue(edit(v, "pin", "yes"));
  await c.issue(settle(c, await read()));
  v = await read();
  const archive = edit(v, "archive", "yes"),
    saved = await c.issue(archive);
  let hidden = await read();
  assert.ok(hidden.library.archived);
  assert.ok(hidden.library.pinned);
  assert.deepEqual(hidden.settlement, v.settlement);
  await c.issue(edit(hidden, "archive", "no"));
  assert.deepEqual((await read()).settlement, v.settlement);
  await c.issue(edit(await read(), "archive", "yes"));
  await server.stop();
  const d = await connect(await x.start());
  assert.deepEqual(await d.issue(archive), saved);
  hidden = await read(d);
  assert.ok(hidden.library.archived);
  await d.issue(
    control(d, hidden, { kind: "pause", queueVersion: hidden.queue.version }),
  );
  hidden = await read(d);
  assert.ok(hidden.library.archived);
  await d.issue(control(d, hidden, { kind: "enqueue", prompt: "继续工作" }));
  const awake = await read(d);
  assert.equal(awake.library.archived, false);
  assert.equal(awake.settlement.settledAt, null);
  assert.ok(awake.queue.paused);
  assert.equal(awake.queue.items.length, 1);
  assert.equal(awake.library.title, "第一条对话");
  assert.ok(awake.library.pinned);
  await d.issue(
    control(d, awake, {
      kind: "organize",
      revision: hidden.library.revision,
      field: "archive",
      value: "yes",
    }),
    409,
  );
});
function age(x, elapsed) {
  const sql = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  try {
    assert.equal(
      sql
        .prepare("UPDATE thread_activity SET last_ms=?")
        .run(Date.now() - elapsed).changes,
      1,
    );
  } finally {
    sql.close();
  }
}
test("settlement: old views stay compatible, explicit settlement retains checkout and resuming cannot replay it", async (t) => {
  const { c, server, x } = await setup(t, true);
  assert.equal((await c.thread()).settlement, undefined);
  const initial = await view(c);
  assert.equal(initial.settlement.settledAt, null);
  const old = settle(c, initial);
  await c.issue(c.command(send(initial)));
  const running = await until(async () => {
    const v = await view(c);
    return v.runs[0]?.phase === "running" && v;
  });
  await c.issue(settle(c, running), 409);
  await until(async () => (await c.thread()).runs[0]?.phase === "completed");
  await c.issue(old, 409);
  const v = await view(c);
  const file = join(v.workspace, "private");
  await writeFile(file, "keep");
  const head = await git(v.workspace, "rev-parse", "HEAD");
  const cmd = settle(c, v),
    receipt = await c.issue(cmd);
  const done = await view(c);
  assert.ok(done.settlement.settledAt);
  assert.equal(done.runs.length, 1);
  await server.stop();
  const d = await connect(await x.start());
  assert.deepEqual((await view(d)).settlement, done.settlement);
  assert.equal(await readFile(file, "utf8"), "keep");
  await d.issue(d.command(send(await view(d), "continue")));
  assert.deepEqual(await d.issue(cmd), receipt);
  const resumed = await view(d);
  assert.equal(resumed.settlement.settledAt, null);
  assert.equal(resumed.workspace, v.workspace);
  assert.equal(await git(v.workspace, "rev-parse", "HEAD"), head);
  assert.equal(await readFile(file, "utf8"), "keep");
});
test("settlement: shared checkout retains independent users and files", async (t) => {
  const { c } = await setup(t, true);
  const a = await view(c);
  await c.issue(c.command(send(a)));
  const done = await until(async () => {
    const v = await view(c);
    return v.runs[0]?.phase === "completed" && v;
  });
  const { threadId } = await c.issue(
    c.command({
      kind: "createGit",
      project: done.project,
      share: a.id,
      base: null,
      model: null,
      supervised: false,
    }),
  );
  const path = join(done.workspace, "private");
  await writeFile(path, "shared");
  await c.issue(settle(c, done));
  const list = (await c.read("tasks?settlement=true")).threads;
  assert.ok(list.find((t) => t.id === a.id).settlement.settledAt);
  const b = list.find((t) => t.id === threadId);
  assert.equal(b.workspace, done.workspace);
  assert.equal(b.settlement.settledAt, null);
  await c.issue(settle(c, b));
  assert.equal(await readFile(path, "utf8"), "shared");
});
test("settlement: seven days, reads and restarts, clock rollback and a paused queue", async (t) => {
  const { x, c, server } = await setup(t);
  await view(c);
  await server.stop();
  for (const elapsed of [-week, week - 60000, week]) {
    age(x, elapsed);
    const s = await x.start(),
      d = await connect(s);
    const v = await view(d);
    assert.equal(!!v.settlement.settledAt, elapsed === week);
    await s.stop();
  }
  const s = await x.start(),
    d = await connect(s);
  const settled = await view(d);
  assert.ok(settled.settlement.settledAt);
  await d.issue(
    control(d, settled, { kind: "pause", queueVersion: settled.queue.version }),
  );
  const paused = await view(d);
  await d.issue(control(d, paused, { kind: "enqueue", prompt: "later" }));
  const queued = await view(d);
  assert.equal(queued.settlement.settledAt, null);
  await d.issue(settle(d, queued), 409);
  await s.stop();
  age(x, week + 1000);
  const after = await view(await connect(await x.start()));
  assert.equal(after.settlement.settledAt, null);
  assert.equal(after.queue.items[0].prompt, "later");
  assert.equal(after.runs.length, 0);
});
test("settlement: terminal blocks settlement, changes invalidate a previous decision and unknown persists", async (t) => {
  const { x, c, server } = await setup(t);
  const v = await view(c),
    old = settle(c, v);
  const {
    hello: { serverId, bootId, epoch },
    url,
    headers,
  } = await login(server);
  const body = {
    serverId,
    bootId,
    epoch,
    threadId: v.id,
    path: v.workspace,
    requestId: crypto.randomUUID(),
  };
  const open = async () =>
    assert.equal((await post(url + "terminals", body, headers)).status, 200);
  await open();
  await c.issue(settle(c, await view(c)), 409);
  await post(url + "terminals/end", body, headers);
  await until(async () => !(await view(c)).settlement.blocked);
  await c.issue(old, 409);
  await c.issue(settle(c, await view(c)));
  body.requestId = crypto.randomUUID();
  await open();
  assert.equal((await view(c)).settlement.settledAt, null);
  await server.stop();
  age(x, week + 1);
  const d = await connect(await x.start());
  const a = await view(d);
  assert.ok(a.settlement.blocked);
  assert.equal(a.settlement.settledAt, null);
  await d.issue(settle(d, a), 409);
});

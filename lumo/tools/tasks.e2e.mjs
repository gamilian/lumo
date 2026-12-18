import { test } from "node:test";
import assert from "node:assert/strict";
import {
  readFile,
  writeFile,
  mkdir,
  rm,
  rename,
  access,
} from "node:fs/promises";
import { join } from "node:path";
import { fixture, login, post } from "./fixture.mjs";
test("v12 invalid commands use Problem and closed setup is terminal", async (t) => {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"]),
    s = await fx.start(),
    c = await connect(s);
  const { url, headers } = await login(s);
  const { action, ...q } = c.command({ kind: "missingOperation" });
  for (const body of [
    JSON.stringify({ ...q, action }),
    JSON.stringify(q),
    JSON.stringify({ ...q, action: { kind: "create" } }).replace(
      "{",
      '{"requestId":"duplicate",',
    ),
  ]) {
    const result = await fetch(url + "tasks", {
      method: "POST",
      headers: { ...headers, "Content-Type": "application/json" },
      body,
    });
    assert.equal(result.status, 400);
    assert.equal((await result.json()).code, "invalid");
  }
  assert.equal(
    (await (await post(url + "requests/close", q, headers)).json()).closed,
    true,
  );
  const get = await fetch(
    url +
      "setup/" +
      q.requestId +
      "?" +
      new URLSearchParams({ serverId: q.serverId, epoch: q.epoch }),
    { headers },
  );
  const retry = await post(
    url + "setup",
    {
      ...q,
      project: "unused",
      source: "unused",
      config: { version: "0", copyFiles: [], setupCommand: "" },
    },
    headers,
  );
  for (const x of [get, retry]) assert.equal((await x.json()).code, "closed");
});
test("closure: acceptance and closure are exclusive, idempotent and survive restart", async (t) => {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"]);
  const first = await fx.start();
  const a = await connect(first);
  const { url, headers, hello } = await login(first);
  assert.ok(hello.capabilities.includes("requests.close"));
  const close = async (
    { requestId, bootId, serverId, epoch },
    status = 200,
  ) => {
    const res = await post(
      url + "requests/close",
      { requestId, bootId, serverId, epoch },
      headers,
    );
    assert.equal(res.status, status);
    const body = await res.json();
    if (status === 200) assert.equal(body.requestId, requestId);
    return body.closed;
  };
  const cmd = () => a.command({ kind: "create" });
  const lost = cmd(),
    ok = cmd();
  await close({ ...ok, epoch: "other" }, 409);
  await close({ ...ok, bootId: "old" }, 409);
  await close({ ...ok, requestId: "bad" }, 400);
  const accepted = await a.issue(ok);
  assert.equal(await close(ok), false);
  assert.deepEqual(await a.issue(ok), accepted);
  assert.equal(await close(lost), true);
  assert.equal(await close(lost), true);
  assert.equal((await a.issue(lost, 409)).code, "closed");
  let count = 1;
  for (let i = 0; i < 12; i++) {
    const q = cmd();
    const [closed, reply] = await Promise.all([
      close(q),
      a.issue(q, [200, 409]),
    ]);
    assert.equal(closed, reply.code === "closed");
    if (!closed) {
      count++;
      assert.deepEqual(await a.receipt(q.requestId), reply);
    }
    assert.equal(await close(q), closed);
  }
  assert.equal((await a.board()).threads.length, count);
  await first.stop();
  const second = await fx.start(),
    b = await connect(second);
  assert.equal(
    (
      await b.issue(
        { ...b.command(lost.action), requestId: lost.requestId },
        409,
      )
    ).code,
    "closed",
  );
  assert.deepEqual(await b.issue(ok), accepted);
  const auth = await login(second);
  const response = await fetch(
    auth.url +
      "tasks/" +
      lost.requestId +
      "?" +
      new URLSearchParams({ serverId: lost.serverId, epoch: lost.epoch }),
    { headers: auth.headers },
  );
  assert.equal(response.status, 409);
  assert.equal((await response.json()).code, "closed");
});
import { id, until, connect, send, stop } from "./tasks-client.mjs";
async function setup(t, step) {
  const { home, start } = await fixture(
    t,
    ["--demo-agent", "--disable-codex"],
    true,
  );
  const pause = join(home, step + ".pause");
  await writeFile(pause, "");
  const server = await start();
  const client = await connect(server);
  return {
    home,
    start,
    server,
    client,
    ready: () =>
      until(() =>
        access(join(home, step + ".ready")).then(
          () => true,
          () => false,
        ),
      ),
    release: () => rm(pause),
    logs: async () => {
      const lines = await readFile(join(home, "agent.jsonl"), "utf8").catch(
        (e) => {
          if (e.code === "ENOENT") return "";
          throw e;
        },
      );
      return lines
        .trim()
        .split("\n")
        .filter(Boolean)
        .map((s) => JSON.parse(s));
    },
  };
}
// The adapter owns this inbox outside the Server. A repeated event always looks up
// its original immutable command before considering the current binding.
async function feishuInbox(home, client, thread, binding) {
  return async function receive(event, prompt) {
    const file = join(home, event + ".json");
    const item = { binding, cmd: client.command(send(thread, prompt)) };
    try {
      await writeFile(file, JSON.stringify(item), { flag: "wx" });
    } catch (e) {
      if (e.code !== "EEXIST") throw e;
    }
    const saved = JSON.parse(await readFile(file, "utf8"));
    return {
      original: saved.cmd,
      deliver: async (status = 200) => {
        if (saved.binding !== binding) return { state: "bindingChanged" };
        return client.issue(saved.cmd, status);
      },
    };
  };
}
test("simulated Feishu inbox preserves original targets across stop, redelivery and rebinding", async (t) => {
  const { home, server, client, ready, release, logs } = await setup(
    t,
    "claimed",
  );
  const adapter = await connect(server);
  await client.create();
  const first = await client.thread();
  const receive = await feishuInbox(home, adapter, first, 1);
  const msg = await receive("message-1", "先执行");
  const slow = await receive("message-2", "慢附件");
  const accepted = await msg.deliver();
  await ready();
  await client.issue(client.command(stop(await client.thread())));
  await release();
  assert.deepEqual(
    await (await receive("message-1", "先执行")).deliver(),
    accepted,
  );
  assert.equal((await slow.deliver(409)).code, "conflict");
  await client.create();
  const rebound = await feishuInbox(home, adapter, await client.thread(), 2);
  const duplicate = await rebound("message-2", "慢附件");
  assert.deepEqual(duplicate.original, slow.original);
  assert.equal((await duplicate.deliver()).state, "bindingChanged");
  assert.deepEqual(
    (await client.board()).threads.map((t) => t.runs.length),
    [0, 1],
  );
  assert.deepEqual(await logs(), []);
});
test("simultaneous idle sends admit one owner and never retry the losing draft", async (t) => {
  const { client, server, ready, release, logs } = await setup(t, "accepted");
  const other = await connect(server);
  await client.create();
  const initial = await client.thread();
  const commands = [
    client.command(send(initial, "a")),
    other.command(send(initial, "b")),
  ];
  const outcomes = await Promise.all([
    client.issue(commands[0], [200, 409]),
    other.issue(commands[1], [200, 409]),
  ]);
  await ready();
  assert.equal(outcomes.filter((r) => r.runId).length, 1);
  assert.equal(outcomes.filter((r) => r.code === "conflict").length, 1);
  const active = await client.thread();
  assert.equal(active.runs.length, 1);
  await other.issue(other.command(stop(active)));
  await release();
  assert.deepEqual(await logs(), []);
});
for (const [step, expected, count] of [
  ["accepted", "interrupted", 0],
  ["marked", "unknown", 0],
  ["started", "unknown", 1],
  ["finished", "unknown", 1],
])
  test("crash at " + step + " never replays external delivery", async (t) => {
    const { client, server, ready, logs, start, release } = await setup(
      t,
      step,
    );
    await client.create();
    const cmd = client.command(send(await client.thread()));
    const r = await client.issue(cmd);
    await ready();
    await server.stop();
    await release();
    for (let i = 0; i < 2; i++) {
      const next = await start();
      const other = await connect(next);
      const thread = await other.thread();
      assert.equal(thread.runs.length, 1);
      assert.equal(thread.runs[0].phase, expected);
      assert.deepEqual(await other.issue(cmd), r);
      assert.deepEqual(await other.receipt(cmd.requestId), r);
      await other.issue({ ...cmd, requestId: id(), action: send(thread) }, 409);
      if (expected === "unknown")
        await other.issue(other.command(send(thread)), 409);
      await next.stop();
    }
    const log = await logs();
    assert.equal(log.length, count * 2);
    if (count) {
      assert.deepEqual(
        log.map((l) => l.event),
        ["received", "started"],
      );
      assert.equal(log[0].run, r.runId);
      assert.match(log[0].cwd, /scratch-/);
    }
  });
test("two entry points stop a claimed operation before delivery and reject stale targets", async (t) => {
  const { client, server, ready, release, logs } = await setup(t, "claimed");
  const other = await connect(server);
  await client.create();
  const orig = await client.thread();
  const cmd = client.command(send(orig));
  const r = await Promise.all([client.issue(cmd), other.issue(cmd)]);
  assert.deepEqual(r[0], r[1]);
  await ready();
  assert.deepEqual(await other.receipt(cmd.requestId), r[0]);
  await other.issue({ ...cmd, action: send(orig, "changed") }, 409);
  const active = await other.thread();
  assert.equal(active.runs.length, 1);
  await other.issue(other.command(send(active)), 409);
  const halt = other.command(stop(active));
  const stopped = await other.issue(halt);
  await release();
  const idle = await client.thread();
  assert.equal(idle.boundary, "1");
  assert.equal(idle.runs[0].phase, "stopped");
  await client.issue(client.command({ ...send(idle), boundary: "0" }), 409);
  const next = await client.issue(client.command(send(idle, "second")));
  assert.deepEqual(await client.issue(halt), stopped);
  await other.issue(other.command(stop(active)), 409);
  await until(
    async () => (await client.thread()).runs.at(-1).phase === "completed",
  );
  assert.deepEqual(
    (await logs()).map((l) => l.run),
    [next.runId, next.runId],
  );
});
test("directory selected by identity is rechecked after claim", async (t) => {
  const { client, home, ready, release, logs } = await setup(t, "claimed");
  const path = join(home, "共享目录 1");
  await mkdir(path);
  assert.equal((await client.add(path)).status, 200);
  await client.create(path);
  await client.issue(client.command(send(await client.thread())));
  await ready();
  await rename(path, path + "old");
  await mkdir(path);
  await release();
  await until(async () => (await client.thread()).runs[0].phase === "failed");
  assert.deepEqual(await logs(), []);
  await writeFile(join(home, ".git"), "gitdir: repo");
  assert.equal((await client.create(path, 409)).code, "workspace");
});
test("ordinary project runs in the selected directory and a late success survives stop", async (t) => {
  const { client, home, ready, release, logs } = await setup(t, "finished");
  const path = join(home, "目录 A");
  await mkdir(path);
  await client.add(path);
  await client.create(path);
  await client.issue(client.command(send(await client.thread())));
  await ready();
  await client.issue(client.command(stop(await client.thread())));
  await release();
  await until(
    async () => (await client.thread()).runs[0].phase === "completed",
  );
  assert.equal((await logs())[0].cwd, path);
  assert.equal((await client.thread()).boundary, "1");
});

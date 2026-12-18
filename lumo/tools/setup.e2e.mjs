import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import {
  access,
  readFile,
  writeFile,
  mkdir,
  symlink,
  rm,
} from "node:fs/promises";
import { DatabaseSync } from "node:sqlite";
import { fixture, login, post } from "./fixture.mjs";
import { repo, git } from "./git-fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";
const wait = async (c, phase) =>
  until(async () => {
    const v = await c.thread();
    return v.runs.at(-1)?.phase === phase && v;
  });
const setupOf = (v) => v.repositories[0].setup;
const act = (c, v, skip = false) =>
  c.command({
    kind: "control",
    boundary: v.boundary,
    threadId: v.id,
    operation: {
      kind: "setup",
      token: setupOf(v).token,
      version: v.version,
      skip,
    },
  });
const absent = (path) => assert.rejects(access(path), { code: "ENOENT" });
const share = (c, src, v) =>
  c.command({
    kind: "createGit",
    project: src,
    model: null,
    supervised: false,
    share: v.id,
  });
async function make(t, { shortTimeout = false } = {}) {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  if (shortTimeout) fx.opts.env.LUMO_TEST_SETUP_SHORT_TIMEOUT = "1";
  const src = await repo(fx.home, "source"),
    s = await fx.start(),
    c = await connect(s),
    { url, headers, hello } = await login(s);
  assert.equal((await c.add(src)).status, 200);
  const config = async () => {
    const res = await fetch(
      url + "setup?" + new URLSearchParams({ project: src, source: src }),
      { headers },
    );
    assert.equal(res.status, 200);
    return res.json();
  };
  const save = async (
    copyFiles = [],
    setupCommand = "",
    version = "0",
    status = 200,
  ) => {
    const { serverId, epoch, bootId } = hello;
    const cmd = {
      serverId,
      epoch,
      bootId,
      project: src,
      source: src,
      requestId: crypto.randomUUID(),
      config: { version, copyFiles, setupCommand },
    };
    const res = await post(url + "setup", cmd, headers);
    assert.equal(res.status, status, await res.clone().text());
    if (status !== 200) return;
    const receipt = await res.json();
    assert.deepEqual(
      await (await post(url + "setup", cmd, headers)).json(),
      receipt,
    );
    assert.equal(receipt.version, String(Number(version) + 1));
    return cmd;
  };
  const run = async () => {
    await c.create(src);
    const v = await c.thread();
    await c.issue(c.command(send(v, "原任务")));
    return v;
  };
  const leases = () => {
    const sql = new DatabaseSync(join(fx.db, "lumo.sqlite3"), {
      readOnly: true,
    });
    try {
      return sql.prepare("select * from resource_leases").all();
    } finally {
      sql.close();
    }
  };
  const hold = async (name) => {
    const file = join(fx.home, name);
    await writeFile(file + ".pause", "");
    return () =>
      until(() =>
        access(file + ".ready").then(
          () => true,
          () => false,
        ),
      );
  };
  return { ...fx, s, c, src, config, save, run, leases, hold, url, headers };
}
for (const stage of ["claimed", "marked"]) {
  test(`shared writer loses its reply while a queue head is ${stage}`, async (t) => {
    const { c, src, home, run, hold } = await make(t);
    const first = await run();
    const active = await wait(c, "running");
    const second = await c.issue(share(c, src, active));
    const lookup = async (id) =>
      (await c.board()).threads.find((v) => v.id === id);
    const barrier = await hold(stage);
    const op = (operation) =>
      c.command({
        kind: "control",
        threadId: second.threadId,
        boundary: "0",
        operation,
      });
    const input = await c.issue(op({ kind: "enqueue", prompt: "保持原位置" }));
    await barrier();
    await writeFile(join(home, "dropStopReply"), "");
    await c.issue(c.command(stop(active)));
    await until(
      async () => (await lookup(first.id)).runs[0].phase === "unknown",
    );
    assert.ok((await lookup(second.threadId)).workspaceRestricted);
    await rm(join(home, stage + ".pause"));
    const result = await until(async () => {
      const v = await lookup(second.threadId);
      return !["claimed", "marked"].includes(v.runs[0].phase) && v;
    });
    assert.equal(result.runs[0].phase, "failed");
    assert.ok(result.queue.paused);
    assert.deepEqual(
      result.queue.items.map((item) => item.id),
      [input.itemId],
    );
    assert.equal(result.queue.items[0].frozen, false);
    await c.issue(
      op({ kind: "release", queueVersion: result.queue.version }),
      409,
    );
    assert.equal(
      (await readFile(join(home, "agent.jsonl"), "utf8")).trim().split("\n")
        .length,
      2,
    );
  });
}
test("unresolved delivery fences an existing shared checkout across two restarts, not an independent checkout", async (t) => {
  const { src, c, s, start, home, run, hold, leases } = await make(t);
  const first = await run();
  const ready = await wait(c, "running");
  await c.issue(c.command(stop(ready)));
  await wait(c, "stopped");
  const second = await c.issue(share(c, src, ready));
  const barrier = await hold("marked");
  const latest = await c.thread();
  assert.equal(latest.id, second.threadId);
  await c.issue(c.command(send(latest)));
  await barrier();
  await s.stop();
  await rm(join(home, "marked.pause"));
  const restarted = await start();
  const d = await connect(restarted);
  const thread = (await d.board()).threads.find((v) => v.id === first.id);
  assert.ok(
    leases().some((l) => l.uncertain && l.resource === first.workspace),
  );
  await d.issue(d.command(send(thread)), 409);
  await d.issue(share(d, src, thread), 409);
  await restarted.stop();
  const other = await connect(await start());
  const existing = (await other.board()).threads.find((v) => v.id === first.id);
  assert.ok(existing.workspaceRestricted);
  await other.issue(other.command(send(existing)), 409);
  await other.create(src);
  const independent = await other.thread();
  await other.issue(other.command(send(independent)));
  const started = await wait(other, "running");
  assert.notEqual(started.workspace, first.workspace);
  assert.equal(started.workspaceRestricted, false);
});
test("failed setup keeps the queue paused when a second window tries to release it", async (t) => {
  const { s, c, save, run, home } = await make(t);
  const other = await connect(s);
  await save([], "exit 2");
  await run();
  const failed = await wait(c, "failed");
  const op = (operation) =>
    other.command({
      kind: "control",
      threadId: failed.id,
      boundary: failed.boundary,
      operation,
    });
  await other.issue(
    op({ kind: "release", queueVersion: failed.queue.version }),
    409,
  );
  await other.issue(op({ kind: "enqueue", prompt: "稍后" }));
  const before = await c.thread();
  await other.issue(
    op({ kind: "release", queueVersion: before.queue.version }),
    409,
  );
  await other.issue(
    op({
      kind: "startOne",
      item: {
        id: before.queue.items[0].id,
        version: before.queue.items[0].version,
        queueVersion: before.queue.version,
      },
    }),
    409,
  );
  await c.issue(act(c, before, true));
  const next = await wait(c, "prepared");
  assert.ok(next.queue.paused);
  assert.equal(next.queue.items[0].prompt, "稍后");
  await absent(join(home, "agent.jsonl"));
});
test("settings are versioned, disabled by default and reject non-file paths", async (t) => {
  const { save, config, headers, url } = await make(t);
  assert.deepEqual(await config(), {
    version: "0",
    copyFiles: [],
    setupCommand: "",
  });
  for (const name of [
    "/tmp/file",
    "../file",
    "dir//file",
    ".git/config",
    "x/.Git/config",
    "a/./b",
    "",
  ])
    await save([name], "", "0", 400);
  await save(["a", "a"], "", "0", 400);
  const cmd = await save(["a"], "echo ok");
  await save([], "", "0", 409);
  cmd.config.setupCommand = "other";
  assert.equal((await post(url + "setup", cmd, headers)).status, 409);
  assert.equal((await config()).setupCommand, "echo ok");
});
test("copies then runs once, explicit sharing reuses result and leases have distinct owners", async (t) => {
  const { src, save, run, c, leases } = await make(t);
  await mkdir(join(src, "local"));
  await writeFile(join(src, "local/file"), "kept");
  await writeFile(join(src, ".env"), "excluded");
  await save(
    ["local/file"],
    'test "$(cat local/file)" = kept && echo once >>count',
  );
  const v = await run();
  const ready = await wait(c, "running");
  assert.equal(setupOf(ready).state, "Ready");
  assert.equal(setupOf(ready).copied, "1");
  await absent(join(v.workspace, ".env"));
  await absent(join(src, "count"));
  const changes = await save([], "echo wrong >>count", "1");
  assert.ok(changes);
  const r = await c.issue(share(c, src, ready));
  const second = await c.thread();
  assert.equal(second.id, r.threadId);
  await c.issue(c.command(send(second)));
  await wait(c, "running");
  assert.equal(
    new Set(
      leases()
        .filter((l) => l.resource === v.workspace)
        .map((l) => l.owner),
    ).size,
    2,
  );
  assert.equal(await readFile(join(v.workspace, "count"), "utf8"), "once\n");
  await until(async () =>
    (await c.board()).threads.every((t) => t.runs[0]?.phase === "completed"),
  );
  assert.deepEqual(leases(), []);
});
test("copy collision leaves existing files intact, skip never sends the original task", async (t) => {
  const { src, save, run, c, home } = await make(t);
  await writeFile(join(src, "README.md"), "changed");
  await save(["README.md"], "echo wrong >run");
  const v = await run();
  const failed = await wait(c, "failed");
  assert.equal(setupOf(failed).state, "Failed");
  assert.equal(await readFile(join(v.workspace, "README.md"), "utf8"), "first");
  await absent(join(v.workspace, "run"));
  await c.issue(share(c, src, failed), 409);
  await c.issue(act(c, failed, true));
  const done = await wait(c, "prepared");
  assert.equal(setupOf(done).state, "Skipped");
  assert.ok(done.queue.paused);
  await absent(join(home, "agent.jsonl"));
  await c.issue(c.command(send(done)));
  await wait(c, "running");
  await absent(join(v.workspace, "run"));
});
for (const where of ["source", "target"])
  test(
    "reject " + where + " directory link without writing through it",
    async (t) => {
      const { save, src, run, c, home } = await make(t);
      const outside = join(home, "outside");
      await mkdir(outside);
      const dir = join(src, "local");
      if (where === "source") {
        await symlink(outside, dir);
        await writeFile(join(outside, "file"), "source");
      } else {
        await symlink(outside, dir);
        await git(src, "add", "local");
        await git(src, "commit", "-m", "link");
        await rm(dir);
        await mkdir(dir);
        await writeFile(join(dir, "file"), "source");
      }
      await save(["local/file"]);
      await run();
      const failed = await wait(c, "failed");
      assert.equal(setupOf(failed).state, "Failed");
      if (where === "target") await absent(join(outside, "file"));
      await absent(join(home, "agent.jsonl"));
    },
  );
test("retry verifies previous copies and old setup tokens expire", async (t) => {
  const { src, c, save, run, home } = await make(t);
  await writeFile(join(src, "a"), "first");
  await save(["a", "b"], "echo once >>count");
  const v = await run();
  const failed = await wait(c, "failed");
  assert.equal(setupOf(failed).copied, "1");
  const a = join(v.workspace, "a");
  await writeFile(a, "user edit");
  await writeFile(join(src, "b"), "second");
  const op = act(c, failed);
  const receipt = await c.issue(op);
  const edited = await wait(c, "failed");
  assert.match(setupOf(edited).message, /变化/);
  assert.equal(await readFile(a, "utf8"), "user edit");
  assert.deepEqual(await c.issue(op), receipt);
  await c.issue(act(c, failed), 409);
  await writeFile(a, "first");
  await c.issue(act(c, edited));
  const done = await wait(c, "prepared");
  assert.equal(setupOf(done).state, "Ready");
  assert.equal(await readFile(join(v.workspace, "count"), "utf8"), "once\n");
  await absent(join(home, "agent.jsonl"));
  assert.ok(done.queue.paused);
});
test("failed command stays blocked until explicit in-place retry, never exposes raw output", async (t) => {
  const { c, save, run, home } = await make(t);
  await save(
    [],
    "echo hidden-setup-value >&2; echo start >>count; test -e fixed",
  );
  const v = await run();
  const failed = await wait(c, "failed");
  assert.doesNotMatch(JSON.stringify(failed), /hidden-setup-value/);
  await writeFile(join(v.workspace, "fixed"), "");
  await c.issue(c.command(send(failed)), 409);
  const again = await c.thread();
  assert.equal(again.runs.length, 1);
  assert.equal(again.runs[0].retryable, false);
  assert.deepEqual(
    again.queue.drafts.map((d) => d.prompt),
    ["原任务"],
  );
  assert.equal(await readFile(join(v.workspace, "count"), "utf8"), "start\n");
  await c.issue(act(c, again));
  const fixed = await wait(c, "prepared");
  assert.equal(setupOf(fixed).state, "Ready");
  assert.equal(
    await readFile(join(v.workspace, "count"), "utf8"),
    "start\nstart\n",
  );
  await absent(join(home, "agent.jsonl"));
});
test("stop between setup claim and mark leaves the original draft and no possible writer", async (t) => {
  const { c, home, save, run, hold, leases } = await make(t);
  await save([], "echo unexpected > ran");
  const barrier = await hold("setupClaimed");
  const first = await run();
  await barrier();
  await c.issue(c.command(stop(await c.thread())));
  await rm(join(home, "setupClaimed.pause"));
  const stopped = await wait(c, "stopped");
  assert.equal(setupOf(stopped).state, "Failed");
  assert.equal(stopped.workspaceRestricted, false);
  assert.deepEqual(leases(), []);
  assert.deepEqual(
    stopped.queue.drafts.map((d) => d.prompt),
    ["原任务"],
  );
  await c.issue(act(c, stopped, true));
  assert.equal(setupOf(await wait(c, "prepared")).state, "Skipped");
  await absent(join(first.workspace, "ran"));
  await absent(join(home, "agent.jsonl"));
});
test("cancel a running setup before allowing manual skip", async (t) => {
  const { c, save, run, home } = await make(t);
  await save([], "echo start >count; exec sleep 60");
  const v = await run();
  await until(() =>
    access(join(v.workspace, "count")).then(
      () => true,
      () => false,
    ),
  );
  await c.issue(c.command(stop(await c.thread())));
  const done = await wait(c, "stopped");
  assert.equal(setupOf(done).state, "Failed");
  assert.equal(done.queue.drafts[0].prompt, "原任务");
  await c.issue(act(c, done, true));
  await wait(c, "prepared");
  await absent(join(home, "agent.jsonl"));
});
test("command timeout leaves no automatic retry or agent delivery", async (t) => {
  const { save, run, c, home, leases } = await make(t, { shortTimeout: true });
  await save([], "echo start >>count; exec sleep 30");
  const v = await run();
  const failed = await wait(c, "failed");
  assert.match(setupOf(failed).message, /超时/);
  assert.deepEqual(leases(), []);
  assert.equal(await readFile(join(v.workspace, "count"), "utf8"), "start\n");
  await absent(join(home, "agent.jsonl"));
});
test("large and split diagnostics are drained without exposing original command output", async (t) => {
  const { save, run, c } = await make(t);
  await save(
    [],
    "head -c 262144 /dev/zero; printf 'hidden-setup-value: Permis' >&2; printf 'sion denied' >&2; exit 1",
  );
  await run();
  const failed = await wait(c, "failed");
  assert.doesNotMatch(
    JSON.stringify(failed),
    /hidden-setup-value|Permission denied/,
  );
  assert.match(
    setupOf(failed).message,
    /标准输出 262144 字节，标准错误 [1-9]\d* 字节，权限不足/,
  );
});
test("unfinished background writer keeps the checkout restricted", async (t) => {
  const { save, run, c, home, leases } = await make(t);
  await save([], "sleep 2 & echo parent-done");
  const v = await run();
  const failed = await wait(c, "failed");
  assert.equal(setupOf(failed).state, "Unknown");
  assert.ok(leases().some((l) => l.uncertain && l.resource === v.workspace));
  await c.issue(act(c, failed), 409);
  await absent(join(home, "agent.jsonl"));
});
test("a restart after copying requires explicit retry and keeps exactly one queued input", async (t) => {
  const { save, src, c, hold, s, start, home } = await make(t);
  await writeFile(join(src, "local"), "first");
  await save(["local"], "echo once >>count");
  const ready = await hold("setupCopied");
  await c.create(src);
  const thread = await c.thread();
  const receipt = await c.issue(
    c.command({
      kind: "control",
      threadId: thread.id,
      boundary: thread.boundary,
      operation: { kind: "enqueue", prompt: "队列任务" },
    }),
  );
  await ready();
  await s.stop();
  await rm(join(home, "setupCopied.pause"));
  const next = await connect(await start());
  const failed = await next.thread();
  assert.equal(setupOf(failed).state, "Failed");
  assert.equal(failed.queue.items[0].id, receipt.itemId);
  assert.equal(failed.queue.drafts.length, 0);
  await absent(join(thread.workspace, "count"));
  await next.issue(act(next, failed));
  const done = await wait(next, "prepared");
  assert.equal(done.queue.items[0].id, receipt.itemId);
  assert.equal(done.queue.items.length, 1);
  assert.equal(done.queue.drafts.length, 0);
  assert.ok(done.queue.paused);
  assert.equal(
    await readFile(join(thread.workspace, "count"), "utf8"),
    "once\n",
  );
  await absent(join(home, "agent.jsonl"));
});
test("two repositories pin separate setup versions and retry only the blocked checkout", async (t) => {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  const project = join(fx.home, "pair"),
    a = await repo(project, "a"),
    b = await repo(project, "b"),
    server = await fx.start(),
    c = await connect(server),
    { headers, url, hello } = await login(server);
  assert.equal((await c.add(project)).status, 200);
  const save = async (source, setupCommand, version = "0") => {
    const { epoch, serverId, bootId } = hello;
    const res = await post(
      url + "setup",
      {
        epoch,
        serverId,
        bootId,
        requestId: crypto.randomUUID(),
        project,
        source,
        config: { version, copyFiles: ["private"], setupCommand },
      },
      headers,
    );
    assert.equal(res.status, 200);
  };
  await writeFile(join(a, "private"), "a");
  await save(a, "echo web >>count");
  await save(b, "echo api >>count");
  await c.issue(
    c.command({
      kind: "createGit",
      project,
      model: null,
      supervised: false,
      repositories: [a, b],
    }),
  );
  const thread = await c.thread();
  await c.issue(c.command(send(thread)));
  const failed = await wait(c, "failed");
  assert.deepEqual(
    failed.repositories.map((r) => r.ready),
    [true, false],
  );
  await absent(join(fx.home, "agent.jsonl"));
  await save(b, "echo wrong >>count", "1");
  await writeFile(join(b, "private"), "b");
  const repair = act(c, failed);
  repair.action.operation.token = failed.repositories[1].setup.token;
  await c.issue(repair);
  const fixed = await wait(c, "prepared");
  assert.equal(fixed.queue.drafts.length, 1);
  assert.ok(fixed.queue.paused);
  await absent(join(fx.home, "agent.jsonl"));
  for (const [name, text] of [
    ["a", "web"],
    ["b", "api"],
  ]) {
    assert.equal(
      await readFile(join(thread.workspace, name, "count"), "utf8"),
      text + "\n",
    );
    assert.equal(
      await readFile(join(thread.workspace, name, "private"), "utf8"),
      name,
    );
  }
});
for (const name of ["setupMarked", "setupExited"])
  test(
    name + " crash preserves uncertainty without replay, skip or sharing",
    async (t) => {
      const { c, src, save, run, s, start, hold, leases, home } = await make(t);
      await save([], "echo start >>count");
      const ready = await hold(name);
      const v = await run();
      await ready();
      await s.stop();
      const d = await connect(await start());
      const state = await d.thread();
      assert.equal(state.runs[0].phase, "interrupted");
      assert.equal(setupOf(state).state, "Unknown");
      assert.ok(
        leases().some((l) => l.resource === v.workspace && l.uncertain),
      );
      await d.issue(act(d, state, true), 409);
      await d.issue(act(d, state), 409);
      await d.issue(share(d, src, state), 409);
      await d.issue(d.command(send(state)), 409);
      assert.equal(state.queue.drafts[0].prompt, "原任务");
      assert.equal(leases().length, 2);
      await absent(join(home, "agent.jsonl"));
      if (name === "setupMarked") await absent(join(v.workspace, "count"));
      else
        assert.equal(
          await readFile(join(v.workspace, "count"), "utf8"),
          "start\n",
        );
    },
  );

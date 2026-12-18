import assert from "node:assert/strict";
import { test } from "node:test";
import {
  access,
  mkdir,
  readFile,
  writeFile,
  rm,
  rename,
  symlink,
} from "node:fs/promises";
import { join } from "node:path";
import { fixture } from "./fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";
import { git, repo, commit } from "./git-fixture.mjs";
async function setup(t) {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  const server = await fx.start(),
    client = await connect(server);
  const add = async (project) =>
    assert.equal((await client.add(project)).status, 200);
  const logs = async () =>
    (
      await readFile(join(fx.home, "agent.jsonl"), "utf8").catch((e) => {
        if (e.code === "ENOENT") return "";
        throw e;
      })
    )
      .split("\n")
      .filter(Boolean)
      .map((s) => JSON.parse(s))
      .filter((e) => e.event === "received");
  return { ...fx, server, client, add, logs };
}
const state = async (c, id) =>
  (await c.board()).threads.find((t) => t.id === id);
async function run(c, thread, prompt = "只读") {
  return c.issue(c.command(send(thread, prompt)));
}
async function wait(c, id, phase) {
  const thread = await until(async () => {
    const s = await state(c, id);
    return (
      ["running", "failed", "completed", "unknown", "stopped"].includes(
        s.runs.at(-1)?.phase,
      ) && s
    );
  });
  assert.equal(thread.runs.at(-1).phase, phase, JSON.stringify(thread));
  return thread;
}
const absent = (p) => assert.rejects(access(p), { code: "ENOENT" });
const createGit = (project, options) => ({
  kind: "createGit",
  project,
  base: null,
  share: null,
  model: null,
  supervised: false,
  ...options,
});
test("empty threads create nothing, two read-only tasks get independent remote checkouts and explicit sharing preserves history isolation", async (t) => {
  const { home, db, client: c, logs, add } = await setup(t);
  const remote = await repo(home, "remote");
  const source = join(home, "目录 源");
  await git(home, "clone", remote, source);
  await writeFile(join(source, "README.md"), "stash");
  await git(source, "stash");
  await writeFile(join(source, "README.md"), "index");
  await git(source, "add", "README.md");
  await writeFile(join(source, "README.md"), "dirty");
  await writeFile(join(source, "local"), "secret");
  const fingerprint = () =>
    Promise.all([
      git(source, "symbolic-ref", "HEAD"),
      git(source, "rev-parse", "HEAD"),
      git(source, "stash", "list"),
      git(source, "status", "--porcelain"),
      git(source, "show", ":README.md"),
      readFile(join(source, "README.md"), "utf8"),
      readFile(join(source, "local"), "utf8"),
    ]);
  const before = await fingerprint();
  await add(source);
  const oldList = await git(source, "worktree", "list", "--porcelain");
  const a = await c.create(source),
    b = await c.create(source);
  const first = await state(c, a.threadId),
    second = await state(c, b.threadId);
  await absent(first.workspace);
  await absent(second.workspace);
  await absent(join(db, "worktrees"));
  assert.equal(await git(source, "worktree", "list", "--porcelain"), oldList);
  const head = await commit(remote, "new upstream");
  await Promise.all([run(c, first), run(c, second)]);
  const [one, two] = await Promise.all([
    wait(c, first.id, "running"),
    wait(c, second.id, "running"),
  ]);
  assert.notEqual(one.workspace, two.workspace);
  assert.notEqual(one.repositories[0].branch, two.repositories[0].branch);
  for (const thread of [one, two]) {
    const [r] = thread.repositories;
    assert.ok(r.ready);
    assert.equal(r.base, head);
    assert.equal(r.origin, "origin/main");
    assert.match(r.comparison, /落后 1/);
    assert.equal(await git(thread.workspace, "rev-parse", "HEAD"), head);
    assert.equal(
      await git(thread.workspace, "symbolic-ref", "HEAD"),
      "refs/heads/" + r.branch,
    );
    await absent(join(thread.workspace, "local"));
    assert.equal(
      await readFile(join(thread.workspace, "README.md"), "utf8"),
      "new upstream",
    );
  }
  assert.deepEqual(
    (await logs()).map((e) => e.cwd).sort(),
    [one.workspace, two.workspace].sort(),
  );
  assert.deepEqual(await fingerprint(), before);
  await writeFile(join(one.workspace, "mine"), "retained");
  await absent(join(two.workspace, "mine"));
  const op = c.command(createGit(source, { share: one.id }));
  const shared = await c.issue(op);
  assert.deepEqual(await c.issue(op), shared);
  const third = await state(c, shared.threadId);
  assert.equal(third.workspace, one.workspace);
  assert.deepEqual(third.runs, []);
  assert.equal(third.sharedFrom, one.id);
  assert.equal(
    await readFile(join(third.workspace, "mine"), "utf8"),
    "retained",
  );
});
test("network failure never falls back, confirmed missing branch may use a local commit", async (t) => {
  const { home, client: c, logs, add } = await setup(t);
  const source = await repo(home, "src");
  const missing = join(home, "unavailable");
  await git(source, "remote", "add", "origin", missing);
  await add(source);
  await c.create(source);
  const thread = await c.thread();
  await run(c, thread);
  const failed = await wait(c, thread.id, "failed");
  assert.match(failed.runs[0].output, /远端/);
  assert.ok(failed.queue.paused);
  assert.deepEqual(await logs(), []);
  await absent(thread.workspace);
  await repo(home, "unavailable");
  await git(source, "branch", "local-only");
  await c.issue(c.command(createGit(source, { base: "local-only" })));
  const fresh = await c.thread();
  await run(c, fresh);
  const ok = await wait(c, fresh.id, "running");
  assert.equal(ok.repositories[0].origin, "本地 local-only");
});
test("failure at the second repository retains the first checkout across restart, retry only fills the gap", async (t) => {
  const { home, server, start, client: c, logs, add } = await setup(t);
  const root = join(home, "pair");
  const a = await repo(root, "a web"),
    b = await repo(root, "b api");
  await git(b, "remote", "add", "origin", join(home, "missing"));
  await add(root);
  await c.create(root, 409);
  await c.issue(c.command(createGit(root, { repositories: [a, home] })), 409);
  await c.issue(c.command(createGit(root, { repositories: [a, a] })), 400);
  await c.issue(c.command(createGit(root, { repositories: [] })), 400);
  await c.issue(c.command(createGit(root, { repositories: [a, b] })));
  const thread = await c.thread();
  await run(c, thread);
  const failed = await wait(c, thread.id, "failed");
  assert.deepEqual(
    failed.repositories.map((r) => r.ready),
    [true, false],
  );
  assert.match(failed.repositories[1].failure, /远端/);
  assert.deepEqual(await logs(), []);
  const file = join(failed.repositories[0].path, "retained");
  await writeFile(file, "yes");
  const original = await git(a, "worktree", "list", "--porcelain");
  await server.stop();
  await git(b, "remote", "remove", "origin");
  const next = await connect(await start());
  const current = await next.thread();
  assert.ok(current.queue.paused);
  assert.deepEqual(await logs(), []);
  await run(next, current, "明确重发");
  const ready = await wait(next, thread.id, "running");
  assert.equal((await logs())[0].cwd, ready.workspace);
  assert.equal(await git(a, "worktree", "list", "--porcelain"), original);
  assert.equal(await readFile(file, "utf8"), "yes");
  for (const name of ["a web", "b api"])
    await access(join(ready.workspace, name, "README.md"));
  assert.ok(ready.repositories.every((r) => r.ready));
});
test("tracked remote takes precedence over origin and exposes omitted local commits", async (t) => {
  const { home, client: c, add } = await setup(t);
  const remote = await repo(home, "upstream"),
    source = join(home, "src");
  await git(home, "clone", "-o", "other", remote, source);
  await git(source, "remote", "add", "origin", join(home, "missing"));
  const omitted = await commit(source, "ours");
  const head = await commit(remote, "theirs");
  await add(source);
  await c.issue(c.command(createGit(source, { base: "main" })));
  const thread = await c.thread();
  await run(c, thread);
  const [r] = (await wait(c, thread.id, "running")).repositories;
  assert.equal(r.origin, "other/main");
  assert.equal(r.base, head);
  assert.deepEqual(r.omitted, [omitted]);
  assert.match(r.comparison, /分叉/);
});
test("a paused enqueue, stale send and stop before checkout have no Git effects", async (t) => {
  const { home, client: c, add, logs } = await setup(t);
  const source = await repo(home, "source");
  await add(source);
  await c.create(source);
  const thread = await c.thread();
  const control = (operation) =>
    c.issue(
      c.command({
        kind: "control",
        threadId: thread.id,
        boundary: thread.boundary,
        operation,
      }),
    );
  await control({ kind: "pause", queueVersion: "0" });
  await control({ kind: "enqueue", prompt: "later" });
  await c.issue(c.command({ ...send(thread), version: "0" }), 409);
  await absent(thread.workspace);
  await writeFile(join(home, "checkoutPlanned.pause"), "");
  await run(c, thread);
  await until(() =>
    access(join(home, "checkoutPlanned.ready")).then(
      () => true,
      () => false,
    ),
  );
  await c.issue(c.command(stop(await c.thread())));
  await rm(join(home, "checkoutPlanned.pause"));
  const final = await wait(c, thread.id, "stopped");
  assert.equal(final.queue.items[0].prompt, "later");
  assert.deepEqual(await logs(), []);
  await absent(thread.workspace);
});
function control(c, t, operation) {
  return c.command({
    kind: "control",
    threadId: t.id,
    boundary: t.boundary,
    operation,
  });
}
function retry(c, t, local = null) {
  return control(c, t, {
    kind: "retryPreparation",
    runId: t.runs.at(-1).id,
    version: t.version,
    queueVersion: t.queue.version,
    local,
  });
}
async function phase(c, expected) {
  return until(async () => {
    const t = await c.thread();
    return t.runs.at(-1)?.phase === expected && t;
  });
}
async function hold(home, name) {
  const path = join(home, name);
  await writeFile(path + ".pause", "");
  return {
    ready: () =>
      until(() =>
        access(path + ".ready").then(
          () => true,
          () => false,
        ),
      ),
    release: () => rm(path + ".pause"),
  };
}
async function offline(t, queued = false) {
  const fx = await setup(t),
    c = fx.client,
    src = await repo(fx.home, "source");
  await git(src, "remote", "add", "origin", join(fx.home, "offline"));
  await fx.add(src);
  await c.create(src);
  const thread = await c.thread();
  if (queued)
    await c.issue(control(c, thread, { kind: "enqueue", prompt: "原队列项" }));
  else await run(c, thread, "原输入");
  const failed = await phase(c, "failed");
  assert.ok(failed.runs[0].retryable);
  return { ...fx, c, src, failed };
}
test("only the displayed local commit can be selected, even after the branch advances", async (t) => {
  const { c, src, failed, logs, server, start } = await offline(t);
  const oid = await git(src, "rev-parse", "HEAD");
  assert.equal(failed.repositories[0].localCommit, oid);
  const newer = await commit(src, "later");
  await c.issue(retry(c, failed, newer), 409);
  const cmd = retry(c, failed, oid),
    result = await c.issue(cmd);
  assert.equal(result.runId, failed.runs[0].id);
  const fixed = await phase(c, "prepared");
  assert.equal(fixed.repositories[0].base, oid);
  assert.equal(fixed.queue.drafts[0].prompt, "原输入");
  assert.ok(fixed.queue.paused);
  assert.deepEqual(await c.issue(cmd), result);
  await c.issue(retry(c, failed), 409);
  await absent(failed.workspace);
  assert.deepEqual(await logs(), []);
  await server.stop();
  const d = await connect(await start());
  const next = await d.thread();
  assert.equal(next.runs.length, 1);
  assert.equal(next.runs[0].phase, "prepared");
  assert.equal(next.queue.drafts.length, 1);
  const taken = await d.issue(
    control(d, next, {
      kind: "take",
      id: next.queue.drafts[0].id,
      queueVersion: next.queue.version,
    }),
  );
  assert.equal(taken.draft, "原输入");
  assert.deepEqual(await logs(), []);
  await run(d, next, taken.draft);
  await phase(d, "running");
  assert.equal(await git(next.workspace, "rev-parse", "HEAD"), oid);
  assert.equal((await logs()).length, 1);
});
test("taking a failed input invalidates retry, including a refreshed queue version", async (t) => {
  const { c, failed, logs } = await offline(t);
  const cmd = retry(c, failed);
  await c.issue(
    control(c, failed, {
      kind: "take",
      id: failed.queue.drafts[0].id,
      queueVersion: failed.queue.version,
    }),
  );
  await c.issue(cmd, 409);
  const next = await c.thread();
  assert.equal(next.runs[0].retryable, false);
  await c.issue(retry(c, next), 409);
  assert.deepEqual(await logs(), []);
});
test("remote retry reserves the same input against another window and never dispatches it", async (t) => {
  const { home, c, failed, logs, server } = await offline(t);
  const other = await connect(server);
  const remote = await repo(home, "offline");
  const oid = await commit(remote, "recovered");
  const barrier = await hold(home, "accepted");
  await c.issue(retry(c, failed));
  await barrier.ready();
  const active = await other.thread();
  assert.notEqual(active.runs[0].target, failed.runs[0].target);
  assert.equal(active.queue.drafts.length, 0);
  await other.issue(
    control(other, failed, {
      kind: "take",
      id: failed.queue.drafts[0].id,
      queueVersion: failed.queue.version,
    }),
    409,
  );
  await other.issue(
    control(other, active, {
      kind: "release",
      queueVersion: active.queue.version,
    }),
    409,
  );
  await barrier.release();
  const done = await phase(c, "prepared");
  assert.equal(done.repositories[0].base, oid);
  assert.equal(done.repositories[0].origin, "origin/main");
  assert.equal(done.queue.drafts.length, 1);
  assert.ok(done.queue.paused);
  await absent(done.workspace);
  assert.deepEqual(await logs(), []);
});
test("editing the original waiting item invalidates even a fresh retry", async (t) => {
  const { c, failed, logs } = await offline(t, true);
  const { id, version } = failed.queue.items[0];
  await c.issue(
    control(c, failed, {
      kind: "edit",
      item: { id, version, queueVersion: failed.queue.version },
      prompt: "已编辑",
    }),
  );
  const next = await c.thread();
  await c.issue(retry(c, next), 409);
  assert.equal(next.runs[0].retryable, false);
  assert.equal(next.queue.drafts.length, 0);
  assert.deepEqual(await logs(), []);
});
test("queued repair freezes its original row, restores order and requires release", async (t) => {
  const { c, home, failed, logs } = await offline(t, true);
  await repo(home, "offline");
  const barrier = await hold(home, "accepted");
  await c.issue(retry(c, failed));
  await barrier.ready();
  const locked = await c.thread();
  const { id, version, frozen } = locked.queue.items[0];
  assert.ok(frozen);
  await c.issue(
    control(c, locked, {
      kind: "remove",
      item: { id, version, queueVersion: locked.queue.version },
    }),
    409,
  );
  await c.issue(control(c, locked, { kind: "enqueue", prompt: "下一条" }));
  await barrier.release();
  const next = await phase(c, "prepared");
  assert.deepEqual(
    next.queue.items.map((i) => i.prompt),
    ["原队列项", "下一条"],
  );
  assert.ok(next.queue.paused);
  assert.equal(next.queue.items[0].frozen, false);
  assert.equal(next.queue.drafts.length, 0);
  assert.deepEqual(await logs(), []);
  await c.issue(
    control(c, next, { kind: "release", queueVersion: next.queue.version }),
  );
  await phase(c, "running");
  assert.equal((await logs()).length, 1);
});
test("stopping a repair revokes retry and restores the unsent input exactly once", async (t) => {
  const { home, c, failed, logs } = await offline(t);
  const barrier = await hold(home, "accepted");
  await c.issue(retry(c, failed));
  await barrier.ready();
  const active = await c.thread();
  await c.issue(c.command(stop(active)));
  await barrier.release();
  const next = await phase(c, "stopped");
  assert.equal(next.queue.drafts.length, 1);
  await c.issue(retry(c, next), 409);
  assert.deepEqual(await logs(), []);
});
for (const replace of [false, true])
  test(
    "writer: verified checkout survives " +
      (replace ? "stop and send" : "stop") +
      " before registration",
    async (t) => {
      const { home, client: c, add, logs } = await setup(t);
      const src = await repo(home, "src");
      await add(src);
      await c.create(src);
      const barrier = await hold(home, "checkoutCreated");
      await run(c, await c.thread(), "A");
      await barrier.ready();
      const th = await c.thread(),
        r = th.runs[0];
      const file = join(th.workspace, "retained");
      await writeFile(file, "mine");
      if (replace)
        await c.issue(
          control(c, th, {
            kind: "stopAndSend",
            run: { runId: r.id, target: r.target, version: th.version },
            prompt: "D",
          }),
        );
      else await c.issue(c.command(stop(th)));
      assert.equal((await c.thread()).runs[0].phase, "stopping");
      await barrier.release();
      await until(async () => (await c.thread()).runs[0].phase === "stopped");
      const after = await c.thread();
      assert.ok(after.repositories[0].ready);
      assert.ok(after.queue.paused);
      if (!replace) await run(c, after, "D");
      await phase(c, "running");
      assert.equal((await c.thread()).runs[1].prompt, "D");
      assert.equal((await logs()).length, 1);
      assert.equal(await readFile(file, "utf8"), "mine");
    },
  );
for (const restart of [true, false])
  test("v12 pending worktree add, restart=" + restart, async (t) => {
    const { home, opts, start } = await fixture(
      t,
      ["--demo-agent", "--disable-codex"],
      true,
    );
    const path = (n) => join(home, n),
      exists = (n) =>
        access(path(n)).then(
          () => true,
          () => false,
        );
    const src = await repo(home, "project");
    await mkdir(path("bin"));
    opts.env.PATH += ":" + process.env.PATH;
    await writeFile(
      path("bin/git"),
      `#!/bin/sh
export PATH="\${PATH#*:}"
case " $* " in *" worktree add "*)
 touch "$HOME/entered"
 i=0
 while [ ! -f "$HOME/continue" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done
 ${restart ? 'git "$@" > /dev/null 2>&1 && touch "$HOME/written"; exit $?' : "exit 1"}
;; esac
exec git "$@"
`,
      { mode: 0o700 },
    );
    const s = await start(),
      c = await connect(s);
    assert.equal((await c.add(src)).status, 200);
    await c.create(src);
    await run(c, await c.thread(), "A");
    await until(() => exists("entered"));
    const th = await c.thread(),
      r = th.runs[0];
    if (restart) {
      await s.stop();
      const b = await connect(await start());
      const after = await b.thread();
      await writeFile(path("continue"), "");
      await until(() => exists("written"));
      assert.equal(
        await readFile(join(th.repositories[0].path, "README.md"), "utf8"),
        "first",
      );
      assert.equal(after.workspaceRestricted, true);
      await b.issue(b.command(send(await b.thread())), 409);
    } else {
      await c.issue(
        control(c, th, {
          kind: "stopAndSend",
          run: { runId: r.id, target: r.target, version: th.version },
          prompt: "D",
        }),
      );
      await writeFile(path("continue"), "");
      const after = await wait(c, th.id, "failed");
      assert.equal(after.runs.length, 1);
      assert.ok(after.queue.paused);
      assert.deepEqual(
        after.queue.drafts.map((x) => x.prompt),
        ["D"],
      );
    }
    await absent(path("agent.jsonl"));
  });
for (const name of ["checkoutPlanned", "checkoutCreated"])
  test(
    "forced restart at " +
      name +
      " neither replays input nor overwrites unverified work",
    async (t) => {
      const { home, client: c, add, server, start, logs } = await setup(t);
      const src = await repo(home, "src");
      const oid = await git(src, "rev-parse", "HEAD");
      await add(src);
      await c.create(src);
      const thread = await c.thread();
      const barrier = await hold(home, name);
      await run(c, thread);
      await barrier.ready();
      await server.stop();
      await barrier.release();
      await commit(src, "moved");
      const d = await connect(await start());
      const current = await d.thread();
      assert.equal(current.runs[0].phase, "interrupted");
      assert.ok(current.queue.paused);
      assert.deepEqual(await logs(), []);
      assert.equal(current.repositories[0].base, oid);
      if (name === "checkoutCreated") {
        const file = join(current.workspace, "local");
        await writeFile(file, "keep");
        assert.equal(current.workspaceRestricted, true);
        await d.issue(d.command(send(current)), 409);
        assert.equal(await readFile(file, "utf8"), "keep");
        assert.deepEqual(await logs(), []);
      } else {
        await absent(current.workspace);
        await run(d, current);
        await phase(d, "running");
        assert.equal(await git(current.workspace, "rev-parse", "HEAD"), oid);
      }
    },
  );
for (const change of ["unchanged", "head", "index", "files"])
  test("resume from claimed Git workspace verifies " + change, async (t) => {
    const { home, client: c, server, start, logs, add } = await setup(t);
    const src = await repo(home, "src");
    await add(src);
    await c.create(src);
    const thread = await c.thread();
    const barrier = await hold(home, "claimed");
    await run(c, thread);
    await barrier.ready();
    await server.stop();
    await barrier.release();
    const d = await connect(await start());
    const next = await d.thread();
    assert.equal(next.runs[0].resumable, true);
    if (change === "head")
      await git(
        next.workspace,
        "commit",
        "--allow-empty",
        "-m",
        "different head",
      );
    if (change === "index")
      await git(next.workspace, "rm", "--cached", "README.md");
    if (change === "files")
      await writeFile(join(next.workspace, "extra"), "new");
    await d.issue(
      control(d, next, {
        kind: "resume",
        runId: next.runs[0].id,
        version: next.version,
      }),
    );
    const ok = change === "unchanged";
    const done = await phase(d, ok ? "running" : "failed");
    assert.equal(done.runs[0].id, next.runs[0].id);
    assert.equal((await logs()).length, ok ? 1 : 0);
  });
test("missing Git blocks Git projects but ordinary folders still run", async (t) => {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  const c = await connect(await fx.start());
  const p = await repo(fx.home, "git");
  assert.equal((await c.add(p)).status, 200);
  await c.create(p, 409);
  assert.deepEqual((await c.board()).threads, []);
  await c.create();
  await run(c, await c.thread());
  await phase(c, "running");
});
test("an empty repository keeps input and can pin its initial commit later", async (t) => {
  const { home, client: c, logs, add } = await setup(t);
  const src = join(home, "empty");
  await mkdir(src);
  await git(src, "init");
  await git(src, "symbolic-ref", "HEAD", "refs/heads/main");
  await add(src);
  await c.create(src);
  await run(c, await c.thread());
  const failed = await phase(c, "failed");
  assert.equal(failed.repositories[0].localCommit, null);
  assert.match(failed.runs[0].output, /初始提交/);
  const oid = await commit(src, "first");
  await c.issue(retry(c, failed));
  const done = await phase(c, "prepared");
  assert.equal(done.repositories[0].base, oid);
  await absent(done.workspace);
  assert.deepEqual(await logs(), []);
});
test("replaced worktree or branch drift blocks dispatch without touching the replacement", async (t) => {
  const { home, client: c, logs, add } = await setup(t);
  const source = await repo(home, "source");
  await mkdir(join(source, "sub"));
  await add(join(source, "sub"));
  await c.create(join(source, "sub"));
  const thread = await c.thread();
  await writeFile(join(home, "claimed.pause"), "");
  await run(c, thread);
  await until(() =>
    access(join(home, "claimed.ready")).then(
      () => true,
      () => false,
    ),
  );
  await git(thread.workspace, "checkout", "--detach");
  await rm(join(home, "claimed.pause"));
  const failed = await wait(c, thread.id, "failed");
  assert.deepEqual(await logs(), []);
  await rename(thread.workspace, thread.workspace + ".old");
  await symlink(source, thread.workspace);
  await run(c, failed);
  await wait(c, thread.id, "failed");
  assert.deepEqual(await logs(), []);
  assert.equal(await git(source, "status", "--porcelain"), "");
});

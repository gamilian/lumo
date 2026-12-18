import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { access, writeFile, readFile, unlink, mkdir } from "node:fs/promises";
import { fixture, post, login } from "./fixture.mjs";
import { repo, git, commit } from "./git-fixture.mjs";
import { connect, until, send, stop } from "./tasks-client.mjs";
async function api(s) {
  const c = await connect(s),
    {
      url,
      headers,
      hello: { serverId, epoch, bootId },
    } = await login(s);
  const target = { serverId, epoch, bootId };
  async function issue(path, params, status = 200) {
    const response = await post(url + path, { ...target, ...params }, headers);
    const data = await response.json();
    assert.equal(response.status, status, JSON.stringify(data));
    return data;
  }
  const board = async () =>
    (await c.read("tasks?settlement=true&files=true")).threads;
  const thread = async (id) => (await board()).find((t) => t.id === id);
  async function settle(id) {
    const v = await thread(id);
    await c.issue(
      c.command({
        kind: "control",
        threadId: id,
        boundary: v.boundary,
        operation: {
          kind: "settle",
          version: v.version,
          revision: v.settlement.revision,
          queueVersion: v.queue.version,
        },
      }),
    );
  }
  const trees = async () => (await issue("worktrees", {})).entries;
  const submit = (q, status) => issue("cleanups", q, status);
  const receipt = (id) =>
    c.read("cleanups/" + id + "?" + new URLSearchParams({ serverId, epoch }));
  const done = async (id) =>
    until(async () => {
      const r = await receipt(id);
      return r.state !== "pending" && r;
    });
  const sendRun = async (id) => c.issue(c.command(send(await thread(id))));
  const finish = async (id) =>
    until(async () => {
      const v = await thread(id);
      return (
        ["completed", "failed", "unknown"].includes(v.runs.at(-1)?.phase) && v
      );
    });
  return {
    c,
    issue,
    thread,
    settle,
    trees,
    submit,
    receipt,
    done,
    sendRun,
    finish,
    target,
  };
}
function confirm(v) {
  const { threadId, repository, path, branch, head, confirmation } = v;
  assert.ok(confirmation, JSON.stringify(v));
  return {
    requestId: crypto.randomUUID(),
    threadId,
    repository,
    path,
    branch,
    head,
    confirmation,
  };
}
async function setup(t) {
  const x = await fixture(
    t,
    ["--terminal", "--disable-codex", "--demo-agent"],
    true,
  );
  x.opts.env.PATH = process.env.PATH;
  const src = await repo(x.home, "src");
  const s = await x.start(),
    a = await api(s);
  await a.c.add(src);
  const { threadId: id } = await a.c.create(src);
  await a.sendRun(id);
  const v = await a.finish(id);
  assert.equal(v.runs[0].phase, "completed");
  await a.settle(id);
  return {
    ...a,
    x,
    s,
    src,
    id,
    path: v.workspace,
    branch: v.repositories[0].branch,
  };
}
test("cleanup: file evidence, ignored private data and terminal invalidate confirmation", async (t) => {
  const { id, path, src, trees, submit, issue, settle, thread } =
    await setup(t);
  const old = confirm((await trees())[0]);
  await writeFile(join(path, "README.md"), "other");
  await submit(old, 409);
  assert.ok((await trees())[0].changes.length);
  await git(path, "restore", "README.md");
  await writeFile(join(src, ".git/info/exclude"), "build/\n");
  await mkdir(join(path, "build"));
  await writeFile(join(path, "build/.env"), "private");
  const dirty = (await trees())[0];
  assert.equal(dirty.confirmation, null);
  assert.ok(dirty.ignored.includes("build/.env"));
  await submit(old, 409);
  assert.equal(await readFile(join(path, "build/.env"), "utf8"), "private");
  await unlink(join(path, "build/.env"));
  await (await import("node:fs/promises")).rmdir(join(path, "build"));
  const beforeTerminal = confirm((await trees())[0]);
  const req = {
    threadId: id,
    repository: src,
    path,
    requestId: crypto.randomUUID(),
  };
  await issue("terminals", req);
  await issue("terminals/end", req);
  await until(async () => !(await thread(id)).settlement.blocked);
  await settle(id);
  await submit(beforeTerminal, 409);
  assert.ok((await trees())[0].confirmation);
});
test("cleanup: shared checkout is removed once and concurrent sends restore the exact local commit", async (t) => {
  const { x, s, src, path, id, branch, c, settle, trees, submit, done, issue } =
    await setup(t);
  const head = await commit(path, "local");
  const { threadId: b } = await c.issue(
    c.command({
      kind: "createGit",
      project: src,
      model: null,
      supervised: false,
      base: null,
      share: id,
    }),
  );
  const list = await trees();
  assert.equal(list.length, 1);
  assert.equal(list[0].users.length, 2);
  assert.equal(list[0].confirmation, null);
  await settle(b);
  const q = confirm((await trees())[0]);
  assert.equal(q.head, head);
  await submit(q);
  assert.equal((await done(q.requestId)).state, "removed");
  await assert.rejects(access(path));
  assert.equal(await git(src, "rev-parse", branch), head);
  await commit(src, "later");
  await issue("setup", {
    requestId: crypto.randomUUID(),
    project: src,
    source: src,
    config: { version: "0", copyFiles: [], setupCommand: "echo yes >> count" },
  });
  await s.stop();
  const a = await api(await x.start());
  assert.equal(
    (await a.submit({ ...q, bootId: c.command({}).bootId })).state,
    "removed",
  );
  assert.equal((await a.trees())[0].state, "removed");
  await assert.rejects(access(path));
  await Promise.all([a.sendRun(id), a.sendRun(b)]);
  for (const key of [id, b])
    assert.equal((await a.finish(key)).runs.at(-1).phase, "completed");
  assert.equal(await git(path, "rev-parse", "HEAD"), head);
  assert.equal(await readFile(join(path, "README.md"), "utf8"), "local");
  const rebuilt = (await a.trees())[0];
  assert.equal(rebuilt.users.length, 2);
  assert.equal(rebuilt.generation, q.requestId);
  assert.equal(
    (await a.submit({ ...q, bootId: c.command({}).bootId })).state,
    "removed",
  );
  await a.submit({ ...q, requestId: crypto.randomUUID() }, 409);
  assert.equal(await readFile(join(path, "count"), "utf8"), "yes\n");
});
test("cleanup: historical patches stay readable without a checkout and after rebuilding", async (t) => {
  const {
    id,
    src,
    path,
    c,
    thread,
    issue,
    settle,
    trees,
    submit,
    done,
    sendRun,
    finish,
  } = await setup(t);
  await sendRun(id);
  const runId = await until(async () => {
    const run = (await thread(id)).runs.at(-1);
    return run.phase === "running" && run.id;
  });
  await commit(path, "during run");
  await c.issue(c.command(stop(await thread(id))));
  await until(async () => (await thread(id)).runs.at(-1).phase === "stopped");
  const history = (selection = null) =>
    issue("changes", { threadId: id, repository: src, runId, selection });
  const list = await history();
  const sel = { version: list.version, key: list.entries[0].key };
  const page = await history(sel);
  assert.match(page.patch, /\+during run/);
  await settle(id);
  const q = confirm((await trees())[0]);
  await submit(q);
  assert.equal((await done(q.requestId)).state, "removed");
  await commit(src, "unrelated");
  assert.deepEqual(await history(sel), page);
  await assert.rejects(access(path), { code: "ENOENT" });
  await sendRun(id);
  assert.equal((await finish(id)).runs.at(-1).phase, "completed");
  assert.deepEqual(await history(sel), page);
});
test("cleanup: changed branch or occupied path retains the replacement input", async (t) => {
  const { id, src, path, branch, trees, submit, done, sendRun, finish } =
    await setup(t);
  const q = confirm((await trees())[0]);
  await submit(q);
  assert.equal((await done(q.requestId)).state, "removed");
  const changed = await commit(src, "other");
  await git(src, "branch", "-f", branch, changed);
  await sendRun(id);
  const failed = await finish(id);
  assert.equal(failed.runs.at(-1).phase, "failed");
  assert.equal(failed.queue.drafts.length, 1);
  await assert.rejects(access(path));
  await git(src, "branch", "-f", branch, q.head);
  await mkdir(path);
  await writeFile(join(path, "keep"), "keep");
  await sendRun(id);
  assert.equal((await finish(id)).runs.at(-1).phase, "failed");
  assert.equal(await readFile(join(path, "keep"), "utf8"), "keep");
});
test("cleanup: an occupied or missing branch cannot be substituted on restore", async (t) => {
  const { x, id, src, path, branch, trees, submit, done, sendRun, finish } =
    await setup(t);
  const q = confirm((await trees())[0]);
  await submit(q);
  assert.equal((await done(q.requestId)).state, "removed");
  const outside = join(x.home, "outside");
  await git(src, "worktree", "add", outside, branch);
  const blocked = async () => {
    await sendRun(id);
    const v = await finish(id);
    assert.equal(v.runs.at(-1).phase, "failed");
    await assert.rejects(access(path), { code: "ENOENT" });
    return v.queue.drafts.length;
  };
  assert.equal(await blocked(), 1);
  assert.equal(await git(outside, "rev-parse", "HEAD"), q.head);
  await git(outside, "switch", "--detach");
  await git(src, "branch", "-m", branch, "saved");
  assert.equal(await blocked(), 2);
  assert.equal(await git(src, "branch", "--list", branch), "");
  assert.equal(await git(src, "rev-parse", "saved"), q.head);
});
test("cleanup: an independent busy checkout and existing stash survive removal", async (t) => {
  const { x, c, id, src, path, trees, submit, done, thread, sendRun } =
    await setup(t);
  await writeFile(join(src, "README.md"), "keep this stash");
  await git(src, "stash", "push", "-m", "private");
  const stash = await git(src, "rev-parse", "refs/stash");
  const peer = (await c.create(src)).threadId;
  const pause = join(x.home, "started.pause");
  await writeFile(pause, "");
  await sendRun(peer);
  // The child acknowledged startup. Its durable Started transition is still paused.
  await until(() =>
    access(join(x.home, "started.ready")).then(
      () => true,
      () => false,
    ),
  );
  const list = await trees();
  assert.equal(list.length, 2);
  assert.equal(list.find((v) => v.threadId === peer).confirmation, null);
  const q = confirm(list.find((v) => v.threadId === id));
  await submit(q);
  assert.equal((await done(q.requestId)).state, "removed");
  await assert.rejects(access(path), { code: "ENOENT" });
  const active = await thread(peer);
  assert.equal(active.runs[0].phase, "marked");
  assert.equal(active.settlement.blocked, true);
  await access(active.workspace);
  assert.equal(await git(src, "rev-parse", "refs/stash"), stash);
  await unlink(pause);
  await until(async () => (await thread(peer)).runs[0].phase === "completed");
});
test("cleanup: cancelling a waiting peer leaves the active setup alone", async (t) => {
  const {
    x,
    c,
    id,
    path,
    src,
    issue,
    settle,
    trees,
    submit,
    done,
    thread,
    sendRun,
    finish,
  } = await setup(t);
  const { threadId: b } = await c.issue(
    c.command({
      kind: "createGit",
      project: src,
      model: null,
      supervised: false,
      base: null,
      share: id,
    }),
  );
  await settle(b);
  const q = confirm((await trees())[0]);
  await submit(q);
  assert.equal((await done(q.requestId)).state, "removed");
  await issue("setup", {
    requestId: crypto.randomUUID(),
    project: src,
    source: src,
    config: { version: "0", copyFiles: [], setupCommand: "echo yes >> count" },
  });
  const pause = async (name) => writeFile(join(x.home, name + ".pause"), "");
  const proceed = async (name) => unlink(join(x.home, name + ".pause"));
  const hit = async (name) =>
    until(() =>
      access(join(x.home, name + ".ready")).then(
        () => true,
        () => false,
      ),
    );
  await pause("checkoutPlanned");
  await pause("setupMarked");
  await sendRun(id);
  await hit("checkoutPlanned");
  await sendRun(b);
  await proceed("checkoutPlanned");
  await hit("setupMarked");
  await c.issue(c.command(stop(await thread(b))));
  assert.equal((await thread(id)).repositories[0].setup.state, "Marked");
  await proceed("setupMarked");
  assert.equal((await finish(id)).runs.at(-1).phase, "completed");
  assert.equal(await readFile(join(path, "count"), "utf8"), "yes\n");
  assert.equal((await thread(b)).repositories[0].setup.state, "Ready");
});
test("cleanup: independent repositories are sorted and only the selected directory is removed", async (t) => {
  const x = await fixture(t, ["--demo-agent", "--disable-codex"]);
  x.opts.env.PATH = process.env.PATH;
  const project = join(x.home, "parent");
  const left = await repo(project, "left"),
    right = await repo(project, "right");
  const a = await api(await x.start());
  await a.c.add(project);
  const { threadId: id } = await a.c.issue(
    a.c.command({
      kind: "createGit",
      project,
      model: null,
      supervised: false,
      base: null,
      share: null,
      repositories: [left, right],
    }),
  );
  await a.sendRun(id);
  const v = await a.finish(id);
  await a.settle(id);
  const [l, r] = v.repositories;
  await writeFile(join(l.path, "keep"), Buffer.alloc(65536, 42));
  const rows = await a.trees();
  assert.equal(rows.length, 2);
  assert.equal(rows[0].path, l.path);
  assert.equal(rows[0].confirmation, null);
  const q = confirm(rows[1]);
  await a.submit(q);
  assert.equal((await a.done(q.requestId)).state, "removed");
  await assert.rejects(access(r.path));
  await a.sendRun(id);
  assert.equal((await a.finish(id)).runs.at(-1).phase, "completed");
  assert.equal((await readFile(join(l.path, "keep"))).length, 65536);
  await access(r.path);
});
test("cleanup: missing local blob must preserve the only working copy", async (t) => {
  const { src, path, trees, submit } = await setup(t);
  const before = confirm((await trees())[0]);
  const oid = await git(path, "rev-parse", "HEAD:README.md");
  await unlink(join(src, ".git", "objects", oid.slice(0, 2), oid.slice(2)));
  assert.equal(await git(path, "status", "--porcelain"), "");
  assert.equal((await trees())[0].confirmation, null);
  await submit(before, 409);
  assert.equal(await readFile(join(path, "README.md"), "utf8"), "first");
});
test("cleanup: hidden edits, branch changes, and a late ignored file protect the checkout", async (t) => {
  const { x, path, src, branch, trees, submit, done } = await setup(t);
  await git(path, "update-index", "--assume-unchanged", "README.md");
  await writeFile(join(path, "README.md"), "value");
  assert.equal(await git(path, "status", "--porcelain"), "");
  assert.equal((await trees())[0].confirmation, null);
  await git(path, "update-index", "--no-assume-unchanged", "README.md");
  await git(path, "restore", "README.md");
  await git(path, "switch", "-c", "alternate");
  assert.equal((await trees())[0].confirmation, null);
  await git(path, "switch", branch);
  const admin = await git(path, "rev-parse", "--absolute-git-dir");
  for (const name of ["index.lock", "logs/extra"]) {
    const file = join(admin, name);
    await writeFile(file, "keep");
    assert.equal((await trees())[0].confirmation, null);
    assert.equal(await readFile(file, "utf8"), "keep");
    await unlink(file);
  }
  await writeFile(join(src, ".git/info/exclude"), ".env\n");
  const q = confirm((await trees())[0]);
  await writeFile(join(x.home, "cleanupMarked.pause"), "");
  await submit(q);
  await until(() =>
    access(join(x.home, "cleanupMarked.ready")).then(
      () => true,
      () => false,
    ),
  );
  await writeFile(join(path, ".env"), "keep");
  await unlink(join(x.home, "cleanupMarked.pause"));
  assert.equal((await done(q.requestId)).state, "rejected");
  assert.equal(await readFile(join(path, ".env"), "utf8"), "keep");
});
for (const held of [false, true])
  test("cleanup: pending file preview, timeout=" + held, async (t) => {
    const { x, id, path, src, issue, trees, submit, done, receipt } =
      await setup(t);
    const q = confirm((await trees())[0]);
    const pause = join(x.home, "filesRead.pause");
    const waiting = join(x.home, "cleanupWaiting.pause");
    await writeFile(pause, "");
    await writeFile(waiting, "");
    const ready = (name) =>
      access(join(x.home, name + ".ready")).then(
        () => true,
        () => false,
      );
    const preview = issue("files", {
      threadId: id,
      repository: src,
      path: "",
      original: false,
      offset: "0",
      version: null,
    }).catch((e) => e);
    await until(() => ready("filesRead"));
    await submit(q);
    try {
      await until(
        async () =>
          (await receipt(q.requestId)).state !== "pending" ||
          ready("cleanupWaiting"),
      );
      assert.equal((await receipt(q.requestId)).state, "pending");
      await unlink(waiting);
      if (held) assert.equal((await done(q.requestId)).state, "rejected");
      await access(path);
    } finally {
      await unlink(pause);
    }
    const page = await preview;
    if (page instanceof Error) throw page;
    assert.ok(page.entries.some((f) => f.name === "README.md"));
    if (held) {
      await access(path);
      assert.ok((await trees())[0].confirmation);
    } else assert.equal((await done(q.requestId)).state, "removed");
  });
test("cleanup: only an admitted follow-up cancels a claimed removal", async (t) => {
  const { x, id, path, trees, submit, receipt, thread, c, sendRun, finish } =
    await setup(t);
  const q = confirm((await trees())[0]);
  const pause = join(x.home, "cleanupClaimed.pause");
  await writeFile(pause, "");
  await submit(q);
  await until(() =>
    access(join(x.home, "cleanupClaimed.ready")).then(
      () => true,
      () => false,
    ),
  );
  await c.issue(c.command({ ...send(await thread(id)), version: "0" }), 409);
  assert.equal((await receipt(q.requestId)).state, "pending");
  await sendRun(id);
  assert.equal((await receipt(q.requestId)).state, "rejected");
  await unlink(pause);
  assert.equal((await finish(id)).runs.at(-1).phase, "completed");
  await access(path);
});
for (const point of ["cleanupClaimed", "cleanupMarked", "cleanupRemoved"])
  test("cleanup: restart at " + point, async (t) => {
    const { x, s, id, path, trees, submit, c } = await setup(t);
    const q = confirm((await trees())[0]);
    await writeFile(join(x.home, point + ".pause"), "");
    await submit(q);
    await until(() =>
      access(join(x.home, point + ".ready")).then(
        () => true,
        () => false,
      ),
    );
    if (point !== "cleanupClaimed")
      await c.issue(c.command(send(await c.thread())), 409);
    await s.stop();
    await unlink(join(x.home, point + ".pause"));
    const a = await api(await x.start());
    const rec = await a.receipt(q.requestId);
    assert.equal(
      rec.state,
      point === "cleanupClaimed" ? "rejected" : "unknown",
    );
    assert.equal(
      (await a.thread(id)).workspaceRestricted,
      point !== "cleanupClaimed",
    );
    const row = (await a.trees())[0];
    if (rec.state === "unknown") {
      assert.equal(row.confirmation, null);
      assert.match(
        row.blockers.join(" "),
        point === "cleanupRemoved"
          ? /目录不存在，Git 未登记/
          : /目录存在，Git 已登记/,
      );
    }
    if (point === "cleanupRemoved") await assert.rejects(access(path));
    else await access(path);
  });

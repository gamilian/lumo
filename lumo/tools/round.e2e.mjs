import { test } from "node:test";
import assert from "node:assert/strict";
import { chmod, rm, writeFile, symlink, access } from "node:fs/promises";
import { join } from "node:path";
import { fixture, login, post } from "./fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";
import { repo, git } from "./git-fixture.mjs";
async function setup(t) {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  const src = await repo(fx.home, "project"),
    server = await fx.start(),
    c = await connect(server);
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  const dir = (await c.thread()).workspace;
  async function begin() {
    await c.issue(c.command(send(await c.thread())));
    return until(async () => {
      const v = await c.thread();
      return v.runs.at(-1)?.phase === "running" && v;
    });
  }
  async function end() {
    await c.issue(c.command(stop(await c.thread())));
    await until(async () => (await c.thread()).runs.at(-1).phase === "stopped");
    return (await reports(server)).at(-1);
  }
  return {
    ...fx,
    server,
    c,
    src,
    dir,
    file: join(dir, "README.md"),
    begin,
    end,
  };
}
async function reports(server) {
  const { url, headers } = await login(server);
  const res = await fetch(url + "tasks?rounds=true", { headers });
  return (await res.json()).threads[0].runs.map((v) => v.rounds?.[0]);
}
async function history(server, threadId, repository) {
  const {
    url,
    headers,
    hello: { serverId, epoch, bootId },
  } = await login(server);
  return async (runId, selection = null, status = 200, overrides = {}) => {
    const response = await post(
      url + "changes",
      {
        serverId,
        epoch,
        bootId,
        threadId,
        repository,
        runId,
        selection,
        ...overrides,
      },
      headers,
    );
    const page = await response.json();
    assert.equal(response.status, status, JSON.stringify(page).slice(0, 300));
    return page;
  };
}
test("historical patches keep both commit endpoints across later edits, new commits and restart", async (t) => {
  const { begin, end, src, dir, file, server, start, c } = await setup(t);
  const first = await begin(),
    run = first.runs[0].id;
  const read = await history(server, first.id, src);
  assert.equal((await read(run, null, 404)).code, "missingRound");
  await writeFile(file, "historical\n");
  await git(dir, "commit", "-am", "one");
  const report = await end();
  const list = await read(run),
    entry = list.entries[0],
    sel = { version: list.version, key: entry.key };
  assert.equal(list.head, report.after.head);
  assert.equal(entry.layer, "committed");
  const second = await begin();
  await writeFile(file, "later\n");
  await git(dir, "commit", "-am", "two");
  await end();
  await writeFile(file, "uncommitted");
  const secondId = second.runs.at(-1).id;
  await read(secondId, sel, 409);
  await read(run, { ...sel, key: "wrong" }, 409);
  await read(run, sel, 409, { repository: dir });
  const peer = await c.issue(
    c.command({
      kind: "createGit",
      project: src,
      share: first.id,
      model: null,
      supervised: false,
    }),
  );
  await read(run, sel, 404, { threadId: peer.threadId });
  const page = await read(run, sel);
  assert.match(page.patch, /^-first$/m);
  assert.match(page.patch, /^\+historical$/m);
  assert.doesNotMatch(page.patch, /later|uncommitted/);
  await server.stop();
  const next = await start();
  const restored = await history(next, first.id, src);
  await git(dir, "switch", "--detach");
  assert.deepEqual(await restored(run, sel), page);
  const id = report.after.head;
  await rm(join(src, ".git", "objects", id.slice(0, 2), id.slice(2)));
  const err = await restored(run, sel, 409);
  assert.match(err.message, /提交对象/);
});
test("paged history always uses settled commits even after another edit and restart", async (t) => {
  const { begin, end, src, server, start, file, dir } = await setup(t);
  const v = await begin(),
    run = v.runs[0].id;
  await writeFile(file, "archived\n".repeat(1700));
  await git(dir, "commit", "-am", "archived");
  await end();
  const read = await history(server, v.id, src),
    list = await read(run),
    sel = { version: list.version, key: list.entries[0].key };
  const first = await read(run, { ...sel, window: { page: "0" } });
  assert.equal(first.window.pages, "2");
  await server.stop();
  await writeFile(file, "subsequent edit");
  const restored = await history(await start(), v.id, src);
  const second = await restored(run, {
    ...sel,
    window: { page: "1", digest: first.digest },
  });
  assert.equal(second.lines[0].end, "1700");
  assert.match(second.patch, /archived/);
  assert.doesNotMatch(second.patch, /subsequent/);
  assert.equal(first.patch + second.patch, (await restored(run, sel)).patch);
});
test("history lists renames, literal pathspecs and binary changes without mixing in live files", async (t) => {
  const { begin, end, src, dir, server } = await setup(t);
  const v = await begin(),
    run = v.runs[0].id;
  await git(dir, "mv", "README.md", "renamed file");
  await writeFile(join(dir, "*.md"), "literal");
  await writeFile(join(dir, "other.md"), "unrelated");
  await writeFile(join(dir, "binary"), Buffer.of(0, 1));
  await git(dir, "add", "-A");
  await git(dir, "commit", "-m", "three");
  await end();
  const read = await history(server, v.id, src);
  const list = await read(run);
  assert.equal(list.entries.length, 4);
  const item = (path) => list.entries.find((e) => e.path === path);
  const patch = (path) =>
    read(run, { version: list.version, key: item(path).key });
  assert.equal(item("renamed file").previous, "README.md");
  assert.match((await patch("renamed file")).patch, /rename from README/);
  const literal = await patch("*.md");
  assert.match(literal.patch, /literal/);
  assert.doesNotMatch(literal.patch, /unrelated/);
  assert.match((await patch("binary")).limited, /二进制/);
});
test("a clean checkout still reports the commit and net changes after restart", async (t) => {
  const { begin, end, server, start, dir, file, src, c } = await setup(t);
  const running = await begin();
  assert.equal(running.runs[0].rounds, undefined);
  const [open] = await reports(server);
  assert.equal(open.before.dirty, false);
  assert.equal(open.after, null);
  await writeFile(file, "updated");
  await git(dir, "commit", "-am", "external");
  const id = await git(dir, "rev-parse", "HEAD");
  const result = await end();
  assert.equal(result.repository, src);
  assert.equal(result.after.dirty, false);
  assert.equal(result.after.head, id);
  assert.deepEqual(result.commits, [id]);
  assert.deepEqual(result.net, [{ path: "README.md", status: "modified" }]);
  assert.notEqual(result.before.index, result.after.index);
  assert.equal(await git(dir, "status", "--porcelain"), "");
  assert.equal((await c.thread()).runs[0].rounds, undefined);
  await server.stop();
  await writeFile(file, "later change");
  assert.deepEqual(await reports(await start()), [result]);
});
test("committing an existing change has no file net change, and reverting worktree content cancels a subsequent commit", async (t) => {
  const { begin, end, dir, file } = await setup(t);
  await begin();
  await writeFile(file, "existing");
  await end();
  await begin();
  await git(dir, "commit", "-am", "mixed");
  const mixed = await end();
  assert.equal(mixed.before.dirty, true);
  assert.equal(mixed.commits.length, 1);
  assert.deepEqual(mixed.net, []);
  await begin();
  await writeFile(file, "intermediate");
  await git(dir, "commit", "-am", "later");
  await writeFile(file, "existing");
  const result = await end();
  assert.equal(result.commits.length, 1);
  assert.deepEqual(result.net, []);
  assert.equal(result.after.dirty, true);
  assert.equal(result.before.tree, result.after.tree);
});
test("untracked content, deletion, mode and index-only changes are distinct", async (t) => {
  const { begin, end, dir, file } = await setup(t);
  await begin();
  await chmod(file, 0o755);
  await writeFile(join(dir, "new"), "initial");
  const first = await end();
  assert.deepEqual(first.commits, []);
  assert.deepEqual(first.net, [
    { path: "README.md", status: "mode" },
    { path: "new", status: "added" },
  ]);
  await begin();
  await git(dir, "add", "new");
  const second = await end();
  assert.deepEqual(second.net, []);
  assert.notEqual(second.before.index, second.after.index);
  await begin();
  await rm(file);
  await writeFile(join(dir, "new"), "edited");
  const last = await end();
  assert.deepEqual(last.net, [
    { path: "README.md", status: "deleted" },
    { path: "new", status: "modified" },
  ]);
});
test("v12 removing ignore rules cannot create additions", async (t) => {
  const { dir, begin, end } = await setup(t);
  await begin();
  await writeFile(join(dir, ".gitignore"), "stay.txt\n");
  await writeFile(join(dir, "stay.txt"), "present");
  await end();
  await begin();
  await rm(join(dir, ".gitignore"));
  const result = await end();
  assert.equal(result.net, null);
  assert.deepEqual(result.commits, []);
});
test("new ignore rules cannot turn an existing untracked file into a deletion", async (t) => {
  const { dir, begin, end } = await setup(t);
  await begin();
  await writeFile(join(dir, "stay.txt"), "present");
  await end();
  await begin();
  await writeFile(join(dir, ".gitignore"), "stay.txt\n");
  const result = await end();
  await access(join(dir, "stay.txt"));
  assert.equal(result.net, null);
  assert.equal(result.after.tree, null);
  assert.deepEqual(result.commits, []);
});
test("an untracked file removed from disk is still a deletion", async (t) => {
  const { dir, begin, end } = await setup(t);
  await begin();
  await writeFile(join(dir, "gone.txt"), "present");
  await end();
  await begin();
  await rm(join(dir, "gone.txt"));
  assert.deepEqual((await end()).net, [
    { path: "gone.txt", status: "deleted" },
  ]);
});
test("same commit on another branch is not a confirmed commit range", async (t) => {
  const { begin, end, dir } = await setup(t);
  await begin();
  await git(dir, "switch", "-c", "other");
  const v = await end();
  assert.equal(v.before.head, v.after.head);
  assert.equal(v.after.branch, "other");
  assert.equal(v.commits, null);
});
test("links limit file comparison without losing command outcome or commit observations", async (t) => {
  const { begin, end, dir, src } = await setup(t);
  await begin();
  await symlink(join(src, "README.md"), join(dir, "link"));
  const result = await end();
  assert.deepEqual(result.commits, []);
  assert.equal(result.net, null);
  assert.equal(result.after.tree, null);
});
test("separate reports and consecutive queue boundaries for two repositories", async (t) => {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  const project = join(fx.home, "group"),
    a = await repo(project, "a"),
    b = await repo(project, "b");
  const server = await fx.start(),
    c = await connect(server);
  assert.equal((await c.add(project)).status, 200);
  await c.issue(
    c.command({
      kind: "createGit",
      project,
      repositories: [a, b],
      supervised: false,
      model: null,
    }),
  );
  const v = await c.thread();
  await c.issue(c.command(send(v, "first")));
  const running = (n) =>
    until(async () => {
      const state = await c.thread();
      return (
        state.runs.length === n &&
        state.runs.at(-1).phase === "running" &&
        state
      );
    });
  const active = await running(1);
  const dirs = Object.fromEntries(
    active.repositories.map((r) => [r.source, r.path]),
  );
  await writeFile(join(dirs[a], "README.md"), "commit");
  await git(dirs[a], "commit", "-am", "first");
  await writeFile(join(dirs[b], "untracked"), "first");
  await c.issue(
    c.command({
      kind: "control",
      threadId: active.id,
      boundary: active.boundary,
      operation: { kind: "enqueue", prompt: "second" },
    }),
  );
  const second = await running(2);
  await rm(join(dirs[b], "untracked"));
  await c.issue(c.command(stop(second)));
  await until(async () => (await c.thread()).runs[1].phase === "stopped");
  const { url, headers } = await login(server);
  const { runs } = (
    await (await fetch(url + "tasks?rounds=true", { headers })).json()
  ).threads[0];
  const reports = runs.map((run) =>
    Object.fromEntries(run.rounds.map((r) => [r.repository, r])),
  );
  assert.equal(reports[0][a].commits.length, 1);
  assert.deepEqual(reports[0][a].net, [
    { path: "README.md", status: "modified" },
  ]);
  assert.deepEqual(reports[0][b].net, [{ path: "untracked", status: "added" }]);
  assert.deepEqual(reports[1][a].net, []);
  assert.deepEqual(reports[1][b].net, [
    { path: "untracked", status: "deleted" },
  ]);
  for (const path of [a, b])
    assert.deepEqual(reports[0][path].after, reports[1][path].before);
});
test("crash after worker exit does not synthesize an end observation from subsequent files", async (t) => {
  const { begin, server, start, home, file, c } = await setup(t);
  const path = join(home, "finished");
  await writeFile(path + ".pause", "");
  const active = await begin();
  await c.issue(c.command(stop(active)));
  await until(() =>
    access(path + ".ready").then(
      () => true,
      () => false,
    ),
  );
  await server.stop();
  await writeFile(file, "later");
  const next = await start();
  const [r] = await reports(next);
  assert.ok(r.before.head);
  assert.equal(r.after, null);
  assert.equal(r.commits, null);
  assert.equal(r.net, null);
});

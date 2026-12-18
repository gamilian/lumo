import { test } from "node:test";
import { DatabaseSync } from "node:sqlite";
import { once } from "node:events";
import assert from "node:assert/strict";
import { join } from "node:path";
import { access, writeFile, rm, readFile, mkdir } from "node:fs/promises";
import { fixture, login, post } from "./fixture.mjs";
import { repo, git } from "./git-fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";

async function api(server, threadId, repository) {
  const {
    headers,
    url,
    hello: { serverId, epoch, bootId, capabilities },
  } = await login(server);
  assert.ok(capabilities.includes("git.commit"));
  assert.ok(capabilities.includes("git.stage"));
  const target = { serverId, epoch, bootId, threadId, repository };
  async function request(path, body, status = 200) {
    const res = body
      ? await post(url + path, body, headers)
      : await fetch(url + path, { headers });
    const data = await res.json();
    assert.equal(res.status, status, JSON.stringify(data));
    return data;
  }
  const receipt = (id) =>
    request("commits/" + id + "?" + new URLSearchParams({ serverId, epoch }));
  return {
    async selection(layer, path = "README.md") {
      const page = await request("changes", { ...target, selection: null });
      const entry = page.entries.find(
        (e) => e.layer === layer && e.path === path,
      );
      assert.ok(entry, JSON.stringify(page.entries));
      return {
        ...target,
        requestId: crypto.randomUUID(),
        version: page.version,
        branch: page.branch,
        head: page.head,
        key: entry.key,
        unstage: layer === "index",
      };
    },
    pushPlan: (remote = "origin", status = 200) =>
      request("pushes/preview", { ...target, remote }, status),
    push: (cmd, status = 200) => request("pushes", cmd, status),
    pushResult: (id) =>
      until(async () => {
        const r = await request(
          "pushes/" + id + "?" + new URLSearchParams({ serverId, epoch }),
        );
        return r.state !== "pending" && r;
      }),
    stage: (cmd, status = 200) => request("stages", cmd, status),
    stageReceipt: (id) =>
      request("stages/" + id + "?" + new URLSearchParams({ serverId, epoch })),
    stageResult: async (id) =>
      until(async () => {
        const r = await request(
          "stages/" + id + "?" + new URLSearchParams({ serverId, epoch }),
        );
        return r.state !== "pending" && r;
      }),
    receipt,
    latest: () =>
      request(
        "commits?" +
          new URLSearchParams({ serverId, epoch, threadId, repository }),
      ),
    async plan(message = "核对范围\n\n仅暂存内容", status = 200) {
      const { version } = await request("changes", {
        ...target,
        selection: null,
      });
      return request(
        "commits/preview",
        { ...target, version, message },
        status,
      );
    },
    command: (plan) => ({
      serverId,
      epoch,
      bootId,
      plan,
      requestId: crypto.randomUUID(),
    }),
    close: (requestId) =>
      request("requests/close", { serverId, epoch, bootId, requestId }),
    submit: (body, status) => request("commits", body, status),
    wait: (id) =>
      until(async () => {
        const r = await receipt(id);
        return r.state !== "pending" && r;
      }),
  };
}
async function pushRepo(t) {
  const x = await open(t),
    dest = join(x.home, "remote.git");
  await git(x.src, "init", "--bare", dest);
  await git(x.src, "remote", "add", "origin", dest);
  await x.hook("pre-push", 'echo call >> "$HOME/calls"');
  return { ...x, dest };
}
test("push: explicit single ref, replay and rejection preserve local work", async (t) => {
  const x = await pushRepo(t);
  await git(x.dir, "tag", "-am", "follow", "tag");
  await git(x.dir, "config", "push.followTags", "true");
  await git(x.dir, "config", "remote.origin.push", "refs/tags/*:refs/tags/*");
  const plan = await x.pushPlan();
  assert.equal(plan.endpoint, x.dest);
  assert.equal(plan.head, await git(x.dir, "rev-parse", "HEAD"));
  assert.equal(await git(x.dest, "for-each-ref"), "");
  const cmd = x.command(plan);
  await x.push({ ...cmd, plan: { ...plan, branch: "other" } }, 409);
  await x.push(cmd);
  const r = await x.pushResult(cmd.requestId);
  assert.equal(r.state, "pushed", JSON.stringify(r));
  assert.deepEqual(await x.push(cmd), r);
  assert.equal(
    await git(x.dest, "for-each-ref", "--format=%(refname)"),
    "refs/heads/" + plan.branch,
  );
  assert.equal(await git(x.dest, "rev-parse", plan.branch), plan.head);
  assert.equal(await readFile(join(x.home, "calls"), "utf8"), "call\n");
  assert.equal(await git(x.dir, "show", ":README.md"), "selected");
  assert.equal(await readFile(x.file, "utf8"), "working\n");
  const next = await git(
    x.dest,
    "commit-tree",
    plan.head + "^{tree}",
    "-p",
    plan.head,
    "-m",
    "peer",
  );
  await git(x.dest, "update-ref", "refs/heads/" + plan.branch, next);
  const reject = x.command(await x.pushPlan());
  await x.push(reject);
  assert.equal((await x.pushResult(reject.requestId)).state, "rejected");
  assert.equal(await git(x.dir, "rev-parse", "HEAD"), plan.head);
  assert.equal(await git(x.dest, "rev-parse", plan.branch), next);
});
test("push: lost Git output after publication never authorizes another write", async (t) => {
  const x = await open(
    t,
    'case " $* " in *" push --porcelain "*) echo sent >>"$HOME/calls"; git "$@" >/dev/null; exit 1;; esac',
  );
  const dest = join(x.home, "remote.git");
  await git(x.src, "init", "--bare", dest);
  await git(x.src, "remote", "add", "origin", dest);
  const cmd = x.command(await x.pushPlan());
  await x.push(cmd);
  const r = await x.pushResult(cmd.requestId);
  assert.equal(r.state, "unknown");
  assert.equal(await git(dest, "rev-parse", cmd.plan.branch), cmd.plan.head);
  assert.deepEqual(await x.push(cmd), r);
  await x.push(x.command(cmd.plan), 409);
  assert.equal(await readFile(join(x.home, "calls"), "utf8"), "sent\n");
});
test("push: local ref named like an OID does not change the confirmed source", async (t) => {
  const x = await pushRepo(t);
  const head = await git(x.dir, "rev-parse", "HEAD");
  const other = await git(
    x.dir,
    "commit-tree",
    head + "^{tree}",
    "-p",
    head,
    "-m",
    "other",
  );
  await git(x.dir, "update-ref", "refs/heads/" + head, other);
  const cmd = x.command(await x.pushPlan());
  await x.push(cmd);
  const r = await x.pushResult(cmd.requestId);
  assert.equal(r.state, "pushed");
  assert.equal(await git(x.dest, "rev-parse", cmd.plan.branch), head);
});
test("push: unsafe or changed routes never receive a write", async (t) => {
  const x = await pushRepo(t),
    plan = await x.pushPlan();
  await git(x.dir, "config", "remote.origin.mirror", "true");
  await x.pushPlan("origin", 409);
  await git(x.dir, "config", "--unset", "remote.origin.mirror");
  await git(x.dir, "config", "remote.origin.pushurl", x.dest);
  await git(x.dir, "config", "--add", "remote.origin.pushurl", x.dest);
  await x.pushPlan("origin", 409);
  await git(
    x.dir,
    "config",
    "--replace-all",
    "remote.origin.pushurl",
    "https://user:example@invalid.invalid/project",
  );
  const err = await x.pushPlan("origin", 409);
  assert.ok(!JSON.stringify(err).includes("example"));
  await x.push(x.command(plan), 409);
  assert.equal(await git(x.dest, "for-each-ref"), "");
});
for (const change of ["branch", "endpoint", "head"])
  test("push: recheck after mark " + change, async (t) => {
    const x = await pushRepo(t),
      cmd = x.command(await x.pushPlan()),
      gate = await x.hold("pushMarked");
    await x.push(cmd);
    await gate.ready();
    if (change === "branch") await git(x.dir, "switch", "-c", "other");
    if (change === "endpoint")
      await git(x.dir, "config", "remote.origin.pushurl", x.src);
    if (change === "head") await git(x.dir, "commit", "-qm", "next");
    await gate.resume();
    assert.equal((await x.pushResult(cmd.requestId)).state, "rejected");
    assert.equal(await git(x.dest, "for-each-ref"), "");
    await assert.rejects(access(join(x.home, "calls")));
  });
for (const point of ["pushClaimed", "pushMarked", "pushPublished"])
  test("push: restart at " + point, async (t) => {
    const x = await pushRepo(t),
      cmd = x.command(await x.pushPlan()),
      gate = await x.hold(point);
    await x.push(cmd);
    await gate.ready();
    await x.server.stop();
    await gate.resume();
    const s = await x.start(),
      a = await api(s, x.threadId, x.src);
    const record = await a.pushResult(cmd.requestId);
    assert.equal(
      record.state,
      point === "pushClaimed" ? "rejected" : "unknown",
    );
    assert.deepEqual(await a.push(cmd), record);
    assert.equal(
      (await (await connect(s)).thread()).workspaceRestricted,
      point !== "pushClaimed",
    );
    if (point === "pushPublished")
      assert.equal(await readFile(join(x.home, "calls"), "utf8"), "call\n");
    else await assert.rejects(access(join(x.home, "calls")));
  });
test("index: stage one literal name, invalidate old plan, unstage without changing worktree", async (t) => {
  const x = await open(t),
    dir = x.dir,
    name = ":(glob)*.txt";
  await writeFile(join(dir, name), "target");
  await writeFile(join(dir, "other.txt"), "other");
  const plan = await x.plan();
  const cmd = await x.selection("untracked", name);
  assert.equal((await x.stage(cmd)).state, "pending");
  const result = await x.stageResult(cmd.requestId);
  assert.equal(result.state, "applied", JSON.stringify(result));
  assert.deepEqual(await x.stage(cmd), result);
  assert.equal((await x.close(cmd.requestId)).closed, false);
  await x.stage({ ...cmd, unstage: true }, 409);
  await x.submit(x.command(plan), 409);
  assert.equal(await git(dir, "show", ":" + name), "target");
  assert.equal(await git(dir, "show", ":README.md"), "selected");
  assert.equal(await git(dir, "ls-files", "other.txt"), "");
  assert.equal(await git(x.src, "status", "--porcelain"), "");
  const cancel = await x.selection("index", name);
  await x.stage(cancel);
  assert.equal((await x.stageResult(cancel.requestId)).state, "applied");
  assert.equal(await readFile(join(dir, name), "utf8"), "target");
  assert.equal(await git(dir, "diff", "--cached", "--name-only"), "README.md");
  const replace = await x.selection("worktree");
  await x.stage(replace);
  assert.equal((await x.stageResult(replace.requestId)).state, "applied");
  assert.equal(await git(dir, "show", ":README.md"), "working");
  assert.equal(await git(dir, "rev-parse", "HEAD"), plan.parent);
  const unstage = await x.selection("index");
  await x.stage(unstage);
  assert.equal((await x.stageResult(unstage.requestId)).state, "applied");
  assert.equal(await git(dir, "diff", "--cached", "--name-only"), "");
  assert.equal(await readFile(x.file, "utf8"), "working\n");
  assert.equal((await x.latest()).record, null);
});
test("index: deletion and both sides of a staged rename", async (t) => {
  const x = await open(t);
  await git(
    x.dir,
    "restore",
    "--source=HEAD",
    "--staged",
    "--worktree",
    "README.md",
  );
  await git(x.dir, "mv", "README.md", "renamed.md");
  const a = await x.selection("index", "renamed.md");
  await x.stage(a);
  assert.equal((await x.stageResult(a.requestId)).state, "applied");
  assert.equal(await git(x.dir, "diff", "--cached", "--name-only"), "");
  const b = await x.selection("worktree");
  await x.stage(b);
  assert.equal((await x.stageResult(b.requestId)).state, "applied");
  assert.equal(
    await git(x.dir, "diff", "--cached", "--diff-filter=D", "--name-only"),
    "README.md",
  );
  assert.equal(await readFile(join(x.dir, "renamed.md"), "utf8"), "first");
});
test("index: locked transaction rejects an intervening edit and blocks cooperating Git writers", async (t) => {
  const x = await open(t),
    cmd = await x.selection("worktree"),
    gate = await x.hold("stageLocked");
  await x.stage(cmd);
  await gate.ready();
  try {
    await assert.rejects(git(x.dir, "add", "README.md"), /index.lock/);
    await assert.rejects(git(x.dir, "update-ref", "HEAD", cmd.head), /lock/);
    await writeFile(x.file, "intervening");
  } finally {
    await gate.resume();
  }
  assert.equal((await x.stageResult(cmd.requestId)).state, "rejected");
  assert.equal(await git(x.dir, "show", ":README.md"), "selected");
  assert.equal(await readFile(x.file, "utf8"), "intervening");
  await git(x.dir, "add", "README.md");
  await git(x.dir, "update-ref", "HEAD", cmd.head);
});
test("index: altered lock content cannot replace the index", async (t) => {
  const x = await open(t),
    cmd = await x.selection("worktree"),
    gate = await x.hold("stageLocked");
  await x.stage(cmd);
  await gate.ready();
  const index = join(
    await git(x.dir, "rev-parse", "--absolute-git-dir"),
    "index",
  );
  const before = await readFile(index);
  await writeFile(index + ".lock", "unexpected");
  await gate.resume();
  assert.equal((await x.stageResult(cmd.requestId)).state, "rejected");
  assert.deepEqual(await readFile(index), before);
});
test("index: opposing layers can cancel without committing, no hook invocation", async (t) => {
  const x = await open(t);
  await writeFile(x.file, "first");
  await x.hook("post-index-change", 'echo touched > "$HOME/calls"');
  await x.hook("reference-transaction", 'echo touched > "$HOME/calls"');
  const cmd = await x.selection("worktree");
  await x.stage(cmd);
  assert.equal((await x.stageResult(cmd.requestId)).state, "applied");
  assert.equal(await git(x.dir, "status", "--porcelain"), "");
  await assert.rejects(access(join(x.home, "calls")), { code: "ENOENT" });
});
test("review: deletion cannot pick up a transient replacement", async (t) => {
  const x = await open(
    t,
    `case " $* " in *" add -A -- README.md "*) echo transient >README.md; git "$@" || exit 1; rm README.md; exit 0;; esac`,
  );
  await rm(x.file);
  const cmd = await x.selection("worktree");
  await x.stage(cmd);
  const result = await x.stageResult(cmd.requestId);
  assert.equal(result.state, "applied");
  assert.equal(await git(x.dir, "ls-files", "README.md"), "");
});
test("review: empty intent to add becomes a real entry", async (t) => {
  const x = await open(t);
  await writeFile(join(x.dir, "empty"), "");
  await git(x.dir, "add", "-N", "empty");
  const cmd = await x.selection("worktree", "empty");
  await x.stage(cmd);
  assert.equal((await x.stageResult(cmd.requestId)).state, "applied");
  assert.equal(
    await git(x.dir, "diff", "--cached", "--name-only", "--", "empty"),
    "empty",
  );
});
test("review: private candidate output above 1 MiB is rejected without fencing", async (t) => {
  const x = await open(
    t,
    `case " $* " in *" add -A -- "*) touch "$HOME/added";; *" ls-files --stage "*) if test -n "$GIT_INDEX_FILE" && test -f "$HOME/added"; then head -c 1048577 /dev/zero;exit 0;fi;; esac`,
  );
  const cmd = await x.selection("worktree");
  await x.stage(cmd);
  const r = await x.stageResult(cmd.requestId);
  assert.equal(r.state, "rejected");
  assert.equal(r.code, "limit");
  assert.equal((await x.c.thread()).workspaceRestricted, false);
  assert.equal(await git(x.dir, "show", ":README.md"), "selected");
});
test("review: replacement refs cannot hide changes relative to the actual parent", async (t) => {
  const x = await open(t);
  const orig = await git(x.dir, "rev-parse", "HEAD");
  await git(x.dir, "commit", "-qm", "alternate");
  const alt = await git(x.dir, "rev-parse", "HEAD");
  await git(x.dir, "reset", "--soft", orig);
  await git(x.dir, "replace", orig, alt);
  await writeFile(join(x.dir, "second"), "second");
  await git(x.dir, "add", "second");
  await x.selection("index", "README.md");
});
test("index: multi-repository targets stay separate even with matching names", async (t) => {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  const project = join(fx.home, "group"),
    a = await repo(project, "a"),
    b = await repo(project, "b"),
    server = await fx.start(),
    c = await connect(server);
  assert.equal((await c.add(project)).status, 200);
  const { threadId } = await c.issue(
    c.command({
      kind: "createGit",
      project,
      repositories: [a, b],
      supervised: false,
      model: null,
    }),
  );
  await c.issue(c.command(send(await c.thread())));
  const v = await until(async () => {
    const s = await c.thread();
    return s.runs[0].phase === "running" && s;
  });
  await c.issue(c.command(stop(v)));
  await until(async () => (await c.thread()).runs[0].phase === "stopped");
  const dirs = Object.fromEntries(
    v.repositories.map((r) => [r.source, r.path]),
  );
  for (const source of [a, b])
    await writeFile(join(dirs[source], "README.md"), "changed");
  const x = await api(server, threadId, a),
    cmd = await x.selection("worktree");
  await x.stage({ ...cmd, repository: b }, 409);
  const other = await api(server, threadId, b),
    pending = await other.selection("worktree");
  const pause = join(fx.home, "stageClaimed.pause");
  await writeFile(pause, "");
  await x.stage(cmd);
  try {
    await other.stage(pending);
  } finally {
    await rm(pause);
  }
  assert.equal((await other.stageResult(pending.requestId)).state, "applied");
  assert.equal((await x.stageResult(cmd.requestId)).state, "applied");
  assert.equal(await git(dirs[a], "show", ":README.md"), "changed");
  assert.equal(await git(dirs[b], "show", ":README.md"), "changed");
});
for (const race of ["index", "branch", "contents", "lock"])
  test("index: stop on concurrent " + race, async (t) => {
    const x = await open(t),
      dir = x.dir,
      cmd = await x.selection("worktree"),
      gate = await x.hold("stageBeforeLock");
    await x.stage(cmd);
    await gate.ready();
    const index = join(
      await git(dir, "rev-parse", "--absolute-git-dir"),
      "index",
    );
    if (race === "contents") await writeFile(x.file, "newer");
    if (race === "index") {
      await writeFile(join(dir, "external"), "kept");
      await git(dir, "add", "external");
    }
    if (race === "branch") await git(dir, "switch", "-c", "different");
    if (race === "lock") await writeFile(index + ".lock", "owned");
    const before = await readFile(index);
    await gate.resume();
    assert.equal((await x.stageResult(cmd.requestId)).state, "rejected");
    assert.deepEqual(await readFile(index), before);
    if (race === "lock")
      assert.equal(await readFile(index + ".lock", "utf8"), "owned");
  });
test("index: one owner across shared checkout and commit, stale or closed targets cannot write", async (t) => {
  const x = await open(t),
    { threadId } = await x.c.issue(
      x.c.command({
        kind: "createGit",
        project: x.src,
        share: x.threadId,
        model: null,
        supervised: false,
      }),
    );
  const peer = await api(x.server, threadId, x.src),
    cmd = await x.selection("worktree"),
    other = await peer.selection("worktree"),
    plan = await peer.plan();
  await x.stage({ ...cmd, unstage: true }, 409);
  await x.stage({ ...cmd, bootId: "old" }, 409);
  await peer.stage({ ...cmd, threadId }, 409);
  const closed = crypto.randomUUID();
  await x.close(closed);
  assert.equal(
    (await x.stage({ ...cmd, requestId: closed }, 409)).code,
    "closed",
  );
  const gate = await x.hold("stageClaimed");
  const replies = await Promise.all([x.stage(cmd), x.stage(cmd)]);
  assert.deepEqual(replies[0], replies[1]);
  await gate.ready();
  await peer.stage(other, 409);
  await peer.submit(peer.command(plan), 409);
  await x.c.issue(x.c.command(send(await x.c.thread())), 409);
  await gate.resume();
  assert.equal((await x.stageResult(cmd.requestId)).state, "applied");
  await peer.stage(other, 409);
});
for (const point of [
  "stageClaimed",
  "stageMarked",
  "stageLocked",
  "stagePublished",
])
  test("index: restart at " + point, async (t) => {
    const x = await open(t),
      cmd = await x.selection("worktree"),
      gate = await x.hold(point);
    await x.stage(cmd);
    await gate.ready();
    await x.server.stop();
    await gate.resume();
    for (let i = 0; i < 2; i++) {
      const s = await x.start(),
        a = await api(s, x.threadId, x.src),
        record = await a.stageReceipt(cmd.requestId);
      assert.equal(
        record.state,
        point === "stageClaimed" ? "rejected" : "unknown",
      );
      assert.deepEqual(await a.stage(cmd), record);
      assert.equal(
        (await (await connect(s)).thread()).workspaceRestricted,
        point !== "stageClaimed",
      );
      assert.equal(
        await git(x.dir, "show", ":README.md"),
        point === "stagePublished" ? "working" : "selected",
      );
      await s.stop();
    }
  });
test("closure: accepted commit cannot be closed during a hook or after publication", async (t) => {
  const x = await open(t),
    plan = await x.plan(),
    held = await x.hold("commitBuilding"),
    cmd = x.command(plan),
    lost = x.command(plan);
  assert.equal((await x.close(lost.requestId)).closed, true);
  assert.equal((await x.submit(lost, 409)).code, "closed");
  await x.submit(cmd);
  await held.ready();
  assert.equal((await x.close(cmd.requestId)).closed, false);
  assert.equal((await x.receipt(cmd.requestId)).state, "pending");
  await held.resume();
  const result = await x.wait(cmd.requestId);
  assert.equal(result.state, "committed");
  assert.equal((await x.close(cmd.requestId)).closed, false);
  assert.deepEqual(await x.submit(cmd), result);
});
async function open(t, wrapper) {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  if (wrapper) {
    const bin = join(fx.home, "bin");
    await mkdir(bin, { recursive: true });
    await writeFile(
      join(bin, "git"),
      '#!/bin/sh\nPATH="' +
        process.env.PATH +
        '"\n' +
        wrapper +
        '\nexec git "$@"\n',
      { mode: 0o700 },
    );
    fx.opts.env.PATH = bin + ":" + process.env.PATH;
  }
  const src = await repo(fx.home, "source");
  await git(src, "config", "user.name", "Fixture");
  await git(src, "config", "user.email", "fixture@example.invalid");
  const server = await fx.start(),
    c = await connect(server);
  assert.equal((await c.add(src)).status, 200);
  const { threadId } = await c.create(src);
  await c.issue(c.command(send(await c.thread())));
  const v = await until(async () => {
    const v = await c.thread();
    return v.runs[0].phase === "running" && v;
  });
  await c.issue(c.command(stop(v)));
  await until(async () => (await c.thread()).runs[0].phase === "stopped");
  const dir = v.workspace,
    file = join(dir, "README.md");
  await writeFile(file, "selected\n");
  await git(dir, "add", "README.md");
  await writeFile(file, "working\n");
  const hooks = join(fx.home, "hooks");
  await mkdir(hooks);
  await git(src, "config", "core.hooksPath", hooks);
  const hook = (name, body) =>
    writeFile(join(hooks, name), "#!/bin/sh\nset -e\n" + body + "\n", {
      mode: 0o700,
    });
  const hold = async (name) => {
    const p = join(fx.home, name);
    await writeFile(p + ".pause", "");
    return {
      ready: () =>
        until(() =>
          access(p + ".ready").then(
            () => true,
            () => false,
          ),
        ),
      resume: () => rm(p + ".pause"),
    };
  };
  return {
    ...fx,
    src,
    server,
    threadId,
    c,
    dir,
    file,
    hook,
    hold,
    ...(await api(server, threadId, src)),
  };
}
test("lifecycle: a rejected build transition releases the untouched checkout without invoking hooks", async (t) => {
  const x = await open(t);
  await x.hook("pre-commit", 'echo called >> "$HOME/calls"');
  const db = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  db.exec(
    "CREATE TRIGGER fail_build BEFORE UPDATE OF phase ON git_commits WHEN new.phase='building' BEGIN SELECT raise(abort,'build fault'); END;",
  );
  db.close();
  const cmd = x.command(await x.plan());
  await x.submit(cmd);
  const r = await x.wait(cmd.requestId);
  assert.equal(r.state, "rejected");
  assert.equal((await x.c.thread()).workspaceRestricted, false);
  assert.equal(await git(x.dir, "rev-parse", "HEAD"), cmd.plan.parent);
  await assert.rejects(access(join(x.home, "calls")), { code: "ENOENT" });
  assert.deepEqual(await x.submit(cmd), r);
});
test("lifecycle: a failed final write retries only the verified result, not hooks or branch update", async (t) => {
  const x = await open(t);
  const failed = await x.hold("commitWriteFailed");
  await x.hook("post-commit", 'echo once >> "$HOME/calls"');
  const db = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  const cmd = x.command(await x.plan());
  try {
    db.exec(
      "CREATE TRIGGER fail_finish BEFORE UPDATE OF phase ON git_commits WHEN new.phase='done' BEGIN SELECT raise(abort,'finish fault'); END;",
    );
    await x.submit(cmd);
    await failed.ready();
    assert.equal((await x.receipt(cmd.requestId)).state, "pending");
    assert.equal((await x.submit(cmd)).state, "pending");
    const rejected = await x.c.create(null, 503);
    assert.equal(rejected.code, "busy");
    db.exec("DROP TRIGGER fail_finish");
  } finally {
    db.close();
    await failed.resume();
  }
  const result = await x.wait(cmd.requestId);
  assert.equal(result.state, "committed");
  assert.equal(result.oid, await git(x.dir, "rev-parse", "HEAD"));
  assert.equal(await readFile(join(x.home, "calls"), "utf8"), "once\n");
  assert.deepEqual(await x.submit(cmd), result);
  await x.c.create();
});
test("lifecycle: shutdown waits for a published commit to persist without replay", async (t) => {
  const x = await open(t),
    step = await x.hold("commitPublished");
  const draining = await x.hold("shutdownPaused");
  await x.hook("post-commit", 'echo once >> "$HOME/calls"');
  const cmd = x.command(await x.plan());
  await x.submit(cmd);
  await step.ready();
  const exit = once(x.server.p, "exit");
  x.server.p.kill("SIGINT");
  await draining.ready();
  await draining.resume();
  await step.resume();
  assert.deepEqual(await exit, [0, null]);
  const restored = await api(await x.start(), x.threadId, x.src);
  const r = await restored.receipt(cmd.requestId);
  assert.equal(r.state, "committed");
  assert.equal(await git(x.dir, "rev-parse", "HEAD"), r.oid);
  assert.deepEqual(await restored.submit(cmd), r);
  assert.equal(await readFile(join(x.home, "calls"), "utf8"), "once\n");
});
test("commit binds partial staging, preserves a concurrent add, runs hooks once and never pushes", async (t) => {
  const x = await open(t),
    { dir, hook, src } = x;
  const index = join(
    await git(dir, "rev-parse", "--absolute-git-dir"),
    "index",
  );
  const bytes = await readFile(index);
  for (const h of [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
  ])
    await hook(h, "echo " + h + ' >> "$HOME/calls"');
  const plan = await x.plan();
  assert.deepEqual(await readFile(index), bytes);
  assert.equal((await x.latest()).record, null);
  const hold = await x.hold("commitCandidate");
  const cmd = x.command(plan);
  const both = await Promise.all([x.submit(cmd), x.submit(cmd)]);
  assert.deepEqual(both[0], both[1]);
  await hold.ready();
  await x.submit(x.command(plan), 409);
  await x.c.issue(x.c.command(send(await x.c.thread())), 409);
  await writeFile(join(dir, "added"), "concurrent");
  await git(dir, "add", "added");
  const after = await readFile(index);
  await hold.resume();
  const r = await x.wait(cmd.requestId);
  assert.equal(r.state, "committed", JSON.stringify(r));
  assert.equal(r.oid, r.candidate);
  assert.equal(await git(dir, "rev-parse", "HEAD"), r.oid);
  assert.deepEqual(await readFile(index), after);
  assert.equal(await git(dir, "show", "HEAD:README.md"), "selected");
  assert.equal(await readFile(x.file, "utf8"), "working\n");
  assert.equal(await git(dir, "diff", "--cached", "--name-only"), "added");
  assert.equal(await git(dir, "log", "-1", "--format=%B"), plan.message);
  assert.equal(await git(src, "rev-parse", "HEAD"), plan.parent);
  assert.deepEqual(await x.submit(cmd), r);
  assert.deepEqual((await x.latest()).record, r);
  assert.equal(
    await readFile(join(x.home, "calls"), "utf8"),
    "pre-commit\nprepare-commit-msg\ncommit-msg\npost-commit\n",
  );
});
test("temporary index replacement during preview must not substitute an unreviewed tree", async (t) => {
  const x = await open(t),
    dir = x.dir;
  const old = await git(dir, "rev-parse", ":README.md");
  const other = await git(dir, "rev-parse", "HEAD:README.md");
  const before = await x.hold("previewBeforeCopy"),
    after = await x.hold("previewAfterCopy");
  const reading = x.plan("不可夹带", 409);
  await before.ready();
  const set = (oid) =>
    git(dir, "update-index", "--cacheinfo", "100644", oid, "README.md");
  await set(other);
  await before.resume();
  await after.ready();
  await set(old);
  await after.resume();
  await reading;
  assert.equal((await x.latest()).record, null);
  assert.equal(await git(dir, "rev-parse", ":README.md"), old);
});
for (const change of ["peer", "detach", "advance", "locked"])
  test("branch transaction handles " + change, async (t) => {
    const x = await open(t);
    const { dir } = x;
    await git(dir, "branch", "peer");
    const plan = await x.plan();
    const hold = await x.hold(
      change === "locked" ? "commitLocked" : "commitBeforeLock",
    );
    const cmd = x.command(plan);
    await x.submit(cmd);
    await hold.ready();
    if (change === "peer")
      await git(dir, "symbolic-ref", "HEAD", "refs/heads/peer");
    if (change === "detach")
      await git(dir, "update-ref", "--no-deref", "HEAD", plan.parent);
    if (change === "advance")
      await git(dir, "commit", "--allow-empty", "-m", "external");
    if (change === "locked")
      await assert.rejects(git(dir, "symbolic-ref", "HEAD", "refs/heads/peer"));
    const prior = await git(dir, "rev-parse", plan.branch);
    await hold.resume();
    const r = await x.wait(cmd.requestId);
    assert.equal(
      r.state,
      change === "locked" ? "committed" : "rejected",
      JSON.stringify(r),
    );
    assert.equal(
      await git(dir, "rev-parse", plan.branch),
      change === "locked" ? r.oid : prior,
    );
    assert.equal(await git(dir, "rev-parse", "peer"), plan.parent);
  });
for (const [name, command, match] of [
  ["pre-commit", "echo extra >extra; git add extra", /改写.*extra/s],
  ["commit-msg", 'echo changed >> "$1"', /改写了提交信息/],
  ["prepare-commit-msg", "exit 1", /钩子拒绝/],
  ["sign", null, /签名/],
])
  test("unchanged reference and staging after " + name, async (t) => {
    const x = await open(t);
    if (command) await x.hook(name, command);
    else {
      await git(x.src, "config", "commit.gpgSign", "true");
      await git(x.src, "config", "gpg.program", "/usr/bin/false");
    }
    const plan = await x.plan();
    assert.equal(plan.sign, !command);
    const cmd = x.command(plan);
    await x.submit(cmd);
    const r = await x.wait(cmd.requestId);
    assert.equal(r.state, "rejected");
    assert.match(r.detail, match);
    assert.equal(await git(x.dir, "rev-parse", "HEAD"), plan.parent);
    assert.equal(
      await git(x.dir, "diff", "--cached", "--name-only"),
      "README.md",
    );
  });
test("shared checkouts serialize commits, retain separate histories and fence uncertain writers", async (t) => {
  const x = await open(t);
  const { threadId } = await x.c.issue(
    x.c.command({
      kind: "createGit",
      project: x.src,
      share: x.threadId,
      model: null,
      supervised: false,
    }),
  );
  const peer = await api(x.server, threadId, x.src);
  const plan = await x.plan(),
    other = await peer.plan();
  assert.equal(plan.tree, other.tree);
  assert.notEqual(plan.version, other.version);
  await peer.submit(peer.command({ ...plan, threadId }), 409);
  await x.submit(x.command({ ...plan, message: "not the preview" }), 409);
  assert.equal((await x.latest()).record, null);
  const step = await x.hold("commitPublishing");
  const cmd = x.command(plan);
  await x.submit(cmd);
  await step.ready();
  assert.equal((await peer.latest()).record, null);
  await peer.submit(peer.command(other), 409);
  await peer.submit({ ...cmd, plan: other }, 409);
  await x.c.issue(
    { ...x.c.command(send(await x.c.thread())), requestId: cmd.requestId },
    409,
  );
  await x.server.stop();
  await step.resume();
  const next = await x.start();
  const c = await connect(next);
  const shared = (await c.board()).threads.find((v) => v.id === threadId);
  assert.ok(shared.workspaceRestricted);
  await c.issue(c.command(send(shared)), 409);
  const restored = await api(next, threadId, x.src);
  await restored.submit(restored.command(await restored.plan()), 409);
  assert.equal((await restored.latest()).record, null);
  assert.equal(await git(x.dir, "rev-parse", "HEAD"), plan.parent);
});
test("writer: a busy shared checkout retains its queue while independent work passes", async (t) => {
  const x = await open(t),
    c = x.c;
  const peer = await c.issue(
    c.command({
      kind: "createGit",
      project: x.src,
      share: x.threadId,
      model: null,
      supervised: false,
    }),
  );
  const other = await c.create();
  const state = async (id) =>
    (await c.board()).threads.find((th) => th.id === id);
  const enqueue = async (id, prompt) =>
    c.issue(
      c.command({
        kind: "control",
        threadId: id,
        boundary: (await state(id)).boundary,
        operation: { kind: "enqueue", prompt },
      }),
    );
  const hold = await x.hold("commitPublishing");
  const cmd = x.command(await x.plan());
  await x.submit(cmd);
  await hold.ready();
  const item = await enqueue(peer.threadId, "waiting");
  await enqueue(other.threadId, "independent");
  await until(
    async () => (await state(other.threadId)).runs[0]?.phase === "running",
  );
  const q = (await state(peer.threadId)).queue;
  assert.equal(q.paused, null);
  assert.equal(q.items[0].id, item.itemId);
  assert.equal(q.items[0].frozen, false);
  await hold.resume();
  assert.equal((await x.wait(cmd.requestId)).state, "committed");
  await until(
    async () => (await state(peer.threadId)).runs[0]?.phase === "running",
  );
  assert.equal((await state(peer.threadId)).runs[0].prompt, "waiting");
  assert.ok((await state(x.threadId)).queue.paused);
});
test("writer: post-commit background work retains the confirmed oid but blocks the checkout", async (t) => {
  const x = await open(t);
  await x.hook("post-commit", "sleep 3 </dev/null >/dev/null 2>&1 &\nexit 0");
  const cmd = x.command(await x.plan());
  await x.submit(cmd);
  const r = await x.wait(cmd.requestId);
  assert.equal(r.state, "committed");
  assert.equal(r.oid, await git(x.dir, "rev-parse", "HEAD"));
  assert.match(r.detail, /钩子.*待核实/);
  assert.equal((await x.c.thread()).workspaceRestricted, true);
  await x.c.issue(x.c.command(send(await x.c.thread())), 409);
  await x.server.stop();
  const s = await x.start();
  const again = await api(s, x.threadId, x.src);
  assert.deepEqual(await again.submit(cmd), r);
  assert.equal((await (await connect(s)).thread()).workspaceRestricted, true);
});
test("writer: loss during post-commit never replays the hook or forgets a verified publication", async (t) => {
  const x = await open(t);
  await x.hook("post-commit", 'echo once >> "$HOME/calls"');
  const mark = await x.hold("postHookMarked"),
    cmd = x.command(await x.plan());
  await x.submit(cmd);
  await mark.ready();
  const head = await git(x.dir, "rev-parse", "HEAD");
  assert.notEqual(head, cmd.plan.parent);
  assert.equal((await x.receipt(cmd.requestId)).state, "pending");
  await x.server.stop();
  await mark.resume();
  for (let i = 0; i < 2; i++) {
    const s = await x.start(),
      again = await api(s, x.threadId, x.src);
    const r = await again.submit(cmd);
    assert.equal(r.state, "committed");
    assert.equal(r.oid, head);
    assert.match(r.detail, /钩子.*待核实/);
    assert.equal((await (await connect(s)).thread()).workspaceRestricted, true);
    await assert.rejects(access(join(x.home, "calls")), { code: "ENOENT" });
    await s.stop();
  }
});
test("an index lock, an unfinished merge and new staging before the build stop publication", async (t) => {
  const x = await open(t);
  const dir = await git(x.dir, "rev-parse", "--absolute-git-dir");
  const plan = await x.plan();
  for (const marker of ["index.lock", "MERGE_HEAD"]) {
    const file = join(dir, marker);
    await writeFile(file, plan.parent + "\n");
    await x.submit(x.command(plan), 409);
    await rm(file);
  }
  const hold = await x.hold("commitClaimed");
  const cmd = x.command(plan);
  await x.submit(cmd);
  await hold.ready();
  await git(x.dir, "add", "README.md");
  await hold.resume();
  assert.equal((await x.wait(cmd.requestId)).state, "rejected");
  assert.equal(await git(x.dir, "rev-parse", "HEAD"), plan.parent);
  assert.equal(await git(x.dir, "show", ":README.md"), "working");
});
test("a reference-transaction hook must not modify the live index or silently change the confirmed tree", async (t) => {
  const x = await open(t);
  await x.hook(
    "reference-transaction",
    'if test "$1" = prepared; then echo extra > extra; git add extra; fi',
  );
  const cmd = x.command(await x.plan());
  await x.submit(cmd);
  const result = await x.wait(cmd.requestId);
  assert.equal(
    await git(x.dir, "diff", "--cached", "--name-only"),
    "README.md",
  );
  assert.equal(await git(x.dir, "rev-parse", "HEAD"), cmd.plan.parent);
  assert.equal(result.state, "rejected");
  assert.match(result.detail, /reference-transaction.*extra/s);
});
test("a failed post-commit hook reports its warning without undoing the commit", async (t) => {
  const x = await open(t);
  await x.hook("post-commit", "exit 1");
  const cmd = x.command(await x.plan());
  await x.submit(cmd);
  const result = await x.wait(cmd.requestId);
  assert.equal(result.state, "committed");
  assert.match(result.detail, /提交后钩子失败/);
  assert.equal(await git(x.dir, "rev-parse", "HEAD"), result.oid);
});
for (const point of [
  "commitAccepted",
  "commitClaimed",
  "commitBuilding",
  "commitCandidate",
  "commitPublishing",
  "commitLocked",
  "commitPublished",
])
  test("no redelivery after restart at " + point, async (t) => {
    const x = await open(t);
    const step = await x.hold(point);
    const cmd = x.command(await x.plan());
    await x.submit(cmd);
    await step.ready();
    await x.server.stop();
    await step.resume();
    const uncertain = [
      "commitBuilding",
      "commitPublishing",
      "commitLocked",
      "commitPublished",
    ].includes(point);
    for (let i = 0; i < 2; i++) {
      const next = await x.start();
      const a = await api(next, x.threadId, x.src);
      const r = await a.receipt(cmd.requestId);
      assert.equal(r.state, uncertain ? "unknown" : "rejected");
      assert.deepEqual(await a.submit(cmd), r);
      await a.submit(a.command(cmd.plan), 409);
      const v = await (await connect(next)).thread();
      assert.equal(v.workspaceRestricted, uncertain);
      assert.equal(
        await git(x.dir, "rev-parse", "HEAD"),
        point === "commitPublished" ? r.candidate : cmd.plan.parent,
      );
      await next.stop();
    }
  });

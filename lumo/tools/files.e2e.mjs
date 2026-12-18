import { test } from "node:test";
import assert from "node:assert/strict";
import {
  access,
  writeFile,
  readFile,
  symlink,
  mkdir,
  rename,
  rm,
  link,
} from "node:fs/promises";
import { join } from "node:path";
import { fixture, login, post } from "./fixture.mjs";
import { connect, send, until } from "./tasks-client.mjs";
import { repo } from "./git-fixture.mjs";

async function open(t) {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  const server = await fx.start();
  const c = await connect(server);
  const {
    url,
    headers,
    hello: { serverId, epoch, bootId },
  } = await login(server);
  const host = { serverId, epoch, bootId };
  const request = async (query, status = 200) => {
    const response = await post(
      url + "files",
      {
        ...host,
        repository: null,
        original: false,
        path: "",
        offset: "0",
        version: null,
        ...query,
      },
      headers,
    );
    const value = await response.json();
    assert.equal(response.status, status, JSON.stringify(value).slice(0, 200));
    return value;
  };
  const hold = async () => {
    const file = join(fx.home, "filesRead");
    await writeFile(file + ".pause", "");
    return async () => {
      await until(() =>
        access(file + ".ready").then(
          () => true,
          () => false,
        ),
      );
      return () => rm(file + ".pause");
    };
  };
  return { ...fx, c, request, url, headers, host, hold, server };
}
const entry = (page, name) => page.entries.find((v) => v.name === name);
const pick = (q, page, name) => ({
  ...q,
  path: q.path ? q.path + "/" + name : name,
  version: entry(page, name).version,
});
test("read a selected repository before checkout, then only the new working tree even during failed initialization", async (t) => {
  const { home, c, request, host, url, headers, hold } = await open(t);
  const project = join(home, "repositories");
  await mkdir(project);
  const a = await repo(project, "A"),
    b = await repo(project, "B"),
    other = await repo(project, "C");
  await writeFile(join(a, "README.md"), "原始未提交");
  await writeFile(join(b, "README.md"), "B 未提交");
  assert.equal((await c.add(project)).status, 200);
  assert.equal(
    (
      await post(
        url + "setup",
        {
          ...host,
          requestId: crypto.randomUUID(),
          project,
          source: a,
          config: {
            version: "0",
            copyFiles: [],
            setupCommand: "echo trouble > report; exit 1",
          },
        },
        headers,
      )
    ).status,
    200,
  );
  const { threadId } = await c.issue(
    c.command({
      kind: "createGit",
      project,
      model: null,
      supervised: false,
      repositories: [a, b],
    }),
  );
  const qa = { threadId, repository: a, original: true },
    qb = { ...qa, repository: b };
  const rootA = await request(qa);
  const source = pick(qa, rootA, "README.md");
  assert.equal((await request(source)).text, "原始未提交");
  assert.equal(
    (await request(pick(qb, await request(qb), "README.md"))).text,
    "B 未提交",
  );
  await request({ ...qa, repository: other }, 409);
  await request({ ...source, repository: b }, 409);
  await request({ ...qa, original: false }, 409);
  await request({ threadId }, 409);
  const empty = await c.thread();
  await assert.rejects(access(empty.workspace), { code: "ENOENT" });
  const barrier = await hold();
  const pending = request(source, 409);
  const release = await barrier();
  await c.issue(c.command(send(empty)));
  await until(async () => (await c.thread()).runs[0]?.phase === "failed");
  await release();
  await pending;
  await request(source, 409);
  const current = { ...qa, original: false };
  const page = await request(current);
  assert.ok(!entry(page, ".git"));
  assert.equal((await request(pick(current, page, "README.md"))).text, "first");
  assert.equal(
    (await request(pick(current, page, "report"))).text,
    "trouble\n",
  );
  assert.equal(await readFile(join(a, "README.md"), "utf8"), "原始未提交");
  assert.ok(!("checkedOut" in (await c.thread()).repositories[1]));
  const board = await (
    await fetch(url + "tasks?files=true", { headers })
  ).json();
  assert.deepEqual(
    board.threads[0].repositories.map((r) => r.checkedOut),
    [true, false],
  );
  await request(qb);
});
test("text pages preserve UTF-8 and refuse a changed file, moved ancestor, links and unsupported files", async (t) => {
  const { home, c, request } = await open(t);
  const { threadId } = await c.create();
  const root = (await c.thread()).workspace;
  const sub = join(root, "目录");
  await mkdir(sub);
  const file = join(sub, "example.txt");
  const content = "a".repeat(32767) + "🌊汉字";
  await writeFile(file, content);
  await writeFile(join(root, "binary"), Buffer.from([1, 0, 255]));
  await writeFile(join(root, "empty"), "");
  await writeFile(join(home, "outside"), "outside");
  await symlink(home, join(root, "linked"));
  await link(join(home, "outside"), join(root, "hard"));
  const q = { threadId };
  const result = await request(q);
  for (const name of ["linked", "hard"]) {
    assert.equal(entry(result, name).available, false);
    await request(pick(q, result, name), 409);
  }
  assert.equal((await request(pick(q, result, "binary"))).text, null);
  assert.equal((await request(pick(q, result, "empty"))).text, "");
  const dir = pick(q, result, "目录"),
    target = pick(dir, await request(dir), "example.txt");
  const first = await request(target);
  assert.ok(first.longLine);
  assert.equal(first.next, "32767");
  const next = { ...target, offset: first.next };
  const second = await request(next);
  assert.equal(first.text + second.text, content);
  assert.equal(second.next, null);
  await writeFile(file, content.replace("a", "b"));
  await request(next, 409);
  const latest = pick(dir, await request(dir), "example.txt");
  await rename(sub, sub + "-moved");
  await symlink(sub + "-moved", sub);
  await request(latest, 409);
  for (const path of ["../outside", "/tmp", ".git/config", "./a", "dir//file"])
    await request({ ...target, path }, 400);
  await request({ ...q, bootId: crypto.randomUUID() }, 409);
});
test("directory paging is stable until the directory changes", async (t) => {
  const { home, c, request } = await open(t);
  const project = join(home, "plain");
  await mkdir(project);
  for (let n = 0; n < 132; n++)
    await writeFile(join(project, String(n).padStart(3, "0")), "");
  assert.equal((await c.add(project)).status, 200);
  const { threadId } = await c.create(project);
  const first = await request({ threadId });
  assert.equal(first.entries.length, 128);
  const next = { threadId, offset: first.next, version: first.version };
  const second = await request(next);
  assert.deepEqual(
    second.entries.map((v) => v.name),
    ["128", "129", "130", "131"],
  );
  assert.equal(second.next, null);
  await writeFile(join(project, "new"), "");
  await request(next, 409);
});
test("a replacement between I/O and response drops previously read text", async (t) => {
  const { c, request, hold } = await open(t);
  const { threadId } = await c.create();
  const file = join((await c.thread()).workspace, "notes");
  await writeFile(file, "before");
  const q = { threadId };
  const target = pick(q, await request(q), "notes");
  const barrier = await hold();
  const result = request(target, 409);
  const release = await barrier();
  await rename(file, file + "-old");
  await writeFile(file, "after");
  await release();
  assert.doesNotMatch(JSON.stringify(await result), /before|after/);
});
async function reference(
  request,
  threadId,
  repository,
  original = true,
  name = "README.md",
) {
  const root = { threadId, repository, original };
  const q = pick(root, await request(root), name);
  const { digest } = await request(q);
  return {
    path: name,
    version: q.version,
    ...(repository ? { repository } : {}),
    original,
    digest,
  };
}
const control = (c, v, operation) =>
  c.command({
    kind: "control",
    threadId: v.id,
    boundary: v.boundary,
    operation,
  });
async function view(server) {
  const { url, headers } = await login(server);
  return (await (await fetch(url + "tasks?files=true", { headers })).json())
    .threads[0];
}
const phase = (c, name) =>
  until(async () => {
    const v = await c.thread();
    return v.runs.at(-1)?.phase === name && v;
  });
test("references distinguish repositories, resolve into the Agent cwd and survive a lost receipt", async (t) => {
  const { home, c, request, server } = await open(t);
  const project = join(home, "projects");
  await mkdir(project);
  const a = await repo(project, "one"),
    b = await repo(project, "two");
  assert.equal((await c.add(project)).status, 200);
  const { threadId } = await c.issue(
    c.command({
      kind: "createGit",
      project,
      repositories: [a, b],
      model: null,
      supervised: false,
    }),
  );
  const files = await Promise.all(
    [a, b].map((path) => reference(request, threadId, path)),
  );
  const action = { ...send(await c.thread()), files };
  const cmd = c.command(action);
  const receipt = await c.issue(cmd);
  const done = await phase(c, "completed");
  const output = done.runs[0].output;
  assert.ok(output.includes('["one/README.md","two/README.md"]'), output);
  assert.ok(!output.includes(project));
  assert.deepEqual((await view(server)).runs[0].files, files);
  assert.deepEqual(await c.issue(cmd), receipt);
  await c.issue({ ...cmd, action: { ...action, files: files.slice(1) } }, 409);
});
test("a dirty source that diverges from the checkout preserves one draft with its original reference across restart", async (t) => {
  const { home, c, request, start, server } = await open(t);
  const project = await repo(home, "repo");
  await writeFile(join(project, "README.md"), "private change");
  assert.equal((await c.add(project)).status, 200);
  const { threadId } = await c.create(project);
  const files = [await reference(request, threadId, project)];
  await c.issue(c.command({ ...send(await c.thread(), "draft"), files }));
  const failed = await phase(c, "failed");
  assert.match(failed.runs[0].output, /README.md/);
  const q = { threadId, repository: project, original: false };
  const compare = {
    ...pick(q, await request(q), "README.md"),
    compare: files[0],
  };
  const diff = (await request(compare)).difference;
  assert.deepEqual(diff, {
    line: "1",
    original: "private change",
    current: "first",
  });
  await writeFile(join(project, "README.md"), "new private text");
  const rejected = await request(compare, 409);
  assert.doesNotMatch(JSON.stringify(rejected), /new private text/);
  assert.equal(failed.queue.drafts.length, 1);
  await assert.rejects(access(join(home, "agent.jsonl")), { code: "ENOENT" });
  await server.stop();
  const next = await start();
  const d = await connect(next);
  const v = await view(next);
  assert.deepEqual(v.queue.drafts[0].files, files);
  const take = {
    kind: "take",
    queueVersion: v.queue.version,
    id: v.queue.drafts[0].id,
  };
  await d.issue(control(d, v, take), 409);
  const cmd = control(d, v, { ...take, withFiles: true });
  const receipt = await d.issue(cmd);
  assert.equal(receipt.draft, "draft");
  assert.deepEqual(receipt.files, files);
  assert.deepEqual(await d.issue(cmd), receipt);
  assert.deepEqual((await d.thread()).queue.drafts, []);
});
test("a queued file changed during downtime cannot be sent, silently edited or discarded by an old client", async (t) => {
  const { home, c, request, server, start } = await open(t);
  const { threadId } = await c.create();
  const v = await c.thread();
  const path = join(v.workspace, "data");
  await writeFile(path, "v1");
  const file = await reference(request, threadId, undefined, false, "data");
  const files = [file];
  await c.issue(control(c, v, { kind: "pause", queueVersion: "0" }));
  const receipt = await c.issue(
    control(c, v, { kind: "enqueue", prompt: "保留", files }),
  );
  await server.stop();
  await writeFile(path, "v2");
  const next = await start();
  const d = await connect(next);
  const saved = await view(next);
  assert.deepEqual(saved.queue.items[0].files, files);
  await d.issue(
    control(d, saved, { kind: "release", queueVersion: saved.queue.version }),
  );
  await phase(d, "failed");
  const failed = await view(next);
  assert.ok(failed.queue.paused);
  assert.equal(failed.queue.items.length, 1);
  assert.equal(failed.queue.items[0].id, receipt.itemId);
  assert.equal(failed.queue.items[0].frozen, false);
  assert.deepEqual(failed.queue.drafts, []);
  assert.deepEqual(failed.queue.items[0].files, files);
  await assert.rejects(access(join(home, "agent.jsonl")), { code: "ENOENT" });
  const item = {
    id: receipt.itemId,
    version: failed.queue.items[0].version,
    queueVersion: failed.queue.version,
  };
  const edit = { kind: "edit", item, prompt: "保留" };
  await d.issue(control(d, failed, edit), 409);
  await d.issue(control(d, failed, { ...edit, files }), 409);
  await d.issue(control(d, failed, { ...edit, files: [] }));
  const fixed = await view(next);
  assert.equal(fixed.queue.items[0].id, receipt.itemId);
  assert.ok(!fixed.queue.items[0].files);
  assert.ok(fixed.queue.paused);
});
test("a stale queued file cannot stop a running task or freeze the waiting slot", async (t) => {
  const { c, request, server } = await open(t);
  const { threadId } = await c.create();
  const v = await c.thread();
  const path = join(v.workspace, "selected.txt");
  await writeFile(path, "one");
  const files = [
    await reference(request, threadId, undefined, false, "selected.txt"),
  ];
  await c.issue(c.command(send(v, "active")));
  const active = await phase(c, "running");
  await c.issue(control(c, active, { kind: "enqueue", prompt: "next", files }));
  const before = await view(server),
    item = before.queue.items[0],
    run = before.runs[0];
  const replacement = control(c, before, {
    kind: "stopAndStart",
    item: {
      id: item.id,
      version: item.version,
      queueVersion: before.queue.version,
    },
    run: { runId: run.id, target: run.target, version: before.version },
  });
  await writeFile(path, "two");
  await c.issue(replacement, 409);
  const after = await view(server);
  assert.equal(after.runs[0].phase, "running");
  assert.equal(after.boundary, before.boundary);
  assert.deepEqual(after.queue, before.queue);
});
test("an edit committed while a replacement is checked keeps the current task running", async (t) => {
  const { home, c, request, server } = await open(t);
  const { threadId } = await c.create();
  const v = await c.thread();
  await writeFile(join(v.workspace, "selected.txt"), "one");
  const files = [
    await reference(request, threadId, undefined, false, "selected.txt"),
  ];
  await c.issue(c.command(send(v, "active")));
  const active = await phase(c, "running");
  await c.issue(control(c, active, { kind: "enqueue", prompt: "next", files }));
  const before = await view(server),
    selected = before.queue.items[0],
    run = before.runs[0];
  const item = {
    id: selected.id,
    version: selected.version,
    queueVersion: before.queue.version,
  };
  const replacement = control(c, before, {
    kind: "stopAndStart",
    item,
    run: { runId: run.id, target: run.target, version: before.version },
  });
  const barrier = join(home, "replacementChecked");
  await writeFile(barrier + ".pause", "");
  const result = c.issue(replacement, 409);
  await until(() =>
    access(barrier + ".ready").then(
      () => true,
      () => false,
    ),
  );
  await c.issue(
    control(c, before, { kind: "edit", item, prompt: "updated", files }),
  );
  await rm(barrier + ".pause");
  await result;
  const after = await view(server);
  assert.equal(after.runs[0].phase, "running");
  assert.equal(after.boundary, before.boundary);
  assert.equal(after.queue.items[0].prompt, "updated");
  assert.equal(after.queue.items[0].frozen, false);
  assert.equal(after.queue.pending, null);
});
test("rejects changed, duplicate, large and binary references before acceptance, then checks again after marking", async (t) => {
  const { c, home, request, server } = await open(t);
  const { threadId } = await c.create();
  const v = await c.thread();
  const path = join(v.workspace, "a");
  await writeFile(path, "v1");
  const ref = (name) => reference(request, threadId, undefined, false, name);
  const first = await ref("a");
  const attempt = (files, status) =>
    c.issue(c.command({ ...send(v), files }), status);
  await attempt([first, first], 400);
  await writeFile(path, "v2");
  await attempt([first], 409);
  for (const [name, content] of [
    ["binary", Buffer.of(0)],
    ["large", Buffer.alloc(4 * 1024 * 1024 + 1, 65)],
  ]) {
    await writeFile(join(v.workspace, name), content);
    const f = await ref(name);
    assert.equal(f.digest, null);
    await attempt([{ ...f, digest: first.digest }], 409);
  }
  assert.equal((await c.thread()).runs.length, 0);
  const files = [await ref("a")];
  await writeFile(join(home, "marked.pause"), "");
  await attempt(files);
  await until(() =>
    access(join(home, "marked.ready")).then(
      () => true,
      () => false,
    ),
  );
  await writeFile(path, "v3");
  await rm(join(home, "marked.pause"));
  await phase(c, "failed");
  const failed = await view(server);
  assert.deepEqual(failed.queue.drafts[0].files, files);
  assert.equal(failed.queue.drafts.length, 1);
  await assert.rejects(access(join(home, "agent.jsonl")), { code: "ENOENT" });
});

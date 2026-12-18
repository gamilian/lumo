import { test } from "node:test";
import { createHash } from "node:crypto";
import assert from "node:assert/strict";
import { join } from "node:path";
import { writeFile, readFile, access, rm } from "node:fs/promises";
import { fixture, login, post } from "./fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";
import { repo, git } from "./git-fixture.mjs";

async function open(t) {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"], true);
  fx.opts.env.PATH = process.env.PATH;
  const src = await repo(fx.home, "source");
  const s = await fx.start();
  const c = await connect(s);
  assert.equal((await c.add(src)).status, 200);
  const { threadId } = await c.create(src);
  const {
    headers,
    hello: { serverId, epoch, bootId },
    url,
  } = await login(s);
  async function changes(selection = null, status = 200, repository = src) {
    const res = await post(
      url + "changes",
      { threadId, repository, serverId, epoch, bootId, selection },
      headers,
    );
    const data = await res.json();
    assert.equal(res.status, status, JSON.stringify(data).slice(0, 300));
    return data;
  }
  const thread = await c.thread();
  const dir = thread.workspace;
  await changes(null, 409);
  await assert.rejects(access(dir), { code: "ENOENT" });
  await c.issue(c.command(send(thread)));
  const active = await until(async () => {
    let v = await c.thread();
    return v.runs[0].phase === "running" && v;
  });
  await c.issue(c.command(stop(active)));
  await until(async () => (await c.thread()).runs[0].phase === "stopped");
  const patch = (list, entry, status = 200) =>
    changes({ version: list.version, key: entry.key }, status);
  return {
    src,
    dir,
    changes,
    patch,
    home: fx.home,
    c,
    server: s,
    start: fx.start,
  };
}
test("index and working changes that cancel out both remain visible without rewriting the index", async (t) => {
  const { src, dir, changes, patch } = await open(t);
  const file = join(dir, "README.md");
  await writeFile(file, "staged\n");
  await git(dir, "add", "README.md");
  await writeFile(file, "first");
  await writeFile(join(dir, "新建 文件"), "new");
  await git(dir, "config", "status.showUntrackedFiles", "no");
  const index = join(
    await git(dir, "rev-parse", "--absolute-git-dir"),
    "index",
  );
  const before = await readFile(index);
  const list = await changes();
  assert.equal(list.patch, null);
  assert.equal(list.head, await git(dir, "rev-parse", "HEAD"));
  assert.deepEqual(
    list.entries.map((e) => [e.path, e.layer]),
    [
      ["README.md", "index"],
      ["README.md", "worktree"],
      ["新建 文件", "untracked"],
    ],
  );
  const [a, b, c] = list.entries;
  assert.match((await patch(list, a)).patch, /[-]first[\s\S]*[+]staged/);
  assert.match((await patch(list, b)).patch, /[-]staged[\s\S]*[+]first/);
  assert.match((await patch(list, c)).limited, /未跟踪/);
  assert.deepEqual(await readFile(index), before);
  assert.equal(await git(src, "status", "--porcelain"), "");
  await changes(null, 409, dir);
  await changes({ key: "missing", version: list.version }, 409);
  await writeFile(file, "other");
  await patch(list, b, 409);
  const fresh = await changes();
  assert.notEqual(fresh.version, list.version);
  await git(dir, "add", "README.md");
  await patch(fresh, b, 409);
  await writeFile(index + ".lock", "");
  await changes(null, 409);
  await rm(index + ".lock");
  const prior = await changes();
  await git(dir, "switch", "-c", "elsewhere");
  const next = await changes();
  assert.equal(next.branch, "elsewhere");
  assert.equal(next.head, prior.head);
  assert.notEqual(next.version, prior.version);
  await patch(prior, prior.entries[0], 409);
  await git(dir, "switch", "--detach");
  const detached = await changes();
  assert.equal(detached.branch, null);
  assert.equal(detached.head, prior.head);
  await patch(next, next.entries[0], 409);
});
test("Git keeps literal names, two rename paths, no-newline markers, binary notices and file modes", async (t) => {
  const { dir, changes, patch } = await open(t);
  const renamed = "two words\nfile";
  await git(dir, "mv", "README.md", renamed);
  await writeFile(join(dir, "*.md"), "literal");
  await writeFile(join(dir, "other.md"), "unrelated");
  await writeFile(join(dir, "binary"), Buffer.of(0, 1, 2));
  await git(dir, "add", "-A");
  const list = await changes();
  const pick = (name) => list.entries.find((v) => v.path === name);
  const rename = list.entries.find((e) => e.status === "R");
  assert.equal(rename.previous, "README.md");
  assert.ok(rename.path.includes("two words"));
  assert.match((await patch(list, rename)).patch, /rename from README.md/);
  const text = (await patch(list, pick("*.md"))).patch;
  assert.match(text, /literal/);
  assert.match(text, /No newline/);
  assert.doesNotMatch(text, /unrelated/);
  assert.match((await patch(list, pick("binary"))).limited, /二进制/);
  await git(dir, "commit", "-m", "add");
  await git(dir, "update-index", "--chmod=+x", "other.md");
  const mode = await changes();
  assert.match(
    (
      await patch(
        mode,
        mode.entries.find((v) => v.layer === "index"),
      )
    ).patch,
    /new mode 100755/,
  );
});
test("merge conflicts remain conflicts and configured diff helpers are not invoked", async (t) => {
  const { dir, changes, patch, home } = await open(t);
  const file = join(dir, "README.md");
  const branch = await git(dir, "symbolic-ref", "--short", "HEAD");
  await git(dir, "switch", "-c", "side");
  await writeFile(file, "other\n");
  await git(dir, "commit", "-am", "other");
  await git(dir, "switch", branch);
  await writeFile(file, "ours\n");
  await git(dir, "commit", "-am", "ours");
  await assert.rejects(git(dir, "merge", "side"));
  const marker = join(home, "external");
  await git(dir, "config", "diff.external", 'touch "' + marker + '"');
  const list = await changes();
  assert.equal(list.entries.length, 1);
  const conflict = list.entries[0];
  assert.equal(conflict.layer, "conflict");
  assert.equal(conflict.status, "UU");
  const combined = await patch(list, conflict);
  assert.match(combined.patch, /diff --cc/);
  assert.deepEqual(combined.lines, []);
  await assert.rejects(access(marker), { code: "ENOENT" });
});
async function annotated(server, query = "files=true&diff=true") {
  const { headers, url } = await login(server);
  const res = await fetch(url + "tasks?" + query, { headers });
  assert.equal(res.status, 200);
  return (await res.json()).threads[0];
}
function reference(src, page, e, old, start = "1", end = start) {
  return {
    repository: src,
    original: false,
    path: e.path,
    version: page.version,
    digest: page.digest,
    diff: {
      key: e.key,
      previous: e.previous,
      head: page.head,
      old,
      staged: e.layer === "index",
      start,
      end,
    },
  };
}
const control = (c, v, operation) =>
  c.command({
    kind: "control",
    threadId: v.id,
    boundary: v.boundary,
    operation,
  });
const phase = (c, expected) =>
  until(async () => {
    const v = await c.thread();
    return v.runs.at(-1)?.phase === expected && v;
  });
test("patch windows reconstruct UTF-8, preserve old and new source numbers and bind the full digest", async (t) => {
  const { dir, src, c, changes, patch } = await open(t);
  const file = join(dir, "README.md");
  const content = (prefix) =>
    Array.from({ length: 2250 }, (_, i) => prefix + (i + 1)).join("\r\n");
  await writeFile(file, content("旧行"));
  await git(dir, "add", "README.md");
  await writeFile(file, content("新行😀"));
  const list = await changes(),
    item = list.entries.find((e) => e.layer === "worktree");
  const full = await patch(list, item);
  assert.equal(full.window, undefined);
  const request = (page, digest, status = 200) =>
    changes(
      {
        key: item.key,
        version: list.version,
        window: { page: String(page), digest },
      },
      status,
    );
  const first = await request(0);
  assert.ok(Number(first.window.pages) >= 5);
  assert.deepEqual(first.entries, []);
  const pieces = [first];
  for (let n = 1; n < Number(first.window.pages); n++)
    pieces.push(await request(n, first.digest));
  assert.equal(pieces.map((p) => p.patch).join(""), full.patch);
  assert.equal(
    createHash("sha256").update(full.patch).digest("hex"),
    first.digest,
  );
  let row = 1;
  for (const p of pieces) {
    assert.equal(p.digest, first.digest);
    assert.equal(p.window.firstRow, String(row));
    assert.equal(p.window.bytes, String(Buffer.byteLength(full.patch)));
    assert.ok(Buffer.byteLength(p.patch) <= 65536);
    const rows = p.patch.split("\n");
    assert.equal(rows.length - 1, Number(p.window.lastRow) - row + 1);
    for (const block of p.lines) {
      for (let n = Number(block.start); n <= Number(block.end); n++) {
        const text =
          rows[Number(block.row) - 1 + n - Number(block.start)].trimEnd();
        assert.equal(text, (block.old ? "-旧行" : "+新行😀") + n);
      }
    }
    row = Number(p.window.lastRow) + 1;
  }
  assert.equal(row - 1, Number(first.window.totalRows));
  assert.deepEqual(await request(0, first.digest), first);
  await request("01", first.digest, 400);
  await request(1, undefined, 400);
  await request(1, "0".repeat(64), 409);
  await request(first.window.pages, first.digest, 400);
  const last = pieces.at(-1);
  const files = [reference(src, last, item, false, "2250")];
  await c.issue(
    control(c, await c.thread(), {
      kind: "enqueue",
      prompt: "最后一行",
      files,
    }),
  );
  await writeFile(file, "changed");
  await request(1, first.digest, 409);
});
test("paged reads isolate very long lines and support patches larger than the legacy response cap", async (t) => {
  const { dir, changes, src, c } = await open(t);
  const file = join(dir, "README.md");
  await writeFile(file, "太长".repeat(180000) + "\nlast line\n");
  const list = await changes(),
    item = list.entries[0],
    sel = { version: list.version, key: item.key };
  await changes(sel, 409);
  const read = (page, digest) => changes({ ...sel, window: { page, digest } });
  const first = await read("0");
  assert.equal(first.window.pages, "3");
  const skipped = await read("1", first.digest);
  assert.equal(skipped.patch, null);
  assert.deepEqual(skipped.lines, []);
  assert.match(skipped.limited, /64 KiB/);
  await c.issue(
    c.command({
      ...send(await c.thread(), "省略的行"),
      files: [reference(src, skipped, item, false, "1")],
    }),
    409,
  );
  await c.issue(
    c.command({
      ...send(await c.thread(), "跨过省略的行"),
      files: [reference(src, skipped, item, false, "1", "2")],
    }),
    409,
  );
  const last = await read("2", first.digest);
  assert.equal(last.patch, "+last line\n");
  assert.deepEqual(last.lines, [
    { row: "1", old: false, start: "2", end: "2" },
  ]);
  const files = [reference(src, last, item, false, "2")];
  await c.issue(c.command({ ...send(await c.thread(), "尾行"), files }));
  const v = await phase(c, "running");
  await c.issue(c.command(stop(v)));
  await phase(c, "stopped");
});
test("same file can reference both sides and layers, with server-checked ranges and exact Agent paths", async (t) => {
  const { src, dir, changes, patch, c, server } = await open(t);
  await writeFile(join(dir, "README.md"), "one\ntwo\nthree\n");
  await git(dir, "add", "README.md");
  await writeFile(join(dir, "README.md"), "one\nsecond\nthree\n");
  const list = await changes(),
    [a, b] = list.entries;
  const left = await patch(list, a),
    right = await patch(list, b);
  assert.deepEqual(
    left.lines.map(({ old, start, end }) => [old, start, end]),
    [
      [true, "1", "1"],
      [false, "1", "3"],
    ],
  );
  assert.deepEqual(
    right.lines.map(({ old, start, end }) => [old, start, end]),
    [
      [true, "2", "2"],
      [false, "2", "2"],
    ],
  );
  const files = [
    reference(src, left, a, true),
    reference(src, left, a, false, "2", "3"),
    reference(src, right, b, true, "2"),
    reference(src, right, b, false, "2"),
  ];
  const v = await c.thread(),
    attempt = (files, status) =>
      c.issue(c.command({ ...send(v, "确认"), files }), status);
  const valid = files[1];
  for (const diff of [
    { old: true },
    { staged: false },
    { end: "4" },
    { head: "b".repeat(40) },
    { previous: "other" },
  ])
    await attempt([{ ...valid, diff: { ...valid.diff, ...diff } }], 409);
  await attempt([{ ...valid, path: "other" }], 409);
  await attempt([{ ...valid, digest: "a".repeat(64) }], 409);
  await attempt([valid, valid], 400);
  await attempt([{ ...valid, diff: { ...valid.diff, start: "02" } }], 400);
  await attempt([reference(src, right, b, true, "1")], 409);
  await attempt(files, 200);
  const done = await phase(c, "completed"),
    output = done.runs.at(-1).output;
  const paths = JSON.parse(output.split("\n").at(-1));
  assert.deepEqual(
    paths.map((p) => [p.path, p.comparison, p.side, p.start, p.end]),
    [
      ["README.md", "HEAD -> index", "old", 1, 1],
      ["README.md", "HEAD -> index", "new", 2, 3],
      ["README.md", "index -> worktree", "old", 2, 2],
      ["README.md", "index -> worktree", "new", 2, 2],
    ],
  );
  assert.equal(paths[1].patchSha256, left.digest);
  assert.ok(!output.includes(src));
  assert.deepEqual((await annotated(server)).runs.at(-1).files, files);
  assert.equal(
    (await annotated(server, "files=true")).runs.at(-1).files,
    undefined,
  );
});
test("changing the index after mark preserves one draft across restart and v7 cannot consume it", async (t) => {
  const { src, dir, changes, patch, c, server, start, home } = await open(t);
  const file = join(dir, "README.md");
  await rm(file);
  const list = await changes(),
    [entry] = list.entries;
  const page = await patch(list, entry);
  const files = [reference(src, page, entry, true)];
  const log = join(home, "agent.jsonl");
  const before = await readFile(log, "utf8");
  const barrier = join(home, "marked");
  await rm(barrier + ".ready", { force: true });
  await writeFile(barrier + ".pause", "");
  await c.issue(c.command({ ...send(await c.thread(), "删除行"), files }));
  await until(() =>
    access(barrier + ".ready").then(
      () => true,
      () => false,
    ),
  );
  await git(dir, "add", "-u");
  await rm(barrier + ".pause");
  await phase(c, "failed");
  assert.equal(await readFile(log, "utf8"), before);
  await server.stop();
  const next = await start(),
    d = await connect(next);
  const v = await annotated(next),
    old = await annotated(next, "files=true");
  assert.equal(v.queue.drafts.length, 1);
  assert.deepEqual(v.queue.drafts[0].files, files);
  assert.equal(old.queue.drafts[0].files, undefined);
  assert.match(old.queue.drafts[0].prompt, /请在新版工作台核对/);
  const take = {
    kind: "take",
    withFiles: true,
    id: v.queue.drafts[0].id,
    queueVersion: v.queue.version,
  };
  await d.issue(control(d, v, take), 409);
  const cmd = control(d, v, { ...take, withDiff: true }),
    receipt = await d.issue(cmd);
  assert.deepEqual(receipt.files, files);
  assert.deepEqual(await d.issue(cmd), receipt);
  assert.equal(receipt.draft, "删除行");
});
test("shared checkouts expose the same patch but references belong to the conversation that selected them", async (t) => {
  const { src, dir, changes, patch, c, server } = await open(t);
  await writeFile(join(dir, "README.md"), "shared\n");
  const list = await changes(),
    [entry] = list.entries;
  const file = reference(src, await patch(list, entry), entry, false);
  const owner = await c.thread();
  const { threadId } = await c.issue(
    c.command({
      kind: "createGit",
      project: src,
      share: owner.id,
      model: null,
      supervised: false,
    }),
  );
  const peer = (await c.board()).threads.find((t) => t.id === threadId);
  assert.equal(peer.workspace, owner.workspace);
  await c.issue(c.command({ ...send(peer), files: [file] }), 409);
  const {
    headers,
    url,
    hello: { serverId, epoch, bootId },
  } = await login(server);
  const read = async (selection) =>
    post(
      url + "changes",
      { serverId, epoch, bootId, threadId, repository: src, selection },
      headers,
    );
  assert.equal(
    (await read({ version: list.version, key: entry.key })).status,
    409,
  );
  const local = await (await read(null)).json();
  assert.notEqual(local.version, list.version);
  const localPatch = await (
    await read({ version: local.version, key: entry.key })
  ).json();
  assert.equal(localPatch.digest, file.digest);
  await c.issue(
    control(c, peer, {
      kind: "enqueue",
      prompt: "同一检出",
      files: [reference(src, localPatch, entry, false)],
    }),
  );
});
test("a staged rename pins both paths and survives a queued edit and restart without following stale numbers", async (t) => {
  const { src, dir, changes, patch, c, server, start } = await open(t);
  const base = Array.from({ length: 20 }, (_, i) => "line-" + i);
  await writeFile(join(dir, "README.md"), base.join("\n"));
  await git(dir, "commit", "-am", "baseline");
  await git(dir, "mv", "README.md", "新 文件");
  base[5] = "new";
  await writeFile(join(dir, "新 文件"), base.join("\n"));
  await git(dir, "add", "新 文件");
  const list = await changes(),
    [entry] = list.entries,
    page = await patch(list, entry);
  assert.equal(entry.previous, "README.md");
  const files = [reference(src, page, entry, true, "6")];
  const v = await c.thread();
  if (!v.queue.paused)
    await c.issue(
      control(c, v, { kind: "pause", queueVersion: v.queue.version }),
    );
  await c.issue(control(c, v, { kind: "enqueue", prompt: "重命名", files }));
  const q = (await annotated(server)).queue;
  const item = {
    id: q.items[0].id,
    version: q.items[0].version,
    queueVersion: q.version,
  };
  const edit = { kind: "edit", item, prompt: "确认重命名" };
  await c.issue(control(c, v, { ...edit, files: [] }), 409);
  await c.issue(control(c, v, { ...edit, files, withDiff: true }));
  await server.stop();
  const next = await start(),
    d = await connect(next),
    saved = await annotated(next);
  assert.deepEqual(saved.queue.items[0].files, files);
  await git(dir, "commit", "-m", "external");
  await d.issue(
    control(d, saved, { kind: "release", queueVersion: saved.queue.version }),
  );
  await phase(d, "failed");
  const failed = await annotated(next);
  assert.ok(failed.queue.paused);
  assert.deepEqual(failed.queue.items[0].files, files);
  assert.equal(failed.queue.items[0].frozen, false);
  assert.equal(failed.queue.items[0].id, item.id);
  assert.equal(failed.queue.items[0].prompt, "确认重命名");
});

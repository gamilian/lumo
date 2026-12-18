import { test } from "node:test";
import assert from "node:assert/strict";
import { writeFile, readFile, mkdir, symlink, unlink } from "node:fs/promises";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import { binary, fixture } from "./fixture.mjs";
import { connect } from "./tasks-client.mjs";
async function source(t) {
  const x = await fixture(t, ["--disable-codex", "--demo-agent"]);
  const host = await x.start();
  await host.stop();
  const dir = join(x.home, "copy"),
    project = join(x.home, "code");
  await mkdir(dir, { mode: 0o700 });
  await mkdir(project);
  const config = join(dir, "config.json"),
    sessions = join(dir, "sessions.json");
  const store = (p, v) => writeFile(p, JSON.stringify(v), { mode: 0o600 });
  await store(config, {
    appId: "cli_0102030405060708",
    appSecret: "never-store-this",
    allowUserIds: ["old-user"],
    workspace: project,
    defaultAgent: "codex",
    registry: { env: { TOKEN: "private-value" } },
  });
  const data = {
    "oc_group:main": {
      sessionId: "group-shared",
      agent: "codex",
      cwd: project,
      title: "旧绑定",
      model: "default",
      skills: ["review"],
      goal: "待核实",
      approval: "must-never-execute",
    },
    "oc_group:omt_x": {
      cwd: join(x.home, "missing"),
      agent: "retired",
      skills: [],
    },
  };
  await store(sessions, data);
  const cmd = (...args) =>
    spawnSync(
      binary,
      ["--data-dir", x.db, "bridge", "--source", dir, ...args],
      { ...x.opts, encoding: "utf8" },
    );
  const request = (...args) => {
    const r = cmd(...args);
    assert.equal(r.status, 0, r.stderr);
    assert.doesNotMatch(
      r.stdout + r.stderr,
      /never-store-this|private-value|must-never-execute|old-user/,
    );
    return JSON.parse(r.stdout);
  };
  return { x, dir, project, data, sessions, config, cmd, request, store };
}
test("bridge: preview, select, back up and import once without activating shared history or old credentials", async (t) => {
  const { x, project, sessions, config, request } = await source(t);
  const before = await Promise.all([readFile(config), readFile(sessions)]);
  const p = request();
  assert.equal(p.entries.length, 4);
  assert.ok(p.entries.some((e) => e.content.scope === "unassigned"));
  assert.ok(p.entries.some((e) => e.content.directory === "missing"));
  assert.equal(p.backup, null);
  const select = p.entries
    .filter((e) => e.kind !== "binding" || e.content.scope === "unassigned")
    .map((e) => e.key)
    .join(",");
  const done = request("--apply", p.preview, "--select", select);
  assert.equal(done.imported, 3);
  assert.ok(done.backup);
  const backup = new DatabaseSync(join(x.db, done.backup), { readOnly: true });
  assert.equal(backup.prepare("SELECT count(*) n FROM projects").get().n, 0);
  backup.close();
  const again = request("--apply", p.preview, "--select", select);
  assert.equal(again.imported, 0);
  assert.equal(again.backup, null);
  const sql = new DatabaseSync(join(x.db, "lumo.sqlite3"), { readOnly: true });
  const rows = sql.prepare("SELECT * FROM bridge_imports").all();
  assert.equal(rows.length, 3);
  assert.doesNotMatch(
    JSON.stringify(rows),
    /never-store-this|private-value|must-never-execute|old-user/,
  );
  assert.equal(sql.prepare("SELECT path FROM projects").get().path, project);
  for (const table of ["runs", "threads", "feishu_scopes", "feishu_received"])
    assert.equal(sql.prepare("SELECT count(*) n FROM " + table).get().n, 0);
  sql.close();
  assert.deepEqual(
    await Promise.all([readFile(config), readFile(sessions)]),
    before,
  );
  assert.equal(
    (await (await connect(await x.start())).board()).threads.length,
    0,
  );
});
test("bridge: failed project insert rolls back all rows and conflicts preserve earlier history", async (t) => {
  const { x, data, store, sessions, cmd, request } = await source(t);
  const p = request();
  const select = p.entries.map((e) => e.key).join(",");
  const db = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  db.exec(
    "CREATE TRIGGER abort_project BEFORE INSERT ON projects BEGIN SELECT RAISE(ABORT,'failed'); END",
  );
  db.close();
  assert.notEqual(cmd("--apply", p.preview, "--select", select).status, 0);
  const verify = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  assert.equal(
    verify.prepare("SELECT count(*) n FROM bridge_imports").get().n,
    0,
  );
  assert.equal(verify.prepare("SELECT version FROM host").get().version, 0);
  verify.exec("DROP TRIGGER abort_project");
  verify.close();
  assert.equal(request("--apply", p.preview, "--select", select).imported, 4);
  data["oc_group:main"].title = "changed";
  await store(sessions, data);
  const next = request();
  assert.equal(next.entries.filter((e) => e.status === "conflict").length, 1);
  assert.equal(
    request("--apply", next.preview, "--select", select).imported,
    0,
  );
  const out = spawnSync(binary, ["--data-dir", x.db, "bridge-history"], {
    ...x.opts,
    encoding: "utf8",
  });
  assert.equal(out.status, 0);
  assert.match(out.stdout, /旧绑定/);
  assert.doesNotMatch(
    out.stdout,
    /changed|never-store-this|private-value|must-never-execute/,
  );
});
test("bridge: changed input, missing selection, source link and active host cannot import", async (t) => {
  const { x, data, request, cmd, store, sessions, config } = await source(t);
  const p = request();
  const apply = [
    "--apply",
    p.preview,
    "--select",
    p.entries.map((e) => e.key).join(","),
  ];
  assert.notEqual(cmd("--apply", p.preview).status, 0);
  await store(sessions, { ...data, "oc_extra:main": {} });
  assert.notEqual(cmd(...apply).status, 0);
  await store(sessions, data);
  const s = await x.start();
  assert.notEqual(cmd(...apply).status, 0);
  await s.stop();
  await unlink(sessions);
  await symlink(config, sessions);
  assert.notEqual(cmd(...apply).status, 0);
});

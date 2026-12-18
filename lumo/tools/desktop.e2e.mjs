import { test } from "node:test";
import assert from "node:assert/strict";
import { createConnection } from "node:net";
import { once } from "node:events";
import { join, resolve } from "node:path";
import {
  lstat,
  mkdir,
  writeFile,
  readFile,
  mkdtemp,
  rm,
  realpath,
} from "node:fs/promises";
import { DatabaseSync } from "node:sqlite";
import { fixture, post, binary } from "./fixture.mjs";
import { spawnSync, execFile, spawn } from "node:child_process";
import { promisify } from "node:util";
import { until } from "./tasks-client.mjs";
import { chromium } from "playwright";

async function local(db, command = "info") {
  const socket = createConnection(join(db, "desktop.sock"));
  socket.setTimeout(3000, () => socket.destroy(Error("desktop timeout")));
  await once(socket, "connect");
  socket.write(command + "\n");
  let reply = "";
  for await (const chunk of socket) reply += chunk;
  return JSON.parse(reply);
}
const desktop = process.env.LUMO_DESKTOP_PROBE;
async function probe(home, action, args = []) {
  const { stdout } = await promisify(execFile)(desktop, args, {
    env: { HOME: home, PATH: process.env.PATH, LUMO_PROBE: action },
    timeout: 30000,
  });
  assert.match(stdout, /desktop ready/);
  return stdout;
}
test(
  "desktop: WKWebView attaches without changing an existing server",
  { skip: !desktop },
  async (t) => {
    const { home, db, start } = await fixture(t, [
      "--desktop",
      "--disable-codex",
    ]);
    await start();
    const before = await local(db);
    assert.match(
      await probe(home, "windows", ["--connect", db]),
      /independent windows/,
    );
    assert.deepEqual(await local(db), before);
  },
);
test(
  "desktop: control panel and task view detect host exit without starting a replacement",
  { skip: !desktop },
  async (t) => {
    const { home, db, start } = await fixture(t, [
      "--desktop",
      "--demo-agent",
      "--disable-codex",
    ]);
    const server = await start();
    const p = spawn(desktop, ["--connect", db], {
      env: { HOME: home, PATH: process.env.PATH, LUMO_PROBE: "offline" },
      stdio: ["ignore", "pipe", "inherit"],
      timeout: 25000,
    });
    t.after(() => {
      if (p.exitCode === null && !p.signalCode) p.kill();
    });
    const exited = once(p, "close");
    let output = "";
    p.stdout.on("data", (chunk) => (output += chunk));
    assert.match(
      String(await Promise.race([once(p.stdout, "data"), exited])),
      /watching host/,
    );
    await server.stop();
    assert.equal((await exited)[0], 0);
    assert.match(output, /desktop ready/);
    await assert.rejects(local(db));
  },
);
test(
  "desktop: cold race, exit during dispatch, browser continuity and deliberate shutdown",
  { skip: !desktop },
  async (t) => {
    const home = await realpath(await mkdtemp("/tmp/lumo-mac-"));
    const db = join(home, "Library/Application Support/Lumo/Trial");
    t.after(async () => {
      const h = await local(db).catch(() => null);
      if (h?.managed) await local(db, "stop " + h.bootId);
      await until(() =>
        lstat(join(db, "desktop.sock")).then(
          () => false,
          (e) => e.code === "ENOENT",
        ),
      );
      await rm(home, { recursive: true, force: true });
    });
    const [sent] = await Promise.all([
      probe(home, "send"),
      probe(home, "attach"),
    ]);
    assert.match(sent, /desktop submitted/);
    const h = await local(db, "pair");
    assert.equal(h.mode, "demo");
    assert.equal(h.terminal, false);
    const base = "http://127.0.0.1:" + h.port + "/";
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const p = await browser.newPage();
    p.setDefaultTimeout(8000);
    await p.goto(base);
    await p.getByLabel("配对码").fill(h.code);
    await p.getByRole("button", { name: "连接主机" }).click();
    const board = () =>
      p.evaluate(
        async () => (await (await fetch("/api/v1/tasks")).json()).threads,
      );
    await p.getByLabel("任务内容").waitFor();
    const [a] = await board();
    assert.equal(a.runs[0].phase, "running");
    await p.getByText("模拟回复 · 桌面联测", { exact: true }).waitFor();
    assert.match(await probe(home, "resume"), /desktop restored/);
    const rows = await board();
    assert.equal(rows.length, 1);
    assert.equal(rows[0].runs.length, 1);
    assert.equal(rows[0].runs[0].id, a.runs[0].id);
    assert.equal(rows[0].runs[0].phase, "completed");
    assert.equal((await local(db)).bootId, h.bootId);
    assert.match(await probe(home, "panel"), /desktop stopped/);
    await until(() =>
      lstat(join(db, "desktop.sock")).then(
        () => false,
        (e) => e.code === "ENOENT",
      ),
    );
  },
);
test("desktop: opt-in local channel, independent one-use pairing, revocation and restart", async (t) => {
  const { start, db } = await fixture(t, ["--disable-codex", "--desktop"]);
  const s = await start();
  const info = await local(db);
  assert.equal(info.protocol, 1);
  assert.equal(info.port, s.port);
  assert.equal(info.managed, false);
  assert.equal(info.code, null);
  assert.equal((await lstat(join(db, "desktop.sock"))).mode & 0o077, 0);
  const browser = await s.pair();
  const [a, b] = await Promise.all([local(db, "pair"), local(db, "pair")]);
  assert.ok(a.code && b.code && a.code !== b.code);
  const origin = new URL(s.base).origin;
  const pair = (code) => post(s.base + "api/v1/pair", { code }, { origin });
  const sessions = [];
  for (const code of [a.code, b.code, browser]) {
    const r = await pair(code);
    assert.equal(r.status, 200);
    assert.equal((await pair(code)).status, 401);
    const cookie = r.headers.get("set-cookie").split(";")[0];
    const h = await (
      await fetch(s.base + "api/v1/hello", { headers: { cookie } })
    ).json();
    for (const key of ["serverId", "epoch", "bootId", "protocol"])
      assert.equal(h[key], info[key]);
    sessions.push(cookie);
  }
  assert.equal(new Set(sessions).size, 3);
  const unused = await local(db, "pair");
  s.p.stdin.write("revoke\n");
  await once(s.p.stdout, "data");
  assert.equal((await pair(unused.code)).status, 401);
  for (const cookie of sessions)
    assert.equal(
      (await fetch(s.base + "api/v1/hello", { headers: { cookie } })).status,
      401,
    );
  assert.equal((await local(db, "stop " + info.bootId)).accepted, false);
  await s.stop();
  await start();
  const newer = await local(db);
  assert.equal(newer.serverId, info.serverId);
  assert.notEqual(newer.bootId, info.bootId);
});
test("desktop: default service has no channel and a file in its place is preserved", async (t) => {
  const { db, opts, start } = await fixture(t, ["--disable-codex"]);
  const server = await start();
  const path = join(db, "desktop.sock");
  await assert.rejects(lstat(path), { code: "ENOENT" });
  await server.stop();
  await writeFile(path, "keep");
  const result = spawnSync(
    binary,
    ["--desktop", "--port", "0", "--data-dir", db],
    { ...opts, timeout: 3000 },
  );
  assert.equal(result.status, 1);
  assert.equal(await readFile(path, "utf8"), "keep");
});
test("desktop: unattended startup refuses a previous database without migrating it", async (t) => {
  const { db, opts, start } = await fixture(t, ["--disable-codex"]);
  const old = process.env.LUMO_REPLY_BINARY;
  if (old) {
    const s = await start(resolve(old));
    await s.stop();
  } else {
    await mkdir(db, { mode: 0o700 });
    const conn = new DatabaseSync(join(db, "lumo.sqlite3"));
    conn.exec("PRAGMA user_version=24");
    conn.close();
  }
  const result = spawnSync(
    binary,
    [
      "--desktop-managed",
      "--demo-agent",
      "--disable-codex",
      "--port",
      "0",
      "--data-dir",
      db,
    ],
    { ...opts, timeout: 3000 },
  );
  assert.equal(result.status, 1);
  assert.match(result.stderr.toString(), /自动升级/);
  const conn = new DatabaseSync(join(db, "lumo.sqlite3"), { readOnly: true });
  try {
    assert.equal(conn.prepare("pragma user_version").get().user_version, 24);
  } finally {
    conn.close();
  }
});
test("desktop: only managed trial service accepts an explicit stop for its own boot", async (t) => {
  const { db, start } = await fixture(t, [
    "--desktop-managed",
    "--demo-agent",
    "--disable-codex",
  ]);
  await mkdir(db, { mode: 0o700 });
  const s = await start();
  const h = await local(db);
  assert.equal(h.managed, true);
  assert.equal((await local(db, "stop wrong")).accepted, false);
  const exited = once(s.p, "exit");
  assert.equal((await local(db, "stop " + h.bootId)).accepted, true);
  assert.equal((await exited)[0], 0);
  await assert.rejects(lstat(join(db, "desktop.sock")), { code: "ENOENT" });
});

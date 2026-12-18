import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { createServer, connect } from "node:net";
import { mkdir, writeFile, readdir, readFile } from "node:fs/promises";

import { join } from "node:path";
import { chromium } from "playwright";

import { binary, fixture, post, login } from "./fixture.mjs";
test("only the issued origin can pair once, and only one writer owns a root or port", async (t) => {
  const { start, db, opts, home } = await fixture(t);
  const s = await start();
  const url = s.base + "api/v1/";
  for (const route of ["hello", "settings", "directories?path=/"])
    assert.equal((await fetch(url + route)).status, 401);
  const code = await s.pair();
  assert.equal((await post(url + "pair", { code })).status, 403);
  assert.equal(
    (await post(url + "pair", { code }, { origin: "http://127.0.0.1:1" }))
      .status,
    403,
  );
  const auth = await login(s);
  assert.equal(
    (await post(url + "pair", { code: auth.code }, { origin: auth.origin }))
      .status,
    401,
  );
  assert.equal(
    (
      await post(
        url + "commands",
        {},
        { cookie: auth.cookie, origin: auth.origin },
      )
    ).status,
    403,
  );
  for (const [root, port] of [
    [db, 0],
    [join(home, "other"), s.port],
  ]) {
    const result = spawnSync(
      binary,
      ["--data-dir", root, "--port", String(port)],
      { ...opts, timeout: 3000 },
    );
    assert.equal(result.status, 1);
  }
  s.p.stdin.write("revoke\n");
  await once(s.p.stdout, "data");
  assert.equal(
    (await fetch(url + "settings", { headers: auth.headers })).status,
    401,
  );
});
test("one concurrent save, idempotent receipt after forced restart, no Agent required", async (t) => {
  const { start, home } = await fixture(t);
  const s = await start();
  const { url, hello, headers } = await login(s);
  const { serverId, epoch, bootId } = hello;
  const paths = [home, join(home, "private")];
  const cmds = paths.map((path) => ({
    serverId,
    epoch,
    expectedVersion: "0",
    requestId: crypto.randomUUID(),
    path,
  }));
  const results = await Promise.all(
    cmds.map((c) => post(url + "commands", c, headers)),
  );
  assert.deepEqual(results.map((r) => r.status).sort(), [200, 409]);
  const winner = cmds[results.findIndex((r) => r.ok)];
  const saved = await results.find((r) => r.ok).json();
  assert.equal(saved.path, winner.path);
  assert.equal(saved.version, "1");
  await s.stop();
  const newer = await start();
  const next = await login(newer);
  assert.equal(next.hello.serverId, serverId);
  assert.equal(next.hello.epoch, epoch);
  assert.notEqual(next.hello.bootId, bootId);
  assert.equal(
    (
      await fetch(next.url + "settings", {
        headers: { cookie: headers.cookie },
      })
    ).status,
    401,
  );
  const read = (route) => fetch(next.url + route, { headers: next.headers });
  const query = new URLSearchParams({ serverId, epoch });
  assert.deepEqual(
    await (await read("receipts/" + winner.requestId + "?" + query)).json(),
    saved,
  );
  assert.equal(
    (
      await read(
        "receipts/" +
          winner.requestId +
          "?serverId=" +
          serverId +
          "&epoch=stale",
      )
    ).status,
    409,
  );
  assert.deepEqual(
    await (await post(next.url + "commands", winner, next.headers)).json(),
    saved,
  );
  assert.equal(
    (
      await post(
        next.url + "commands",
        { ...winner, epoch: "stale" },
        next.headers,
      )
    ).status,
    409,
  );
  assert.equal(
    (await post(next.url + "commands", { ...winner, path: "/" }, next.headers))
      .status,
    409,
  );
  const settings = await (await read("settings")).json();
  assert.deepEqual(settings.projects, [winner.path]);
  assert.equal(settings.codex, "missing");
});
test("Codex status is derived from isolated CLI results, including disabled and failed", async (t) => {
  const { home, start } = await fixture(t);
  const s = await start();
  const { url, headers } = await login(s);
  await mkdir(join(home, "bin"));
  // A present CLI with an unavailable interpreter is not an absent installation.
  await writeFile(join(home, "bin/codex"), "#!/missing/interpreter\n", {
    mode: 0o700,
  });
  assert.equal(
    (await (await fetch(url + "settings", { headers })).json()).codex,
    "unavailable",
  );
  for (const [script, status] of [
    ['echo "Not logged in" >&2;exit 1', "signedOut"],
    ["exit 2", "unavailable"],
    ["exit 0", "ready"],
  ]) {
    await writeFile(join(home, "bin/codex"), "#!/bin/sh\n" + script + "\n", {
      mode: 0o700,
    });
    assert.equal(
      (await (await fetch(url + "settings", { headers })).json()).codex,
      status,
    );
  }
});
test("embedded WebUI pairs over a forwarded port, browses the server and persists a project", async (t) => {
  const { start, home } = await fixture(t, ["--disable-codex"]);
  const project = "工作目录 1";
  await mkdir(join(home, project));
  const s = await start();
  // A raw TCP forward preserves browser Host and Origin, including a distinct local port.
  const forward = createServer((client) => {
    const remote = connect(s.port, "127.0.0.1");
    client.on("error", () => remote.destroy());
    remote.on("error", () => client.destroy());
    client.pipe(remote).pipe(client);
  });
  forward.listen(0, "127.0.0.1");
  await once(forward, "listening");
  t.after(() => forward.close());
  const port = forward.address().port;
  const url = "http://127.0.0.1:" + port + "/";
  assert.equal((await fetch(url)).status, 403);
  const code = await s.pair(port);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage();
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(url);
  await page.getByLabel("配对码").fill(code);
  await page.getByRole("button", { name: "连接主机" }).click();
  await page.getByText("已禁用").waitFor();
  await page.getByRole("button", { name: "浏览目录" }).click();
  await page.getByRole("button", { name: "↳ " + project }).click();
  await page.getByRole("button", { name: "添加项目" }).click();
  await page.getByRole("status").waitFor();
  await page.reload();
  await page.getByText(project, { exact: true }).waitFor();
  assert.equal(await page.evaluate(() => document.cookie), "");
  await page.getByRole("button", { name: "退出登录" }).click();
  await page.getByLabel("配对码").waitFor();
  assert.deepEqual(errors, []);
  await page.close();
  await s.stop();
  const newer = await start();
  const auth = await login(newer);
  const data = await (
    await fetch(auth.url + "settings", { headers: auth.headers })
  ).json();
  assert.deepEqual(data.projects, [join(home, project)]);
});
test("Vite proxy keeps the paired browser authority on a narrow screen", async (t) => {
  const { start, home } = await fixture(t, ["--disable-codex"]);
  const server = await start();
  const { createServer: createVite } = await import("vite");
  const vite = await createVite({
    root: "apps/web",
    server: { port: 0, proxy: { "/api": { target: server.base } } },
  });
  t.after(() => vite.close());
  await vite.listen();
  const port = vite.httpServer.address().port;
  const code = await server.pair(port);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(5000);
  const overflow = () =>
    page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  await page.goto("http://127.0.0.1:" + port + "/");
  await page.getByLabel("配对码").fill(code);
  assert.equal(await overflow(), 0);
  await page.getByRole("button", { name: "连接主机" }).click();
  await page.getByText("已禁用").waitFor();
  await page.getByLabel("绝对路径").fill(home);
  await page.getByRole("button", { name: "添加项目" }).click();
  await page.getByRole("status").waitFor();
  assert.equal(await overflow(), 0);
  await page.close();
});
test("bundle serves the exact current web build", async (t) => {
  const { start } = await fixture(t);
  const server = await start();
  const root = "apps/web/dist/";
  for (const file of await readdir(root, {
    recursive: true,
    withFileTypes: true,
  })) {
    if (!file.isFile()) continue;
    const path = join(file.parentPath, file.name);
    const relative = path.slice(root.length);
    const response = await fetch(server.base + relative);
    assert.equal(response.status, 200);
    assert.deepEqual(
      Buffer.from(await response.arrayBuffer()),
      await readFile(path),
    );
  }
});
test("two paired browsers share task state, recover a lost response and reconnect independently", async (t) => {
  const { start } = await fixture(t, ["--demo-agent", "--disable-codex"]);
  const s = await start();
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  async function open(url = s.base) {
    const p = await browser.newPage({ viewport: { width: 360, height: 780 } });
    p.setDefaultTimeout(7000);
    p.on("pageerror", (e) => t.diagnostic(e.message));
    const code = await s.pair(Number(new URL(url).port));
    await p.goto(url);
    await p.getByLabel("配对码").fill(code);
    await p.getByText("连接主机", { exact: true }).click();
    await p.getByText("已同步").waitFor();
    return p;
  }
  const sockets = new Set();
  let connected = true;
  const forward = createServer((client) => {
    if (!connected) {
      client.destroy();
      return;
    }
    const remote = connect(s.port, "127.0.0.1");
    sockets.add(client);
    client.on("close", () => {
      sockets.delete(client);
      remote.destroy();
    });
    client.on("error", () => remote.destroy());
    remote.on("error", () => client.destroy());
    client.pipe(remote).pipe(client);
  });
  forward.listen(0, "127.0.0.1");
  await once(forward, "listening");
  t.after(() => {
    for (const client of sockets) client.destroy();
    forward.close();
  });
  const a = await open(),
    b = await open("http://127.0.0.1:" + forward.address().port + "/");
  await a.getByText("新建对话").click();
  await b.getByLabel("任务内容").fill("本地草稿");
  let writes = 0,
    queries = 0;
  await a.route("**/api/v1/tasks**", async (route) => {
    if (route.request().method() === "POST" && ++writes === 1) {
      await route.fetch();
      return route.abort();
    }
    if (route.request().method() === "GET") queries++;
    return route.continue();
  });
  await a.getByLabel("任务内容").fill("第一条");
  await a.getByText("发送任务").click();
  await b.getByText("运行中", { exact: true }).waitFor();
  await b.getByText("停止任务").click();
  await a.getByText("已停止", { exact: true }).waitFor();
  assert.equal(writes, 1);
  assert.equal(queries, 1);
  assert.equal(await b.getByLabel("任务内容").inputValue(), "本地草稿");
  connected = false;
  for (const client of sockets) client.destroy();
  await b.getByText("正在连接…").waitFor();
  await a.getByLabel("任务内容").fill("第二条");
  await a.getByText("发送任务").click();
  await a.getByText("运行中", { exact: true }).waitFor();
  await a.close();
  connected = true;
  await b.getByText("模拟回复 · 第二条").waitFor();
  assert.equal(await b.locator("article").count(), 2);
  assert.equal(await b.getByLabel("任务内容").inputValue(), "本地草稿");
  assert.equal(
    await b.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
  s.p.stdin.write("revoke\n");
  await b.getByLabel("配对码").waitFor();
});
test("two browsers arbitrate queue edits and stop-and-send survives closing the sender", async (t) => {
  const { start } = await fixture(t, ["--demo-agent", "--disable-codex"]);
  const server = await start();
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const errors = [];
  const button = (page, name) =>
    page.getByRole("button", { name, exact: true });
  async function open() {
    const p = await browser.newPage({ viewport: { width: 360, height: 780 } });
    p.on("pageerror", (e) => errors.push(e.message));
    p.setDefaultTimeout(7000);
    await p.goto(server.base);
    await p.getByLabel("配对码").fill(await server.pair());
    await button(p, "连接主机").click();
    await p.getByText("已同步").waitFor();
    return p;
  }
  const a = await open(),
    b = await open();
  await button(a, "新建对话").click();
  await button(b, "暂停队列").click();
  for (const msg of ["B", "C", "X"]) {
    await a.getByLabel("任务内容").fill(msg);
    await button(a, "加入暂停队列").click();
    await b.locator("li").filter({ hasText: msg }).waitFor();
  }
  const row = (p, i) => p.locator("ol li").nth(i);
  await button(row(a, 2), "编辑").click();
  await a.getByLabel("编辑等待项").fill("X2");
  await button(row(b, 2), "移除").click();
  await a.getByText(/队列已变化/).waitFor();
  assert.ok(await button(a, "保存修改").isDisabled());
  await button(a, "取消编辑").click();
  await button(row(a, 1), "编辑").click();
  await a.getByLabel("编辑等待项").fill("测".repeat(3000));
  await button(a, "保存修改").click();
  await a.getByText(/8192/).waitFor();
  assert.equal((await a.getByLabel("编辑等待项").inputValue()).length, 3000);
  await a.getByLabel("编辑等待项").fill("C2");
  await button(a, "保存修改").click();
  await b.getByText("2. C2", { exact: true }).waitFor();
  await button(row(b, 1), "上移").click();
  await a.getByText("1. C2", { exact: true }).waitFor();
  await a.getByLabel("任务内容").fill("A");
  await button(a, "发送任务").click();
  await a.getByText("运行中", { exact: true }).waitFor();
  await a.getByLabel("任务内容").fill("D");
  const saved = a.waitForResponse(
    (r) => r.url().endsWith("/tasks") && r.request().method() === "POST",
  );
  await button(
    a.locator("form").filter({ has: a.getByLabel("任务内容") }),
    "停止当前轮并发送",
  ).click();
  assert.ok((await saved).ok());
  await a.close();
  await b.getByText("模拟回复 · D", { exact: true }).waitFor();
  await b.getByText("已停止", { exact: true }).waitFor();
  assert.equal(await b.locator("ol li").count(), 2);
  assert.equal(
    await b.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
  await button(b, "继续队列").click();
  await b.getByText("模拟回复 · C2", { exact: true }).waitFor();
  await b.getByText("模拟回复 · B", { exact: true }).waitFor();
  assert.equal(await b.locator("ol li").count(), 0);
  assert.deepEqual(errors, []);
});

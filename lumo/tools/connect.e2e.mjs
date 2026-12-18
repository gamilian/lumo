import { test } from "node:test";
import { createServer } from "node:https";
import { execFileSync, execFile } from "node:child_process";
import { promisify } from "node:util";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";
import { once } from "node:events";
import { join, resolve } from "node:path";
import {
  writeFile,
  mkdir,
  symlink,
  chmod,
  readFile,
  unlink,
} from "node:fs/promises";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { WebSocketServer } from "ws";
import { Frame, frame } from "./feishu-frame.mjs";
import { fixture, login, post } from "./fixture.mjs";
import { connect, stop, until } from "./tasks-client.mjs";
import { chromium } from "playwright";
async function platform(t, tls) {
  const server = tls ? createServer(tls) : null;
  if (server) {
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    t.after(() => server.close());
  }
  const w = new WebSocketServer(
    server ? { server } : { host: "127.0.0.1", port: 0 },
  );
  if (!server) await once(w, "listening");
  t.after(() => {
    for (const s of w.clients) s.terminate();
    w.close();
  });
  const sockets = [],
    acks = [],
    responses = [];
  w.on("connection", (s) => {
    sockets.push(s);
    s.on("message", (b) => {
      const f = Frame.decode(b);
      if (f.method === 1) {
        const result = JSON.parse(Buffer.from(f.payload).toString());
        acks.push(result.code);
        responses.push(
          result.data ? JSON.parse(Buffer.from(result.data, "base64")) : null,
        );
      } else
        s.send(
          Frame.encode({
            ...f,
            headers: [{ key: "type", value: "pong" }],
            payload: new Uint8Array(),
          }).finish(),
        );
    });
  });
  const appId = "cli_" + crypto.randomUUID().replaceAll("-", "").slice(0, 16),
    tenant = "tenant_demo",
    bot = "ou_test";
  let seq = 1;
  function send(id, text = "hello", overrides = {}, adjust = () => {}) {
    const msg = {
      schema: "2.0",
      header: {
        app_id: appId,
        tenant_key: tenant,
        event_type: "im.message.receive_v1",
        event_id: crypto.randomUUID(),
        ...overrides,
      },
      event: {
        sender: {
          sender_type: "user",
          sender_id: { open_id: "ou_a" },
          tenant_key: tenant,
        },
        message: {
          message_id: id,
          chat_id: "oc_mine",
          chat_type: "p2p",
          message_type: "text",
          content: JSON.stringify({ text }),
          create_time: String(1700000000000),
        },
      },
    };
    adjust(msg);
    sockets.at(-1).send(frame(msg, seq++));
  }
  return {
    sockets,
    responses,
    acks,
    w,
    send,
    config: { appId, tenant, bot },
    port: w.address().port,
  };
}
async function host(t, p, entry, extra = []) {
  const args = ["--disable-codex", ...extra];
  const x = await fixture(t, args);
  const dir = join(x.home, "component");
  await mkdir(dir);
  const path = join(x.home, "credential");
  await symlink(entry?.node ?? process.execPath, join(dir, "node"));
  if (entry) await writeFile(join(dir, "connect.mjs"), entry.script);
  else
    await symlink(
      resolve("apps/feishu/test/connect.mjs"),
      join(dir, "connect.mjs"),
    );
  const secret = "synthetic-" + p.port;
  const put = async (appId = p.config.appId) =>
    writeFile(path, JSON.stringify({ appId, appSecret: secret }), {
      mode: 0o600,
    });
  await put();
  args.push("--feishu-component", dir, "--feishu-credential", path);
  async function start(binary) {
    const s = await x.start(binary);
    const a = await login(s);
    const { serverId, epoch, bootId } = a.hello;
    const url = a.url + "feishu-connection";
    const state = async () => {
      const res = await fetch(url, { headers: a.headers });
      assert.equal(res.status, 200);
      const raw = await res.text();
      assert.ok(!raw.includes(secret));
      return JSON.parse(raw);
    };
    const command = (v, operation, config = p.config) => ({
      serverId,
      epoch,
      bootId,
      requestId: crypto.randomUUID(),
      version: v.version,
      operation,
      ...config,
      confirmed: operation === "start",
    });
    const request = async (cmd, status = 200) => {
      const res = await post(url, cmd, a.headers);
      const result = await res.json();
      assert.equal(res.status, status, JSON.stringify(result));
      return result;
    };
    const act = async (op) => request(command(await state(), op));
    const wait = (phase) =>
      until(async () => {
        const v = await state();
        return v.state === phase && v;
      });
    return { s, a, state, url, command, request, act, wait };
  }
  return { args, x, start, path, put, secret, dir };
}
const liveArgs = ["--demo-agent", "--feishu-review"];
async function reviewClient(c) {
  const board = await connect(c.s);
  const inbox = () => board.read("feishu-inbox");
  const url = c.a.url + "feishu-inbox";
  function command(page, index = 0, decision = "enqueue") {
    const { serverId, epoch, bootId, connectionVersion } = page;
    const { id, threadId, version, boundary, queueVersion } = page.items[index];
    return {
      serverId,
      epoch,
      bootId,
      connectionVersion,
      id,
      threadId,
      version,
      boundary,
      queueVersion,
      decision,
      requestId: crypto.randomUUID(),
    };
  }
  async function submit(cmd, status = 200) {
    const res = await post(url, cmd, c.a.headers);
    const result = await res.json();
    assert.equal(res.status, status, JSON.stringify(result));
    return result;
  }
  return { board, inbox, command, submit, url };
}
test(
  "live inbox: v22 observations and later observation-only deliveries never acquire admission rights",
  { skip: !process.env.LUMO_CONNECT_BINARY },
  async (t) => {
    const p = await platform(t),
      h = await host(t, p);
    const old = await h.start(resolve(process.env.LUMO_CONNECT_BINARY));
    await old.act("save");
    await old.act("start");
    await old.wait("connected");
    p.send("old");
    await until(() => p.acks.length === 1);
    await old.act("stop");
    await old.s.stop();
    const observe = await h.start();
    await observe.act("start");
    await observe.wait("connected");
    p.send("only");
    await until(() => p.acks.length === 2);
    await observe.act("stop");
    await observe.s.stop();
    h.args.push(...liveArgs);
    const c = await h.start(),
      { inbox } = await reviewClient(c);
    assert.equal((await c.state()).total, 2);
    assert.equal((await inbox()).pending, 0);
    await c.act("start");
    await c.wait("connected");
    p.send("old");
    p.send("only");
    p.send("fresh");
    await until(() => p.acks.length === 5);
    assert.equal((await c.state()).duplicates, 2);
    assert.deepEqual(
      (await inbox()).items.map((i) => i.messageId),
      ["fresh"],
    );
    await c.act("stop");
  },
);
test("live inbox: stop, configuration replacement and restart fence stale confirmations without deleting pending input", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, liveArgs),
    c = await h.start();
  const { board, inbox, command, submit } = await reviewClient(c);
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  p.send("first");
  p.send("second");
  await until(() => p.acks.length === 2);
  const page = await inbox(),
    cmd = command(page);
  await c.act("stop");
  assert.equal((await inbox()).active, false);
  await submit(cmd, 409);
  await submit(command(await inbox()), 409);
  await c.request(
    c.command(await c.state(), "save", { ...p.config, bot: "ou_other" }),
  );
  assert.equal((await inbox()).pending, 0);
  await submit(
    {
      ...cmd,
      decision: "cancel",
      connectionVersion: (await inbox()).connectionVersion,
    },
    409,
  );
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  await submit(cmd, 409);
  assert.equal((await board.board()).threads.length, 0);
  const fresh = await inbox();
  assert.equal(fresh.items[0].id, cmd.id);
  const cancel = command(fresh, 0, "cancel");
  const result = await submit(cancel);
  assert.equal(result.enqueued, false);
  assert.equal(result.threadId, null);
  const waiting = command(await inbox());
  await c.act("stop");
  await c.s.stop();
  const next = await h.start(),
    after = await reviewClient(next);
  assert.deepEqual(await after.submit(cancel), result);
  assert.equal((await after.inbox()).pending, 1);
  await next.act("start");
  await next.wait("connected");
  await after.submit(
    { ...waiting, connectionVersion: (await after.inbox()).connectionVersion },
    409,
  );
  assert.equal((await after.board.board()).threads.length, 0);
  await next.act("stop");
});
test("live inbox: a failed receipt rolls back the Scratch and queue, closed and reused commands stay fenced", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, liveArgs),
    c = await h.start(),
    { board, inbox, submit, command } = await reviewClient(c);
  const saved = await c.act("save");
  await c.act("start");
  await c.wait("connected");
  p.send("one");
  await until(() => p.acks.length);
  const page = await inbox(),
    cmd = command(page);
  const { serverId, epoch, bootId } = cmd;
  const closed = command(page);
  const close = async (requestId) =>
    (
      await post(
        c.a.url + "requests/close",
        { serverId, epoch, bootId, requestId },
        c.a.headers,
      )
    ).json();
  assert.equal((await close(closed.requestId)).closed, true);
  assert.equal((await submit(closed, 409)).code, "closed");
  assert.equal(
    (await submit({ ...cmd, requestId: saved.requestId }, 409)).code,
    "reused",
  );
  await submit({ ...cmd, connectionVersion: undefined }, 400);
  await submit({ ...cmd, actor: "ou_other" }, 400);
  const db = new DatabaseSync(join(h.x.db, "lumo.sqlite3"));
  t.after(() => db.close());
  db.exec(
    "CREATE TRIGGER fail_admission BEFORE UPDATE OF receipt ON feishu_pending BEGIN SELECT RAISE(ABORT,'fail'); END",
  );
  await submit(cmd, 503);
  assert.equal((await board.board()).threads.length, 0);
  assert.equal(
    db.prepare("SELECT thread_id FROM feishu_scopes").get().thread_id,
    null,
  );
  assert.equal((await inbox()).pending, 1);
  db.exec("DROP TRIGGER fail_admission");
  const accepted = await submit(cmd);
  assert.deepEqual(await submit(cmd), accepted);
  assert.equal(
    (await submit({ ...cmd, decision: "cancel" }, 409)).code,
    "reused",
  );
  assert.equal((await close(cmd.requestId)).closed, false);
  assert.equal((await board.board()).threads.length, 1);
  assert.equal((await inbox()).pending, 0);
  await c.act("stop");
});
test("live inbox: a lost response and running process crash never create a second dispatch", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, liveArgs),
    c = await h.start(),
    a = await reviewClient(c);
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  p.send("running");
  await until(() => p.acks.length);
  const cmd = a.command(await a.inbox());
  const response = await post(a.url, cmd, c.a.headers);
  assert.equal(response.status, 200);
  await response.body.cancel();
  await until(
    async () => (await a.board.thread()).runs.at(-1)?.phase === "running",
  );
  await c.s.stop();
  await until(() => !p.w.clients.size);
  const next = await h.start(),
    b = await reviewClient(next);
  const { serverId, epoch, requestId } = cmd;
  const receipt = await b.board.read(
    "feishu-inbox/" +
      requestId +
      "?" +
      new URLSearchParams({ serverId, epoch }),
  );
  assert.equal(receipt.id, cmd.id);
  assert.deepEqual(await b.submit(cmd), receipt);
  const original = await b.board.thread();
  assert.equal(original.runs.length, 1);
  assert.equal(original.runs[0].phase, "unknown");
  assert.equal(original.queue.items.length, 0);
  await next.act("start");
  await next.wait("connected");
  p.send("running");
  await until(() => p.acks.length === 2);
  assert.equal((await b.inbox()).pending, 0);
  assert.deepEqual(await b.board.thread(), original);
  await next.act("stop");
});
test("live inbox: a stop invalidates old decisions and renewed consent respects a paused queue", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, liveArgs),
    c = await h.start(),
    { board, inbox, command, submit } = await reviewClient(c);
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  p.send("a", "initial");
  p.send("b", "after stop");
  await until(() => p.acks.length === 2);
  await submit(command(await inbox()));
  const running = await until(async () => {
    const v = await board.thread();
    return v.runs.at(-1)?.phase === "running" && v;
  });
  const old = command(await inbox());
  await board.issue(board.command(stop(running)));
  await until(
    async () => (await board.thread()).runs.at(-1).phase === "stopped",
  );
  await submit(old, 409);
  const stopped = await board.thread();
  if (!stopped.queue.paused)
    await board.issue(
      board.command({
        kind: "control",
        threadId: stopped.id,
        boundary: stopped.boundary,
        operation: { kind: "pause", queueVersion: stopped.queue.version },
      }),
    );
  const fresh = await inbox();
  assert.ok(fresh.items[0].paused);
  assert.notEqual(old.boundary, fresh.items[0].boundary);
  const accepted = await submit(command(fresh));
  const state = await board.thread();
  assert.ok(state.queue.paused);
  assert.equal(state.runs.length, 1);
  assert.equal(state.queue.items[0].id, accepted.requestId);
  assert.equal(state.queue.items[0].prompt, "after stop");
  await c.act("stop");
});
test("live inbox: settlement survives receipt and cancellation until explicit admission", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, liveArgs),
    c = await h.start(),
    { board, inbox, command, submit } = await reviewClient(c);
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  p.send("a", "one");
  await until(() => p.acks.length === 1);
  const first = await submit(command(await inbox()));
  const thread = async () =>
    (await board.read("tasks?settlement=true&library=true")).threads[0];
  const v = await until(async () => {
    const cur = await thread();
    return (
      cur.runs.at(-1)?.phase === "completed" && !cur.settlement.blocked && cur
    );
  });
  await board.issue(
    board.command({
      kind: "control",
      threadId: v.id,
      boundary: v.boundary,
      operation: {
        kind: "settle",
        version: v.version,
        queueVersion: v.queue.version,
        revision: v.settlement.revision,
      },
    }),
  );
  await board.issue(
    board.command({
      kind: "control",
      threadId: v.id,
      boundary: v.boundary,
      operation: {
        kind: "organize",
        revision: v.library.revision,
        field: "archive",
        value: "yes",
      },
    }),
  );
  const done = (await thread()).settlement;
  assert.ok(done.settledAt);
  p.send("a", "one");
  p.send("b", "cancel");
  p.send("c", "resume");
  await until(() => p.acks.length === 4);
  await submit(command(await inbox(), 0, "cancel"));
  assert.deepEqual((await thread()).settlement, done);
  assert.equal((await thread()).library.archived, true);
  const next = await submit(command(await inbox()));
  assert.equal(next.threadId, first.threadId);
  assert.equal((await thread()).settlement.settledAt, null);
  assert.equal((await thread()).library.archived, false);
  await c.act("stop");
});
test(
  "live inbox: narrow workbench recovers one lost admission, preserves a draft and cancels while disconnected",
  { skip: !process.env.LUMO_FEISHU_BROWSER },
  async (t) => {
    const p = await platform(t),
      h = await host(t, p, undefined, liveArgs),
      c = await h.start(),
      { board, inbox } = await reviewClient(c);
    const work = await board.create();
    await c.act("save");
    await c.act("start");
    await c.wait("connected");
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const page = await browser.newPage({
      viewport: { width: 360, height: 740 },
    });
    page.setDefaultTimeout(9000);
    await page.goto(c.s.base);
    await page.getByLabel("配对码").fill(await c.s.pair());
    await page.getByText("连接主机", { exact: true }).click();
    await page.getByLabel("任务内容").fill("本地草稿");
    const summary = page.getByText(/飞书长连接收件 · 待核对/);
    await summary.click();
    p.send("narrow", "来自飞书");
    p.send("later", "取消这一条");
    const row = (id) =>
      page.getByRole("region", { name: "收件 " + id, exact: true });
    const click = (name) => page.getByText(name, { exact: true }).click();
    await row("narrow").getByText("核对入队").click();
    assert.equal(await page.getByText(/个人单聊关联 ·/).count(), 0);
    let writes = 0;
    await page.route("**/api/v1/feishu-inbox", async (route) => {
      if (route.request().method() !== "POST") return route.continue();
      writes++;
      assert.ok((await route.fetch()).ok());
      await route.abort();
    });
    await click("确认原文入队");
    await page.getByText(/未能连接主机/).waitFor();
    await page.unroute("**/api/v1/feishu-inbox");
    await page.reload();
    await summary.click();
    await click("查询收件回执");
    await click("定位接收对话");
    await page.getByText("模拟回复 · 来自飞书", { exact: true }).waitFor();
    await page.getByText(/飞书长连接 · 范围/).waitFor();
    await page.locator("#thread").selectOption(work.threadId);
    assert.equal(await page.getByLabel("任务内容").inputValue(), "本地草稿");
    assert.equal(writes, 1);
    await c.act("stop");
    await page.getByText(/连接未就绪/).waitFor();
    assert.ok(await row("later").getByText("核对入队").isDisabled());
    await row("later").getByText("取消收件").click();
    await click("确认取消本条");
    await page.getByText(/已取消收件/).waitFor();
    assert.equal((await inbox()).pending, 0);
    assert.equal(
      await page.evaluate(
        () => document.documentElement.scrollWidth - innerWidth,
      ),
      0,
    );
  },
);
test(
  "live inbox: WKWebView and Chromium confirm two authors in the same topic",
  { skip: !process.env.LUMO_DESKTOP_PROBE || !process.env.LUMO_FEISHU_BROWSER },
  async (t) => {
    const p = await platform(t),
      h = await host(t, p, undefined, [...liveArgs, "--desktop"]),
      c = await h.start(),
      { board, inbox } = await reviewClient(c);
    await c.act("save");
    await c.act("start");
    await c.wait("connected");
    for (const [id, author] of [
      ["om_c", "ou_a"],
      ["om_d", "ou_b"],
    ])
      p.send(id, "@_user_1 " + author, {}, ({ event }) => {
        event.sender.sender_id.open_id = author;
        Object.assign(event.message, {
          chat_type: "group",
          chat_id: "oc_team",
          thread_id: "omt_shared",
          mentions: [{ id: { open_id: p.config.bot }, key: "@_user_1" }],
        });
      });
    await until(() => p.acks.length === 2);
    const { stdout } = await promisify(execFile)(
      process.env.LUMO_DESKTOP_PROBE,
      ["--connect", h.x.db],
      {
        env: {
          HOME: h.x.home,
          PATH: process.env.PATH,
          LUMO_PROBE: "live-inbox",
        },
        timeout: 25000,
      },
    );
    assert.match(stdout, /desktop topic received/);
    assert.match(stdout, /desktop ready/);
    const after = await inbox();
    assert.equal(after.pending, 1);
    const thread = after.items[0].threadId;
    assert.ok(thread);
    assert.equal(after.items[0].actor, "ou_b");
    await until(
      async () => (await board.thread()).runs.at(-1)?.phase === "completed",
    );
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(c.s.base);
    await page.getByLabel("配对码").fill(await c.s.pair());
    await page.getByText("连接主机", { exact: true }).click();
    await page.getByText(/飞书长连接收件 · 待核对/).click();
    const row = page.getByRole("region", { name: "收件 om_d" });
    await row.getByText(new RegExp(thread)).waitFor();
    await row.getByText("核对入队").click();
    await row.getByText("确认原文入队").click();
    await page.getByText(/已确认入队/).waitFor();
    await page.getByText("模拟回复 · ou_b", { exact: true }).waitFor();
    const rows = (await board.board()).threads;
    assert.equal(rows.length, 1);
    assert.equal(rows[0].id, thread);
    assert.deepEqual(
      rows[0].runs.map((r) => r.prompt),
      ["ou_a", "ou_b"],
    );
    assert.equal((await inbox()).pending, 0);
    await c.act("stop");
  },
);
test("cards: a text-only start cannot enable shared controls", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, [
      ...liveArgs,
      "--feishu-reply",
      "--feishu-cards",
    ]),
    c = await h.start();
  assert.ok(c.a.hello.capabilities.includes("feishu.cards"));
  await c.act("save");
  await c.request(
    { ...c.command(await c.state(), "startReply"), confirmed: true },
    400,
  );
  assert.equal(p.sockets.length, 0);
});
test("reply: starting a reply-enabled connection requires an aware administrator", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, [...liveArgs, "--feishu-reply"]),
    c = await h.start();
  assert.ok(c.a.hello.capabilities.includes("feishu.reply"));
  await c.act("save");
  await c.request(c.command(await c.state(), "start"), 400);
  assert.equal(p.sockets.length, 0);
});
test("live inbox: a pending handshake cannot authorize admission", async (t) => {
  const p = await platform(t),
    h = await host(t, p, { script: "setInterval(()=>{},1000)" }, liveArgs),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connecting");
  const { inbox } = await reviewClient(c);
  assert.equal((await inbox()).active, false);
  await c.act("stop");
});
test("live inbox: observation alone gives no right to enqueue", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, ["--demo-agent"]),
    c = await h.start();
  assert.ok(!c.a.hello.capabilities.includes("feishu.review"));
  assert.equal(
    (await fetch(c.a.url + "feishu-inbox", { headers: c.a.headers })).status,
    403,
  );
});
test("live inbox: isolate members, share topics, bind DM owner and serialize first admission", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, liveArgs),
    c = await h.start();
  assert.ok(c.a.hello.capabilities.includes("feishu.review"));
  const { board, inbox, submit, command, url } = await reviewClient(c);
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  const group = (id, actor, topic) =>
    p.send(id, "@_user_1 " + id, {}, (e) => {
      e.event.sender.sender_id.open_id = actor;
      Object.assign(e.event.message, {
        chat_id: "oc_team",
        chat_type: "group",
        thread_id: topic,
        mentions: [{ key: "@_user_1", id: { open_id: p.config.bot } }],
      });
    });
  p.send("a");
  p.send("a");
  p.send("b");
  p.send(
    "wrong",
    "someone else",
    {},
    (e) => (e.event.sender.sender_id.open_id = "ou_b"),
  );
  group("m1", "ou_a");
  group("m2", "ou_b");
  group("t1", "ou_a", "omt_1");
  group("t2", "ou_b", "omt_1");
  group("t3", "ou_a", "omt_2");
  await until(() => p.acks.length === 9);
  assert.equal(p.acks.filter((x) => x === 500).length, 1);
  const page = await inbox();
  assert.equal(page.pending, 7);
  assert.equal(new Set(page.items.map((i) => i.scope)).size, 5);
  assert.equal((await board.board()).threads.length, 0);
  assert.deepEqual(
    page.items.filter((i) => i.blocked).map((i) => i.messageId),
    ["b", "t2"],
  );
  await submit(command(page, 1), 409);
  const first = command(page);
  const other = await login(c.s);
  const race = await Promise.all(
    [c.a, other].map((a) =>
      post(url, { ...first, requestId: crypto.randomUUID() }, a.headers),
    ),
  );
  assert.deepEqual(race.map((r) => r.status).sort(), [200, 409]);
  const win = await race.find((r) => r.ok).json();
  assert.ok(win.threadId);
  const next = await inbox();
  assert.equal(next.items[0].threadId, win.threadId);
  await submit(command(next, 0, "cancel"));
  const topic = await submit(command(page, 4));
  const later = (await inbox()).items.find((i) => i.messageId === "t2");
  assert.equal(later.threadId, topic.threadId);
  assert.equal(later.blocked, false);
  assert.notEqual(win.threadId, topic.threadId);
  const rows = (await board.read("tasks?live=true")).threads;
  assert.equal(rows.length, 2);
  assert.equal(
    rows.find((r) => r.id === win.threadId).liveScope,
    page.items[0].scope,
  );
  assert.ok(rows.every((r) => !r.replayScope));
  await c.act("stop");
});
test("connection: no session, missing confirmation, stale write, closed request and invalid config", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  assert.equal((await fetch(c.url)).status, 401);
  const current = await c.state(),
    cmd = c.command(current, "save");
  assert.equal(
    (await post(c.url, cmd, { cookie: c.a.cookie, origin: c.a.origin })).status,
    403,
  );
  await c.request({ ...cmd, appId: "cli_wrong" }, 400);
  await c.request({ ...cmd, secret: "must not be accepted" }, 400);
  await c.request({ ...cmd, tenant: "" }, 400);
  await c.request({ ...cmd, bootId: crypto.randomUUID() }, 409);
  const v = await c.request(cmd);
  assert.deepEqual(await c.request(cmd), v);
  await c.request({ ...cmd, requestId: crypto.randomUUID() }, 409);
  assert.equal(
    (await c.request({ ...cmd, bot: "ou_other" }, 409)).code,
    "reused",
  );
  const observed = await c.state();
  const start = c.command(observed, "start");
  const { serverId, epoch, bootId, requestId } = start;
  assert.equal(
    (
      await post(
        c.a.url + "requests/close",
        { serverId, epoch, bootId, requestId },
        c.a.headers,
      )
    ).status,
    200,
  );
  assert.equal((await c.request(start, 409)).code, "closed");
  assert.ok(c.a.hello.capabilities.includes("requests.close"));
  await c.s.stop();
  const restored = await h.start();
  assert.equal((await restored.request(start, 409)).code, "closed");
  assert.equal(p.sockets.length, 0);
});
test("connection: storage failure, no early success, manual recovery, ignored events and tenant mismatch", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  const sql = new DatabaseSync(join(h.x.db, "lumo.sqlite3"));
  t.after(() => sql.close());
  sql.exec(
    "CREATE TRIGGER broken BEFORE INSERT ON feishu_received BEGIN SELECT RAISE(ABORT,'offline'); END;",
  );
  p.send("lost");
  assert.equal((await c.wait("failed")).issue, "storage");
  assert.equal(p.acks.length, 0);
  assert.equal(
    sql.prepare("SELECT generation FROM feishu_connection").get().generation,
    null,
  );
  sql.exec("DROP TRIGGER broken");
  await c.act("start");
  await c.wait("connected");
  p.send("lost");
  p.send("ignore", "/link");
  p.send("other", "no", { tenant_key: "wrong" });
  await until(() => p.acks.length === 3);
  assert.deepEqual(p.acks.sort(), [200, 200, 500]);
  const view = await c.state();
  assert.equal(view.total, 1);
  assert.equal(view.ignored, 1);
  assert.equal(view.recent[0].messageId, "lost");
  await c.act("stop");
  const closed = await c.state();
  assert.equal(closed.state, "stopped");
  assert.equal(
    sql.prepare("select generation from feishu_connection").get().generation,
    null,
  );
  for (const f of ["lumo.sqlite3", "lumo.sqlite3-wal"])
    assert.ok(!(await readFile(join(h.x.db, f))).includes(h.secret));
});
test("connection: a full receipt window rejects excess frames until durable writes resume", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  const db = new DatabaseSync(join(h.x.db, "lumo.sqlite3"));
  t.after(() => db.close());
  db.exec("BEGIN IMMEDIATE");
  try {
    for (let i = 0; i < 33; i++) p.send("burst" + i);
    await until(() => p.acks.length);
    assert.deepEqual(p.acks, [500]);
    assert.equal(
      db.prepare("SELECT count(*) AS n FROM feishu_received").get().n,
      0,
    );
  } finally {
    db.exec("ROLLBACK");
  }
  await until(() => p.acks.length === 33);
  assert.equal(p.acks.filter((n) => n === 200).length, 32);
  assert.equal((await c.state()).total, 32);
  const records = new Set(
    db
      .prepare("SELECT message_id FROM feishu_received")
      .all()
      .map((r) => r.message_id),
  );
  for (let i = 0; i < 33; i++)
    if (!records.has("burst" + i)) p.send("burst" + i);
  await until(() => p.acks.length === 34);
  assert.equal(p.acks.at(-1), 200);
  assert.equal((await c.state()).total, 33);
  await c.act("stop");
});
test("connection: heartbeat timeout releases the application for a repaired component", async (t) => {
  const p = await platform(t),
    h = await host(t, p, {
      script: `import { createInterface } from 'node:readline';createInterface({ input:process.stdin }).once('line',()=>console.log(JSON.stringify({kind:'ready'})));setInterval(()=>{},1000);`,
    }),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  await delay(10000);
  assert.equal((await c.wait("failed")).issue, "timeout");
  await writeFile(
    join(h.dir, "connect.mjs"),
    "import " +
      JSON.stringify(
        pathToFileURL(resolve("apps/feishu/test/connect.mjs")).href,
      ),
  );
  await c.act("start");
  await c.wait("connected");
  assert.equal(p.sockets.length, 1);
  await c.act("stop");
});
test("connection: stop while waiting for readiness, delayed commands cannot restart the worker", async (t) => {
  const p = await platform(t);
  const h = await host(t, p, { script: "setInterval(()=>{},1000)" });
  const c = await h.start();
  await c.act("save");
  const start = c.command(await c.state(), "start");
  const receipt = await c.request(start);
  await c.wait("connecting");
  await c.act("stop");
  assert.deepEqual(await c.request(start), receipt);
  assert.equal((await c.state()).state, "stopped");
  assert.equal(p.sockets.length, 0);
});
test(
  "connection: narrow settings, preserve draft, repair and query after lost start response",
  { skip: !process.env.LUMO_FEISHU_BROWSER },
  async (t) => {
    const p = await platform(t),
      h = await host(t, p),
      c = await h.start();
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const page = await browser.newPage({
      viewport: { width: 360, height: 760 },
    });
    page.setDefaultTimeout(7500);
    await page.goto(c.s.base);
    await page.getByLabel("配对码").fill(await c.s.pair());
    await page.getByText("连接主机", { exact: true }).click();
    const panel = page.getByRole("region", { name: "飞书长连接" });
    const button = (name) => panel.getByRole("button", { name, exact: true });
    await button("编辑飞书配置").click();
    await panel.getByLabel("租户标识").fill("draft");
    await c.act("save");
    await button("刷新连接").click();
    await panel.getByText(/另一窗口已修改/).waitFor();
    assert.ok(await button("保存飞书配置").isDisabled());
    assert.equal(await panel.getByLabel("租户标识").inputValue(), "draft");
    await button("退出编辑").click();
    await button("编辑飞书配置").click();
    await panel.getByLabel("机器人 Open ID").fill(p.config.bot);
    await button("保存飞书配置").click();
    await panel.getByText(/配置已保存/).waitFor();
    assert.ok(await button("启动长连接").isDisabled());
    await chmod(h.path, 0o644);
    await panel.getByRole("checkbox").check();
    await button("启动长连接").click();
    await panel.getByText(/请在主机检查凭据/).waitFor();
    await chmod(h.path, 0o600);
    let starts = 0;
    await page.route("**/api/v1/feishu-connection", async (r) => {
      if (r.request().method() !== "POST") return r.continue();
      starts++;
      assert.ok((await r.fetch()).ok());
      await r.abort();
    });
    await panel.getByRole("checkbox").check();
    await button("启动长连接").click();
    await panel.getByText(/启动请求已受理/).waitFor();
    await panel.getByText(/长连接已建立/).waitFor();
    await page.unroute("**/api/v1/feishu-connection");
    p.send("browser", "只收件，不执行");
    await until(() => p.acks.length);
    await button("刷新连接").click();
    await panel.getByText(/最近收件/).click();
    await panel.getByText("只收件，不执行", { exact: true }).waitFor();
    assert.equal(starts, 1);
    assert.equal(p.sockets.length, 1);
    assert.equal(
      await page.evaluate(
        () => document.documentElement.scrollWidth - innerWidth,
      ),
      0,
    );
    await button("停用长连接").click();
    await panel.getByText(/已停用/).waitFor();
    assert.ok(!(await page.content()).includes(h.secret));
  },
);
test("reply: review alone has no delivery capability or endpoint", async (t) => {
  const p = await platform(t),
    h = await host(t, p, undefined, liveArgs),
    c = await h.start();
  assert.ok(!c.a.hello.capabilities.includes("feishu.reply"));
  assert.equal(
    (await fetch(c.a.url + "feishu-replies", { headers: c.a.headers })).status,
    403,
  );
});
async function secureHost(t, extra = [], mock = "") {
  const tmp = await fixture(t);
  const name = "local-connection-test.feishu.cn";
  const keyFile = join(tmp.home, "key.pem"),
    certFile = join(tmp.home, "cert.pem");
  execFileSync(
    "openssl",
    [
      "req",
      "-x509",
      "-newkey",
      "rsa:2048",
      "-nodes",
      "-keyout",
      keyFile,
      "-out",
      certFile,
      "-days",
      "1",
      "-subj",
      "/CN=" + name,
      "-addext",
      "subjectAltName=DNS:" + name,
    ],
    { stdio: "ignore" },
  );
  const p = await platform(t, {
    key: await readFile(keyFile),
    cert: await readFile(certFile),
  });
  const pkg = process.env.LUMO_FEISHU_PACKAGE;
  const path = pkg
    ? resolve(pkg, "connect.mjs")
    : resolve("apps/feishu/src/connect.ts");
  // An isolated test entry supplies simulated discovery responses and local-only DNS.
  // No trust store, DNS settings, endpoint or environment changes outside this child.
  const script = `import dns from 'node:dns';import tls from 'node:tls';import fs from 'node:fs';
 tls.setDefaultCACertificates([fs.readFileSync(${JSON.stringify(certFile)},'utf8')]);
 dns.lookup=(host,options,cb)=>{if(host!=='${name}')throw Error('offline');if(options.all)cb(null,[{address:'127.0.0.1',family:4}]);else cb(null,'127.0.0.1',4)};
 globalThis.fetch=async(url,o)=>{
 if(o.redirect!=='error'||!o.signal)throw Error('http');const data=JSON.parse(o.body??'{}');
 const reply=x=>Response.json({code:0,...x});
 if(url==='https://open.feishu.cn/open-apis/auth/v3/tenant_access_token/internal'&&data.app_id==='${p.config.appId}'&&data.app_secret==='synthetic-${p.port}')return reply({tenant_access_token:'fake'});
 if(url==='https://open.feishu.cn/open-apis/bot/v3/info'&&o.headers.Authorization==='Bearer fake')return reply({bot:{open_id:'ou_test'}});
 if(url==='https://open.feishu.cn/callback/ws/endpoint'&&data.AppID==='${p.config.appId}'&&data.AppSecret==='synthetic-${p.port}')return reply({data:{URL:'wss://${name}:${p.port}/?x=1&service_id=1&device_id=test',ClientConfig:{PingInterval:30,ReconnectCount:2,ReconnectInterval:1,ReconnectNonce:0}}});
 ${mock}
 throw Error('wrong request')};await import(${JSON.stringify(pathToFileURL(path).href)});`;
  const h = await host(
    t,
    p,
    { node: pkg ? resolve(pkg, "node") : process.execPath, script },
    extra,
  );
  return { p, h };
}
test("connection: production discovery and WSS with a local certificate, reject a mismatched bot before connecting", async (t) => {
  const { p, h } = await secureHost(t),
    c = await h.start();
  const wrong = { ...p.config, bot: "ou_wrong" };
  await c.request(c.command(await c.state(), "save", wrong));
  await c.request(c.command(await c.state(), "start", wrong));
  assert.equal((await c.wait("failed")).issue, "identity");
  assert.equal(p.sockets.length, 0);
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  p.send("secure", "local TLS");
  await until(() => p.acks.length === 1);
  assert.deepEqual(p.acks, [200]);
  assert.equal((await c.state()).recent[0].text, "local TLS");
  await c.act("stop");
  await until(() => !p.w.clients.size);
});
async function replying(t, cards = false) {
  const tmp = await fixture(t),
    log = join(tmp.home, "sends"),
    barriers = join(tmp.home, "block");
  await writeFile(log, "");
  const mock = `const match=/^https:\\/\\/open[.]feishu[.]cn\\/open-apis\\/im\\/v1\\/messages\\/([a-z0-9_-]+)(.*)$/.exec(url);
 if(match&&o.headers.Authorization==='Bearer fake'){
 const [,id,tail]=match; const topic=id.startsWith('topic');const group=topic||id.startsWith('group');
 const base={message_id:id,msg_type:'text',chat_id:group?'oc_team':'oc_mine',deleted:false,updated:false,create_time:'1700000000000',...(topic?{thread_id:'omt_one'}:{})};
 const record=kind=>fs.appendFileSync(${JSON.stringify(log)},JSON.stringify({id,kind,data})+'\\n');
 if(o.method==='GET'&&tail==='?user_id_type=open_id'){
 record('check');
 if(id==='waitcheck'&&fs.existsSync(${JSON.stringify(barriers)}))await new Promise(()=>{});
 if(id==='recheck')while(fs.existsSync(${JSON.stringify(barriers)}))await new Promise(resolve=>setTimeout(resolve,20));
 const original={...base,body:{content:JSON.stringify({text:(group?'@_user_1 ':'')+id})},sender:{sender_type:'user',id_type:'open_id',id:'ou_a',tenant_key:'tenant_demo'},mentions:group?[{id_type:'open_id',id:'ou_test',key:'@_user_1'}]:[]};
 if(id==='deleted')original.deleted=true;
 if(id==='topic_wrong')original.thread_id='omt_other';
 if(id==='edited')original.updated=true;
 if(id==='sender'||id.endsWith('_b'))original.sender.id='ou_b';
 if(id==='tenant')original.sender.tenant_key='wrong';
 if(id==='text')original.body.content=JSON.stringify({text:'edited'});
 return reply({data:{items:[original]}});
 }
 if(o.method==='PATCH'&&id.startsWith('om_card_')&&!tail){record('patch');return reply({});}
 if(o.method==='POST'&&tail==='/reply'){
 if(data.msg_type==='interactive'){record('card');return reply({data:{...base,msg_type:'interactive',message_id:'om_card_'+id,parent_id:id}});}
 record('send');
 if(id==='waitsend')await new Promise(()=>{});
 if(id==='lost')throw Error('response lost');
 if(id==='topic_reject')return reply({code:230001});
 return reply({data:{...base,message_id:'om_sent_'+id,parent_id:id==='mismatch'?'wrong':id}});
 }
 }`;
  const { p, h } = await secureHost(
    t,
    [...liveArgs, "--feishu-reply", ...(cards ? ["--feishu-cards"] : [])],
    mock,
  );
  const records = async () =>
    (await readFile(log, "utf8"))
      .split("\n")
      .filter(Boolean)
      .map((l) => JSON.parse(l));
  const send = (id) => {
    const group = id.startsWith("topic") || id.startsWith("group");
    p.send(id, (group ? "@_user_1 " : "") + id, {}, ({ event }) => {
      if (id.endsWith("_b")) event.sender.sender_id.open_id = "ou_b";
      if (group)
        Object.assign(event.message, {
          chat_type: "group",
          chat_id: "oc_team",
          mentions: [{ key: "@_user_1", id: { open_id: p.config.bot } }],
          ...(id.startsWith("topic") ? { thread_id: "omt_one" } : {}),
        });
    });
  };
  async function open() {
    const c = await h.start(),
      a = await reviewClient(c);
    if (!(await c.state()).appId) await c.act("save");
    const start = async () => {
      await c.request({
        ...c.command(await c.state(), cards ? "startCards" : "startReply"),
        confirmed: true,
      });
      await c.wait("connected");
    };
    const reports = async () => (await a.board.read("feishu-replies")).items;
    async function enqueue(id) {
      const n = p.acks.length;
      send(id);
      await until(() => p.acks.length > n);
      const page = await a.inbox();
      assert.equal(page.items[0].messageId, id);
      assert.equal(page.items[0].reply, true);
      if (cards) {
        assert.equal(page.items[0].card, true);
        await a.submit(a.command(page, 0, "enqueueReply"), 409);
      }
      return a.submit(
        a.command(page, 0, cards ? "enqueueCard" : "enqueueReply"),
      );
    }
    const status = (id, state) =>
      until(async () =>
        (await reports()).find((r) => r.messageId === id && r.state === state),
      );
    return { ...a, c, start, enqueue, reports, status };
  }
  return { open, p, h, records, send, barriers };
}
async function cardFixture(t, id) {
  const x = await replying(t, true),
    a = await x.open();
  await a.start();
  const receipt = await a.enqueue(id);
  const message = "om_card_" + id,
    chat = id.startsWith("dm") ? "oc_mine" : "oc_team";
  async function card(label, parent = id) {
    return until(async () => {
      const records = (await x.records()).filter(
        (r) =>
          (r.kind === "card" && r.id === parent) ||
          (r.kind === "patch" && r.id === "om_card_" + parent),
      );
      if (!records.length) return;
      const data = JSON.parse(records.at(-1).data.content);
      const buttons = data.elements.flatMap((e) => e.actions ?? []);
      const button = buttons.find((b) => b.text.content === label);
      return (
        button && { value: button.value, data, message: "om_card_" + parent }
      );
    });
  }
  async function click(button, actor = "ou_a", options = {}) {
    const n = x.p.acks.length;
    x.p.send(
      "callback",
      "",
      {
        event_type: "card.action.trigger",
        event_id: options.event ?? crypto.randomUUID(),
      },
      (raw) => {
        raw.event = {
          operator: { open_id: actor, tenant_key: x.p.config.tenant },
          context: {
            open_chat_id: options.chat ?? chat,
            open_message_id: options.message ?? button.message ?? message,
          },
          action: { tag: "button", value: button.value },
        };
      },
    );
    await until(() => x.p.acks.length > n);
    assert.equal(x.p.acks[n], 200);
    return x.p.responses[n].toast.type;
  }
  const op = async (fn) => {
    const v = await a.board.thread();
    return a.board.issue(
      a.board.command({
        kind: "control",
        threadId: v.id,
        boundary: v.boundary,
        operation: fn(v.queue),
      }),
    );
  };
  return { x, a, card, click, op, receipt };
}
test("cards: ordinary group owner stops only the original run and replay cannot stop the next", async (t) => {
  const { x, a, card, click } = await cardFixture(t, "group_owner");
  const button = await card("停止本次任务");
  assert.equal(await click(button, "ou_b"), "warning");
  assert.equal(await click(button, "ou_a", { message: "other" }), "warning");
  assert.equal(await click(button, "ou_a", { chat: "oc_wrong" }), "warning");
  const event = crypto.randomUUID();
  assert.equal(await click(button, "ou_a", { event }), "success");
  await until(async () => (await a.board.thread()).runs[0].phase === "stopped");
  assert.equal(await click(button, "ou_a", { event }), "success");
  assert.equal(await click(button), "warning");
  await until(async () =>
    (await x.records()).some(
      (r) => r.kind === "patch" && r.data.content.includes("已停止"),
    ),
  );
  assert.equal((await x.records()).filter((r) => r.kind === "send").length, 0);
  await a.c.act("stop");
});
test("cards: shared topic permits a peer to cancel a specific paused item without disclosing it", async (t) => {
  const { x, a, card, click, op } = await cardFixture(t, "topic_control");
  await op((q) => ({ kind: "pause", queueVersion: q.version }));
  for (const prompt of ["private-A", "private-B"])
    await op(() => ({ kind: "enqueue", prompt }));
  await a.enqueue("topic_wait");
  await a.status("topic_control", "sent");
  await until(async () =>
    (await x.records()).some(
      (r) =>
        r.id === "om_card_topic_control" &&
        r.kind === "patch" &&
        r.data.content.includes("任务已完成"),
    ),
  );
  const old = await card("取消第 2 项", "topic_wait");
  assert.doesNotMatch(JSON.stringify(old.data), /private|topic_wait|ou_a/);
  await op((q) => ({
    kind: "edit",
    item: {
      id: q.items[1].id,
      queueVersion: q.version,
      version: q.items[1].version,
    },
    prompt: "private-edited",
  }));
  assert.equal(await click(old, "ou_b"), "warning");
  const fresh = await until(async () => {
    const b = await card("取消第 2 项", "topic_wait");
    return b.value.revision !== old.value.revision && b;
  });
  assert.equal(await click(fresh, "ou_b"), "success");
  assert.equal(await click(fresh, "ou_b"), "warning");
  const v = await a.board.thread();
  assert.deepEqual(
    v.queue.items.map((i) => i.prompt),
    ["private-A", "topic_wait"],
  );
  assert.ok(v.queue.paused);
  assert.equal(v.runs.length, 1);
  assert.ok(
    (await x.records())
      .filter((r) => r.kind === "card")
      .every((r) => r.data.reply_in_thread),
  );
  await a.c.act("stop");
});
test("reply: original DM, member and topic replies use their own message IDs and receipts", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await a.start();
  for (const id of ["dm", "group_a", "topic_a"]) await a.enqueue(id);
  const rows = await Promise.all(
    ["dm", "group_a", "topic_a"].map((id) => a.status(id, "sent")),
  ).catch(async (e) => {
    t.diagnostic(
      JSON.stringify({
        records: await x.records(),
        reports: await a.reports(),
        phase: (await a.c.state()).state,
        runs: (await a.board.board()).threads.map((v) =>
          v.runs.map((r) => r.phase),
        ),
      }),
    );
    throw e;
  });
  assert.equal(new Set(rows.map((r) => r.threadId)).size, 3);
  const records = await x.records();
  assert.equal(records.length, 6);
  for (const r of rows) {
    const sent = records.find((v) => v.kind === "send" && v.id === r.messageId);
    assert.deepEqual(sent.data, {
      msg_type: "text",
      content: JSON.stringify({ text: "模拟回复 · " + r.messageId }),
      reply_in_thread: r.messageId === "topic_a",
      uuid: r.id,
    });
    assert.equal(r.remote, "om_sent_" + r.messageId);
  }
  await a.c.act("stop");
});
test(
  "reply: narrow Web shows the external effect before start and admission, then the remote receipt",
  { skip: !process.env.LUMO_FEISHU_BROWSER },
  async (t) => {
    const x = await replying(t),
      a = await x.open();
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const page = await browser.newPage({
      viewport: { width: 360, height: 780 },
    });
    page.setDefaultTimeout(10000);
    await page.goto(a.c.s.base);
    await page.getByLabel("配对码").fill(await a.c.s.pair());
    await page.getByText("连接主机", { exact: true }).click();
    const start = page.getByRole("button", { name: "启动长连接并启用回信" });
    assert.ok(await start.isDisabled());
    await page.getByLabel(/同意发送真实回信/).check();
    await start.click();
    await a.c.wait("connected");
    x.send("topic_ui");
    await page.getByText(/飞书长连接收件 · 待核对/).click();
    const row = page.getByRole("region", { name: "收件 topic_ui" });
    await row.getByText(/会向飞书原消息回信/).waitFor();
    await row.getByText("核对入队").click();
    assert.deepEqual(await x.records(), []);
    await row.getByText("确认入队并回信").click();
    await page.getByText(/已确认入队/).waitFor();
    await page.getByText(/回信记录（最近/).click();
    await page.getByText("平台消息 om_sent_topic_ui").waitFor();
    await page.getByText("平台已确认", { exact: true }).waitFor();
    assert.equal(
      await page.evaluate(
        () => document.documentElement.scrollWidth - innerWidth,
      ),
      0,
    );
    await a.c.act("stop");
  },
);
test("reply: receipt persistence failure leaves the completed run and fences automatic retransmission", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await a.start();
  const sql = new DatabaseSync(join(x.h.x.db, "lumo.sqlite3"));
  t.after(() => sql.close());
  sql.exec(
    "CREATE TRIGGER lost_receipt BEFORE UPDATE ON feishu_replies WHEN NEW.state='sent' BEGIN SELECT RAISE(ABORT,'full'); END",
  );
  await a.enqueue("disk");
  await a.c.wait("failed");
  const prior = await a.status("disk", "unknown");
  assert.equal((await a.board.thread()).runs[0].phase, "completed");
  sql.exec("DROP TRIGGER lost_receipt");
  await a.start();
  await a.enqueue("next");
  await a.status("next", "sent");
  assert.deepEqual(await a.status("disk", "unknown"), prior);
  assert.deepEqual(
    (await x.records()).filter((r) => r.kind === "send").map((r) => r.id),
    ["disk", "next"],
  );
  await a.c.act("stop");
});
test("reply: two members use separate group conversations and shared topic with distinct parents", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await a.start();
  const ids = ["group_a", "group_b", "topic_a", "topic_b"];
  const rows = [];
  for (const id of ids) {
    await a.enqueue(id);
    rows.push(await a.status(id, "sent"));
  }
  await a.c.act("stop");
  assert.equal(new Set(rows.map((r) => r.threadId)).size, 3);
  assert.equal(rows[2].threadId, rows[3].threadId);
  assert.equal(new Set(rows.map((r) => r.runId)).size, 4);
  assert.equal(new Set(rows.map((r) => r.id)).size, 4);
  const sends = (await x.records()).filter((r) => r.kind === "send");
  assert.deepEqual(
    sends.map((r) => r.id),
    ids,
  );
  for (const [i, { data }] of sends.entries()) {
    assert.equal(data.uuid, rows[i].id);
    assert.equal(rows[i].remote, "om_sent_" + ids[i]);
    assert.equal(data.reply_in_thread, i >= 2);
    assert.deepEqual(JSON.parse(data.content), {
      text: "模拟回复 · " + ids[i],
    });
  }
});
test("reply: WSS reconnect invalidates an in-flight original message check", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await writeFile(x.barriers, "");
  await a.start();
  await a.enqueue("recheck");
  await until(async () => (await x.records()).length === 1);
  const pending = await a.status("recheck", "pending");
  x.p.sockets.at(-1).terminate();
  await until(() => x.p.sockets.length === 2);
  await a.c.wait("connected");
  await unlink(x.barriers);
  assert.equal((await a.status("recheck", "sent")).id, pending.id);
  await a.c.act("stop");
  const requests = await x.records();
  assert.deepEqual(
    requests.map((v) => v.kind),
    ["check", "check", "send"],
  );
  assert.equal(requests[2].data.uuid, pending.id);
});
for (const id of ["waitcheck", "waitsend"])
  test(
    "reply: restart while " + id + " never repeats a possible write",
    async (t) => {
      const x = await replying(t),
        a = await x.open();
      await writeFile(x.barriers, "");
      await a.start();
      await a.enqueue(id);
      const marked = id === "waitsend";
      await until(async () => (await x.records()).length === (marked ? 2 : 1));
      const original = await a.status(id, marked ? "sending" : "pending");
      await a.c.s.stop();
      await until(() => !x.p.w.clients.size);
      await unlink(x.barriers);
      const b = await x.open();
      assert.equal(
        (await b.reports())[0].state,
        marked ? "unknown" : "pending",
      );
      await b.start();
      await b.status(id, marked ? "unknown" : "sent");
      x.send(id);
      await until(() => x.p.acks.length === 2);
      await delay(1000);
      const sent = (await x.records()).filter((r) => r.kind === "send");
      assert.equal(sent.length, 1);
      assert.equal(sent[0].data.uuid, original.id);
      assert.equal((await b.board.thread()).runs.length, 1);
      await b.c.act("stop");
    },
  );
test("reply: deleted, edited or mismatched messages stay blocked and never fall back to another location", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await a.start();
  for (const id of [
    "deleted",
    "topic_wrong",
    "sender",
    "tenant",
    "text",
    "edited",
  ]) {
    await a.enqueue(id);
    await a.status(id, "blocked");
  }
  assert.equal((await x.records()).filter((r) => r.kind === "send").length, 0);
  await a.c.act("stop");
});
test("reply: explicit rejection, lost result and wrong parent remain distinct after reconnect", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await a.start();
  for (const id of ["lost", "topic_reject", "mismatch"]) {
    await a.enqueue(id);
    await a.status(id, id === "topic_reject" ? "rejected" : "unknown");
  }
  const reports = await a.reports();
  assert.ok(reports.every((r) => r.remote === null));
  await a.c.act("stop");
  await a.start();
  await delay(1200);
  assert.deepEqual(await a.reports(), reports);
  assert.equal((await x.records()).filter((r) => r.kind === "send").length, 3);
  assert.equal(
    (await a.board.board()).threads
      .flatMap((v) => v.runs)
      .filter((r) => r.phase === "completed").length,
    3,
  );
  await a.c.act("stop");
});
test("reply: changing queued input even back to its original body never publishes a private turn", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await a.start();
  await a.enqueue("first");
  await until(
    async () => (await a.board.thread()).runs[0]?.phase === "running",
  );
  const act = async (op) => {
    const v = await a.board.thread();
    return a.board.issue(
      a.board.command({
        kind: "control",
        threadId: v.id,
        boundary: v.boundary,
        operation: op(v.queue),
      }),
    );
  };
  await act((q) => ({ kind: "pause", queueVersion: q.version }));
  await a.enqueue("edit");
  for (const prompt of ["private", "edit"])
    await act((q) => ({
      kind: "edit",
      item: {
        id: q.items[0].id,
        version: q.items[0].version,
        queueVersion: q.version,
      },
      prompt,
    }));
  await a.status("first", "sent");
  await act((q) => ({ kind: "release", queueVersion: q.version }));
  await a.status("edit", "changed");
  await act(() => ({ kind: "enqueue", prompt: "private web only" }));
  await until(
    async () => (await a.board.thread()).runs[2]?.phase === "completed",
  );
  assert.equal((await a.reports()).length, 2);
  assert.deepEqual(
    (await x.records()).map((r) => r.id),
    ["first", "first"],
  );
  await a.c.act("stop");
});
test("reply: only the original tenant can drain an undispatched result after a stop", async (t) => {
  const x = await replying(t),
    a = await x.open();
  await a.start();
  const accepted = await a.enqueue("original");
  await a.c.act("stop");
  const pending = await a.status("original", "pending");
  assert.equal(accepted.threadId, pending.threadId);
  assert.deepEqual(await x.records(), []);
  const other = { ...x.p.config, tenant: "other" };
  await a.c.request(a.c.command(await a.c.state(), "save", other));
  await a.c.request({
    ...a.c.command(await a.c.state(), "startReply", other),
    confirmed: true,
  });
  await a.c.wait("connected");
  await delay(1100);
  assert.deepEqual(await a.reports(), []);
  assert.deepEqual(await x.records(), []);
  await a.c.request(a.c.command(await a.c.state(), "stop", other));
  await a.c.act("save");
  await a.start();
  assert.equal((await a.status("original", "sent")).id, pending.id);
  await a.c.act("stop");
  assert.equal((await x.records()).filter((r) => r.kind === "send").length, 1);
});
for (const previous of [false, true])
  test(
    "reply: " +
      (previous ? "v23" : "current") +
      " review-only admissions cannot be promoted after restart",
    { skip: previous && !process.env.LUMO_ADMIT_BINARY },
    async (t) => {
      const x = await replying(t);
      x.h.args.splice(x.h.args.indexOf("--feishu-reply"), 1);
      const c = await x.h.start(
        previous ? resolve(process.env.LUMO_ADMIT_BINARY) : undefined,
      );
      await c.act("save");
      await c.act("start");
      await c.wait("connected");
      x.send("prior");
      await until(() => x.p.acks.length === 1);
      await c.act("stop");
      await c.s.stop();
      x.h.args.push("--feishu-reply");
      const a = await x.open();
      await a.start();
      const page = await a.inbox();
      assert.equal(page.items[0].reply, undefined);
      await a.submit(a.command(page, 0, "enqueueReply"), 409);
      await a.submit(a.command(page));
      await until(
        async () => (await a.board.thread()).runs[0]?.phase === "completed",
      );
      assert.deepEqual(await a.reports(), []);
      assert.deepEqual(await x.records(), []);
      x.send("fresh");
      await until(() => x.p.acks.length === 2);
      await a.submit(a.command(await a.inbox()), 409);
      await a.c.act("stop");
    },
  );
test("connection: an orphaned adapter must release its app before a second host can take over", async (t) => {
  const p = await platform(t);
  const h = await host(t, p, {
    script: `import {createInterface} from 'node:readline';const input=createInterface({input:process.stdin});input.once('line',()=>console.log(JSON.stringify({kind:'ready'})));input.once('close',()=>setTimeout(()=>process.exit(0),1750));`,
  });
  const c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  const other = await host(t, p);
  const b = await other.start();
  await b.act("save");
  await c.s.stop();
  await b.act("start");
  const found = await until(async () => {
    const v = await b.state();
    return v.state !== "connecting" && v;
  });
  assert.equal(found.issue, "occupied");
  assert.equal(p.sockets.length, 0);
  await delay(1900);
  await b.act("start");
  await b.wait("connected");
  await b.act("stop");
});
test("connection: stop transaction fences queued frames while the writer is held", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  const connected = await c.wait("connected");
  const db = new DatabaseSync(join(h.x.db, "lumo.sqlite3"));
  t.after(() => db.close());
  db.exec("BEGIN IMMEDIATE");
  const stopping = c.request(c.command(connected, "stop"));
  await delay(200);
  p.send("late");
  await delay(100);
  assert.equal(p.acks.length, 0);
  db.exec("ROLLBACK");
  await stopping;
  await until(() => p.w.clients.size === 0);
  assert.equal((await c.state()).total, 0);
  assert.equal(p.acks.length, 0);
  await c.act("start");
  await c.wait("connected");
  p.send("late");
  await until(() => p.acks.length);
  assert.equal((await c.state()).total, 1);
  await c.act("stop");
});
test("connection: repeated short disconnects stop retrying until explicitly restarted", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  for (let i = 1; i <= 4; i++) {
    p.sockets.at(-1).terminate();
    await until(async () => {
      const v = await c.state();
      return (
        v.state === "failed" ||
        (p.sockets.length > i && v.state === "connected" && v.retries === i)
      );
    });
  }
  const result = await c.state();
  assert.equal(result.state, "failed");
  assert.equal(result.issue, "unstable");
  assert.equal(p.w.clients.size, 0);
  await c.act("start");
  assert.equal((await c.wait("connected")).retries, 0);
  await c.act("stop");
});
test("connection: original envelope, group mentions and topic, recent records by application", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  const group = (m) => {
    Object.assign(m.event.message, {
      chat_type: "group",
      chat_id: "oc_group",
      thread_id: "omt_test",
      mentions: [{ id: { open_id: p.config.bot }, key: "@_user_1" }],
    });
  };
  p.send("g1", "@_user_1  话题消息", {}, group);
  p.send("g2", "无提及", {}, group);
  p.send(
    "wrong",
    "冲突",
    { tenant_key: "another" },
    (m) => (m.event.tenant_key = p.config.tenant),
  );
  await until(() => p.acks.length === 3);
  assert.deepEqual(p.acks.sort(), [200, 200, 500]);
  const view = await c.state();
  assert.equal(view.total, 1);
  assert.equal(view.ignored, 1);
  assert.equal(view.recent[0].topic, "omt_test");
  assert.equal(view.recent[0].group, true);
  assert.equal(view.recent[0].text, "话题消息");
  for (let i = 0; i < 23; i++) p.send("many" + i);
  await until(() => p.acks.length === 26);
  const rows = await c.state();
  assert.equal(rows.total, 24);
  assert.equal(rows.recent.length, 20);
  assert.equal(rows.recent.at(-1).messageId, "many3");
  await c.act("stop");
  await c.request(
    c.command(await c.state(), "save", { ...p.config, tenant: "other" }),
  );
  assert.deepEqual((await c.state()).recent, []);
  await c.act("save");
  assert.equal((await c.state()).total, 24);
});
test(
  "connection: paired WKWebView observes and stops the same agentless connection",
  { skip: !process.env.LUMO_DESKTOP_PROBE },
  async (t) => {
    const p = await platform(t),
      h = await host(t, p, undefined, ["--desktop"]),
      c = await h.start();
    await c.act("save");
    await c.act("start");
    await c.wait("connected");
    p.send("desktop", "桌面收件验证");
    await until(() => p.acks.length);
    const { stdout } = await promisify(execFile)(
      process.env.LUMO_DESKTOP_PROBE,
      ["--connect", h.x.db],
      {
        env: {
          HOME: h.x.home,
          PATH: process.env.PATH,
          LUMO_PROBE: "connection",
        },
        timeout: 25000,
      },
    );
    assert.match(stdout, /desktop connection stopped/);
    assert.match(stdout, /desktop ready/);
    assert.equal((await c.state()).state, "stopped");
    assert.equal(p.w.clients.size, 0);
    assert.equal(p.sockets.length, 1);
  },
);
test("connection: graceful shutdown and component exit invalidate the receive generation", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  await c.act("save");
  await c.act("start");
  await c.wait("connected");
  const db = new DatabaseSync(join(h.x.db, "lumo.sqlite3"), { readOnly: true });
  t.after(() => db.close());
  const generation = () =>
    db.prepare("SELECT generation FROM feishu_connection").get().generation;
  assert.ok(generation());
  const done = once(c.s.p, "exit");
  c.s.p.kill("SIGTERM");
  assert.equal((await done)[0], 0);
  assert.equal(generation(), null);
  const broken = await host(t, p, { script: "process.exit(1)" });
  const other = await broken.start();
  await other.act("save");
  await other.act("start");
  assert.equal((await other.wait("failed")).issue, "component");
  const sql = new DatabaseSync(join(broken.x.db, "lumo.sqlite3"), {
    readOnly: true,
  });
  t.after(() => sql.close());
  assert.equal(
    sql.prepare("SELECT generation FROM feishu_connection").get().generation,
    null,
  );
});
test("connection: disabled by default, no adapter capability", async (t) => {
  const x = await fixture(t, ["--disable-codex"]);
  const a = await login(await x.start());
  assert.ok(!a.hello.capabilities.includes("feishu.connection"));
  assert.equal(
    (await fetch(a.url + "feishu-connection", { headers: a.headers })).status,
    403,
  );
});
test("connection: no Agent, concurrent start, admission after commit, reconnect, stop and reboot", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  assert.ok(c.a.hello.capabilities.includes("feishu.connection"));
  assert.equal((await c.state()).state, "stopped");
  await c.act("save");
  const current = await c.state();
  const start = c.command(current, "start");
  await c.request({ ...start, confirmed: false }, 400);
  assert.equal(p.sockets.length, 0);
  const race = await Promise.all(
    [start, { ...start, requestId: crypto.randomUUID() }].map((cmd) =>
      post(c.url, cmd, c.a.headers),
    ),
  );
  assert.deepEqual(race.map((r) => r.status).sort(), [200, 409]);
  const v = await c.wait("connected");
  assert.equal(p.sockets.length, 1);
  assert.equal(v.appId, p.config.appId);
  const sql = new DatabaseSync(join(h.x.db, "lumo.sqlite3"));
  t.after(() => sql.close());
  sql.exec("BEGIN IMMEDIATE");
  p.send("o1");
  await delay(180);
  assert.deepEqual(p.acks, []);
  sql.exec("ROLLBACK");
  await until(() => p.acks.length === 1);
  assert.deepEqual(p.acks, [200]);
  p.sockets.at(-1).terminate();
  await until(() => p.sockets.length === 2);
  await c.wait("connected");
  p.send("o1");
  p.send("o1", "changed");
  p.send("o2", "world");
  await until(() => p.acks.length === 4);
  assert.deepEqual(p.acks, [200, 200, 500, 200]);
  const received = await c.state();
  assert.equal(received.total, 2);
  assert.equal(received.duplicates, 1);
  assert.equal(received.conflicts, 1);
  assert.deepEqual(
    received.recent.map((m) => m.text),
    ["world", "hello"],
  );
  for (const table of ["replay_inbox", "threads", "runs"])
    assert.equal(sql.prepare("SELECT count(*) n FROM " + table).get().n, 0);
  const stop = c.command(received, "stop");
  const reply = await c.request(stop);
  await c.wait("stopped");
  await until(() => !p.w.clients.size);
  assert.deepEqual(await c.request(stop), reply);
  await c.s.stop();
  const next = await h.start();
  assert.equal((await next.state()).state, "stopped");
  assert.equal((await next.state()).total, 2);
  assert.deepEqual(await next.request(stop), reply);
  await next.request({ ...start, requestId: crypto.randomUUID() }, 409);
  assert.equal(p.sockets.length, 2);
});
test("connection: private credential, wrong app, repair and same-user lock across data roots", async (t) => {
  const p = await platform(t),
    h = await host(t, p),
    c = await h.start();
  await c.act("save");
  await chmod(h.path, 0o644);
  await c.act("start");
  assert.equal((await c.wait("failed")).issue, "credential");
  await chmod(h.path, 0o600);
  await h.put("cli_other");
  await c.act("start");
  assert.equal((await c.wait("failed")).issue, "credential");
  assert.equal(p.sockets.length, 0);
  await h.put();
  await c.act("start");
  await c.wait("connected");
  const other = await host(t, p),
    b = await other.start();
  await b.act("save");
  await b.act("start");
  assert.equal((await b.wait("failed")).issue, "occupied");
  assert.equal(p.sockets.length, 1);
  await c.s.stop();
  await until(() => !p.w.clients.size);
  await b.act("start");
  await b.wait("connected");
  assert.equal(p.sockets.length, 2);
  const done = once(b.s.p, "exit");
  b.s.p.kill("SIGTERM");
  assert.equal((await done)[0], 0);
  await until(() => !p.w.clients.size);
});

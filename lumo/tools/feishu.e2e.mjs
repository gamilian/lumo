import { test } from "node:test";
import assert from "node:assert/strict";
import { join, resolve } from "node:path";
import { mkdir, symlink, writeFile, readdir } from "node:fs/promises";
import { once } from "node:events";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { DatabaseSync } from "node:sqlite";
import { WebSocketServer } from "ws";
import { Frame, frame } from "./feishu-frame.mjs";
import { setTimeout as delay } from "node:timers/promises";
import { fixture, login, post } from "./fixture.mjs";
import { connect, until, stop } from "./tasks-client.mjs";
import { chromium } from "playwright";
const source = {
  appId: "cli_0000000000000000",
  tenant: "tenant_a",
  bot: "ou_bot",
};
function message(
  id,
  actor = "ou_a",
  topic = "",
  chat = "oc_team",
  text = "输入" + id,
) {
  const group = chat !== "oc_dm";
  return {
    schema: "2.0",
    header: {
      app_id: source.appId,
      tenant_key: source.tenant,
      event_type: "im.message.receive_v1",
      event_id: crypto.randomUUID(),
    },
    event: {
      sender: {
        sender_type: "user",
        sender_id: { open_id: actor },
        tenant_key: source.tenant,
      },
      message: {
        message_id: id,
        chat_id: chat,
        chat_type: group ? "group" : "p2p",
        ...(topic ? { thread_id: topic } : {}),
        message_type: "text",
        create_time: "1750000000000",
        mentions: group
          ? [{ key: "@_user_1", id: { open_id: source.bot } }]
          : [],
        content: JSON.stringify({ text: (group ? "@_user_1 " : "") + text }),
      },
    },
  };
}
const packaged = process.env.LUMO_FEISHU_PACKAGE;
async function setup(
  t,
  events,
  entry = packaged
    ? resolve(packaged, "replay.mjs")
    : resolve("apps/feishu/src/replay.ts"),
) {
  const args = ["--demo-agent", "--disable-codex"];
  const x = await fixture(t, args);
  const path = join(x.home, "events.jsonl");
  const feed = (events, origin = source) =>
    writeFile(
      path,
      [origin, ...events].map((v) => JSON.stringify(v)).join("\n") + "\n",
    );
  await feed(events);
  args.push(
    "--feishu-replay",
    path,
    "--feishu-node",
    packaged ? resolve(packaged, "node") : process.execPath,
    "--feishu-entry",
    entry,
  );
  async function start(binary) {
    const server = await x.start(binary);
    const c = await connect(server);
    const a = await login(server);
    const inbox = () => c.read("feishu");
    const ready = () =>
      until(async () => {
        const page = await inbox();
        return ["finished", "failed"].includes(page.state) && page;
      });
    function command(row, decision = "enqueue") {
      const { serverId, epoch, bootId } = a.hello;
      const { id, threadId, boundary, queueVersion, version } = row;
      return {
        serverId,
        epoch,
        bootId,
        requestId: crypto.randomUUID(),
        id,
        decision,
        threadId,
        boundary,
        queueVersion,
        version,
      };
    }
    async function submit(cmd, status = 200) {
      const r = await post(a.url + "feishu", cmd, a.headers);
      const v = await r.json();
      assert.equal(r.status, status, JSON.stringify(v));
      return v;
    }
    return { c, a, server, inbox, ready, command, submit };
  }
  return { ...x, feed, start, args };
}
test("Feishu: durable scoped inbox, shared topic, per-member and DM isolation, redelivery and first creation race", async (t) => {
  const events = [
    message("m1"),
    message("m1"),
    message("m2", "ou_b"),
    message("m3", "ou_a", "omt_1"),
    message("m4", "ou_b", "omt_1"),
    message("m5", "ou_a", "omt_2"),
    message("m6", "ou_a", "", "oc_dm"),
    message("m7", "ou_a", "", "oc_other"),
  ];
  const x = await setup(t, events);
  const s = await x.start();
  const page = await s.ready();
  assert.equal(page.state, "finished");
  assert.equal(page.pending, 7);
  assert.equal(page.duplicates, 1);
  assert.deepEqual((await s.c.board()).threads, []);
  const [a, b, c, d, e, f, g] = page.items;
  assert.equal(c.scope, d.scope);
  assert.equal(new Set([a, b, c, e, f, g].map((v) => v.scope)).size, 6);
  assert.equal(d.blocked, true);
  assert.equal(c.text, "输入m3");
  await s.submit(s.command(d), 409);
  const requests = [s.command(c), s.command(c)];
  const results = await Promise.all(
    requests.map((q) => post(s.a.url + "feishu", q, s.a.headers)),
  );
  assert.deepEqual(results.map((r) => r.status).sort(), [200, 409]);
  const winner = results.findIndex((r) => r.ok);
  const receipt = await results[winner].json();
  assert.deepEqual(await s.submit(requests[winner]), receipt);
  assert.equal(
    (await readdir(x.db)).filter((v) => v.startsWith("scratch-")).length,
    1,
  );
  await s.submit(s.command(d), 409);
  const active = await until(async () => {
    const v = await s.c.thread();
    return v?.runs.at(-1)?.phase === "running" && v;
  });
  assert.equal(active.id, receipt.threadId);
  assert.equal(active.runs[0].prompt, "输入m3");
  const follow = (await s.inbox()).items.find((v) => v.messageId === "m4");
  assert.equal(follow.threadId, active.id);
  assert.equal(follow.blocked, false);
  const old = s.command(follow);
  await s.c.issue(s.c.command(stop(active)));
  await s.submit(old, 409);
  await until(async () => (await s.c.thread()).runs[0].phase === "stopped");
  const fresh = (await s.inbox()).items.find((v) => v.messageId === "m4");
  assert.equal(fresh.paused, true);
  await s.submit(s.command(fresh));
  const thread = await s.c.thread();
  assert.equal(thread.queue.items[0].prompt, "输入m4");
  assert.ok(thread.queue.paused);
  assert.equal(thread.runs.length, 1);
  const discard = s.command(a, "cancel");
  await s.submit(discard);
  await s.submit(s.command(a), 409);
  assert.equal((await s.c.board()).threads.length, 1);
  await s.server.stop();
  const next = await x.start();
  const again = await next.ready();
  assert.equal(again.duplicates, 8);
  assert.equal(again.pending, 4);
  assert.deepEqual(await next.submit(requests[winner]), receipt);
  await next.submit(s.command(b), 409);
  assert.equal((await next.c.thread()).runs.length, 1);
  assert.equal((await next.c.thread()).queue.items.length, 1);
});
test("Feishu: only matching text and group mentions, content conflicts and commands cannot enter the queue", async (t) => {
  const list = [
    message("ok"),
    message("ok", "ou_b"),
    message("ok", "ou_a", "", "oc_team", "changed"),
    message("new", "ou_a", "omt_t", "oc_team", "/new"),
  ];
  for (const modify of [
    (m) => (m.header.app_id = "other"),
    (m) => (m.header.tenant_key = "other"),
    (m) => (m.event.sender.sender_type = "app"),
    (m) => (m.event.message.mentions = []),
    (m) => (m.event.message.mentions[0].id.open_id = "ou_wrong"),
    (m) => (m.event.message.message_type = "image"),
    (m) => (m.event.message.content = "bad"),
    (m) => (m.event.message.create_time = ""),
    (m) =>
      (m.event.message.content = JSON.stringify({ text: "@_user_10 wrong" })),
  ]) {
    const e = message("bad" + list.length);
    modify(e);
    list.push(e);
  }
  const x = await setup(t, list);
  const s = await x.start();
  const page = await s.ready();
  assert.equal(page.state, "finished");
  assert.equal(page.pending, 1);
  assert.equal(page.conflicts, 2);
  assert.equal(page.ignored, 10);
  assert.equal(page.items[0].text, "输入ok");
  await s.submit({ ...s.command(page.items[0]), sender: "fake" }, 400);
  await s.submit(
    { ...s.command(page.items[0]), threadId: crypto.randomUUID() },
    409,
  );
  const cmd = s.command(page.items[0]);
  await s.c.issue({
    ...s.c.command({ kind: "create", project: null }),
    requestId: cmd.requestId,
  });
  await s.submit(cmd, 409);
  assert.equal((await s.inbox()).pending, 1);
});
test("Feishu: message and scope are isolated by application and tenant", async (t) => {
  const x = await setup(t, []);
  for (const [i, origin] of [
    source,
    { ...source, appId: "cli_0000000000000001" },
    { ...source, tenant: "tenant_b" },
  ].entries()) {
    const event = message("same");
    event.header.app_id = origin.appId;
    event.header.tenant_key = origin.tenant;
    event.event.sender.tenant_key = origin.tenant;
    await x.feed([event], origin);
    const s = await x.start();
    const page = await s.ready();
    assert.equal(page.stored, 1);
    assert.equal(page.pending, i + 1);
    assert.equal(new Set(page.items.map((m) => m.scope)).size, i + 1);
    await s.server.stop();
  }
});
test("Feishu rewind: prior receipts remain frozen across replay, delayed first delivery needs new review", async (t) => {
  const x = await setup(t, [message("active"), message("frozen")]);
  const s = await x.start();
  const page = await s.ready();
  const first = s.command(page.items[0]);
  const accepted = await s.submit(first);
  const v = await until(async () => {
    const row = await s.c.thread();
    return row.runs.at(-1)?.phase === "completed" && row;
  });
  const old = s.command((await s.inbox()).items[0]);
  const cmd = s.c.command({
    kind: "control",
    threadId: v.id,
    boundary: v.boundary,
    operation: {
      kind: "rewind",
      runId: v.runs[0].id,
      version: v.version,
      queueVersion: v.queue.version,
    },
  });
  const receipt = await s.c.issue(cmd);
  assert.equal(receipt.draft, "输入active");
  assert.deepEqual(await s.submit(first), accepted);
  await s.submit(old, 409);
  const frozen = (await s.inbox()).items[0];
  assert.equal(frozen.blocked, true);
  await s.submit(s.command(frozen), 409);
  await s.server.stop();
  await x.feed([message("frozen"), message("late"), message("late")]);
  const d = await x.start();
  const pending = await d.ready();
  assert.equal(pending.duplicates, 2);
  assert.equal(pending.pending, 2);
  assert.equal(pending.items[0].blocked, true);
  assert.equal(pending.items[1].blocked, true);
  await d.submit(d.command(pending.items[0], "cancel"));
  const late = (await d.inbox()).items[0];
  assert.equal(late.blocked, false);
  assert.equal(late.threadId, v.id);
  assert.equal((await d.c.thread()).runs.length, 0);
  await d.submit(d.command(late));
  await until(async () => (await d.c.thread()).runs[0]?.phase === "completed");
  assert.equal((await d.c.thread()).runs[0].prompt, "输入late");
});
test("Feishu: a settled conversation wakes only on explicit admission, never on replay or cancellation", async (t) => {
  const x = await setup(t, [message("original")]);
  const s = await x.start();
  const first = (await s.ready()).items[0];
  const cmd = s.command(first);
  const accepted = await s.submit(cmd);
  await until(
    async () => (await s.c.thread()).runs.at(-1)?.phase === "completed",
  );
  const view = async (c) =>
    (await c.read("tasks?settlement=true&replay=true")).threads[0];
  const v = await view(s.c);
  assert.equal(v.replayScope, first.scope);
  await s.c.issue(
    s.c.command({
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
  const settled = (await view(s.c)).settlement;
  assert.ok(settled.settledAt);
  await s.server.stop();
  await x.feed([message("original"), message("cancel"), message("next")]);
  const next = await x.start();
  const page = await next.ready();
  assert.equal(page.duplicates, 1);
  assert.equal(page.pending, 2);
  assert.deepEqual(await next.submit(cmd), accepted);
  await next.submit(next.command(page.items[0], "cancel"));
  assert.deepEqual((await view(next.c)).settlement, settled);
  const entry = (await next.inbox()).items[0];
  assert.equal(entry.threadId, v.id);
  await next.submit(next.command(entry));
  const after = await view(next.c);
  assert.equal(after.settlement.settledAt, null);
  assert.equal(after.id, v.id);
  assert.equal(after.workspace, v.workspace);
});
for (const when of ["immediate", "running"])
  test("Feishu: lost review response and forced restart " + when, async (t) => {
    const x = await setup(t, [message("first"), message("next")]);
    const s = await x.start();
    const page = await s.ready();
    const cmd = s.command(page.items[0]);
    const { requestId, serverId, epoch } = cmd;
    const res = await post(s.a.url + "feishu", cmd, s.a.headers);
    assert.equal(res.status, 200);
    await res.body.cancel();
    if (when === "running")
      await until(
        async () => (await s.c.thread()).runs.at(-1)?.phase === "running",
      );
    await s.server.stop();
    const next = await x.start();
    const after = await next.ready();
    assert.equal(after.duplicates, 2);
    assert.deepEqual(
      after.items.map((v) => v.id),
      [page.items[1].id],
    );
    const receipt = await next.c.read(
      "feishu/" + requestId + "?" + new URLSearchParams({ serverId, epoch }),
    );
    assert.equal(receipt.id, cmd.id);
    assert.equal(receipt.requestId, requestId);
    assert.ok(receipt.enqueued);
    const before = await next.c.board();
    assert.deepEqual(await next.submit(cmd), receipt);
    assert.deepEqual(await next.c.board(), before);
    assert.equal(before.threads.length, 1);
    const { id, queue, runs } = before.threads[0];
    assert.equal(id, receipt.threadId);
    assert.ok(queue.paused);
    assert.equal(queue.drafts.length, 0);
    assert.equal(queue.pending, null);
    assert.ok(runs.length <= 1);
    const db = new DatabaseSync(join(x.db, "lumo.sqlite3"), { readOnly: true });
    try {
      const attempts = db
        .prepare(
          "SELECT a.run_id,a.evidence,a.effect,json_extract(r.state,'$.source') AS source FROM attempts a JOIN runs r ON r.id=a.run_id",
        )
        .all();
      assert.equal(attempts.length, runs.length);
      const attempt = attempts[0];
      if (when === "running") assert.equal(attempt?.evidence, "started");
      if (attempt) {
        assert.equal(attempt.run_id, runs[0].id);
        assert.equal(attempt.source, requestId);
      }
      if (!attempt || attempt.evidence === "unsent") {
        if (attempt) {
          assert.equal(runs[0].phase, "interrupted");
          assert.equal(attempt.effect, null);
        }
        assert.equal(queue.items.length, 1);
        assert.equal(queue.items[0].id, requestId);
        assert.equal(queue.items[0].frozen, false);
      } else {
        assert.ok(["marked", "started"].includes(attempt.evidence));
        assert.ok(attempt.effect);
        assert.equal(runs[0].phase, "unknown");
        assert.deepEqual(
          queue.items.map((i) => [i.id, i.frozen]),
          attempt.evidence === "marked" ? [[requestId, true]] : [],
        );
      }
    } finally {
      db.close();
    }
  });
function direct(id, actor, text) {
  const e = message(id, actor, "", "oc_dm", text);
  e.event.message.chat_id = "oc_" + actor;
  return e;
}
function links(s) {
  const {
    url,
    hello: { serverId, epoch, bootId },
    headers,
  } = s.a;
  const state = () => s.c.read("feishu-links");
  const command = (page, op, person, extra = {}) => ({
    serverId,
    epoch,
    bootId,
    requestId: crypto.randomUUID(),
    version: page.version,
    previous: page.active,
    scope: person.scope,
    binding: person.binding,
    operation: op,
    ticket: null,
    code: null,
    threadId: null,
    ...extra,
  });
  const request = async (cmd, status = 200) => {
    const r = await post(url + "feishu-links", cmd, headers);
    const body = await r.json();
    assert.equal(r.status, status, JSON.stringify(body));
    return body;
  };
  const replay = async (events, x) => {
    await x.feed(events);
    assert.match(await s.server.terminal("replay"), /开始回放/);
    const p = await s.ready();
    assert.equal(p.state, "finished");
    return p;
  };
  const confirm = async (page, person) => {
    const ticket = person.ticket;
    assert.ok(ticket);
    const code = (await s.server.terminal("link " + ticket)).split(" ").at(-1);
    assert.match(code, /^[0-9a-f]{16}$/);
    return command(page, "confirm", person, { ticket, code });
  };
  return { state, command, request, confirm, replay };
}
test("Feishu link: direct challenges, replacement, stale decisions and cancellation", async (t) => {
  const first = direct("a", "alice", "/link");
  const x = await setup(t, [
    first,
    first,
    direct("b", "bob", "/link"),
    message("group", "bob", "", "oc_team", "/link"),
  ]);
  const s = await x.start();
  const inbox = await s.ready();
  const l = links(s);
  const start = await l.state();
  assert.equal(inbox.pending, 0);
  assert.equal(inbox.duplicates, 1);
  assert.equal(inbox.ignored, 1);
  assert.equal(start.active, null);
  assert.equal(start.chats.length, 2);
  const alice = start.chats.find((c) => c.actor === "alice"),
    bob = start.chats.find((c) => c.actor === "bob");
  const a = await l.confirm(start, alice),
    b = await l.confirm(start, bob);
  assert.ok(!JSON.stringify(start).includes(a.code));
  await l.request({ ...a, code: b.code }, 409);
  await l.request({ ...a, scope: b.scope }, 409);
  assert.equal((await l.state()).active, null);
  const result = await l.request(a);
  assert.deepEqual(await l.request(a), result);
  await l.request({ ...a, requestId: crypto.randomUUID() }, 409);
  await l.request(b, 409);
  const current = await l.state();
  assert.equal(current.active, a.scope);
  assert.ok(current.chats.every((c) => !c.ticket));
  assert.equal((await s.c.board()).threads.length, 0);
  await l.replay([first, direct("new", "bob", "/link")], x);
  const pending = await l.state();
  const other = pending.chats.find((c) => c.actor === "bob");
  const old = await l.confirm(pending, other);
  await l.request(l.command(pending, "cancel", other, { ticket: old.ticket }));
  await l.request(old, 409);
  assert.equal((await l.state()).active, a.scope);
  await l.replay([direct("again", "bob", "/link")], x);
  const replace = await l.state();
  const swap = await l.confirm(
    replace,
    replace.chats.find((c) => c.actor === "bob"),
  );
  await l.request({ ...swap, previous: null }, 409);
  await l.request(swap);
  assert.equal((await l.state()).active, b.scope);
  assert.deepEqual(await l.request(a), result);
  assert.equal((await l.state()).active, b.scope);
});
test("Feishu link: independent DM history, immutable target, revoked admission and preserved accepted work", async (t) => {
  const x = await setup(t, [
    direct("link", "alice", "/link"),
    direct("own", "alice", "mine"),
    direct("their", "bob", "other"),
    message("group"),
    message("topic", "alice", "tt"),
  ]);
  const s = await x.start();
  const page = await s.ready();
  const l = links(s);
  const work = (await s.c.create()).threadId;
  for (const item of page.items) await s.submit(s.command(item));
  const before = await l.state();
  const a = before.chats.find((c) => c.actor === "alice");
  assert.equal(a.sessions.length, 1);
  assert.equal(a.selected, null);
  const own = a.sessions[0];
  assert.notEqual(own, work);
  await l.request(l.command(before, "select", a, { threadId: work }), 409);
  await l.request(await l.confirm(before, a));
  const newer = (await s.c.create()).threadId;
  const linked = await l.state();
  const owner = linked.chats.find((c) => c.actor === "alice"),
    other = linked.chats.find((c) => c.actor === "bob");
  assert.equal(other.sessions.length, 1);
  assert.deepEqual(owner.sessions.sort(), [own, work, newer].sort());
  assert.equal(owner.selected, null);
  await l.request(l.command(linked, "select", other, { threadId: work }), 409);
  await l.request(
    l.command(linked, "select", owner, { threadId: other.sessions[0] }),
    409,
  );
  await l.replay([direct("old", "alice", "still mine")], x);
  const choose = l.command(linked, "select", owner, { threadId: work });
  await l.request(choose);
  await l.request({ ...choose, requestId: crypto.randomUUID() }, 409);
  const queued = await l.replay(
    [direct("m1", "alice", "follow up"), direct("m2", "alice", "not admitted")],
    x,
  );
  assert.deepEqual(
    queued.items.map((i) => i.threadId),
    [own, work, work],
  );
  await s.submit(s.command(queued.items[0], "cancel"));
  await s.submit(s.command((await s.inbox()).items[0]));
  const oldInput = (await s.inbox()).items[0];
  const now = await l.state();
  await l.request(
    l.command(
      now,
      "revoke",
      now.chats.find((c) => c.scope === a.scope),
    ),
  );
  const revoked = await l.state();
  const me = revoked.chats.find((c) => c.scope === a.scope);
  assert.equal(revoked.active, null);
  assert.equal(me.selected, null);
  assert.deepEqual(me.sessions, [own]);
  await s.submit(s.command(oldInput), 409);
  const blocked = (await s.inbox()).items[0];
  assert.equal(blocked.threadId, work);
  assert.ok(blocked.blocked);
  await s.submit(s.command(blocked, "cancel"));
  const fresh = await l.replay([direct("free", "alice", "mine again")], x);
  assert.equal(fresh.items[0].threadId, own);
  await until(
    async () =>
      (await s.c.board()).threads.find((c) => c.id === work).runs.at(-1)
        ?.phase === "completed",
  );
});
test("Feishu link: competing windows, failed transaction, expired and restarted challenges", async (t) => {
  const events = [
    direct("one", "alice", "/link"),
    direct("two", "bob", "/link"),
  ];
  const x = await setup(t, events);
  const s = await x.start();
  await s.ready();
  const l = links(s);
  const p = await l.state();
  const a = await l.confirm(p, p.chats[0]);
  const b = await l.confirm(p, p.chats[1]);
  const sql = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  t.after(() => sql.close());
  sql.exec(
    "CREATE TRIGGER fail_link BEFORE INSERT ON replay_link_receipts BEGIN SELECT RAISE(ABORT,'blocked'); END;",
  );
  await l.request(a, 503);
  assert.deepEqual(await l.state(), p);
  sql.exec("DROP TRIGGER fail_link");
  const other = await login(s.server);
  const responses = await Promise.all(
    [a, b].map((cmd, i) =>
      post(s.a.url + "feishu-links", cmd, i ? s.a.headers : other.headers),
    ),
  );
  assert.deepEqual(responses.map((r) => r.status).sort(), [200, 409]);
  const won = responses[0].ok ? a : b;
  const receipt = await l.request(won);
  const updated = await l.state();
  assert.equal(updated.active, won.scope);
  assert.equal(updated.version, "1");
  const actor = updated.chats.find((c) => c.scope !== won.scope).actor;
  await l.replay([direct("later", actor, "/link")], x);
  const pending = await l.state();
  const expiring = await l.confirm(
    pending,
    pending.chats.find((c) => c.ticket),
  );
  sql.exec("UPDATE replay_tickets SET expires=issued");
  await l.request(expiring, 409);
  assert.equal((await l.state()).active, won.scope);
  await l.replay([direct("new", actor, "/link")], x);
  const fresh = await l.state();
  const stale = await l.confirm(
    fresh,
    fresh.chats.find((c) => c.ticket),
  );
  await s.server.stop();
  const second = await x.start();
  await second.ready();
  const r = links(second);
  assert.equal((await r.state()).active, won.scope);
  assert.ok((await r.state()).chats.every((c) => !c.ticket));
  await r.request({ ...stale, bootId: second.a.hello.bootId }, 409);
  assert.deepEqual(await r.request(won), receipt);
});
test(
  "Feishu link: narrow screen, lost response, replacement and revocation",
  { skip: !process.env.LUMO_FEISHU_BROWSER },
  async (t) => {
    const x = await setup(t, [direct("linka", "alice", "/link")]);
    const s = await x.start();
    await s.ready();
    const l = links(s);
    const work = (await s.c.create()).threadId;
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const p = await browser.newPage({ viewport: { width: 360, height: 780 } });
    p.setDefaultTimeout(6000);
    await p.goto(s.server.base);
    await p.getByLabel("配对码").fill(await s.server.pair());
    await p.getByText("连接主机", { exact: true }).click();
    await p.getByLabel("任务内容").fill("保留这条草稿");
    const click = (label) => p.getByText(label, { exact: true }).click();
    const open = async () => {
      await p.getByText(/飞书离线回放 · 待核对/).click();
      await p.getByText(/个人单聊关联 ·/).click();
    };
    await open();
    const enter = async () => {
      await click("核对关联");
      const query = await p
        .locator("code")
        .filter({ hasText: /link / })
        .innerText();
      const code = (await s.server.terminal(query)).split(" ").at(-1);
      await p.getByLabel("单聊核对码").fill(code);
      return code;
    };
    const code = await enter();
    let count = 0;
    await p.route("**/api/v1/feishu-links", async (r) => {
      if (r.request().method() !== "POST") return r.continue();
      count++;
      assert.ok((await r.fetch()).ok());
      await r.abort();
    });
    await click("确认关联");
    await p.getByText(/关联待查编号/).waitFor();
    await p.getByText(/无法确认结果/).waitFor();
    assert.ok(
      !(
        await p.evaluate(
          () => JSON.stringify(sessionStorage) + JSON.stringify(localStorage),
        )
      ).includes(code),
    );
    await p.unroute("**/api/v1/feishu-links");
    await p.reload();
    await open();
    await click("查询关联回执");
    await p.getByText(/确认关联已受理/).waitFor();
    assert.equal(count, 1);
    await click("选为新消息目标");
    await click("切换目标");
    await p.getByText(/切换目标已受理/).waitFor();
    assert.equal((await l.state()).chats[0].selected, work);
    await x.feed([
      direct("later", "alice", "待核实"),
      direct("linkb", "bob", "/link"),
    ]);
    await click("重新读取回放文件");
    await click("确认重读");
    await p.getByText(/回放结束.*新收 2/).waitFor();
    await enter();
    await p.getByText(/将替换.*alice/).waitFor();
    await click("确认关联");
    await p.getByText(/个人单聊关联 · bob/).waitFor();
    await p.getByText(/原单聊关联已失效/).waitFor();
    assert.ok(await p.getByText("核对入队", { exact: true }).isDisabled());
    await click("核对解除");
    await click("解除关联");
    await p.getByText(/解除关联已受理/).waitFor();
    assert.equal((await l.state()).active, null);
    assert.equal(await p.getByLabel("任务内容").inputValue(), "保留这条草稿");
    assert.equal(
      await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
      0,
    );
  },
);
test("Feishu link: same chat relink never reauthorizes pending messages, same id never rebinds", async (t) => {
  const x = await setup(t, [direct("a", "alice", "/link")]);
  const s = await x.start();
  await s.ready();
  const l = links(s);
  const { threadId } = await s.c.create();
  async function pick() {
    const p = await l.state();
    await l.request(await l.confirm(p, p.chats[0]));
    const q = await l.state();
    await l.request(l.command(q, "select", q.chats[0], { threadId }));
  }
  await pick();
  const message = direct("once", "alice", "original");
  const pending = await l.replay([message], x);
  const row = pending.items[0];
  assert.equal(row.threadId, threadId);
  const active = await l.state();
  await l.request(l.command(active, "revoke", active.chats[0]));
  await l.replay([direct("again", "alice", "/link")], x);
  await pick();
  const after = await l.replay([message, direct("new", "alice", "next")], x);
  assert.equal(after.duplicates, 1);
  assert.equal(after.items[0].id, row.id);
  await s.submit(s.command(row), 409);
  await s.submit(s.command(row, "cancel"));
  const fresh = (await s.inbox()).items[0];
  assert.equal(fresh.threadId, threadId);
  assert.equal(fresh.blocked, false);
  const oldState = await l.state();
  await l.request(
    l.command(oldState, "select", oldState.chats[0], { threadId: null }),
  );
  assert.equal((await s.inbox()).items[0].threadId, threadId);
  await s.submit(s.command(fresh));
});
test(
  "Feishu link: v20 upgrade preserves original DM, topic, pending input and receipt",
  { skip: !process.env.LUMO_REPLAY_BINARY },
  async (t) => {
    const items = [
      direct("old", "alice", "my own"),
      message("old-topic", "bob", "topic"),
      direct("old-wait", "alice", "pending"),
    ];
    const x = await setup(t, items);
    const legacy = await x.start(resolve(process.env.LUMO_REPLAY_BINARY));
    const page = await legacy.ready();
    const cmd = legacy.command(page.items[0]);
    const own = await legacy.submit(cmd);
    const topic = await legacy.submit(legacy.command(page.items[1]));
    const work = await legacy.c.create();
    await legacy.server.stop();
    await x.feed([...items, direct("challenge", "alice", "/link")]);
    const s = await x.start();
    const after = await s.ready();
    assert.equal(after.duplicates, 3);
    assert.equal(after.pending, 1);
    assert.equal(after.items[0].threadId, own.threadId);
    assert.deepEqual(await s.submit(cmd), own);
    const l = links(s);
    const state = await l.state();
    assert.deepEqual(state.chats[0].sessions, [own.threadId]);
    await l.request(await l.confirm(state, state.chats[0]));
    const current = await l.state();
    assert.deepEqual(current.chats[0].sessions, [own.threadId, work.threadId]);
    await l.request(
      l.command(current, "select", current.chats[0], {
        threadId: topic.threadId,
      }),
      409,
    );
  },
);
test("Feishu link: repair file on the same boot, one restart per observed batch", async (t) => {
  const event = direct("saved", "alice", "mine");
  const x = await setup(t, [event]);
  const s = await x.start();
  const page = await s.ready();
  const { serverId, epoch, bootId } = s.a.hello;
  const reload = async (cmd) =>
    post(s.a.url + "feishu-restart", cmd, s.a.headers);
  const batch = async () => (await s.c.read("feishu?links=true")).batch;
  const cmd = {
    serverId,
    epoch,
    bootId,
    batch: await batch(),
    requestId: crypto.randomUUID(),
  };
  await writeFile(join(x.home, "events.jsonl"), "broken");
  const race = await Promise.all([
    reload(cmd),
    reload({ ...cmd, requestId: crypto.randomUUID() }),
  ]);
  assert.deepEqual(race.map((r) => r.status).sort(), [200, 409]);
  assert.equal((await s.ready()).state, "failed");
  assert.equal((await reload(cmd)).status, 409);
  const failed = await batch();
  assert.notEqual(failed, cmd.batch);
  await x.feed([event, direct("fresh", "alice", "new")]);
  const recovery = { ...cmd, batch: failed, requestId: crypto.randomUUID() };
  assert.equal(
    (await reload({ ...recovery, bootId: crypto.randomUUID() })).status,
    409,
  );
  assert.equal((await reload(recovery)).status, 200);
  const ok = await s.ready();
  assert.equal(ok.state, "finished");
  assert.equal(ok.duplicates, 1);
  assert.equal(ok.pending, 2);
  assert.equal(ok.items[0].id, page.items[0].id);
  assert.equal((await s.c.board()).threads.length, 0);
});
test("Feishu link: closing an unaccepted request fences late confirmation and cross-operation reuse", async (t) => {
  const x = await setup(t, [
    direct("a", "alice", "/link"),
    direct("chat", "alice", "hi"),
  ]);
  const s = await x.start();
  const inbox = await s.ready();
  const l = links(s);
  const page = await l.state();
  const cmd = await l.confirm(page, page.chats[0]);
  async function close({ serverId, epoch, bootId, requestId }) {
    const reply = await post(
      s.a.url + "requests/close",
      { serverId, epoch, bootId, requestId },
      s.a.headers,
    );
    assert.equal(reply.status, 200);
    return (await reply.json()).closed;
  }
  assert.ok(await close(cmd));
  assert.equal((await l.request(cmd, 409)).code, "closed");
  assert.deepEqual(await l.state(), page);
  const c = s.c.command({ kind: "create", project: null });
  await s.c.issue(c);
  assert.equal(
    (await l.request({ ...cmd, requestId: c.requestId }, 409)).code,
    "reused",
  );
  const fresh = { ...cmd, requestId: crypto.randomUUID() };
  await l.request(fresh);
  assert.equal(await close(fresh), false);
  assert.equal(
    (
      await s.submit(
        { ...s.command(inbox.items[0]), requestId: fresh.requestId },
        409,
      )
    ).code,
    "reused",
  );
  assert.equal((await s.inbox()).pending, 1);
});
test("Feishu link: original receipt after restart never reactivates a revoked link", async (t) => {
  const x = await setup(t, [direct("a", "alice", "/link")]);
  const s = await x.start();
  await s.ready();
  const l = links(s);
  const page = await l.state();
  const cmd = await l.confirm(page, page.chats[0]);
  const receipt = await l.request(cmd);
  const linked = await l.state();
  await l.request(l.command(linked, "revoke", linked.chats[0]));
  const revoked = await l.state();
  await s.server.stop();
  const next = await x.start();
  await next.ready();
  const { serverId, epoch, requestId } = cmd;
  assert.deepEqual(
    await next.c.read(
      "feishu-links/" +
        requestId +
        "?" +
        new URLSearchParams({ serverId, epoch }),
    ),
    receipt,
  );
  const after = links(next);
  assert.deepEqual(await after.request(cmd), receipt);
  assert.notEqual(next.a.hello.bootId, revoked.bootId);
  assert.deepEqual(await after.state(), {
    ...revoked,
    bootId: next.a.hello.bootId,
  });
  assert.equal(revoked.active, null);
  assert.equal(revoked.chats[0].ticket, null);
  await after.request({ ...cmd, requestId: crypto.randomUUID() }, 409);
});
test("Feishu: ordinary server never admits replay actions", async (t) => {
  const x = await fixture(t, ["--demo-agent", "--disable-codex"]);
  const server = await x.start();
  const { url, headers, hello } = await login(server);
  assert.ok(!hello.capabilities.includes("feishu.replay"));
  assert.ok(!hello.capabilities.includes("feishu.links"));
  assert.equal((await fetch(url + "feishu-links", { headers })).status, 403);
  assert.equal((await fetch(url + "feishu", { headers })).status, 403);
  assert.equal((await (await connect(server)).board()).threads.length, 0);
});
test("Feishu: one decision wins, closed request cannot arrive late and an empty scope stays empty", async (t) => {
  const x = await setup(t, [message("a"), message("b")]);
  const s = await x.start();
  const p = await s.ready();
  const cmd = s.command(p.items[0]);
  const { serverId, epoch, bootId, requestId } = cmd;
  assert.equal(
    (
      await post(
        s.a.url + "requests/close",
        { serverId, epoch, bootId, requestId },
        s.a.headers,
      )
    ).status,
    200,
  );
  assert.equal((await s.submit(cmd, 409)).code, "closed");
  const cancel = s.command(p.items[0], "cancel");
  const r = await s.submit(cancel);
  assert.equal(r.threadId, null);
  assert.equal(r.enqueued, false);
  assert.deepEqual(await s.submit(cancel), r);
  assert.equal(
    (await s.submit({ ...cancel, decision: "enqueue" }, 409)).code,
    "reused",
  );
  assert.equal((await s.c.board()).threads.length, 0);
  const row = (await s.inbox()).items[0];
  assert.ok(!row.blocked);
  const race = await Promise.all(
    ["enqueue", "cancel"].map((d) =>
      post(s.a.url + "feishu", s.command(row, d), s.a.headers),
    ),
  );
  assert.deepEqual(race.map((v) => v.status).sort(), [200, 409]);
  assert.equal((await s.inbox()).pending, 0);
  assert.equal((await s.c.board()).threads.length, Number(race[0].ok));
});
test(
  "Feishu: replay inbox is recoverable after lost post and page reload on a narrow display",
  { skip: !process.env.LUMO_FEISHU_BROWSER },
  async (t) => {
    const x = await setup(t, [message("z1"), message("z2")]);
    const s = await x.start();
    await s.ready();
    await s.c.create();
    const original = await s.c.thread();
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const p = await browser.newPage({ viewport: { width: 360, height: 780 } });
    p.setDefaultTimeout(8000);
    await p.goto(s.server.base);
    await p.getByLabel("配对码").fill(await s.server.pair());
    await p.getByText("连接主机", { exact: true }).click();
    await p.getByLabel("任务内容").fill("保留输入");
    const summary = p.getByText(/飞书离线回放 · 待核对/);
    await summary.click();
    const row = p.getByRole("region", { name: "收件 z1" });
    await row.getByText("输入z1", { exact: true }).waitFor();
    const second = p.getByRole("region", { name: "收件 z2" });
    assert.ok(await second.getByText("核对入队").isDisabled());
    await row.getByText("核对入队").click();
    assert.equal((await s.c.board()).threads.length, 1);
    let writes = 0;
    await p.route("**/api/v1/feishu", async (route) => {
      if (route.request().method() !== "POST") return route.continue();
      writes++;
      const response = await route.fetch();
      assert.ok(response.ok());
      await route.abort();
    });
    await row.getByText("确认原文入队").click();
    await p.getByText(/未能连接主机/).waitFor();
    await p.reload();
    await summary.click();
    await p.getByText("查询收件回执").click();
    await p.getByText(/已确认入队/).waitFor();
    await p.getByText("定位接收对话").click();
    await p.getByText("模拟回复 · 输入z1", { exact: true }).waitFor();
    assert.equal(writes, 1);
    assert.equal((await s.c.board()).threads.length, 2);
    await p.locator("#thread").selectOption(original.id);
    assert.equal(await p.getByLabel("任务内容").inputValue(), "保留输入");
    await p.unroute("**/api/v1/feishu");
    await second.getByText("取消收件").click();
    const response = p.waitForResponse(
      (r) => r.url().endsWith("/feishu") && r.request().method() === "POST",
    );
    await second.getByText("确认取消本条").click();
    const res = await response;
    if (!res.ok())
      t.diagnostic(
        JSON.stringify({
          submitted: res.request().postDataJSON(),
          current: (await s.inbox()).items[0],
          problem: await res.json(),
        }),
      );
    assert.equal(res.status(), 200);
    await p.getByText(/已取消收件/).waitFor();
    assert.equal((await s.inbox()).pending, 0);
    assert.equal(
      await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
      0,
    );
  },
);
async function localSocket(t) {
  const wss = new WebSocketServer({ host: "127.0.0.1", port: 0 });
  await once(wss, "listening");
  t.after(() => {
    for (const c of wss.clients) c.terminate();
    wss.close();
  });
  const sockets = [];
  const responses = [];
  wss.on("connection", (socket) => {
    sockets.push(socket);
    socket.on("message", (bytes) => {
      const f = Frame.decode(bytes);
      if (f.method === 1)
        responses.push(JSON.parse(Buffer.from(f.payload).toString()).code);
    });
  });
  return { wss, sockets, responses };
}
test(
  "Feishu: v21 replay grant and selected target stay isolated from a live message with identical IDs",
  { skip: !process.env.LUMO_LINK_BINARY },
  async (t) => {
    const { wss, sockets, responses } = await localSocket(t);
    const x = await setup(t, [direct("ticket", "ou_a", "/link")]);
    const old = await x.start(resolve(process.env.LUMO_LINK_BINARY));
    await old.ready();
    const { threadId } = await old.c.create();
    const l = links(old);
    const page = await l.state();
    const grant = await l.confirm(page, page.chats[0]);
    const receipt = await l.request(grant);
    const active = await l.state();
    await l.request(l.command(active, "select", active.chats[0], { threadId }));
    const msg = direct("same", "ou_a", "offline");
    const pending = await l.replay([msg], x);
    assert.equal(pending.items[0].threadId, threadId);
    await old.server.stop();
    const component = join(x.home, "adapter"),
      key = join(x.home, "credential");
    await mkdir(component);
    await symlink(process.execPath, join(component, "node"));
    await symlink(
      resolve("apps/feishu/test/connect.mjs"),
      join(component, "connect.mjs"),
    );
    await writeFile(
      key,
      JSON.stringify({
        appId: source.appId,
        appSecret: "synthetic-" + wss.address().port,
      }),
      { mode: 0o600 },
    );
    const replay = x.args.splice(
      2,
      x.args.length - 2,
      "--feishu-component",
      component,
      "--feishu-credential",
      key,
      "--feishu-review",
    );
    const live = await x.start();
    const { serverId, epoch, bootId, capabilities } = live.a.hello;
    assert.ok(!capabilities.includes("feishu.links"));
    for (const path of ["feishu", "feishu-links"])
      assert.equal(
        (await fetch(live.a.url + path, { headers: live.a.headers })).status,
        403,
      );
    const state = () => live.c.read("feishu-connection");
    assert.equal((await state()).appId, "");
    for (const operation of ["save", "start"]) {
      const r = await post(
        live.a.url + "feishu-connection",
        {
          serverId,
          epoch,
          bootId,
          requestId: crypto.randomUUID(),
          operation,
          confirmed: operation === "start",
          version: (await state()).version,
          ...source,
        },
        live.a.headers,
      );
      assert.equal(r.status, 200);
    }
    await until(async () => (await state()).state === "connected");
    sockets[0].send(frame(direct("same", "ou_a", "live"), 1));
    await until(() => responses.length);
    assert.deepEqual(responses, [200]);
    const view = await state();
    assert.equal(view.total, 1);
    assert.equal(view.recent[0].text, "live");
    const board = await live.c.board();
    assert.equal(board.threads.length, 1);
    assert.equal(board.threads[0].runs.length, 0);
    assert.deepEqual(board.threads[0].queue.items, []);
    const pendingLive = await live.c.read("feishu-inbox");
    assert.equal(pendingLive.pending, 1);
    const item = pendingLive.items[0];
    assert.equal(item.threadId, null);
    assert.notEqual(item.scope, pending.items[0].scope);
    const cmd = {
      ...live.command(item),
      connectionVersion: pendingLive.connectionVersion,
    };
    const res = await post(live.a.url + "feishu-inbox", cmd, live.a.headers);
    assert.equal(res.status, 200);
    const liveThread = (await res.json()).threadId;
    assert.ok(liveThread);
    assert.notEqual(liveThread, threadId);
    await live.server.stop();
    x.args.splice(2, x.args.length - 2, ...replay);
    const next = await x.start();
    const inbox = await next.ready();
    assert.equal(inbox.duplicates, 1);
    assert.equal(inbox.items[0].id, pending.items[0].id);
    assert.equal(inbox.items[0].threadId, threadId);
    assert.equal(inbox.items[0].text, "offline");
    const restored = links(next);
    assert.deepEqual(await restored.request(grant), receipt);
    const snapshot = await restored.state();
    const owner = snapshot.chats[0];
    assert.equal(owner.selected, threadId);
    assert.ok(!owner.sessions.includes(liveThread));
    await restored.request(
      restored.command(snapshot, "select", owner, { threadId: liveThread }),
      409,
    );
    assert.equal((await restored.state()).chats[0].selected, threadId);
    assert.equal(
      (
        await fetch(next.a.url + "feishu-connection", {
          headers: next.a.headers,
        })
      ).status,
      403,
    );
  },
);
async function socketReplay(t, n) {
  const { wss, sockets, responses } = await localSocket(t);
  const x = await setup(
    t,
    Array.from({ length: n }, () => ({ port: wss.address().port })),
    resolve("apps/feishu/test/loopback.mjs"),
  );
  const s = await x.start();
  await until(() => sockets.length);
  const db = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  t.after(() => db.close());
  return { s, sockets, responses, db };
}
test("Feishu SDK: WS acknowledgement waits for SQLite, reconnect redelivery does not duplicate", async (t) => {
  const { s, sockets, responses, db } = await socketReplay(t, 2);
  db.exec("BEGIN IMMEDIATE");
  sockets[0].send(frame(message("m1"), 1));
  await delay(250);
  assert.deepEqual(responses, []);
  assert.equal(db.prepare("select count(*) as n from replay_inbox").get().n, 0);
  db.exec("ROLLBACK");
  await until(() => responses.length);
  assert.deepEqual(responses, [200]);
  assert.equal(db.prepare("select count(*) as n from replay_inbox").get().n, 1);
  sockets[0].terminate();
  await until(() => sockets.length === 2);
  sockets[1].send(frame(message("m1"), 2));
  const page = await s.ready();
  assert.equal(page.pending, 1);
  assert.equal(page.duplicates, 1);
  assert.equal(page.state, "finished");
  assert.deepEqual(responses, [200, 200]);
  assert.equal((await s.c.board()).threads.length, 0);
});
test("Feishu SDK: failed inbox transaction never produces success acknowledgement", async (t) => {
  const { s, sockets, responses, db } = await socketReplay(t, 1);
  db.exec(
    "CREATE TRIGGER reject_message BEFORE INSERT ON replay_inbox BEGIN SELECT RAISE(ABORT,'blocked'); END;",
  );
  sockets[0].send(frame(message("lost"), 1));
  const page = await s.ready();
  assert.equal(page.state, "failed");
  assert.equal(page.pending, 0);
  assert.equal(
    db.prepare("select count(*) as n from replay_bindings").get().n,
    0,
  );
  assert.ok(!responses.includes(200));
});
for (const signal of ["SIGTERM", "SIGKILL"])
  test("Feishu SDK: disconnect after server " + signal, async (t) => {
    const { s, sockets } = await socketReplay(t, 1);
    const exited = once(s.server.p, "exit");
    const disconnected = once(sockets[0], "close", {
      signal: AbortSignal.timeout(4000),
    });
    s.server.p.kill(signal);
    await disconnected;
    const [code] = await exited;
    if (signal === "SIGTERM") assert.equal(code, 0);
  });
test("Feishu: review and receipt roll back together, same text with new id survives", async (t) => {
  const x = await setup(t, [
    message("one", "ou_a", "", "oc_dm", "相同"),
    message("two", "ou_a", "", "oc_dm", "相同"),
    message("three", "ou_b", "", "oc_dm", "同一单聊换人"),
  ]);
  const s = await x.start();
  const page = await s.ready();
  assert.equal(page.pending, 2);
  assert.equal(page.conflicts, 1);
  const cmd = s.command(page.items[0]);
  const db = new DatabaseSync(join(x.db, "lumo.sqlite3"));
  t.after(() => db.close());
  db.exec(
    "CREATE TRIGGER abort_review BEFORE UPDATE OF receipt ON replay_inbox BEGIN SELECT RAISE(ABORT,'blocked'); END;",
  );
  const res = await post(s.a.url + "feishu", cmd, s.a.headers);
  assert.ok([500, 503].includes(res.status));
  assert.equal((await s.inbox()).pending, 2);
  assert.equal((await s.c.board()).threads.length, 0);
  assert.equal(
    (await readdir(x.db)).filter((p) => p.startsWith("scratch-")).length,
    0,
  );
  db.exec("DROP TRIGGER abort_review");
  const committed = await s.submit(cmd);
  assert.equal(committed.enqueued, true);
  assert.equal((await s.inbox()).items[0].messageId, "two");
});
test(
  "Feishu: packaged sample continues from WKWebView to Chromium in exactly one topic",
  {
    skip:
      !packaged ||
      !process.env.LUMO_DESKTOP_PROBE ||
      !process.env.LUMO_FEISHU_BROWSER,
  },
  async (t) => {
    const { start, db, home } = await fixture(t, [
      "--desktop",
      "--demo-agent",
      "--disable-codex",
      "--feishu-replay",
      resolve(packaged, "example.jsonl"),
      "--feishu-node",
      resolve(packaged, "node"),
      "--feishu-entry",
      resolve(packaged, "replay.mjs"),
    ]);
    const s = await start(),
      c = await connect(s);
    await until(async () => (await c.read("feishu")).state === "finished");
    const first = await c.read("feishu");
    assert.equal(first.pending, 5);
    assert.equal(first.duplicates, 1);
    assert.equal(new Set(first.items.map((i) => i.scope)).size, 4);
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const p = await browser.newPage();
    p.setDefaultTimeout(9000);
    await p.goto(s.base);
    await p.getByLabel("配对码").fill(await s.pair());
    await p.getByText("连接主机", { exact: true }).click();
    await p.getByText(/飞书离线回放 · 待核对 5/).click();
    const { stdout } = await promisify(execFile)(
      process.env.LUMO_DESKTOP_PROBE,
      ["--connect", db],
      {
        env: { HOME: home, PATH: process.env.PATH, LUMO_PROBE: "inbox" },
        timeout: 30000,
      },
    );
    assert.match(stdout, /desktop topic received/);
    assert.match(stdout, /desktop ready/);
    await p.getByText("模拟回复 · 汇总本周进展", { exact: true }).waitFor();
    await p.getByText("刷新收件箱").click();
    const next = p.getByRole("region", { name: "收件 om_d", exact: true });
    await next.getByText("核对入队").click();
    await next.getByText("确认原文入队").click();
    await p.getByText("模拟回复 · 补充发布说明", { exact: true }).waitFor();
    const { threads } = await c.board();
    assert.equal(threads.length, 1);
    assert.equal(threads[0].runs.length, 2);
    assert.equal((await c.read("feishu")).pending, 3);
  },
);
test("Feishu: failed component leaves Web tasks available", async (t) => {
  const x = await setup(t, [], resolve("apps/feishu/absent.ts"));
  const s = await x.start();
  assert.equal((await s.ready()).state, "failed");
  await s.c.create();
  assert.equal((await s.c.board()).threads.length, 1);
});

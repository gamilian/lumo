import { test } from "node:test";
import { setup } from "./agent-fixture.mjs";
import assert from "node:assert/strict";
import { login, post } from "./fixture.mjs";
import {
  unlink,
  mkdir,
  symlink,
  writeFile,
  readFile,
  access,
} from "node:fs/promises";
import { join } from "node:path";

import { connect, send, stop, until } from "./tasks-client.mjs";
test("models: Pi only returns permitted identifiers, rejects ambiguous results and creates no task", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  const { headers, url, hello } = await login(s);
  const { serverId, epoch, bootId } = hello;
  const file = join(fx.home, "pi", "probe.json");
  const query = async (status, overrides = {}) => {
    const res = await post(
      url + "agent-models",
      { serverId, epoch, bootId, instance: "pi", ...overrides },
      headers,
    );
    assert.equal(res.status, status);
    return res.json();
  };
  const row = {
    provider: "local",
    id: "fixture",
    name: "Model",
    apiKey: "PRIVATE_FIELD",
  };
  await writeFile(file, JSON.stringify([row, { ...row, provider: "unknown" }]));
  await query(409, { bootId: crypto.randomUUID() });
  await query(409, { instance: "claude" });
  const result = await query(200);
  assert.deepEqual(
    result.models.map((m) => m.id),
    ["local/fixture"],
  );
  assert.doesNotMatch(JSON.stringify(result), /PRIVATE_FIELD|unknown/);
  await writeFile(file, JSON.stringify([row, row]));
  await query(409);
  await writeFile(file, "[]");
  assert.deepEqual((await query(200)).models, []);
  assert.deepEqual((await c.board()).threads, []);
  await assert.rejects(access(join(fx.home, "pi", "operations")));
});
test("model change: original session, unchanged recipient, idle only, concurrent choice and stale input", async (t) => {
  const fx = await setup(t);
  const p = fx.entries.find((x) => x.id === "pi");
  p.models.push("local/second", "local/third", "other/second");
  await fx.save();
  const s = await fx.start(),
    c = await connect(s);
  await create(c, "pi");
  const control = (v, operation) =>
    c.command({
      kind: "control",
      threadId: v.id,
      boundary: v.boundary,
      operation,
    });
  const change = (v, model) =>
    control(v, {
      kind: "changeModel",
      version: v.version,
      queueVersion: v.queue.version,
      model,
    });
  await c.issue(c.command(send(await c.thread(), "first")));
  const running = await phase(c, "running");
  await c.issue(change(running, "local/second"), 409);
  const idle = await phase(c, "completed");
  await c.issue(change(idle, "other/second"), 409);
  await c.issue(change(idle, "local/unregistered"), 409);
  const choices = [change(idle, "local/second"), change(idle, "local/third")];
  const receipts = await Promise.all(
    choices.map((x) => c.issue(x, [200, 409])),
  );
  assert.equal(receipts.filter((x) => x.cursor).length, 1);
  const index = receipts.findIndex((x) => x.cursor);
  assert.deepEqual(await c.issue(choices[index]), receipts[index]);
  const changed = await c.thread();
  assert.equal(changed.model, choices[index].action.operation.model);
  assert.equal(changed.runs.length, 1);
  await c.issue(c.command(send(idle, "old draft")), 409);
  await c.issue(
    control(idle, { kind: "enqueue", prompt: "stale queued" }),
    409,
  );
  await c.issue(c.command(send(changed, "second")));
  await until(async () => (await c.thread()).runs[1]?.phase === "completed");
  const rows = (await readFile(join(p.home, "operations"), "utf8"))
    .trim()
    .split("\n")
    .map((x) => JSON.parse(x));
  assert.equal(rows.length, 2);
  assert.equal(rows[1].session, rows[0].session);
  assert.equal(rows[1].model, changed.model.split("/")[1]);
  assert.equal(rows[1].message, "second");
  const v = await c.thread();
  await c.issue(control(v, { kind: "pause", queueVersion: v.queue.version }));
  await c.issue(control(v, { kind: "enqueue", prompt: "pinned" }));
  await c.issue(change(await c.thread(), "local/fixture"), 409);
});
async function skillsFixture(t) {
  const fx = await setup(t),
    server = await fx.start(),
    c = await connect(server);
  await create(c);
  const thread = await c.thread(),
    {
      url,
      headers,
      hello: { serverId, epoch, bootId },
    } = await login(server);
  const skill = async (base, dir, body) => {
    const root = join(base, dir);
    await mkdir(root, { recursive: true });
    const file = join(root, "SKILL.md");
    await writeFile(
      file,
      "---\nname: audit\ndescription: Test only\n---\n" + body,
    );
    return file;
  };
  const home = join(fx.home, "claude");
  const original = await skill(home, ".claude/skills/a", "host rules");
  await skill(thread.workspace, ".agents/skills/b", "project rules");
  await skill(join(fx.home, "pi"), ".agents/skills/x", "other instance");
  await symlink("a", join(home, ".claude/skills/alias"));
  await symlink(home, join(thread.workspace, ".agents/skills/outside"));
  const browse = async (key, status = 200) => {
    const res = await post(
      url + "skills",
      { serverId, epoch, bootId, threadId: thread.id, key },
      headers,
    );
    assert.equal(res.status, status);
    return res.json();
  };
  const control = (operation) =>
    c.command({
      kind: "control",
      threadId: thread.id,
      boundary: thread.boundary,
      operation,
    });
  const state = async () =>
    (await c.read("tasks?files=true&attachments=true&skills=true")).threads[0];
  return {
    c,
    server,
    thread,
    browse,
    original,
    control,
    state,
    log: join(home, "evidence"),
  };
}
test("skills: same name, safe aliases, changed file, single use and immutable queue snapshot", async (t) => {
  const { c, thread, browse, original, control, state, log } =
    await skillsFixture(t);
  const list = await browse();
  assert.equal(list.items.length, 2);
  assert.deepEqual(
    list.items.map((x) => x.name),
    ["audit", "audit"],
  );
  assert.equal(new Set(list.items.map((x) => x.source)).size, 2);
  assert.doesNotMatch(JSON.stringify(list), /host rules|other instance/);
  const files = await Promise.all(
    list.items.map(async (x) => (await browse(x.key)).file),
  );
  await writeFile(original, "changed rules");
  await browse(list.items.find((x) => x.source.includes(".claude")).key, 409);
  await c.issue(control({ kind: "pause", queueVersion: thread.queue.version }));
  const enqueue = () => control({ kind: "enqueue", prompt: "use both", files });
  const bad = enqueue();
  bad.action.operation.files = structuredClone(files);
  bad.action.operation.files[1].attachment.skill.source = "forged";
  await c.issue(bad, [400, 409]);
  const requests = [enqueue(), enqueue()];
  const results = await Promise.all(
    requests.map((x) => c.issue(x, [200, 409])),
  );
  assert.equal(results.filter((r) => r.itemId).length, 1);
  const win = results.findIndex((r) => r.itemId);
  assert.deepEqual(await c.issue(requests[win]), results[win]);
  const q = (await state()).queue;
  assert.deepEqual(q.items[0].files, files);
  assert.equal(q.items.length, 1);
  assert.equal((await c.thread()).queue.items[0].files, undefined);
  await c.issue(control({ kind: "release", queueVersion: q.version }));
  await phase(c, "completed");
  await sent(c, "plain");
  const [first, second] = (await readFile(log, "utf8"))
    .trim()
    .split("\n")
    .map(JSON.parse);
  assert.match(first.text, /host rules/);
  assert.match(first.text, /project rules/);
  assert.doesNotMatch(first.text, /changed rules|other instance/);
  assert.equal(second.text, "plain");
});
for (const failure of ["reject", "refuse"])
  test(
    "skills: refused opening allows an explicit recovery with a new selection and preserves original receipt " +
      failure,
    async (t) => {
      const { c, thread, browse, control, state, log } = await skillsFixture(t);
      const file = (await browse((await browse()).items[0].key)).file;
      const refuse = join(log, "..", failure);
      await writeFile(refuse, "yes");
      const cmd = c.command({ ...send(thread, "restore me"), files: [file] });
      const receipt = await c.issue(cmd);
      const queue = await until(async () => {
        const { queue, runs } = await state();
        if (
          ["completed", "interrupted", "failed", "unknown"].includes(
            runs.at(-1)?.phase,
          )
        )
          assert.equal(queue.drafts.length, 1, JSON.stringify(runs));
        return queue.drafts.length && queue;
      });
      const take = control({
        kind: "take",
        id: queue.drafts[0].id,
        queueVersion: queue.version,
        withAttachments: true,
      });
      const result = await c.issue(take);
      assert.deepEqual(await c.issue(take), result);
      assert.equal(result.files[0].version, file.version);
      assert.notEqual(
        result.files[0].attachment.skill.selection,
        file.attachment.skill.selection,
      );
      assert.deepEqual(await c.issue(cmd), receipt);
      await c.issue(
        c.command({ ...send(await c.thread(), "stale"), files: [file] }),
        409,
      );
      await unlink(refuse);
      if (failure === "refuse") {
        assert.equal((await state()).workspaceRestricted, true);
        await c.issue(
          c.command({
            ...send(await c.thread(), result.draft),
            files: result.files,
          }),
          409,
        );
        await assert.rejects(access(log));
        return;
      }
      await c.issue(
        c.command({
          ...send(await c.thread(), result.draft),
          files: result.files,
        }),
      );
      await phase(c, "completed");
      assert.match(await readFile(log, "utf8"), /restore me/);
    },
  );
test("goal: stale commands, queue and handoff snapshots, clearing and restart", async (t) => {
  const fx = await setup(t);
  let server = await fx.start(),
    c = await connect(server);
  await create(c);
  const state = async () =>
    (await c.read("tasks?goal=true&instances=true")).threads[0];
  const first = await state();
  assert.deepEqual(first.goal, { version: "0", objective: null });
  const op = (operation, goalVersion) => ({
    ...c.command({
      kind: "control",
      threadId: first.id,
      boundary: first.boundary,
      operation,
    }),
    goalVersion,
  });
  const set = (objective, version) => op({ kind: "goal", objective, version });
  const initial = set("first goal", "0");
  const receipt = await c.issue(initial);
  assert.deepEqual(await c.issue(initial), receipt);
  await c.issue(set("lost", "0"), 409);
  const next = await state();
  assert.equal(next.runs.length, 0);
  assert.equal(next.goal.objective, "first goal");
  assert.equal((await c.thread()).goal, undefined);
  await c.issue(c.command(send(next, "unaware")), 409);
  await c.issue(op({ kind: "pause", queueVersion: next.queue.version }));
  await c.issue(op({ kind: "enqueue", prompt: "queued" }, "1"));
  await c.issue(set("second goal", "1"));
  await c.issue(op({ kind: "enqueue", prompt: "stale" }, "1"), 409);
  const q = (await state()).queue;
  assert.equal(q.items[0].objective, "first goal");
  await c.issue(op({ kind: "release", queueVersion: q.version }));
  await phase(c, "completed");
  const done = await state();
  assert.equal(done.runs[0].prompt, "queued");
  assert.match(done.runs[0].output, /first goal/);
  assert.doesNotMatch(done.runs[0].output, /second goal/);
  const stale = await plan(c, "dsh");
  assert.equal(stale.objective, "second goal");
  await c.issue(set("third goal", "2"));
  await c.issue({ ...stale.send("stale"), goalVersion: "3" }, 409);
  const preview = await plan(c, "dsh");
  await c.issue({ ...preview.send("move"), goalVersion: "3" });
  await phase(c, "completed");
  const moved = await state();
  assert.equal(moved.instance, "dsh");
  assert.equal(moved.goal.objective, "third goal");
  assert.match(moved.runs.at(-1).output, /third goal/);
  await server.stop();
  server = await fx.start();
  c = await connect(server);
  assert.deepEqual((await state()).goal, moved.goal);
  await confirm(c, "dsh");
  const clear = set(null, "3");
  clear.action.boundary = moved.boundary;
  await c.issue(clear);
  const cleared = await state();
  assert.equal(cleared.goal.objective, null);
  assert.equal(cleared.runs.length, 2);
  await c.issue({ ...c.command(send(cleared, "done")), goalVersion: "4" });
  await phase(c, "completed");
  assert.doesNotMatch((await state()).runs.at(-1).output, /third goal/);
});
test("rewind: fresh session takes the recovered skill only after confirmation, stale selection stays spent", async (t) => {
  const { c, thread, browse, state, log } = await skillsFixture(t);
  const file = (await browse((await browse()).items[0].key)).file;
  await c.issue(c.command({ ...send(thread, "before edit"), files: [file] }));
  const done = await phase(c, "completed");
  const receipt = await c.issue(rewind(c, done, done.runs[0]));
  assert.notEqual(
    receipt.files[0].attachment.skill.selection,
    file.attachment.skill.selection,
  );
  const sendTo = (p, files, authorize) => {
    const cmd = p.send("after edit", authorize);
    cmd.action.operation.files = files;
    cmd.action.operation.confirmFiles = true;
    return cmd;
  };
  const other = await plan(c, "dsh", true);
  await c.issue(sendTo(other, receipt.files, true), 409);
  const p = await plan(c, "claude", true);
  const req = sendTo(p, receipt.files, true);
  await c.issue(sendTo(p, [file], true), 409);
  const missing = structuredClone(req);
  missing.action.operation.confirmFiles = false;
  await c.issue(missing, 409);
  await c.issue(req);
  await phase(c, "completed");
  const runs = (await state()).runs;
  assert.equal(runs.length, 1);
  assert.deepEqual(runs[0].files, receipt.files);
  const calls = (await readFile(log, "utf8"))
    .trim()
    .split("\n")
    .map(JSON.parse);
  assert.equal(calls.length, 2);
  assert.notEqual(calls[0].session, calls[1].session);
  assert.match(calls[1].text, /after edit/);
  assert.match(calls[1].text, /host rules|project rules/);
  assert.doesNotMatch(calls[1].text, /before edit/);
});
for (const [driver, mode] of [
  ["claude", "permission"],
  ["dsh", "permission"],
  ["claude", "ambiguous"],
  ["claude", "form"],
  ["claude", "cancel"],
  ["dsh", "change"],
  ["claude", "reuse"],
  ["claude", "duplicate"],
  ["dsh", "stop"],
])
  test("ACP decision: " + driver + " " + mode, async (t) => {
    const fx = await setup(t),
      server = await fx.start(),
      c = await connect(server),
      peer = await connect(server);
    await create(c, driver);
    const thread = await c.thread();
    const path = join(fx.home, driver, "decision");
    await c.issue(c.command(send(thread, "ask " + mode)));
    const read = async () =>
      (await c.read("tasks?decisions=true")).threads[0].runs[0];
    const run = await until(async () => {
      const r = await read();
      return (
        (r.requests.length ||
          ["completed", "unknown", "failed"].includes(r.phase)) &&
        r
      );
    });
    if (mode === "ambiguous") {
      assert.deepEqual(run.requests, []);
      assert.equal(
        JSON.parse(await readFile(path, "utf8")).result?.outcome?.optionId,
        undefined,
      );
      return;
    }
    assert.equal(run.requests.length, 1);
    const q = run.requests[0];
    const choice = (yes) =>
      c.command({
        threadId: thread.id,
        runId: run.id,
        target: run.target,
        key: q.key,
        ...(mode === "form"
          ? {
              kind: "answer",
              answers: q.questions.map((x) =>
                x.text.includes("Style") ? (yes ? "plain" : "bold") : "note",
              ),
            }
          : { kind: "approve", allow: yes }),
      });
    if (["cancel", "change", "reuse", "duplicate"].includes(mode)) {
      await until(async () => (await read()).output === "cancelled request");
      assert.deepEqual((await read()).requests, []);
      await peer.issue(choice(true), 409);
      if (["reuse", "duplicate"].includes(mode))
        assert.equal(
          JSON.parse(await readFile(path, "utf8")).error.code,
          -32601,
        );
      assert.equal((await read()).decisions[0].delivery, "expired");
      await c.issue(c.command(stop(await c.thread())));
      return;
    }
    if (mode === "stop") {
      await c.issue(c.command(stop(await c.thread())));
      await phase(c, "stopped");
      await peer.issue(choice(true), 409);
      await assert.rejects(access(path));
      return;
    }
    if (mode === "form") {
      assert.equal(q.questions.length, 2);
      const invalid = choice(true);
      invalid.action.answers = ["bad", "bad"];
      await c.issue(invalid, 400);
    } else {
      assert.match(
        q.detail,
        driver === "dsh" ? /target.md/ : /Generate report/,
      );
      assert.doesNotMatch(q.detail, /PRIVATE_BODY/);
      assert.match(q.title, new RegExp(driver));
    }
    const ordinary = c.command({
      kind: "control",
      threadId: thread.id,
      boundary: thread.boundary,
      operation: { kind: "enqueue", prompt: "not an answer" },
    });
    await peer.issue(ordinary);
    assert.equal((await read()).requests.length, 1);
    await assert.rejects(access(path));
    const options = [choice(true), choice(false)];
    const replies = await Promise.all(
      options.map((cmd, i) => [c, peer][i].issue(cmd, [200, 409])),
    );
    assert.equal(replies.filter((x) => x.cursor).length, 1);
    const winner = replies.findIndex((x) => x.cursor);
    assert.deepEqual(await c.issue(options[winner]), replies[winner]);
    await until(async () => (await read()).phase === "completed");
    const result = JSON.parse(await readFile(path, "utf8")).result;
    if (mode === "form")
      assert.deepEqual(result, {
        action: "accept",
        content: { style: winner ? "bold" : "plain", note: "note" },
      });
    else
      assert.deepEqual(result, {
        outcome: { outcome: "selected", optionId: winner ? "no" : "once" },
      });
    assert.equal((await read()).decisions[0].delivery, "unconfirmed");
  });
async function create(c, id = "claude") {
  await c.issue(
    c.command({
      kind: "createCodex",
      model: id === "pi" ? "local/fixture" : "fixture",
      instance: id,
      supervised: false,
    }),
  );
  await confirm(c, id);
}
async function phase(c, name) {
  return until(async () => {
    const t = (await c.read("tasks?instances=true&handoff=true")).threads[0];
    return t.runs.at(-1)?.phase === name && t;
  });
}
for (const id of ["claude", "pi", "dsh"])
  test(
    "agents: " +
      id +
      " disconnect before acknowledgement never binds a session",
    async (t) => {
      const fx = await setup(t),
        c = await connect(await fx.start());
      await create(c, id);
      await c.issue(c.command(send(await c.thread(), "disconnect")));
      const thread = await phase(c, "unknown");
      assert.equal(thread.runs[0].nativeThread, null);
      assert.deepEqual(thread.queue.drafts, []);
    },
  );
async function plan(c, instance, fresh = false) {
  const t = await c.thread();
  const model = instance === "pi" ? "local/fixture" : "fixture";
  const p = await c.read(
    "handoff?" +
      new URLSearchParams({
        threadId: t.id,
        instance,
        model,
        supervised: false,
        fresh,
      }),
  );
  return {
    ...p,
    send: (prompt, authorize = !p.authorized) =>
      c.command({
        kind: "control",
        threadId: t.id,
        boundary: t.boundary,
        operation: {
          kind: "handoff",
          instance,
          model,
          supervised: false,
          preview: p.preview,
          fingerprint: p.recipient.fingerprint,
          boot: p.recipient.boot,
          authorize,
          fresh,
          prompt,
        },
      }),
  };
}
async function sent(c, prompt) {
  await c.issue(c.command(send(await c.thread(), prompt)));
  return phase(c, "completed");
}
test("handoff: preview is local, consent is scoped, switching back only carries missing turns, revocation fences previews", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c);
  const original = await sent(c, "first-constraint");
  const log = join(fx.home, "dsh", "evidence");
  const first = await plan(c, "dsh");
  assert.equal(first.authorized, false);
  assert.equal(first.resume, false);
  assert.match(first.history, /first-constraint/);
  await c.issue(first.send("denied", false), 409);
  await assert.rejects(access(log));
  await sent(c, "second-note");
  await c.issue(first.send("stale"), 409);
  await assert.rejects(access(log));
  const current = await plan(c, "dsh"),
    cmd = current.send("dsh-task");
  const receipt = await c.issue(cmd);
  assert.deepEqual(await c.issue(cmd), receipt);
  let after = await phase(c, "completed");
  assert.equal(after.id, original.id);
  assert.equal(after.workspace, original.workspace);
  assert.equal(after.instance, "dsh");
  assert.equal(after.runs.at(-1).prompt, "dsh-task");
  assert.equal(after.runs.at(-1).handoff.included.length, 2);
  assert.equal(after.grants.length, 1);
  assert.equal(after.grants[0].instance, "dsh");
  assert.match(
    JSON.parse((await readFile(log, "utf8")).trim()).text,
    /second-note/,
  );
  const back = await plan(c, "claude");
  assert.equal(back.resume, true);
  assert.equal(back.authorized, false);
  assert.deepEqual(back.included, [receipt.runId]);
  await c.issue(back.send("new-work"));
  after = await phase(c, "completed");
  assert.equal(after.instance, "claude");
  const auto = await plan(c, "dsh");
  assert.equal(auto.authorized, true);
  assert.ok(auto.resume);
  assert.deepEqual(auto.included, [after.runs.at(-1).id]);
  await c.issue(
    c.command({
      kind: "control",
      threadId: after.id,
      boundary: after.boundary,
      operation: {
        kind: "revokeHandoff",
        version: after.version,
        instance: "dsh",
      },
    }),
  );
  await c.issue(auto.send("old click"), 409);
  const revoked = await plan(c, "dsh");
  assert.equal(revoked.authorized, false);
  await c.issue(revoked.send("unauthorized", false), 409);
  await c.issue(revoked.send("resume"));
  after = await phase(c, "completed");
  assert.equal(after.instance, "dsh");
  assert.equal(after.runs.length, 5);
});
function rewind(c, t, run) {
  return c.command({
    kind: "control",
    threadId: t.id,
    boundary: t.boundary,
    operation: {
      kind: "rewind",
      runId: run.id,
      version: t.version,
      queueVersion: t.queue.version,
    },
  });
}
test("rewind: preserve workspace, fence every old route and old input, only retained history crosses into a new session", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  await create(c);
  const before = await sent(c, "keep");
  const removed = await sent(c, "discard");
  await c.issue((await plan(c, "dsh")).send("lost-task"));
  const switched = await phase(c, "completed");
  const pending = await plan(c, "claude"),
    old = c.command(send(switched, "stale"));
  const cmd = rewind(c, switched, removed.runs[1]);
  const receipt = await c.issue(cmd);
  assert.equal(receipt.draft, "discard");
  assert.deepEqual(receipt.draftScope, {
    instance: "dsh",
    model: "fixture",
    history: "1",
    goal: "0",
  });
  assert.deepEqual(await c.issue(cmd), receipt);
  const read = async () =>
    (await c.read("tasks?instances=true&handoff=true&rewind=true")).threads[0];
  const after = await read();
  assert.equal(after.id, before.id);
  assert.equal(after.workspace, before.workspace);
  assert.equal(after.instance, "dsh");
  assert.equal(after.history.version, "1");
  assert.ok(after.history.needsSession);
  assert.deepEqual(after.grants, []);
  assert.deepEqual(
    after.runs.map((r) => r.prompt),
    ["keep"],
  );
  await c.issue(old, 409);
  await c.issue(pending.send("stale route"), 409);
  await c.issue(c.command(send(after, "no consent")), 409);
  const fresh = await plan(c, "dsh", true);
  assert.equal(fresh.resume, false);
  assert.match(fresh.history, /keep/);
  assert.doesNotMatch(fresh.history, /discard|lost-task/);
  await s.stop();
  const d = await connect(await fx.start());
  assert.deepEqual(await d.issue(cmd), receipt);
  await d.issue(fresh.send("stale boot"), 409);
  await d.issue((await plan(d, "dsh", true)).send("revised"));
  const resumed = await phase(d, "completed");
  assert.notEqual(
    resumed.runs.at(-1).nativeThread,
    switched.runs.at(-1).nativeThread,
  );
  const back = await plan(d, "claude");
  assert.equal(back.resume, false);
  assert.doesNotMatch(back.history, /discard|lost-task/);
  await d.issue(back.send("back"));
  const final = await phase(d, "completed");
  assert.equal(final.runs.length, 3);
  assert.notEqual(final.runs.at(-1).nativeThread, before.runs[0].nativeThread);
});
test("handoff: dropped prompt leaves source and consent untouched and no retry copy", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c);
  await sent(c, "before");
  await c.issue((await plan(c, "dsh")).send("disconnect"));
  const v = await phase(c, "unknown");
  assert.equal(v.instance, "claude");
  assert.deepEqual(v.grants, []);
  assert.equal(v.runs.at(-1).handoff.delivered, false);
  assert.deepEqual(v.queue.drafts, []);
});
test("handoff: suspect credential turns omitted, refused opening recovers input and never advances route", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c);
  await sent(c, "visible");
  await sent(c, "api_key=synthetic-change-me");
  const p = await plan(c, "dsh");
  assert.match(p.history, /visible/);
  assert.doesNotMatch(p.history, /synthetic/);
  assert.equal(p.omitted, "1");
  await writeFile(join(fx.home, "dsh", "refuse"), "yes");
  await c.issue(p.send("retry later"));
  const v = await until(async () => {
    const row = (await c.read("tasks?handoff=true&instances=true")).threads[0];
    return ["failed", "interrupted"].includes(row.runs.at(-1).phase) && row;
  });
  assert.equal(v.instance, "claude");
  assert.deepEqual(v.grants, []);
  assert.equal(v.queue.drafts[0].prompt, "retry later");
  await assert.rejects(access(join(fx.home, "dsh", "evidence")));
});
test("rewind: a new session returning the old identifier cannot receive the revised input", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c);
  const v = await sent(c, "old");
  await c.issue(rewind(c, v, v.runs[0]));
  await writeFile(join(fx.home, "claude", "reuse"), v.runs[0].nativeThread);
  await c.issue((await plan(c, "claude", true)).send("revised"));
  const after = await phase(c, "failed");
  assert.equal(after.queue.drafts[0].prompt, "revised");
  assert.doesNotMatch(
    await readFile(join(fx.home, "claude", "evidence"), "utf8"),
    /revised/,
  );
  assert.ok(
    (await c.read("tasks?rewind=true")).threads[0].history.needsSession,
  );
});
async function fork(c, t, side = true, run = t.runs.at(-1)) {
  const source = t.id,
    anchor = run.id;
  const p = await c.read(
    "fork?" + new URLSearchParams({ source, anchor, side }),
  );
  return {
    ...p,
    command: (prompt = null) =>
      c.command({
        kind: "fork",
        source,
        anchor,
        side,
        preview: p.preview,
        prompt,
      }),
  };
}
async function lookup(c, id, phase) {
  return until(async () => {
    const v = (
      await c.read("tasks?forks=true&instances=true&handoff=true&rewind=true")
    ).threads.find((t) => t.id === id);
    return v && (!phase || v.runs.at(-1)?.phase === phase) && v;
  });
}
test("fork: never dispatch to a parent or sibling native session even on a first attempt", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c);
  const main = await sent(c, "parent");
  const log = join(fx.home, "claude", "evidence"),
    old = await readFile(log, "utf8");
  await writeFile(join(fx.home, "claude", "reuse"), main.runs[0].nativeThread);
  const req = await fork(c, main);
  const { threadId } = await c.issue(req.command("private child input"));
  const failed = await until(async () => {
    const v = await lookup(c, threadId);
    return (
      ["completed", "failed", "interrupted"].includes(v.runs[0].phase) && v
    );
  });
  assert.equal(failed.runs[0].phase, "failed");
  assert.equal(await readFile(log, "utf8"), old);
  assert.equal(failed.queue.drafts[0].prompt, "private child input");
  assert.equal((await lookup(c, main.id)).runs.length, 1);
});
test("fork: concurrent sibling claims allow exactly one prompt for a shared identifier", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c);
  const main = await sent(c, "parent");
  const session = crypto.randomUUID();
  await writeFile(join(fx.home, "claude", "reuse"), session);
  const p = await fork(c, main);
  const children = await Promise.all(
    ["one", "two"].map((text) => c.issue(p.command(text))),
  );
  const states = await until(async () => {
    const rows = await Promise.all(children.map((r) => lookup(c, r.threadId)));
    return (
      rows.every((row) =>
        ["completed", "failed"].includes(row.runs[0].phase),
      ) && rows
    );
  });
  assert.deepEqual(states.map((row) => row.runs[0].phase).sort(), [
    "completed",
    "failed",
  ]);
  const log = await readFile(join(fx.home, "claude", "evidence"), "utf8");
  const prompts = log
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line))
    .filter((row) => row.session === session);
  assert.equal(prompts.length, 1);
  const loser = states.find((row) => row.runs[0].phase === "failed");
  assert.equal(loser.queue.drafts[0].prompt, loser.runs[0].prompt);
  assert.ok(!prompts[0].text.endsWith(loser.runs[0].prompt));
});
test("fork: live first turn, separate sessions, independent stop and follow-up without repeated injection", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c);
  await c.issue(c.command(send(await c.thread(), "wait")));
  const main = await phase(c, "running");
  await until(
    async () => (await lookup(c, main.id)).runs[0].output === "claude wait",
  );
  const p = await fork(c, main);
  assert.match(p.history, /claude wait/);
  assert.equal(p.partial, true);
  const cmd = p.command("side wait"),
    receipt = await c.issue(cmd);
  assert.deepEqual(await c.issue(cmd), receipt);
  const side = await lookup(c, receipt.threadId, "running");
  assert.equal(side.fork.source, main.id);
  assert.equal(side.fork.side, true);
  assert.notEqual(side.workspace, main.workspace);
  assert.notEqual(side.runs[0].nativeThread, main.runs[0].nativeThread);
  assert.deepEqual(side.grants, []);
  await c.issue(c.command(stop(side)));
  await lookup(c, side.id, "stopped");
  const still = await lookup(c, main.id, "running");
  assert.equal(still.boundary, main.boundary);
  assert.equal(still.queue.paused, null);
  await c.issue(c.command(send(await lookup(c, side.id), "follow up")));
  const next = await lookup(c, side.id, "completed");
  assert.equal(next.runs.at(-1).output, "claude follow up");
  assert.equal(next.runs[0].nativeThread, next.runs[1].nativeThread);
  await c.issue(c.command(stop(still)));
  await lookup(c, main.id, "stopped");
});
test("fork: stable point excludes later runs, independent Git checkout and context survive rewind and restart", async (t) => {
  const fx = await setup(t);
  fx.opts.env.PATH = process.env.PATH;
  const s = await fx.start(),
    c = await connect(s);
  const { repo } = await import("./git-fixture.mjs");
  const path = await repo(fx.home, "source");
  assert.ok((await c.add(path)).ok);
  await c.issue(
    c.command({
      kind: "createGit",
      project: path,
      instance: "claude",
      model: "fixture",
      supervised: false,
    }),
  );
  await confirm(c, "claude");
  const main = await sent(c, "first context");
  await writeFile(join(main.workspace, "local-only"), "change");
  const current = await sent(c, "later work");
  const p = await fork(c, current, false, main.runs[0]);
  assert.match(p.history, /first context/);
  assert.doesNotMatch(p.history, /later work/);
  const cmd = p.command(),
    created = await c.issue(cmd);
  const branch = await lookup(c, created.threadId);
  assert.deepEqual(branch.runs, []);
  assert.equal(branch.fork.side, false);
  assert.notEqual(branch.workspace, main.workspace);
  await c.issue(rewind(c, current, main.runs[0]));
  await c.issue(p.command(), 409);
  await s.stop();
  const d = await connect(await fx.start());
  assert.deepEqual(await d.issue(cmd), created);
  const saved = await lookup(d, branch.id);
  assert.equal(saved.fork.anchor, main.runs[0].id);
  assert.equal(saved.fork.historyVersion, "0");
  const r = await d.read("recipient?instance=claude");
  await d.issue(
    d.command({
      kind: "control",
      threadId: branch.id,
      boundary: saved.boundary,
      operation: {
        kind: "confirmRecipient",
        version: saved.version,
        queueVersion: saved.queue.version,
        fingerprint: r.fingerprint,
        boot: r.boot,
      },
    }),
  );
  await d.issue(d.command(send(await lookup(d, branch.id), "new question")));
  const completed = await lookup(d, branch.id, "completed");
  assert.match(completed.runs[0].output, /first context/);
  assert.doesNotMatch(completed.runs[0].output, /later work/);
  assert.notEqual(
    completed.repositories[0].branch,
    current.repositories[0].branch,
  );
  await assert.rejects(access(join(completed.workspace, "local-only")));
  assert.equal(
    await readFile(join(main.workspace, "local-only"), "utf8"),
    "change",
  );
});
const context = async (c) =>
  (await c.read("tasks?context=true&instances=true")).threads[0];
const compact = (c, v) =>
  c.command({
    kind: "control",
    threadId: v.id,
    boundary: v.boundary,
    operation: { kind: "compact", version: v.version },
  });
test("context: ACP usage falling does not imply compaction or acknowledge a prompt", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c, "dsh");
  await sent(c, "usage");
  const row = await context(c);
  assert.equal(row.canCompact, false);
  assert.equal(row.runs[0].context.used, "2100");
  assert.equal(row.runs[0].context.window, "8192");
  assert.deepEqual(row.runs[0].context.events, []);
  await c.issue(compact(c, row), 409);
  await c.issue(c.command(send(row, "/compact")), 409);
  assert.equal((await c.thread()).runs.length, 1);
  await c.issue(c.command(send(row, "usage disconnect")));
  const v = await phase(c, "unknown");
  assert.equal(v.runs[1].nativeThread, null);
});
test("context: Pi auto failure and abort stay distinct from successful work and are durable", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  await create(c, "pi");
  await sent(c, "auto");
  const v = await context(c);
  assert.equal(v.canCompact, true);
  assert.deepEqual(
    v.runs[0].context.events.map((e) => e.state),
    ["failed", "stopped"],
  );
  assert.doesNotMatch(JSON.stringify(v), /internal secret/);
  await s.stop();
  assert.deepEqual(
    (await context(await connect(await fx.start()))).runs[0].context,
    v.runs[0].context,
  );
});
test("context: Pi reservation precedes automatic queue, duplicate receipt cannot replay, manual operation uses original session", async (t) => {
  const fx = await setup(t),
    c = await connect(await fx.start());
  await create(c, "pi");
  await c.issue(c.command(send(await c.thread(), "original")));
  const running = await phase(c, "running");
  const cmd = compact(c, running);
  const scheduled = await c.issue(cmd);
  assert.deepEqual(await c.issue(cmd), scheduled);
  assert.ok((await context(c)).runs[0].context.scheduled);
  await c.issue(
    c.command({
      kind: "control",
      threadId: running.id,
      boundary: running.boundary,
      operation: { kind: "enqueue", prompt: "queued" },
    }),
  );
  const v = await until(async () => {
    const row = await context(c);
    return row.runs.length === 3 && row.runs[2].phase === "completed" && row;
  });
  assert.equal(v.runs[1].id, scheduled.runId);
  assert.equal(v.runs[1].context.manual, true);
  assert.equal(v.runs[1].context.events[0].before, "10300");
  assert.equal(v.runs[1].context.events[0].estimatedAfter, "2900");
  assert.doesNotMatch(JSON.stringify(v), /internal summary/);
  const records = (await readFile(join(fx.home, "pi", "operations"), "utf8"))
    .trim()
    .split("\n")
    .map((s) => JSON.parse(s));
  assert.deepEqual(
    records.map((r) => r.type),
    ["prompt", "compact", "prompt"],
  );
  assert.ok(records.every((r) => r.session === running.runs[0].nativeThread));
});
for (const mode of ["hold", "lost"])
  test(
    "context: Pi manual stop or lost reply pauses queue and never replays " +
      mode,
    async (t) => {
      const fx = await setup(t),
        s = await fx.start(),
        c = await connect(s);
      await create(c, "pi");
      const v = await sent(c, "initial");
      await writeFile(join(fx.home, "pi", mode), "true");
      await c.issue(compact(c, v));
      if (mode === "hold") {
        const running = await until(async () => {
          const row = await context(c);
          return row.runs[1]?.context.events[0]?.state === "running" && row;
        });
        await c.issue(c.command(stop(running)));
      }
      const ended = await phase(c, mode === "hold" ? "stopped" : "unknown");
      assert.ok(ended.queue.paused);
      assert.deepEqual(ended.queue.drafts, []);
      await s.stop();
      const d = await connect(await fx.start());
      assert.equal((await d.thread()).runs.length, 2);
      assert.equal(
        (await readFile(join(fx.home, "pi", "operations"), "utf8"))
          .trim()
          .split("\n").length,
        2,
      );
    },
  );
async function confirm(c, id) {
  const t = await c.thread();
  const r = await c.read("recipient?instance=" + id);
  return c.issue(
    c.command({
      kind: "control",
      threadId: t.id,
      boundary: t.boundary,
      operation: {
        kind: "confirmRecipient",
        version: t.version,
        queueVersion: t.queue.version,
        fingerprint: r.fingerprint,
        boot: r.boot,
      },
    }),
  );
}
for (const id of ["claude", "dsh", "antigravity", "pi"])
  test(
    "agents: " +
      id +
      " isolates transport, waits for terminal evidence, stops and fences old recipients",
    async (t) => {
      const fx = await setup(t),
        s = await fx.start(),
        c = await connect(s);
      const agents = (await c.read("agents")).items;
      assert.equal(agents.length, 4);
      const model = agents.find((a) => a.id === id).models[0];
      await c.issue(
        c.command({
          kind: "createCodex",
          model,
          instance: id,
          supervised: false,
        }),
      );
      await confirm(c, id);
      await c.issue(c.command(send(await c.thread(), "one")));
      await until(async () => (await c.thread()).runs[0].phase === "running");
      const first = await until(async () => {
        const v = await c.thread();
        return v.runs[0].phase === "completed" && v;
      });
      assert.equal(first.runs[0].output, id + " one");
      assert.equal(first.runs[0].steerable, false);
      await c.issue(c.command(send(first, "wait")));
      await until(async () => (await c.thread()).runs[1]?.phase === "running");
      await c.issue(c.command(stop(await c.thread())));
      await until(async () => (await c.thread()).runs[1]?.phase === "stopped");
      await s.stop();
      const d = await connect(await fx.start());
      await d.issue(d.command(send(await d.thread(), "should not start")), 409);
      assert.equal((await d.thread()).runs.length, 2);
    },
  );

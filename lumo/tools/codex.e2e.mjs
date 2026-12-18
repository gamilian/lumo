import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdir, writeFile, readFile, access, rm } from "node:fs/promises";
import { resolve, join } from "node:path";
import { fixture, login, post } from "./fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";
async function peer(t, mode) {
  const { start, home, opts } = await fixture(
    t,
    ["--codex-agent", "--max-runs", "1"],
    true,
  );
  if (mode === "settled") await writeFile(join(home, "finished.pause"), "");
  opts.env.SCENARIO = mode;
  await mkdir(join(home, "bin"));
  await writeFile(
    join(home, "bin/codex"),
    '#!/bin/sh\nexec "' +
      process.execPath +
      '" "' +
      resolve("tools/fixtures/codex.mjs") +
      '"\n',
    { mode: 0o700 },
  );
  const server = await start();
  const a = await connect(server);
  await a.issue(
    a.command({ kind: "createCodex", model: "fixture", supervised: true }),
  );
  await a.confirmRecipient();
  if (mode === "signedOut") await writeFile(join(home, "logout"), "");
  const original = a.command(
    mode.startsWith("refusal") && mode !== "refusalDirect"
      ? {
          kind: "control",
          threadId: (await a.thread()).id,
          boundary: "0",
          operation: { kind: "enqueue", prompt: "held" },
        }
      : send(await a.thread()),
  );
  const receipt = await a.issue(original);
  const wait = async (predicate) =>
    until(async () => {
      const run = (await a.thread()).runs.at(-1);
      return predicate(run) && run;
    });
  const log = async () => {
    const data = await readFile(join(home, "observed.jsonl"), "utf8").catch(
      (e) => {
        if (e.code === "ENOENT") return "";
        throw e;
      },
    );
    return data
      .split("\n")
      .filter(Boolean)
      .map((s) => JSON.parse(s));
  };
  return { start, server, a, original, receipt, wait, log, home };
}
test("Codex defaults: concurrent windows, project scope, pending approval, queue and restart", async (t) => {
  const { server, start, a, wait, home } = await peer(t, "approval");
  await wait((r) => r.requests.length);
  await act(a, { kind: "enqueue", prompt: "keep" });
  const before = await a.thread();
  assert.equal((await a.add(home)).status, 200);
  const {
    url,
    headers,
    hello: { serverId, epoch, bootId },
  } = await login(server);
  const save = (cmd) => post(url + "defaults", cmd, headers);
  const change = {
    requestId: crypto.randomUUID(),
    serverId,
    epoch,
    bootId,
    config: {
      project: "",
      version: "0",
      model: "fixture",
      supervised: false,
      preferQueue: true,
    },
  };
  assert.deepEqual((await a.read("defaults")).entries, []);
  const candidates = [change, { ...change, requestId: crypto.randomUUID() }];
  const results = await Promise.all(candidates.map(save));
  assert.deepEqual(results.map((r) => r.status).sort(), [200, 409]);
  const winner = candidates[results.findIndex((r) => r.ok)];
  const updated = { ...change.config, version: "1" };
  assert.deepEqual(await (await save(winner)).json(), {
    requestId: winner.requestId,
    version: "1",
  });
  assert.equal(
    (await save({ ...winner, config: { ...updated, supervised: true } }))
      .status,
    409,
  );
  const project = {
    ...change.config,
    project: home,
    supervised: true,
    preferQueue: false,
  };
  const write = (config) =>
    save({ ...change, requestId: crypto.randomUUID(), config });
  assert.equal(
    (await write({ ...project, project: home + "/missing" })).status,
    400,
  );
  assert.equal((await write({ ...project, model: "unlisted" })).status, 409);
  assert.equal((await write(project)).status, 200);
  assert.deepEqual(await a.thread(), before);
  await server.stop();
  const next = await start();
  const b = await connect(next);
  assert.deepEqual((await b.read("defaults")).entries, [
    updated,
    { ...project, version: "1" },
  ]);
  const auth = await login(next);
  assert.equal(
    (await post(auth.url + "defaults", winner, auth.headers)).status,
    200,
  );
  assert.equal(
    (
      await post(
        auth.url + "defaults",
        { ...winner, requestId: crypto.randomUUID(), config: updated },
        auth.headers,
      )
    ).status,
    409,
  );
});
for (const mode of ["compact", "compactLost"])
  test(
    "Codex context: manual compaction requires matching evidence " + mode,
    async (t) => {
      const { a, wait, log } = await peer(t, mode);
      const first = await wait((r) => r.phase === "completed");
      const cmd = a.command(send(await a.thread(), "/compact"));
      const receipt = await a.issue(cmd);
      assert.deepEqual(await a.issue(cmd), receipt);
      const v = await wait(
        (r) =>
          r.id === receipt.runId &&
          ["failed", "completed", "unknown"].includes(r.phase),
      );
      assert.equal(
        v.phase,
        mode === "compact" ? "completed" : "unknown",
        JSON.stringify(v),
      );
      const row = (await a.read("tasks?context=true")).threads[0];
      assert.equal(row.runs.at(-1).context.manual, true);
      assert.deepEqual(await log(), [
        { method: "turn/start" },
        { method: "thread/compact/start", threadId: first.nativeThread },
      ]);
      if (mode === "compact") {
        assert.equal(v.nativeTurn, "compact-1");
        assert.equal(row.runs.at(-1).context.events[0].state, "completed");
      } else assert.ok(row.queue.paused);
    },
  );
for (const mode of ["usage", "badUsage"])
  test(
    "Codex usage: scoped observation persists across restart " + mode,
    async (t) => {
      const { server, start, a, wait } = await peer(t, mode);
      const run = await wait((r) => r.phase === "completed");
      assert.equal(run.usage, undefined);
      const expected =
        mode === "usage"
          ? {
              total: "345",
              last: "123",
              input: "100",
              output: "23",
              window: "8192",
            }
          : { total: null, last: "0", input: null, output: null, window: null };
      const check = async (c) =>
        assert.deepEqual(
          (await c.read("tasks?usage=true")).threads[0].runs[0].usage,
          expected,
        );
      await check(a);
      await server.stop();
      await check(await connect(await start()));
    },
  );
for (const suffix of [
  "",
  "Direct",
  "Method",
  "Before",
  "After",
  "Worker",
  "Internal",
  "Custom",
  "Mixed",
  "Mismatch",
  "Disconnect",
]) {
  test("turn refusal: " + (suffix || "queued"), async (t) => {
    const { a, receipt, wait, log, server, start } = await peer(
      t,
      "refusal" + suffix,
    );
    const clear = ["", "Direct", "Method"].includes(suffix);
    const run = await wait(
      (r) => r && ["unknown", "failed", "completed"].includes(r.phase),
    );
    assert.equal(run.phase, clear ? "failed" : "unknown");
    const check = async (c) => {
      const th = await c.thread();
      assert.ok(th.queue.paused);
      assert.equal(th.runs.length, 1);
      if (suffix === "Direct") {
        assert.equal(th.queue.items.length, 0);
        assert.equal(th.runs[0].prompt, "你好");
        assert.equal(th.runs[0].resumable, false);
      } else {
        assert.equal(th.queue.items.length, 1);
        assert.equal(th.queue.items[0].id, receipt.itemId);
        assert.equal(th.queue.items[0].prompt, "held");
        assert.equal(th.queue.items[0].frozen, !clear);
      }
      assert.equal(th.workspaceRestricted, !clear);
    };
    await check(a);
    await server.stop();
    await check(await connect(await start()));
    assert.equal(
      (await log()).filter((r) => r.method === "turn/start").length,
      1,
    );
  });
}
test("a persisted native terminal survives restart without draining the queue", async (t) => {
  const { a, home, start, server, log } = await peer(t, "settled");
  await until(() =>
    access(join(home, "finished.ready")).then(
      () => true,
      () => false,
    ),
  );
  await act(a, { kind: "enqueue", prompt: "B" });
  await server.stop();
  const b = await connect(await start());
  const state = await b.thread();
  assert.equal(state.runs[0].phase, "completed");
  assert.equal(state.runs[0].output, "早到");
  assert.equal(state.queue.items[0].prompt, "B");
  assert.ok(state.queue.paused);
  assert.equal((await log()).length, 1);
});
for (const mode of ["evidence", "evidenceLost"])
  test(
    "command evidence survives restart independent of turn outcome: " + mode,
    async (t) => {
      const { a, wait, start, server } = await peer(t, mode);
      const legacy = await wait(
        (r) => r.phase === (mode === "evidence" ? "completed" : "unknown"),
      );
      assert.equal(legacy.commands, undefined);
      async function snapshot(s) {
        const { url, headers } = await login(s);
        return (
          await (await fetch(url + "tasks?commands=true", { headers })).json()
        ).threads[0].runs[0];
      }
      const run = await snapshot(server);
      const [first, ...rest] = run.commands;
      assert.equal(first.command, "cd app\ncargo test");
      assert.equal(first.exitCode, "1");
      assert.equal(first.status, "failed");
      assert.equal(first.durationMs, "26");
      assert.equal(
        run.tools[first.tool],
        "命令 · failed\ncd app\ncargo test\ncase A failed",
      );
      if (mode === "evidence") {
        assert.match(run.output, /测试已通过/);
        assert.deepEqual(
          rest.map((c) => [c.status, c.exitCode]),
          [
            ["completed", null],
            ["declined", null],
            ["unconfirmed", null],
          ],
        );
      } else assert.equal(rest.length, 0);
      assert.equal((await a.thread()).runs[0].commands, undefined);
      await server.stop();
      const again = await snapshot(await start());
      assert.deepEqual(again.commands, run.commands);
      assert.deepEqual(again.tools, run.tools);
    },
  );
for (const mode of ["exit", "eof", "silent"])
  test("lost Codex connection: " + mode, async (t) => {
    const { a, wait, log, original, receipt } = await peer(t, mode);
    const run = await wait((r) => r.phase === "unknown");
    assert.equal(run.nativeTurn, "turn-a");
    assert.deepEqual(await a.issue(original), receipt);
    await a.issue(a.command(send(await a.thread())), 409);
    assert.equal((await log()).length, 1);
  });
for (const mode of ["mismatch", "signedOut"])
  test("no turn on " + mode, async (t) => {
    const { wait, log } = await peer(t, mode);
    await wait((r) => r.phase === "failed");
    assert.deepEqual(await log(), []);
  });
for (const mode of ["early", "late"])
  test("ordered turn events: " + mode, async (t) => {
    const { a, wait, log } = await peer(t, mode);
    const done = await wait((r) => r.phase === "completed");
    assert.equal(done.output, mode === "early" ? "早到" : "早到续写");
    await a.issue(a.command(send(await a.thread())));
    await wait((r) => r.phase === "failed");
    assert.equal((await log()).length, 1);
  });
function approve(a, r, allow, thread) {
  return a.command({
    kind: "approve",
    key: r.requests[0].key,
    threadId: thread.id,
    runId: r.id,
    target: r.target,
    allow,
  });
}
async function evidence(server) {
  const { url, headers } = await login(server);
  return async () =>
    (
      await (await fetch(url + "tasks?decisions=true", { headers })).json()
    ).threads[0].runs.at(-1).decisions;
}
test("decision evidence: separate observed decision, delivery and resolution across two clients", async (t) => {
  const { a, server, start, wait, home, log } = await peer(
    t,
    "approvalReceipt",
  );
  const r = await wait((r) => r.requests.length),
    thread = await a.thread(),
    key = r.requests[0].key;
  const view = await evidence(server),
    other = await evidence(server);
  await a.issue(approve(a, r, false, thread));
  await until(async () => (await log()).length === 2);
  assert.deepEqual((await a.thread()).runs[0].requests, []);
  assert.equal((await a.thread()).runs[0].decisions, undefined);
  const expected = {
    key,
    title: r.requests[0].title,
    decision: "denied",
    delivery: "sending",
  };
  assert.deepEqual(await view(), [expected]);
  assert.deepEqual(await other(), [expected]);
  await a.issue(approve(a, r, true, thread), 409);
  await writeFile(join(home, "resolve.now"), "");
  await wait((r) => r.phase === "completed");
  expected.delivery = "resolved";
  assert.deepEqual(await other(), [expected]);
  await server.stop();
  assert.deepEqual(await (await evidence(await start()))(), [expected]);
  assert.equal((await log()).length, 2);
});
test("competing approvals deliver once and replay the same receipt", async (t) => {
  const { a, server, wait, log } = await peer(t, "approval");
  const b = await connect(server);
  const r = await wait((r) => r.requests.length);
  const thread = await a.thread();
  const commands = [approve(a, r, true, thread), approve(b, r, false, thread)];
  const results = await Promise.all(
    commands.map((cmd, i) => [a, b][i].issue(cmd, [200, 409])),
  );
  const index = results.findIndex((r) => r.cursor);
  assert.ok(index >= 0);
  assert.equal(results[1 - index].code, "conflict");
  await wait((r) => r.phase === "completed");
  assert.deepEqual(await b.issue(commands[index]), results[index]);
  assert.deepEqual((await log()).slice(1), [
    { id: 42, result: { decision: index === 0 ? "accept" : "decline" } },
  ]);
});
test("interrupt receipt does not override late success and approval expires", async (t) => {
  const { a, wait, log } = await peer(t, "approval");
  const r = await wait((r) => r.requests.length);
  const thread = await a.thread();
  await a.issue(a.command(stop(thread)));
  const end = await wait((r) => r.phase === "completed");
  assert.deepEqual(end.requests, []);
  await a.issue(approve(a, r, true, thread), 409);
  assert.deepEqual((await log()).slice(1), [
    { threadId: r.nativeThread, turnId: "turn-a" },
  ]);
});
test("an approval retains its slot and can be answered while another thread waits", async (t) => {
  const { a, wait, server, log, home } = await peer(t, "approval");
  const r = await wait((r) => r.requests.length);
  const first = await a.thread();
  const b = await connect(server);
  await writeFile(join(home, "capacityWait.pause"), "");
  const second = await b.issue(
    b.command({ kind: "createCodex", model: "fixture", supervised: true }),
  );
  await b.confirmRecipient();
  await act(b, { kind: "enqueue", prompt: "D" });
  await until(() =>
    access(join(home, "capacityWait.ready")).then(
      () => true,
      () => false,
    ),
  );
  assert.equal((await log()).length, 1);
  assert.equal((await b.thread()).runs.length, 0);
  await b.issue(approve(b, r, true, first));
  await until(
    async () =>
      (await b.board()).threads.find((t) => t.id === first.id).runs[0].phase ===
      "completed",
  );
  await rm(join(home, "capacityWait.pause"));
  await until(
    async () =>
      (await b.board()).threads.find((t) => t.id === second.threadId).runs[0]
        ?.phase === "completed",
  );
  const secondRun = (await b.board()).threads.find(
    (t) => t.id === second.threadId,
  ).runs[0];
  assert.ok(secondRun.nativeThread && r.nativeThread);
  assert.notEqual(secondRun.nativeThread, r.nativeThread);
  assert.deepEqual(
    (await log()).map((x) => x.method || x.result.decision),
    ["turn/start", "accept", "turn/start"],
  );
});
test("decisionRecorded survives a crash without delivering an old answer", async (t) => {
  const { a, wait, server, start, log, home } = await peer(t, "approval");
  const r = await wait((r) => r.requests.length);
  const first = await a.thread();
  await writeFile(join(home, "decisionRecorded.pause"), "");
  const cmd = approve(a, r, true, first);
  const accepted = await a.issue(cmd);
  await until(() =>
    access(join(home, "decisionRecorded.ready")).then(
      () => true,
      () => false,
    ),
  );
  await a.issue(approve(a, r, false, first), 409);
  const expected = {
    key: r.requests[0].key,
    title: r.requests[0].title,
    decision: "allowed",
    delivery: "decided",
  };
  assert.deepEqual(await (await evidence(server))(), [expected]);
  await server.stop();
  const restarted = await start();
  const b = await connect(restarted);
  assert.deepEqual(await (await evidence(restarted))(), [
    { ...expected, delivery: "expired" },
  ]);
  assert.deepEqual(await b.issue(cmd), accepted);
  assert.deepEqual((await b.thread()).runs[0].requests, []);
  assert.equal((await log()).length, 1);
});
test("pending approval expires across restart", async (t) => {
  const { a, server, start, wait, log } = await peer(t, "approval");
  const r = await wait((r) => r.requests.length);
  const thread = await a.thread();
  await server.stop();
  const b = await connect(await start());
  const after = (await b.thread()).runs[0];
  assert.equal(after.phase, "unknown");
  assert.deepEqual(after.requests, []);
  await b.issue(approve(b, r, true, thread), 409);
  assert.equal((await log()).length, 1);
});
async function act(c, operation, status = 200) {
  const t = await c.thread();
  return c.issue(
    c.command({
      kind: "control",
      threadId: t.id,
      boundary: t.boundary,
      operation,
    }),
    status,
  );
}
for (const mode of ["steerMultiple", "steerRestart"])
  test("steerDispatched out of order: " + mode, async (t) => {
    const { a, server, start, wait, log } = await peer(t, mode);
    const r = await wait((r) => r.phase === "running");
    await act(a, { kind: "enqueue", prompt: "B" });
    for (const prompt of ["S1", "S2"])
      await act(a, { kind: "steer", runId: r.id, target: r.target, prompt });
    await until(
      async () =>
        (await log()).filter((e) => e.method === "turn/steer").length === 2,
    );
    const snapshot = await a.thread();
    await act(a, {
      kind: "stopAndSend",
      prompt: "D",
      run: { runId: r.id, target: r.target, version: snapshot.version },
    });
    if (mode === "steerRestart") {
      await wait(
        (r) => r.terminal === "stopped" && r.steers[1]?.status === "Accepted",
      );
      assert.equal((await a.thread()).queue.pending.prompt, "D");
      await server.stop();
      for (let i = 0; i < 2; i++) {
        const next = await start();
        const b = await connect(next);
        const state = await b.thread();
        assert.equal(state.runs.length, 1);
        assert.equal(state.runs[0].phase, "unknown");
        assert.equal(state.runs[0].terminal, "stopped");
        assert.deepEqual(
          state.runs[0].steers.map((s) => s.status),
          ["Unknown", "Accepted"],
        );
        assert.deepEqual(
          state.queue.drafts.map((s) => s.prompt),
          ["D"],
        );
        assert.deepEqual(
          state.queue.items.map((s) => s.prompt),
          ["B"],
        );
        assert.ok(state.queue.paused);
        await next.stop();
      }
      assert.equal(
        (await log()).filter((e) => e.method === "turn/start").length,
        1,
      );
    } else {
      await wait((r) => r.prompt === "D" && r.phase === "completed");
      const state = await a.thread();
      assert.deepEqual(
        state.runs[0].steers.map((s) => s.status),
        ["Queued", "Accepted"],
      );
      assert.deepEqual(
        state.queue.items.map((s) => s.prompt),
        ["B", "S1"],
      );
      assert.ok(state.queue.paused);
    }
    assert.deepEqual(
      (await log())
        .filter((e) => e.method === "turn/steer")
        .map((e) => e.params.input[0].text),
      ["S1", "S2"],
    );
  });
for (const mode of [
  "steerFirst",
  "steerLast",
  "steerLost",
  "steerFallback",
  "steerDenied",
  "steerAmbiguous",
  "approval",
])
  test("steer while running: " + mode, async (t) => {
    const { a, wait, log } = await peer(t, mode);
    const r = await wait((r) =>
      mode === "approval" ? r.requests.length : r.phase === "running",
    );
    await act(a, { kind: "enqueue", prompt: "B" });
    const steer = { kind: "steer", runId: r.id, target: r.target, prompt: "S" };
    await act(a, steer);
    if (mode === "approval") {
      assert.deepEqual(
        (await a.thread()).queue.items.map((i) => i.prompt),
        ["B", "S"],
      );
      assert.equal((await log()).length, 1);
      return;
    }
    await until(async () =>
      (await log()).some((e) => e.method === "turn/steer"),
    );
    const record = (await log())[1];
    assert.equal(record.params.expectedTurnId, r.nativeTurn);
    assert.equal(record.params.threadId, r.nativeThread);
    if (mode === "steerFallback" || mode === "steerDenied") {
      await wait((r) => ["Queued", "Rejected"].includes(r.steers[0].status));
      const { queue: q } = await a.thread();
      assert.deepEqual(
        q.items.map((i) => i.prompt),
        mode === "steerFallback" ? ["B", "S"] : ["B"],
      );
      assert.equal(q.drafts.length, mode === "steerFallback" ? 0 : 1);
      return;
    }
    if (mode === "steerAmbiguous") {
      const state = await wait((r) => r.steers[0].status === "Unknown");
      assert.equal(state.phase, "running");
      assert.ok((await a.thread()).queue.paused);
      await a.issue(a.command(stop(await a.thread())));
      await wait((r) => r.phase === "unknown");
      return;
    }
    const snapshot = await a.thread();
    await act(a, {
      kind: "stopAndSend",
      prompt: "D",
      run: { runId: r.id, target: r.target, version: snapshot.version },
    });
    await wait(
      (r) =>
        r.phase === "unknown" || (r.prompt === "D" && r.phase === "completed"),
    );
    const state = await a.thread();
    assert.deepEqual(
      state.queue.items.map((i) => i.prompt),
      ["B"],
    );
    assert.ok(state.queue.paused);
    assert.equal(state.queue.pending, null);
    assert.equal(state.runs[0].terminal, "stopped");
    assert.equal(
      state.runs[0].steers[0].status,
      mode === "steerLost" ? "Unknown" : "Accepted",
    );
    assert.equal(state.runs.length, mode === "steerLost" ? 1 : 2);
    assert.deepEqual(
      state.queue.drafts.map((d) => d.prompt),
      mode === "steerLost" ? ["D"] : [],
    );
    await act(a, steer, 409);
  });

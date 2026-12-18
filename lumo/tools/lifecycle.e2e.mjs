import { test } from "node:test";
import assert from "node:assert/strict";
import { once } from "node:events";
import { DatabaseSync } from "node:sqlite";
import { mkdir, writeFile, readFile, access, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fixture } from "./fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";

function database(root, fn) {
  const db = new DatabaseSync(join(root, "lumo.sqlite3"));
  try {
    return fn(db);
  } finally {
    db.close();
  }
}
const exists = (path) =>
  access(path).then(
    () => true,
    () => false,
  );
const state = (fx) =>
  database(fx.db, (db) =>
    db
      .prepare("SELECT json_extract(state,'$.phase') phase,blocking FROM runs")
      .get(),
  );
async function native(t, scenario) {
  const fx = await fixture(t, ["--codex-agent"], true);
  await mkdir(join(fx.home, "bin"));
  fx.opts.env.SCENARIO = scenario;
  if (scenario.startsWith("identity"))
    await writeFile(join(fx.home, "identity"), "A");
  await writeFile(
    join(fx.home, "bin/codex"),
    '#!/bin/sh\nexec "' +
      process.execPath +
      '" "' +
      resolve("tools/fixtures/codex.mjs") +
      '"\n',
    { mode: 0o700 },
  );
  const server = await fx.start(),
    c = await connect(server);
  await c.issue(
    c.command({ kind: "createCodex", model: "fixture", supervised: true }),
  );
  await c.confirmRecipient();
  const act = async (operation) => {
    const th = await c.thread();
    return c.issue(
      c.command({
        kind: "control",
        threadId: th.id,
        boundary: th.boundary,
        operation,
      }),
    );
  };
  const run = async () => (await c.thread()).runs[0];
  const log = async () =>
    (await readFile(join(fx.home, "observed.jsonl"), "utf8"))
      .trim()
      .split("\n")
      .map((v) => JSON.parse(v));
  return { ...fx, server, c, run, act, log };
}
for (const mode of [
  "openRefused",
  "resumeRefused",
  "openMixed",
  "wrongProvider",
  "changed-provider",
  "changed-url",
])
  test("v12 native open " + mode, async (t) => {
    const { home, c } = await native(t, mode);
    if (mode === "resumeRefused") {
      await c.issue(c.command(send(await c.thread())));
      await until(async () => (await c.thread()).runs[0].phase === "completed");
    }
    if (mode.startsWith("changed-")) await writeFile(join(home, mode), "");
    await c.issue(c.command(send(await c.thread())));
    const v = await until(async () => {
      const v = await c.thread();
      return (
        ["failed", "interrupted", "completed"].includes(v.runs.at(-1)?.phase) &&
        v
      );
    });
    assert.equal(
      v.runs.at(-1).phase,
      mode === "openMixed" ? "interrupted" : "failed",
    );
    assert.equal(v.workspaceRestricted, mode === "openMixed");
    if (mode.endsWith("Refused")) assert.match(v.runs.at(-1).output, /-32601/);
    const log = await readFile(join(home, "observed.jsonl"), "utf8").catch(
      () => "",
    );
    assert.equal(
      log.split("turn/start").length - 1,
      mode === "resumeRefused" ? 1 : 0,
    );
  });
for (const timing of ["marked", "running"])
  test("v12 provider route changes while " + timing, async (t) => {
    const { home, c, act, run } = await native(t, "identityLiveSteer");
    const gate = join(home, "marked");
    if (timing === "marked") await writeFile(gate + ".pause", "");
    await c.issue(c.command(send(await c.thread())));
    if (timing === "marked") await until(() => exists(gate + ".ready"));
    else await until(async () => (await run()).phase === "running");
    await writeFile(join(home, "changed-url"), "");
    if (timing === "marked") await rm(gate + ".pause");
    else {
      const r = await run();
      await act({ kind: "steer", runId: r.id, target: r.target, prompt: "S" });
    }
    await until(async () =>
      ["failed", "unknown", "completed"].includes((await run()).phase),
    );
    const calls = await readFile(join(home, "observed.jsonl"), "utf8");
    assert.ok(
      !calls.includes(timing === "marked" ? "turn/start" : "turn/steer"),
    );
    assert.equal(
      (await run()).phase,
      timing === "marked" ? "failed" : "unknown",
    );
  });
test("v12 marked stop waits for original process group", async (t) => {
  const { home, c, act } = await native(t, "openChild");
  await writeFile(join(home, "marked.pause"), "");
  await c.issue(c.command(send(await c.thread())));
  await until(() => exists(join(home, "marked.ready")));
  const v = await c.thread(),
    r = v.runs[0];
  await act({
    kind: "stopAndSend",
    run: { runId: r.id, target: r.target, version: v.version },
    prompt: "D",
  });
  await rm(join(home, "marked.pause"));
  await until(async () => (await c.thread()).runs[0].phase === "stopped");
  const after = await c.thread();
  assert.equal(after.runs.length, 1);
  assert.equal(after.workspaceRestricted, true);
  assert.deepEqual(
    after.queue.drafts.map((d) => d.prompt),
    ["D"],
  );
});
test("v12 closure during stop attaches to the sent decision", async (t) => {
  const { c, run, log } = await native(t, "resolveOnStop");
  await c.issue(c.command(send(await c.thread())));
  await until(async () => (await run()).requests.length);
  const r = await run();
  await c.issue(
    c.command({
      kind: "approve",
      allow: true,
      key: r.requests[0].key,
      runId: r.id,
      target: r.target,
      threadId: (await c.thread()).id,
    }),
  );
  await until(async () => (await log()).some((x) => x.id === 42));
  await c.issue(c.command(stop(await c.thread())));
  await until(async () => (await run()).phase === "stopped");
  assert.equal(
    (await c.read("tasks?decisions=true")).threads[0].runs[0].decisions[0]
      .delivery,
    "resolved",
  );
});
for (const mode of [
  "steerTimeout",
  "steerTimeoutTerminal",
  "steerTimeoutRefused",
])
  test("v12 late steer updates evidence only " + mode, async (t) => {
    const { c, run, act, home } = await native(t, mode);
    await writeFile(join(home, "short-steer-timeout"), "");
    await c.issue(c.command(send(await c.thread())));
    await until(async () => (await run()).phase === "running");
    const r = await run();
    await act({ kind: "enqueue", prompt: "B" });
    await act({ kind: "steer", runId: r.id, target: r.target, prompt: "S" });
    await until(async () => (await run()).steers[0]?.status === "Unknown");
    assert.ok((await c.thread()).queue.paused);
    await writeFile(join(home, "allow-late"), "");
    await until(async () =>
      ["completed", "unknown"].includes((await run()).phase),
    );
    const v = await c.thread();
    assert.equal(
      v.runs[0].steers[0].status,
      mode === "steerTimeoutRefused" ? "Rejected" : "Accepted",
    );
    assert.deepEqual(
      v.queue.drafts.map((d) => d.prompt),
      mode === "steerTimeoutRefused" ? ["S"] : [],
    );
    assert.equal(v.runs[0].phase, "completed");
    assert.ok(v.queue.paused);
    assert.deepEqual(
      v.queue.items.map((i) => i.prompt),
      ["B"],
    );
  });
for (const decision of [false, true])
  test(
    "recipient: live change blocks " + (decision ? "approval" : "steer"),
    async (t) => {
      const x = await native(
          t,
          decision ? "identityLiveDecision" : "identityLiveSteer",
        ),
        { c, act, home, run, log } = x;
      await c.issue(c.command(send(await c.thread(), "initial")));
      const r = await until(async () => {
        const v = await run();
        return v.phase === "running" && (!decision || v.requests.length) && v;
      });
      await writeFile(join(home, "identity"), "B");
      if (decision)
        await c.issue(
          c.command({
            kind: "approve",
            allow: true,
            key: r.requests[0].key,
            runId: r.id,
            target: r.target,
            threadId: (await c.thread()).id,
          }),
        );
      else
        await act({
          kind: "steer",
          runId: r.id,
          target: r.target,
          prompt: "private",
        });
      await until(async () =>
        ["unknown", "completed"].includes((await run()).phase),
      );
      assert.deepEqual(
        (await log()).map((r) => r.method),
        ["thread/start", "turn/start"],
      );
      assert.equal((await run()).phase, "unknown");
      const v = await c.thread();
      assert.ok(v.queue.paused);
      if (!decision) assert.equal(v.queue.items[0].prompt, "private");
    },
  );
for (const stable of [true, false])
  test(
    "recipient: restart, stale confirmation and paused queue, stable=" + stable,
    async (t) => {
      const x = await native(t, stable ? "identity" : "identityHint");
      await x.act({
        kind: "pause",
        queueVersion: (await x.c.thread()).queue.version,
      });
      await x.act({ kind: "enqueue", prompt: "private" });
      const { fingerprint, boot } = await x.c.read("recipient");
      assert.equal(boot === null, stable);
      await x.server.stop();
      const server = await x.start(),
        c = await connect(server),
        other = await connect(server);
      const view = async () =>
        (await c.read("tasks?recipient=true")).threads[0];
      assert.equal((await view()).confirmed, stable);
      assert.equal((await view()).recipient, fingerprint);
      const command = async (operation) => {
        const { id: threadId, boundary } = await view();
        return c.command({ kind: "control", threadId, boundary, operation });
      };
      const confirmation = async () => {
        const { version, queue } = await view();
        const { fingerprint, boot } = await c.read("recipient");
        return command({
          kind: "confirmRecipient",
          version,
          queueVersion: queue.version,
          fingerprint,
          boot,
        });
      };
      const old = await confirmation();
      if (!stable) {
        await c.issue(c.command(send(await c.thread())), 409);
        await c.issue(
          await command({
            kind: "release",
            queueVersion: (await view()).queue.version,
          }),
          409,
        );
      }
      const q = (await view()).queue;
      const { id, version } = q.items[0];
      await other.issue(
        await command({
          kind: "edit",
          item: { id, version, queueVersion: q.version },
          prompt: "edited",
        }),
      );
      await c.issue(old, 409);
      assert.equal((await view()).confirmed, stable);
      const cmd = await confirmation();
      await writeFile(join(x.home, "identity"), "B");
      await c.issue(cmd, 409);
      await c.issue(await confirmation(), 409);
      await writeFile(join(x.home, "identity"), "A");
      const receipt = await c.issue(cmd);
      assert.deepEqual(await c.issue(cmd), receipt);
      const v = await view();
      assert.ok(v.confirmed);
      assert.ok(v.queue.paused);
      assert.equal(v.runs.length, 0);
      assert.deepEqual(
        v.queue.items.map((i) => i.prompt),
        ["edited"],
      );
      assert.equal(await exists(join(x.home, "observed.jsonl")), false);
      await c.issue(
        await command({ kind: "release", queueVersion: v.queue.version }),
      );
      await until(async () => (await view()).runs[0]?.phase === "completed");
    },
  );
test("recipient: stop during final account read prevents delivery", async (t) => {
  const { c, act, run, log, home } = await native(t, "identitySlow");
  await act({ kind: "enqueue", prompt: "private" });
  await until(() => exists(join(home, "checking")));
  await c.issue(c.command(stop(await c.thread())));
  await writeFile(join(home, "proceed"), "");
  await until(async () =>
    ["failed", "completed", "stopped"].includes((await run()).phase),
  );
  assert.deepEqual(
    (await log()).map((r) => r.method),
    ["thread/start"],
  );
  assert.equal((await run()).phase, "stopped");
  assert.equal((await c.thread()).queue.items[0].prompt, "private");
});
for (const scenario of ["identity", "identityHint", "identityLate"])
  test(
    "recipient: " + scenario + " cannot receive another account’s queued input",
    async (t) => {
      const x = await native(t, scenario),
        { c, act, home } = x;
      await act({
        kind: "pause",
        queueVersion: (await c.thread()).queue.version,
      });
      await act({ kind: "enqueue", prompt: "private" });
      if (scenario !== "identityLate")
        await writeFile(join(home, "identity"), "B");
      await act({
        kind: "release",
        queueVersion: (await c.thread()).queue.version,
      });
      await until(async () =>
        ["failed", "completed"].includes((await x.run())?.phase),
      );
      const v = await c.thread();
      assert.equal(v.runs[0].phase, "failed");
      assert.ok(v.queue.paused);
      assert.equal(v.queue.items[0].prompt, "private");
      assert.equal(v.queue.items[0].frozen, false);
      const calls = (await exists(join(home, "observed.jsonl")))
        ? await x.log()
        : [];
      assert.deepEqual(
        calls.map((r) => r.method),
        scenario === "identityLate" ? ["thread/start"] : [],
      );
    },
  );
for (const method of ["thread/start", "thread/resume"])
  test(
    "session evidence: " +
      method +
      " survives loss before reply without dispatch",
    async (t) => {
      const resume = method === "thread/resume";
      const x = await native(t, resume ? "openResume" : "openStart");
      const { c, act } = x;
      if (resume) {
        await c.issue(c.command(send(await c.thread(), "D")));
        await until(async () => (await x.run()).phase === "completed");
      }
      await act({ kind: "enqueue", prompt: "not sent" });
      await until(
        async () =>
          (await exists(join(x.home, "observed.jsonl"))) &&
          (await x.log()).at(-1).method === method,
      );
      const row = database(x.db, (db) =>
        db.prepare("select state from runs order by seq desc limit 1").get(),
      );
      const opening = JSON.parse(row.state).opening;
      assert.equal(opening?.state, "Marked");
      assert.equal(
        opening.previous,
        resume ? (await x.run()).nativeThread : null,
      );
      assert.notEqual(opening.effect, JSON.parse(row.state).effect);
      await x.server.stop();
      const next = await x.start(),
        b = await connect(next),
        th = await b.thread();
      assert.equal(th.workspaceRestricted, true);
      assert.equal(th.runs.at(-1).phase, "interrupted");
      assert.equal(th.runs.at(-1).resumable, false);
      assert.equal(th.queue.items[0].prompt, "not sent");
      assert.equal(th.queue.items[0].frozen, false);
      assert.ok(th.queue.paused);
      assert.equal(
        (await x.log()).filter((v) => v.method === "turn/start").length,
        resume ? 1 : 0,
      );
    },
  );
test("lifecycle: short-lived helpers finish before a clean checkout release", async (t) => {
  const { c, run } = await native(t, "shortHelper");
  await c.issue(c.command(send(await c.thread())));
  await until(async () => (await run()).phase === "completed");
  const th = await c.thread();
  assert.equal(th.workspaceRestricted, false);
  assert.equal(
    await readFile(join(th.workspace, "helper-finished"), "utf8"),
    "ok",
  );
});
for (const mode of ["childComplete", "childStop", "heldPipe"])
  test(
    "lifecycle: keep native result and protect checkout on " + mode,
    async (t) => {
      const x = await native(t, mode),
        { c, act, run } = x;
      await c.issue(c.command(send(await c.thread())));
      if (mode === "childStop") {
        await until(async () => (await run()).phase === "running");
        const a = await c.thread(),
          r = a.runs[0];
        await act({
          kind: "stopAndSend",
          run: { runId: r.id, target: r.target, version: a.version },
          prompt: "D",
        });
      }
      await until(
        async () =>
          (await run()).phase ===
          (mode === "childStop" ? "stopped" : "completed"),
      );
      const a = await c.thread();
      assert.equal(a.workspaceRestricted, true);
      assert.equal(a.runs.length, 1);
      assert.ok(a.queue.paused);
      assert.deepEqual(
        a.queue.drafts.map((it) => it.prompt),
        mode === "childStop" ? ["D"] : [],
      );
      await c.issue(c.command(send(a, "later")), 409);
      assert.equal(
        (await x.log()).filter((e) => e.method === "turn/start").length,
        1,
      );
      await x.server.stop();
      const b = await connect(await x.start());
      assert.equal((await b.thread()).workspaceRestricted, true);
    },
  );
for (const signal of ["SIGINT", "SIGTERM"])
  test(
    "lifecycle: " + signal + " pauses before interrupt and drains active work",
    async (t) => {
      const x = await native(t, "approval"),
        { c, server, run, act } = x;
      await c.issue(c.command(send(await c.thread())));
      await until(async () => (await run()).requests.length);
      const originalSession = (await run()).nativeThread;
      await act({ kind: "enqueue", prompt: "B" });
      const done = once(server.p, "exit");
      server.p.kill(signal);
      assert.deepEqual(await done, [0, null]);
      assert.equal(state(x).phase, "Completed");
      assert.equal(state(x).blocking, 0);
      assert.deepEqual((await x.log()).slice(1), [
        { threadId: originalSession, turnId: "turn-a" },
      ]);
      const b = await connect(await x.start());
      const a = await b.thread();
      assert.equal(a.runs.length, 1);
      assert.equal(a.workspaceRestricted, false);
      assert.ok(a.queue.paused);
      assert.deepEqual(
        a.queue.items.map((v) => v.prompt),
        ["B"],
      );
    },
  );
test("lifecycle: shutdown cancels a saved stop slot even before interrupt delivery", async (t) => {
  const x = await native(t, "steerLast");
  const { c, server, act, run } = x;
  await c.issue(c.command(send(await c.thread())));
  await until(async () => (await run()).phase === "running");
  const th = await c.thread(),
    r = th.runs[0];
  const barrier = join(x.home, "stopSlotSaved");
  await writeFile(barrier + ".pause", "");
  const submitted = act({
    kind: "stopAndSend",
    run: { runId: r.id, target: r.target, version: th.version },
    prompt: "D",
  }).catch(() => null);
  await until(() => exists(barrier + ".ready"));
  const done = once(server.p, "exit");
  server.p.kill("SIGTERM");
  await until(async () =>
    (await x.log()).some((row) => row.turnId === "turn-a"),
  );
  await rm(barrier + ".pause");
  await submitted;
  assert.deepEqual(await done, [0, null]);
  assert.equal(state(x).phase, "Stopped");
  const a = await (await connect(await x.start())).thread();
  assert.equal(a.runs.length, 1);
  assert.equal(a.queue.pending, null);
  assert.deepEqual(
    a.queue.drafts.map((v) => v.prompt),
    ["D"],
  );
  assert.equal(
    (await x.log()).filter((row) => row.method === "turn/start").length,
    1,
  );
});
test("lifecycle: failing Started cannot leave an orphan controller or replay the prompt", async (t) => {
  const x = await native(t, "approval"),
    { c, run } = x;
  database(x.db, (db) =>
    db.exec(
      "CREATE TRIGGER fail_started BEFORE UPDATE OF state ON runs WHEN json_extract(new.state,'$.phase')='Running' BEGIN SELECT raise(abort,'started fault'); END;",
    ),
  );
  await c.issue(c.command(send(await c.thread())));
  await until(() => exists(join(x.home, "observed.jsonl")));
  await until(async () => (await run()).phase === "unknown");
  assert.equal((await c.thread()).workspaceRestricted, true);
  assert.equal((await x.log()).length, 1);
  database(x.db, (db) => db.exec("DROP TRIGGER fail_started"));
  await x.server.stop();
  const b = await connect(await x.start());
  await b.issue(b.command(send(await b.thread())), 409);
});
test("lifecycle: terminal and steer can finish after the heartbeat deadline", async (t) => {
  const x = await native(t, "heartbeat"),
    { c, act, run } = x;
  await c.issue(c.command(send(await c.thread())));
  await until(async () => (await run()).phase === "running");
  const r = await run();
  await act({ kind: "steer", runId: r.id, target: r.target, prompt: "S" });
  await until(async () =>
    ["completed", "unknown"].includes((await run()).phase),
  );
  const result = await run();
  assert.equal(result.phase, "completed");
  assert.equal(result.steers[0].status, "Accepted");
  assert.equal((await c.thread()).workspaceRestricted, false);
});

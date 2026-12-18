import { once } from "node:events";
import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { writeFile, rm, access, readFile } from "node:fs/promises";
import { fixture } from "./fixture.mjs";
import { connect, until, send, stop } from "./tasks-client.mjs";
function op(c, t, operation) {
  return c.command({
    kind: "control",
    threadId: t.id,
    boundary: t.boundary,
    operation,
  });
}
function runRef(t) {
  const { runId, target, version } = stop(t);
  return { runId, target, version };
}
function item(t, i = 0) {
  const { id, version } = t.queue.items[i];
  return { id, version, queueVersion: t.queue.version };
}
const prompts = (t) => t.queue.items.map((v) => v.prompt);
async function setup(t, step, options = []) {
  const { home, start } = await fixture(
    t,
    ["--demo-agent", "--disable-codex", ...options],
    true,
  );
  const server = await start();
  const a = await connect(server),
    b = await connect(server);
  await a.create();
  const hold = async (name) => {
    const file = join(home, name);
    await writeFile(file + ".pause", "");
    return {
      ready: () =>
        until(() =>
          access(file + ".ready").then(
            () => true,
            () => false,
          ),
        ),
      release: () => rm(file + ".pause"),
    };
  };
  const hook = step ? await hold(step) : null;
  const logs = async () =>
    (await readFile(join(home, "agent.jsonl"), "utf8"))
      .trim()
      .split("\n")
      .map((s) => JSON.parse(s))
      .filter((e) => e.event === "received");
  return { a, b, start, server, hook, logs, hold, home };
}
async function control(c, operation) {
  const t = await c.thread();
  return c.issue(
    op(c, t, typeof operation === "function" ? operation(t) : operation),
  );
}
const queue = (c, prompt) => control(c, { kind: "enqueue", prompt });
const toggle = (c, kind) =>
  control(c, (t) => ({ kind, queueVersion: t.queue.version }));
async function run(c, prompt) {
  return c.issue(c.command(send(await c.thread(), prompt)));
}
async function waitFor(c, check) {
  return until(async () => {
    const t = await c.thread();
    return check(t.runs.at(-1), t) && t;
  });
}
test("v12 capacity wait exits on shutdown", { timeout: 9000 }, async (t) => {
  const { a, hook, server } = await setup(t, "capacityRegistered", [
    "--max-runs",
    "1",
  ]);
  await run(a, "A");
  await waitFor(a, (r) => r.phase === "running");
  await a.create();
  await queue(a, "B");
  await hook.ready();
  const done = once(server.p, "exit");
  server.p.kill("SIGTERM");
  assert.deepEqual(await done, [0, null]);
});
for (const graceful of [true, false])
  test("v12 pre-dispatch restart, graceful=" + graceful, async (t) => {
    const { a, hook, server, hold, home, start } = await setup(t, "claimed");
    const path = join((await a.thread()).workspace, "ordinary");
    await writeFile(path, "old");
    await run(a, "A");
    await hook.ready();
    if (graceful) {
      const shutdown = await hold("shutdownPaused"),
        done = once(server.p, "exit");
      server.p.kill("SIGTERM");
      await shutdown.ready();
      await hook.release();
      await shutdown.release();
      assert.deepEqual(await done, [0, null]);
    } else {
      await server.stop();
      await hook.release();
    }
    const b = await connect(await start()),
      v = await b.thread();
    assert.equal(v.runs[0].resumable, true);
    const gate = await hold("marked");
    await control(b, {
      kind: "resume",
      version: v.version,
      runId: v.runs[0].id,
    });
    await gate.ready();
    await writeFile(path, "changed");
    await gate.release();
    const result = await waitFor(b, (r) =>
      ["running", "failed"].includes(r.phase),
    );
    assert.equal(result.runs[0].phase, "failed");
    await assert.rejects(access(join(home, "agent.jsonl")), { code: "ENOENT" });
  });
for (const registration of ["capacityWait", "capacityRegistered"])
  for (const pause of [false, true])
    test(registration + " with pause=" + pause, async (t) => {
      const { a, b, hook, hold, logs } = await setup(t, registration, [
        "--max-runs",
        "1",
      ]);
      const { id } = await a.thread();
      const byId = async (id) =>
        (await b.board()).threads.find((t) => t.id === id);
      await run(a, "A");
      const active = await waitFor(a, (r) => r.phase === "running");
      const { threadId } = await b.create();
      const queued = await byId(threadId);
      const claimed = await hold("capacityAvailable");
      await b.issue(op(b, queued, { kind: "enqueue", prompt: "B" }));
      await hook.ready();
      const next = await b.issue(b.command(send(queued, "C")));
      assert.ok(next.itemId);
      assert.equal(next.runId, null);
      const pending = await byId(threadId);
      assert.deepEqual(prompts(pending), ["B", "C"]);
      assert.equal(pending.runs.length, 0);
      assert.equal(pending.queue.items[0].frozen, false);
      await b.issue(
        op(b, pending, { kind: "edit", item: item(pending), prompt: "B2" }),
      );
      if (pause) {
        const before = await byId(threadId);
        await b.issue(
          op(b, before, { kind: "pause", queueVersion: before.queue.version }),
        );
      }
      await a.issue(a.command(stop(active)));
      await until(async () => (await byId(id)).runs[0].phase === "stopped");
      await hook.release();
      await claimed.ready();
      const { threadId: third } = await a.create();
      await b.issue(op(b, await byId(third), { kind: "enqueue", prompt: "E" }));
      await claimed.release();
      const winner = pause ? third : threadId;
      const other = pause ? threadId : third;
      await until(
        async () => (await byId(winner)).runs[0]?.phase === "running",
      );
      assert.equal((await byId(winner)).runs[0].prompt, pause ? "E" : "B2");
      assert.equal((await byId(other)).runs.length, 0);
      assert.equal((await logs()).length, 2);
      if (pause) {
        const paused = await byId(threadId);
        assert.ok(paused.queue.paused);
        assert.deepEqual(prompts(paused), ["B2", "C"]);
      }
    });
test("a direct run waiting for capacity can be stopped before delivery", async (t) => {
  const { a, b, logs } = await setup(t, null, ["--max-runs", "1"]);
  await run(a, "A");
  const active = await waitFor(a, (r) => r.phase === "running");
  await b.create();
  await run(b, "B");
  const blocked = await b.thread();
  assert.equal(blocked.runs[0].phase, "preparing");
  await b.issue(b.command(stop(blocked)));
  assert.equal((await b.thread()).runs[0].phase, "stopped");
  await a.issue(a.command(stop(active)));
  await waitFor(a, (r) => r.phase === "stopped");
  assert.equal((await logs()).length, 1);
});
for (const slot of [false, true])
  test(
    "normal success after " +
      (slot ? "stopSlotSaved" : "stopAccepted") +
      " preserves the paused queue",
    async (t) => {
      const { a, b, hook, hold } = await setup(
        t,
        slot ? "stopSlotSaved" : "stopAccepted",
      );
      const done = await hold("finished");
      await run(a, "A");
      await done.ready();
      await queue(a, "B");
      const active = await a.thread();
      const cmd = slot
        ? op(a, active, {
            kind: "stopAndSend",
            run: runRef(active),
            prompt: "D",
          })
        : a.command(stop(active));
      const waiting = a.issue(cmd);
      await hook.ready();
      const saved = await b.receipt(cmd.requestId);
      await b.issue(b.command(send(await b.thread(), "E")), 409);
      await done.release();
      const settled = await waitFor(b, (r) => r.phase === "completed");
      await hook.release();
      assert.deepEqual(await waiting, saved);
      assert.deepEqual(prompts(settled), ["B"]);
      assert.ok(settled.queue.paused);
      assert.deepEqual(
        settled.queue.drafts.map((d) => d.prompt),
        slot ? ["D"] : [],
      );
    },
  );
test("laterPromptMarked blocks resume when a later delivery is unresolved after restart", async (t) => {
  const { a, hook, hold, server, start } = await setup(t, "claimed");
  await run(a, "A");
  await hook.ready();
  await queue(a, "B");
  await server.stop();
  await hook.release();
  const gate = await hold("laterPromptMarked");
  const second = await start();
  const b = await connect(second);
  await toggle(b, "release");
  await gate.ready();
  await second.stop();
  await gate.release();
  const c = await connect(await start());
  const state = await c.thread();
  assert.equal(state.runs[1].phase, "unknown");
  assert.equal(state.runs[0].resumable, false);
  assert.ok(state.queue.paused);
  assert.ok(state.queue.items[0].frozen);
  await c.issue(
    op(c, state, {
      kind: "resume",
      runId: state.runs[0].id,
      version: state.version,
    }),
    409,
  );
});
test("shared queue editing, reordering, stale removal and one-off send preserve pause", async (t) => {
  const { a, b } = await setup(t);
  await toggle(a, "pause");
  await queue(a, "B");
  await queue(b, "C");
  await queue(a, "D");
  const initial = await a.thread();
  const stale = op(a, initial, { kind: "remove", item: item(initial) });
  await control(b, { kind: "edit", item: item(initial), prompt: "B2" });
  await a.issue(stale, 409);
  await control(a, (t) => ({ kind: "move", item: item(t, 2), position: "0" }));
  assert.deepEqual(prompts(await b.thread()), ["D", "B2", "C"]);
  await control(b, (t) => ({ kind: "remove", item: item(t, 2) }));
  const one = await control(a, (t) => ({ kind: "startOne", item: item(t, 1) }));
  const latest = await waitFor(b, (r) => r.phase === "completed");
  assert.equal(latest.runs[0].id, one.runId);
  assert.equal(latest.runs[0].prompt, "B2");
  assert.deepEqual(prompts(latest), ["D"]);
  assert.ok(latest.queue.paused);
});
test("normal completion schedules a single head and commits a repeated enqueue once", async (t) => {
  const { a, b, logs } = await setup(t);
  await run(a, "A");
  const add = op(a, await a.thread(), { kind: "enqueue", prompt: "B" });
  const [x, y] = await Promise.all([a.issue(add), b.issue(add)]);
  assert.deepEqual(x, y);
  await queue(b, "C");
  const before = await b.thread();
  const next = await waitFor(
    b,
    (r) => r.prompt === "B" && r.phase === "running",
  );
  assert.deepEqual(prompts(next), ["C"]);
  await a.issue(op(a, before, { kind: "remove", item: item(before) }), 409);
  await a.issue(a.command(stop(next)));
  await waitFor(b, (r) => r.phase === "stopped");
  assert.deepEqual(
    (await logs()).map((o) => o.run),
    next.runs.map((r) => r.id),
  );
});
test("stop and send reserves D, fences E and keeps B/C paused", async (t) => {
  const { a, b, hook, logs } = await setup(t, "started");
  await run(a, "A");
  await hook.ready();
  await queue(a, "B");
  await queue(b, "C");
  const active = await b.thread();
  const replace = op(a, active, {
    kind: "stopAndSend",
    run: runRef(active),
    prompt: "D",
  });
  const saved = await a.issue(replace);
  const waiting = await b.thread();
  assert.equal(waiting.queue.pending.prompt, "D");
  await b.issue(b.command(send(waiting, "E")), 409);
  await b.issue(op(b, active, { kind: "enqueue", prompt: "late" }), 409);
  await hook.release();
  const done = await waitFor(
    b,
    (r) => r.prompt === "D" && r.phase === "completed",
  );
  assert.deepEqual(
    done.runs.map((r) => r.phase),
    ["stopped", "completed"],
  );
  assert.ok(done.queue.paused);
  assert.deepEqual(prompts(done), ["B", "C"]);
  assert.equal(done.queue.pending, null);
  assert.deepEqual(await b.issue(replace), saved);
  assert.equal((await logs()).length, 2);
});
for (const scenario of ["cancel", "restart", "completed"])
  test("pending after stop: " + scenario, async (t) => {
    const { a, b, server, start, hook } = await setup(
      t,
      scenario === "completed" ? "finished" : "started",
    );
    await run(a, "A");
    await hook.ready();
    await queue(a, "B");
    await queue(a, "C");
    const active = await a.thread();
    const queued = scenario !== "completed";
    await control(
      a,
      queued
        ? { kind: "stopAndStart", run: runRef(active), item: item(active, 1) }
        : { kind: "stopAndSend", run: runRef(active), prompt: "D" },
    );
    if (scenario === "cancel") {
      const waiting = await b.thread();
      assert.ok(waiting.queue.items[1].frozen);
      await control(b, {
        kind: "cancelPending",
        id: waiting.queue.pending.id,
        queueVersion: waiting.queue.version,
      });
    }
    if (scenario === "restart") await server.stop();
    await hook.release();
    const c = scenario === "restart" ? await connect(await start()) : a;
    const state = await waitFor(c, (r) =>
      ["completed", "stopped", "unknown"].includes(r.phase),
    );
    assert.equal(state.runs.length, 1);
    assert.deepEqual(prompts(state), ["B", "C"]);
    assert.ok(state.queue.paused);
    assert.equal(state.queue.pending, null);
    assert.ok(!state.queue.items[1].frozen);
    assert.equal(state.queue.drafts.length, queued ? 0 : 1);
    if (!queued) {
      const take = op(c, state, {
        kind: "take",
        id: state.queue.drafts[0].id,
        queueVersion: state.queue.version,
      });
      const receipt = await c.issue(take);
      assert.equal(receipt.draft, "D");
      assert.deepEqual(await b.issue(take), receipt);
      assert.deepEqual((await b.thread()).queue.drafts, []);
    }
  });
test("two boots fence stale release and resume creates a new attempt for the same unstarted Run only", async (t) => {
  const { a, start, server, hook, logs } = await setup(t, "claimed");
  await run(a, "A");
  await hook.ready();
  await queue(a, "B");
  const before = await a.thread();
  await server.stop();
  await hook.release();
  const middle = await start();
  const b = await connect(middle);
  const old = await b.thread();
  const oldRelease = op(b, old, {
    kind: "release",
    queueVersion: old.queue.version,
  });
  await middle.stop();
  const c = await connect(await start());
  const fresh = await c.thread();
  await c.issue(oldRelease, 409);
  await c.issue(
    {
      ...oldRelease,
      action: op(c, fresh, {
        kind: "release",
        queueVersion: fresh.queue.version,
      }).action,
    },
    409,
  );
  assert.ok(fresh.runs[0].resumable);
  const resume = op(c, fresh, {
    kind: "resume",
    runId: before.runs[0].id,
    version: fresh.version,
  });
  const saved = await c.issue(resume);
  assert.equal(saved.runId, before.runs[0].id);
  const resumed = await waitFor(c, (r) => r.phase === "running");
  assert.notEqual(resumed.runs[0].target, before.runs[0].target);
  await c.issue(c.command({ ...stop(before), version: resumed.version }), 409);
  const end = await waitFor(c, (r) => r.phase === "completed");
  assert.equal(end.runs.length, 1);
  assert.ok(end.queue.paused);
  assert.deepEqual(prompts(end), ["B"]);
  assert.equal((await logs()).length, 1);
});
test("claim and cancel are exclusive, an unstarted queue item returns to its position after a crash", async (t) => {
  const { a, b, start, server, hook } = await setup(t, "headClaimed");
  await toggle(a, "pause");
  await queue(a, "B");
  await queue(a, "C");
  const old = await b.thread();
  await toggle(a, "release");
  await hook.ready();
  const now = await b.thread();
  assert.ok(now.queue.items[0].frozen);
  await b.issue(op(b, old, { kind: "remove", item: item(old) }), 409);
  await b.issue(op(b, now, { kind: "remove", item: item(now) }), 409);
  await server.stop();
  await hook.release();
  const c = await connect(await start());
  const state = await c.thread();
  assert.deepEqual(prompts(state), ["B", "C"]);
  assert.ok(state.queue.paused);
  assert.equal(state.queue.items[0].frozen, false);
  assert.ok(!state.runs[0].resumable);
  await control(c, { kind: "remove", item: item(state) });
  assert.deepEqual(prompts(await c.thread()), ["C"]);
});
test("a changed file between interruption and resume prevents dispatch", async (t) => {
  const { a, home, server, start, hook } = await setup(t, "claimed");
  const thread = await a.thread();
  const path = join(home, "private", "scratch-" + thread.id, "sample");
  await writeFile(path, "before");
  await run(a, "A");
  await hook.ready();
  await server.stop();
  await hook.release();
  await writeFile(path, "after");
  const c = await connect(await start());
  const fresh = await c.thread();
  await control(c, {
    kind: "resume",
    runId: fresh.runs[0].id,
    version: fresh.version,
  });
  const end = await waitFor(c, (r) => r.phase === "failed");
  assert.match(end.runs[0].output, /文件已变化/);
  await assert.rejects(access(join(home, "agent.jsonl")), { code: "ENOENT" });
});
test("after a successor starts an older interrupted Run cannot resume", async (t) => {
  const { a, server, start, hook } = await setup(t, "accepted");
  await run(a, "A");
  await hook.ready();
  await queue(a, "B");
  await server.stop();
  await hook.release();
  const c = await connect(await start());
  await toggle(c, "release");
  const after = await waitFor(c, (r) => r.phase === "completed");
  assert.equal(after.runs[0].resumable, false);
  await c.issue(
    op(c, after, {
      kind: "resume",
      version: after.version,
      runId: after.runs[0].id,
    }),
    409,
  );
});
for (const first of ["resume", "release"])
  test("resume vs head claim, first = " + first, async (t) => {
    const { a, server, start, hook, hold } = await setup(t, "accepted");
    await run(a, "A");
    await hook.ready();
    await queue(a, "B");
    await server.stop();
    await hook.release();
    const gate = await hold("claimed");
    const fresh = await start();
    const c = await connect(fresh),
      other = await connect(fresh);
    const snapshot = await c.thread();
    const resume = op(c, snapshot, {
      kind: "resume",
      runId: snapshot.runs[0].id,
      version: snapshot.version,
    });
    const release = op(other, snapshot, {
      kind: "release",
      queueVersion: snapshot.queue.version,
    });
    if (first === "resume") {
      await c.issue(resume);
      await gate.ready();
      await other.issue(release);
    } else {
      await other.issue(release);
      await gate.ready();
      await c.issue(resume, 409);
    }
    const state = await c.thread();
    assert.equal(state.runs.filter((r) => r.phase === "claimed").length, 1);
    assert.equal(state.runs.at(-1).prompt, first === "resume" ? "A" : "B");
    await c.issue(c.command(stop(state)));
    await gate.release();
    const end = await c.thread();
    assert.deepEqual(prompts(end), ["B"]);
    if (first === "release") assert.ok(end.runs[0].resumable);
  });
test("stop-and-start transfers one selected queue item without releasing the rest", async (t) => {
  const { a, hook, logs } = await setup(t, "started");
  await run(a, "A");
  await hook.ready();
  await queue(a, "B");
  await queue(a, "C");
  const state = await a.thread();
  const cmd = op(a, state, {
    kind: "stopAndStart",
    run: runRef(state),
    item: item(state, 1),
  });
  await a.issue(cmd);
  await hook.release();
  const end = await waitFor(
    a,
    (r) => r.prompt === "C" && r.phase === "completed",
  );
  assert.deepEqual(prompts(end), ["B"]);
  assert.ok(end.queue.paused);
  assert.equal((await logs()).length, 2);
});

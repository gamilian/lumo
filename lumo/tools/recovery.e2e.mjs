import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { chromium } from "playwright";
import { fixture } from "./fixture.mjs";
import { connect, send, stop, until } from "./tasks-client.mjs";

const now = () => performance.now();
const round = (n) => Number(n.toFixed(2));
function stats(samples) {
  const sorted = samples.toSorted((a, b) => a - b);
  const quantile = (p) => round(sorted[Math.ceil(p * sorted.length) - 1]);
  return {
    n: sorted.length,
    p50: quantile(0.5),
    p95: quantile(0.95),
    max: quantile(1),
  };
}
function rss(pid) {
  const kb = execFileSync("ps", ["-o", "rss=", "-p", String(pid)], {
    encoding: "utf8",
  });
  return round(Number(kb.trim()) / 1024);
}
// Delay just the first ACK, then validate and reassemble the next snapshot in Chromium.
async function slowReader(t, server) {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage();
  await page.goto(server.base);
  await page.evaluate(
    async (code) => {
      const pair = await fetch("/api/v1/pair", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ code }),
      });
      if (!pair.ok) throw Error("pair failed");
      const { serverId, epoch, bootId } = await (
        await fetch("/api/v1/hello")
      ).json();
      const ws = new WebSocket("ws://" + location.host + "/api/v1/events");
      ws.onopen = () => ws.send(JSON.stringify({ serverId, epoch, bootId }));
      window.state = { frames: 0, boards: [] };
      const state = window.state;
      let chunks = [],
        cursor;
      ws.onclose = () => (state.closed = true);
      ws.onmessage = (e) => {
        const frame = JSON.parse(e.data);
        if (!chunks.length) cursor = frame.cursor;
        if (frame.cursor !== cursor || frame.part !== String(chunks.length))
          state.invalid = true;
        chunks.push(frame.data);
        if (frame.last) {
          const board = JSON.parse(chunks.join(""));
          if (board.cursor !== cursor) state.invalid = true;
          state.boards.push({
            cursor,
            parts: chunks.length,
            items: board.threads[0].queue.items.map((i) => i.id),
            phase: board.threads[0].runs.at(-1)?.phase,
          });
          chunks = [];
        }
        const ack = () =>
          ws.send(JSON.stringify({ cursor: frame.cursor, part: frame.part }));
        if (++state.frames === 1) window.release = ack;
        else ack();
      };
    },
    await server.pair(),
  );
  await page.waitForFunction(() => window.state.frames === 1, null, {
    timeout: 5000,
  });
  return page;
}

test(
  "a delayed reader converges after a burst and two forced restarts keep receipts and queue order",
  { timeout: 60000 },
  async (t) => {
    const args = ["--demo-agent", "--disable-codex"];
    const initial = [];
    for (let i = 0; i < 5; i++) {
      const fresh = await fixture(t, args);
      const before = now();
      const server = await fresh.start();
      initial.push(now() - before);
      await server.stop();
    }
    const { start } = await fixture(t, args);
    let server = await start();
    const client = await connect(server);
    await client.create();
    const idleRSS = rss(server.p.pid);
    const thread = await client.thread();
    const control = (operation) =>
      client.command({
        kind: "control",
        threadId: thread.id,
        boundary: thread.boundary,
        operation,
      });
    await client.issue(
      control({ kind: "pause", queueVersion: thread.queue.version }),
    );
    const page = await slowReader(t, server);
    const times = [],
      expected = [];
    let cmd, receipt;
    const started = now();
    for (let i = 0; i < 256; i++) {
      cmd = control({ kind: "enqueue", prompt: i + " " + "月".repeat(680) });
      const before = now();
      receipt = await client.issue(cmd);
      times.push(now() - before);
      assert.equal(receipt.itemId, cmd.requestId);
      expected.push(receipt.itemId);
    }
    assert.equal(new Set(expected).size, 256);
    const queueRSS = rss(server.p.pid);
    const ready = await client.thread();
    await client.issue(client.command(send(ready, "A")));
    const active = await until(async () => {
      const v = await client.thread();
      return v.runs[0].phase === "running" && v;
    });
    const stopping = client.command(stop(active));
    const beforeStop = now();
    await client.issue(stopping);
    const ack = now();
    const final = await until(async () => {
      const board = await client.board();
      return board.threads[0].runs[0].phase === "stopped" && board;
    });
    const stopped = now();
    const held = await page.evaluate(() => {
      const first = window.state.frames;
      window.release();
      return first;
    });
    assert.equal(held, 1);
    await page.waitForFunction(
      (cursor) => window.state.boards.at(-1)?.cursor === cursor,
      final.cursor,
      { timeout: 5000 },
    );
    const sync = now();
    const state = await page.evaluate(() => window.state);
    assert.ok(!state.invalid && !state.closed);
    assert.equal(state.boards.length, 2);
    const last = state.boards.at(-1);
    assert.ok(last.parts > 1);
    assert.deepEqual(last.items, expected);
    assert.equal(last.phase, "stopped");
    const afterRSS = rss(server.p.pid);
    await page.close();
    const oldThread = final.threads[0];
    const late = client.command({
      kind: "control",
      threadId: thread.id,
      boundary: oldThread.boundary,
      operation: { kind: "enqueue", prompt: "late" },
    });
    const restart = [];
    const boots = new Set([late.bootId]);
    for (let i = 0; i < 2; i++) {
      await server.stop();
      const begin = now();
      server = await start();
      restart.push(round(now() - begin));
      const current = await connect(server);
      boots.add(current.command(late.action).bootId);
      assert.deepEqual(await current.issue(cmd), receipt);
      assert.deepEqual(await current.receipt(cmd.requestId), receipt);
      assert.equal((await current.issue(late, 409)).code, "conflict");
      const recovered = await current.thread();
      assert.equal(recovered.boundary, oldThread.boundary);
      assert.ok(recovered.queue.paused);
      assert.deepEqual(
        recovered.queue.items.map((i) => i.id),
        expected,
      );
      assert.deepEqual(
        recovered.runs.map((r) => r.phase),
        ["stopped"],
      );
    }
    assert.equal(boots.size, 3);
    t.diagnostic(
      JSON.stringify({
        platform: process.platform,
        arch: process.arch,
        emptyStartMs: stats(initial),
        restartMs: restart,
        enqueueMs: stats(times),
        stopReceiptMs: round(ack - beforeStop),
        stoppedObservedMs: round(stopped - beforeStop),
        delayedMs: round(stopped - started),
        catchupMs: round(sync - stopped),
        bytes: Buffer.byteLength(JSON.stringify(final)),
        parts: last.parts,
        rssMiB: [idleRSS, queueRSS, afterRSS],
      }),
    );
  },
);

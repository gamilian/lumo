import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdir, writeFile, readFile } from "node:fs/promises";
import { resolve, join } from "node:path";
import { spawnSync } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import { binary, fixture } from "./fixture.mjs";
import { connect, send, until } from "./tasks-client.mjs";

for (const duplicate of [false, true])
  test(`v24 native ownership before resume: duplicate=${duplicate}`, async (t) => {
    const fx = await fixture(t, ["--codex-agent"]);
    await mkdir(join(fx.home, "bin"));
    fx.opts.env.SCENARIO = "identityUpgrade";
    await writeFile(join(fx.home, "identity"), "A");
    await writeFile(
      join(fx.home, "bin/codex"),
      `#!/bin/sh\nexec "${process.execPath}" "${resolve("tools/fixtures/codex.mjs")}"\n`,
      { mode: 0o700 },
    );
    const prior = await fx.start(
      resolve(
        process.env.LUMO_REPLY_BINARY ??
          "artifacts/m2.2-reply/lumo-server-dev-darwin-arm64/lumo-server",
      ),
    );
    const a = await connect(prior);
    const create = () =>
      a.issue(
        a.command({ kind: "createCodex", model: "fixture", supervised: true }),
      );
    await create();
    await a.confirmRecipient();
    await a.issue(a.command(send(await a.thread(), "before")));
    const original = await until(async () => {
      const v = await a.thread();
      return v.runs[0]?.phase === "completed" && v;
    });
    if (duplicate) await create();
    await prior.stop();
    const db = new DatabaseSync(join(fx.db, "lumo.sqlite3"));
    try {
      assert.equal(db.prepare("PRAGMA user_version").get().user_version, 24);
      if (duplicate)
        db.prepare(
          "UPDATE threads SET native=(SELECT native FROM threads WHERE id=?) WHERE native IS NULL",
        ).run(original.id);
    } finally {
      db.close();
    }
    const b = await connect(await fx.start());
    const read = async () =>
      (await b.board()).threads.find((row) => row.id === original.id);
    await b.issue(b.command(send(await read(), "after")));
    const last = await until(async () => {
      const v = (await read()).runs[1];
      return v && ["failed", "completed"].includes(v.phase) && v;
    });
    const calls = (await readFile(join(fx.home, "observed.jsonl"), "utf8"))
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line).method);
    if (duplicate) {
      assert.equal(last.phase, "failed");
      assert.equal((await read()).queue.drafts[0].prompt, "after");
      assert.deepEqual(calls, ["thread/start", "turn/start"]);
    } else {
      assert.equal(last.phase, "completed");
      assert.equal(last.nativeThread, original.runs[0].nativeThread);
      assert.deepEqual(calls, [
        "thread/start",
        "turn/start",
        "thread/resume",
        "turn/start",
      ]);
    }
  });
for (const version of [10, 11])
  test(
    "v" +
      version +
      " rollback and migration: native history and paused input require explicit recipient confirmation",
    async (t) => {
      const old = resolve(
          version === 10
            ? process.env.LUMO_RECEIPTS_BINARY
            : (process.env.LUMO_NATIVE_BINARY ??
                "artifacts/m1.3-native/lumo-server-dev-darwin-arm64/lumo-server"),
        ),
        args = ["--codex-agent"];
      const { home, db, start, opts } = await fixture(t, args);
      await mkdir(join(home, "bin"));
      opts.env.SCENARIO = "identity";
      await writeFile(join(home, "identity"), "A");
      await writeFile(
        join(home, "bin/codex"),
        '#!/bin/sh\nexec "' +
          process.execPath +
          '" "' +
          resolve("tools/fixtures/codex.mjs") +
          '"\n',
        { mode: 0o700 },
      );
      const server = await start(old),
        a = await connect(server);
      const create = a.command({
        kind: "createCodex",
        model: "fixture",
        supervised: true,
      });
      const saved = await a.issue(create);
      const command = (c, t, operation) =>
        c.command({
          kind: "control",
          threadId: t.id,
          boundary: t.boundary,
          operation,
        });
      if (version === 11) await a.confirmRecipient();
      const priorAccount =
        version === 11
          ? (await a.read("tasks?recipient=true")).threads[0].recipient
          : null;
      await a.issue(a.command(send(await a.thread(), "first")));
      await until(async () => (await a.thread()).runs[0].phase === "completed");
      const v = await a.thread();
      await a.issue(
        command(a, v, { kind: "pause", queueVersion: v.queue.version }),
      );
      await a.issue(command(a, v, { kind: "enqueue", prompt: "retained" }));
      await server.stop();
      function inspect(version, action) {
        const sql = new DatabaseSync(join(db, "lumo.sqlite3"));
        try {
          assert.equal(
            sql.prepare("PRAGMA user_version").get().user_version,
            version,
          );
          action?.(sql);
        } finally {
          sql.close();
        }
      }
      const refusal = (exe) => {
        const r = spawnSync(exe, ["--data-dir", db, "--port", "0", ...args], {
          ...opts,
          timeout: 3000,
          encoding: "utf8",
        });
        assert.ok(!r.error && r.status > 0);
        return r.stderr;
      };
      inspect(version, (s) =>
        s.exec(
          "CREATE TRIGGER block_guard BEFORE UPDATE ON task_meta BEGIN SELECT raise(abort,'guard blocked'); END;",
        ),
      );
      assert.match(refusal(binary), /guard blocked/);
      inspect(version, (s) => {
        assert.ok(
          !s
            .prepare("PRAGMA table_info(task_meta)")
            .all()
            .some(
              (x) =>
                x.name ===
                (version === 10 ? "native_guard_hash" : "provider_hash"),
            ),
        );
        s.exec("DROP TRIGGER block_guard");
      });
      const rollback = await start(old);
      assert.equal(
        (await (await connect(rollback)).thread()).queue.items[0].prompt,
        "retained",
      );
      await rollback.stop();
      for (let attempt = 0; attempt < 2; attempt++) {
        const next = await start(),
          c = await connect(next);
        inspect(25);
        assert.deepEqual(await c.issue(create), saved);
        const view = async () =>
          (await c.read("tasks?recipient=true")).threads[0];
        const t = await view();
        assert.equal(t.confirmed, attempt === 1);
        assert.equal(t.runs[0].nativeThread, v.runs[0].nativeThread);
        assert.equal(t.queue.items[0].prompt, "retained");
        assert.ok(t.queue.paused);
        if (!attempt) {
          await c.issue(c.command(send(t)), 409);
          await c.issue(
            command(c, t, { kind: "release", queueVersion: t.queue.version }),
            409,
          );
          if (version === 11) {
            assert.match(priorAccount, /^[a-f0-9]{64}$/);
            assert.equal(t.recipient, priorAccount);
            assert.equal(t.confirmed, false);
            await writeFile(join(home, "identity"), "B");
            await assert.rejects(c.confirmRecipient(), /instance/);
            await writeFile(join(home, "identity"), "A");
          }
          await c.confirmRecipient();
          assert.equal((await view()).confirmed, true);
          assert.equal(
            (await view()).recipient,
            (await c.read("recipient")).fingerprint,
          );
          assert.deepEqual((await view()).queue, t.queue);
        }
        assert.equal((await view()).runs.length, 1);
        await next.stop();
        assert.match(refusal(old), /不支持的数据库版本 25/);
      }
      assert.deepEqual(
        (await readFile(join(home, "observed.jsonl"), "utf8"))
          .trim()
          .split("\n")
          .map((x) => JSON.parse(x).method),
        ["thread/start", "turn/start"],
      );
    },
  );

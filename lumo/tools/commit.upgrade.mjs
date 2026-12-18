import { test } from "node:test";
import assert from "node:assert/strict";
import { join, resolve } from "node:path";
import { readFile, writeFile } from "node:fs/promises";
import { spawnSync } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import { binary, fixture, login, post } from "./fixture.mjs";
import { connect, send, until } from "./tasks-client.mjs";
import { git, repo } from "./git-fixture.mjs";

for (const [version, prior, table, column] of [
  [24, process.env.LUMO_REPLY_BINARY, "feishu_cards", "cards_hash"],
  [23, process.env.LUMO_ADMIT_BINARY, "feishu_replies", "replies_hash"],
  [22, process.env.LUMO_CONNECT_BINARY, "feishu_scopes", "admission_hash"],
  [21, process.env.LUMO_LINK_BINARY, "feishu_connection", "connection_hash"],
  [20, process.env.LUMO_REPLAY_BINARY, "replay_links", "links_hash"],
  [19, process.env.LUMO_DESKTOP_BINARY, "replay_inbox", "inbox_hash"],
  [18, process.env.LUMO_CLEANUP_BINARY, "codex_defaults", "defaults_hash"],
  [17, process.env.LUMO_SETTLE_BINARY, "cleanups", "cleanup_hash"],
  [16, process.env.LUMO_TERMINAL_BINARY, "thread_activity", "activity_hash"],
  [
    15,
    process.env.LUMO_ATTACHMENTS_BINARY,
    "input_revisions",
    "revisions_hash",
  ],
  [14, process.env.LUMO_PUSH_BINARY, "attachments_hash", "attachments_hash"],
  [13, process.env.LUMO_STAGE_BINARY, "checkout_edits", "writes_hash"],
  [12, process.env.LUMO_FIXES_BINARY, "git_stages", "stages_hash"],
  [8, process.env.LUMO_HISTORY_BINARY, "git_commits", "commits_hash"],
  [9, process.env.LUMO_RELIABILITY_BINARY, "closed_requests", "closures_hash"],
])
  test(
    "v" +
      version +
      " migration rolls back on failure, retains rounds, request identities and staging, then excludes the old writer",
    async (t) => {
      const previous = resolve(prior);
      const args = ["--demo-agent", "--disable-codex"];
      const { home, db, opts, start } = await fixture(t, args);
      opts.env.PATH = process.env.PATH;
      const source = await repo(home, "source");
      const old = await start(previous),
        a = await connect(old);
      assert.equal((await a.add(source)).status, 200);
      const { threadId } = await a.create(source);
      const cmd = a.command(send(await a.thread()));
      const accepted = await a.issue(cmd);
      const v = await until(async () => {
        const v = await a.thread();
        return v.runs.at(-1)?.phase === "running" && v;
      });
      const file = join(v.workspace, "README.md");
      await writeFile(file, "recorded\n");
      await git(v.workspace, "commit", "-am", "prior round");
      await until(
        async () => (await a.thread()).runs.at(-1)?.phase === "completed",
      );
      await writeFile(file, "staged\n");
      let stage;
      if (version >= 13) {
        const {
          url,
          headers,
          hello: { serverId, epoch, bootId },
        } = await login(old);
        const target = {
          serverId,
          epoch,
          bootId,
          threadId,
          repository: source,
        };
        const list = await (
          await post(url + "changes", { ...target, selection: null }, headers)
        ).json();
        const { head, branch, version: pageVersion } = list;
        const requestId = crypto.randomUUID();
        stage = {
          ...target,
          requestId,
          head,
          branch,
          version: pageVersion,
          unstage: false,
          key: list.entries.find(
            (e) => e.path === "README.md" && e.layer === "worktree",
          ).key,
        };
        assert.equal((await post(url + "stages", stage, headers)).status, 200);
        await until(
          async () =>
            (
              await (
                await fetch(
                  url +
                    "stages/" +
                    requestId +
                    "?" +
                    new URLSearchParams({ serverId, epoch }),
                  { headers },
                )
              ).json()
            ).state === "applied",
        );
      } else await git(v.workspace, "add", "README.md");
      await writeFile(file, "later\n");
      const index = join(
        await git(v.workspace, "rev-parse", "--absolute-git-dir"),
        "index",
      );
      const bytes = await readFile(index);
      async function history(s) {
        const {
          headers,
          url,
          hello: { serverId, epoch, bootId },
        } = await login(s);
        const target = {
          serverId,
          epoch,
          bootId,
          threadId,
          repository: source,
          runId: accepted.runId,
        };
        const list = await (
          await post(url + "changes", { ...target, selection: null }, headers)
        ).json();
        const patch = await (
          await post(
            url + "changes",
            {
              ...target,
              selection: { key: list.entries[0].key, version: list.version },
            },
            headers,
          )
        ).json();
        assert.match(patch.patch, /^\+recorded$/m);
        return { serverId, epoch, patch };
      }
      const before = await history(old);
      await old.stop();
      const inspect = (version, action) => {
        const sql = new DatabaseSync(join(db, "lumo.sqlite3"));
        try {
          assert.equal(
            sql.prepare("pragma user_version").get().user_version,
            version,
          );
          action?.(sql);
        } finally {
          sql.close();
        }
      };
      const refused = (exe) => {
        const r = spawnSync(exe, ["--data-dir", db, "--port", "0", ...args], {
          ...opts,
          timeout: 3000,
          encoding: "utf8",
        });
        assert.ok(!r.error && r.status > 0);
        return r.stderr;
      };
      inspect(version, (sql) =>
        sql.exec(
          version === 14
            ? "ALTER TABLE task_meta ADD COLUMN attachments_hash TEXT"
            : "CREATE TABLE " + table + "(blocker TEXT)",
        ),
      );
      assert.ok(refused(binary).includes(table));
      inspect(version, (sql) => {
        if (version === 14) {
          sql.exec("ALTER TABLE task_meta DROP COLUMN attachments_hash");
          return;
        }
        assert.ok(
          !sql
            .prepare("PRAGMA table_info(task_meta)")
            .all()
            .some((x) => x.name === column),
        );
        sql.exec("DROP TABLE " + table);
      });
      const rollback = await start(previous);
      assert.deepEqual(await history(rollback), before);
      await rollback.stop();
      for (let i = 0; i < 2; i++) {
        const migrated = await start();
        inspect(25);
        const c = await connect(migrated);
        if (stage) {
          const { url, headers } = await login(migrated);
          const result = await (
            await post(url + "stages", stage, headers)
          ).json();
          assert.equal(result.state, "applied");
          assert.equal(result.requestId, stage.requestId);
        }
        assert.deepEqual(await c.issue(cmd), accepted);
        assert.deepEqual(await history(migrated), before);
        assert.deepEqual(await readFile(index), bytes);
        assert.equal(await readFile(file, "utf8"), "later\n");
        await migrated.stop();
        assert.match(refused(previous), /不支持的数据库版本 25/);
      }
    },
  );

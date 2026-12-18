import { createHash } from "node:crypto";
import { test } from "node:test";
import assert from "node:assert/strict";
import { chromium } from "playwright";
import { login, post, fixture } from "./fixture.mjs";
import { git, repo } from "./git-fixture.mjs";
import { connect, until } from "./tasks-client.mjs";
import { join, resolve } from "node:path";
import { writeFile } from "node:fs/promises";
const reliability =
  process.env.LUMO_RELIABILITY_BINARY &&
  resolve(process.env.LUMO_RELIABILITY_BINARY);
const commit =
  process.env.LUMO_COMMIT_BINARY && resolve(process.env.LUMO_COMMIT_BINARY);
const history =
  process.env.LUMO_HISTORY_BINARY && resolve(process.env.LUMO_HISTORY_BINARY);
const round =
  process.env.LUMO_ROUND_BINARY && resolve(process.env.LUMO_ROUND_BINARY);
const v7 =
  process.env.LUMO_FILES_BINARY && resolve(process.env.LUMO_FILES_BINARY);
const previous =
  process.env.LUMO_PREVIOUS_BINARY && resolve(process.env.LUMO_PREVIOUS_BINARY);
for (const [version, binary] of [
  ["M1.2", previous],
  ...(process.env.LUMO_REPLY_BINARY
    ? [["reply", resolve(process.env.LUMO_REPLY_BINARY)]]
    : []),
  ...(process.env.LUMO_ADMIT_BINARY
    ? [["admit", resolve(process.env.LUMO_ADMIT_BINARY)]]
    : []),
  ...(process.env.LUMO_CONNECT_BINARY
    ? [["connect", resolve(process.env.LUMO_CONNECT_BINARY)]]
    : []),
  ...(process.env.LUMO_LINK_BINARY
    ? [["link", resolve(process.env.LUMO_LINK_BINARY)]]
    : []),
  ...(process.env.LUMO_REPLAY_BINARY
    ? [["replay", resolve(process.env.LUMO_REPLAY_BINARY)]]
    : []),
  ...(process.env.LUMO_DESKTOP_BINARY
    ? [["desktop", resolve(process.env.LUMO_DESKTOP_BINARY)]]
    : []),
  ...(process.env.LUMO_CLEANUP_BINARY
    ? [["cleanup", resolve(process.env.LUMO_CLEANUP_BINARY)]]
    : []),
  ...(process.env.LUMO_SETTLE_BINARY
    ? [["settle", resolve(process.env.LUMO_SETTLE_BINARY)]]
    : []),
  ...(process.env.LUMO_TERMINAL_BINARY
    ? [["terminal", resolve(process.env.LUMO_TERMINAL_BINARY)]]
    : []),
  ...(process.env.LUMO_ATTACHMENTS_BINARY
    ? [["attachments", resolve(process.env.LUMO_ATTACHMENTS_BINARY)]]
    : []),
  ...(process.env.LUMO_PUSH_BINARY
    ? [["push", resolve(process.env.LUMO_PUSH_BINARY)]]
    : []),
  ...(process.env.LUMO_STAGE_BINARY
    ? [["stage", resolve(process.env.LUMO_STAGE_BINARY)]]
    : []),
  ...(process.env.LUMO_FIXES_BINARY
    ? [["fixes", resolve(process.env.LUMO_FIXES_BINARY)]]
    : []),
  ...(process.env.LUMO_NATIVE_BINARY
    ? [["native", resolve(process.env.LUMO_NATIVE_BINARY)]]
    : []),
  ...(process.env.LUMO_RECEIPTS_BINARY
    ? [["receipts", resolve(process.env.LUMO_RECEIPTS_BINARY)]]
    : []),
  ...(reliability ? [["reliability", reliability]] : []),
  ...(commit ? [["commit", commit]] : []),
  ...(history ? [["history", history]] : []),
  ...(round ? [["round", round]] : []),
  ...(v7 ? [["v7", v7]] : []),
])
  for (const oldPage of [true, false])
    test(
      oldPage
        ? version + " Web with current Server"
        : "current Web with " + version + " Server",
      async (t) => {
        assert.ok(binary, "set LUMO_PREVIOUS_BINARY to M1.2");
        const host = await fixture(t, ["--demo-agent", "--disable-codex"]);
        host.opts.env.PATH = process.env.PATH;
        const assets = await fixture(t);
        const backend = await host.start(oldPage ? undefined : binary);
        const ui = await assets.start(oldPage ? binary : undefined);
        const project = await repo(host.home, "project");
        const c = await connect(backend);
        assert.equal((await c.add(project)).status, 200);
        await c.create(project);
        const browser = await chromium.launch({
          executablePath: process.env.CHROMIUM_PATH,
        });
        t.after(() => browser.close());
        const page = await browser.newPage();
        page.setDefaultTimeout(9000);
        // A synthetic document can cause Chromium to block the real loopback WebSocket.
        // Keep the Server document and load the other version's entry assets into it.
        const html = await (await fetch(ui.base)).text();
        const assetsByType = new Map(
          [
            ...html.matchAll(
              /(?:src|href)="(\/assets\/index-[^"]+\.(js|css))"/g,
            ),
          ].map(([, path, type]) => [type, path]),
        );
        assert.equal(assetsByType.size, 2);
        const loaded = new Set();
        await page.route("**/assets/*", async (route) => {
          const path = new URL(route.request().url()).pathname;
          const type = path.match(/^\/assets\/index-[^/]+\.(js|css)$/)?.[1];
          const selected = assetsByType.get(type) ?? path;
          // The lazy chunk imports its own entry by hash. Give the entry a
          // single module URL, or the second import mounts a second Vue app.
          if (type === "js" && path !== selected)
            return route.fulfill({
              contentType: "text/javascript",
              body: "import " + JSON.stringify(selected) + ";",
            });
          const response = await page.request.get(
            new URL(selected, ui.base).href,
          );
          assert.equal(response.status(), 200);
          if (type) loaded.add(type);
          await route.fulfill({ response });
        });
        await page.goto(backend.base);
        await page.getByLabel("配对码").fill(await backend.pair());
        await page.getByRole("button", { name: "连接主机" }).click();
        assert.equal(loaded.size, 2);
        await page.getByLabel("任务内容").fill("版本兼容");
        await page
          .getByRole("button", { name: "发送任务", exact: true })
          .click();
        if (version !== "M1.2" && version !== "v7") {
          const v = await until(async () => {
            const v = await c.thread();
            return v.runs[0]?.phase === "running" && v;
          });
          await writeFile(join(v.workspace, "README.md"), "observed");
          await git(v.workspace, "commit", "-am", "in round");
          await page
            .getByText("模拟回复 · 版本兼容", { exact: true })
            .waitFor();
          await page.getByText(/本轮变更 ·/).click();
          await page.getByText("期间新增提交 · 1").waitFor();
          assert.equal(
            await page.getByText("查看本轮提交差异").count(),
            version === "round" ? 0 : 1,
          );
          if (version !== "round") {
            await git(project, "config", "user.name", "Fixture");
            await git(
              project,
              "config",
              "user.email",
              "fixture@example.invalid",
            );
            await writeFile(join(v.workspace, "added"), "new");
            await git(v.workspace, "add", "added");
          }
          await writeFile(join(v.workspace, "README.md"), "after");
          await page.getByText("当前未提交变更", { exact: true }).click();
          await page
            .getByRole("group", { name: "未暂存", exact: true })
            .getByRole("button", { name: /README/ })
            .click();
          await page
            .getByRole("textbox", { name: "只读 Git 差异" })
            .getByText("+after", { exact: true })
            .waitFor();
          const message = page.getByLabel("提交信息", { exact: true });
          if (version !== "round" && version !== "history") {
            await message.fill("compatible");
            await page.getByRole("button", { name: "预览本地提交" }).click();
            await page.getByRole("button", { name: "确认本地提交" }).click();
            await page.getByText("本地提交成功", { exact: true }).waitFor();
            assert.equal(await git(v.workspace, "show", "HEAD:added"), "new");
            assert.equal(
              await git(v.workspace, "show", "HEAD:README.md"),
              "observed",
            );
          } else assert.equal(await message.count(), 0);
          if (oldPage && version === "push") {
            const {
              headers,
              url,
              hello: { serverId, epoch, bootId },
            } = await login(backend);
            const { id: threadId, boundary, queue } = await c.thread();
            const bytes = Buffer.from("attachment");
            const digest = createHash("sha256").update(bytes).digest("hex");
            const file = await (
              await fetch(
                url +
                  "attachments?" +
                  new URLSearchParams({
                    serverId,
                    epoch,
                    bootId,
                    threadId,
                    name: "note.txt",
                    size: String(bytes.length),
                    digest,
                  }),
                { headers, method: "POST", body: bytes },
              )
            ).json();
            const op = (operation) =>
              c.issue(
                c.command({ kind: "control", threadId, boundary, operation }),
              );
            await op({ kind: "pause", queueVersion: queue.version });
            await op({ kind: "enqueue", prompt: "带附件", files: [file] });
            await page
              .getByText(/含 1 个文件引用，请在新版工作台核对/)
              .waitFor();
            await page
              .getByRole("button", { name: "编辑", exact: true })
              .click();
            await page.getByLabel("编辑等待项").fill("旧端");
            const rejected = page.waitForResponse(
              (r) =>
                r.url() === url + "tasks" && r.request().method() === "POST",
            );
            await page
              .getByRole("button", { name: "保存修改", exact: true })
              .click();
            assert.equal((await rejected).status(), 409);
            const current = (await c.read("tasks?files=true&attachments=true"))
              .threads[0].queue.items[0];
            assert.equal(current.prompt, "带附件");
            assert.deepEqual(current.files, [file]);
          }
          return;
        }
        await page.getByText("模拟回复 · 版本兼容", { exact: true }).waitFor();
        assert.equal(
          await page.getByText("工作区文件 · 只读").count(),
          version === "v7" ? 1 : 0,
        );
        assert.equal(await page.getByText("当前未提交变更").count(), 0);
        if (!oldPage) return;
        const {
          headers,
          url,
          hello: { serverId, epoch, bootId },
        } = await login(backend);
        const { id: threadId, boundary, queue } = await c.thread();
        const read = async (path, version) =>
          (
            await post(
              url + "files",
              {
                serverId,
                epoch,
                bootId,
                threadId,
                repository: project,
                original: false,
                path,
                version,
                offset: "0",
              },
              headers,
            )
          ).json();
        const { version: fileVersion } = (await read("", null)).entries.find(
          (e) => e.name === "README.md",
        );
        const { digest } = await read("README.md", fileVersion);
        let files = [
          {
            path: "README.md",
            repository: project,
            original: false,
            version: fileVersion,
            digest,
          },
        ];
        if (version === "v7") {
          await writeFile(
            join((await c.thread()).workspace, "README.md"),
            "changed\n",
          );
          const changes = async (selection = null) =>
            (
              await post(
                url + "changes",
                {
                  serverId,
                  epoch,
                  bootId,
                  threadId,
                  repository: project,
                  selection,
                },
                headers,
              )
            ).json();
          const list = await changes(),
            { key } = list.entries[0];
          const patch = await changes({ version: list.version, key });
          files = [
            {
              ...files[0],
              version: list.version,
              digest: patch.digest,
              diff: {
                key,
                head: patch.head,
                previous: null,
                staged: false,
                old: true,
                start: "1",
                end: "1",
              },
            },
          ];
        }
        const op = (operation) =>
          c.issue(
            c.command({ kind: "control", threadId, boundary, operation }),
          );
        await op({ kind: "pause", queueVersion: queue.version });
        await op({ kind: "enqueue", prompt: "新等待项", files });
        await page.getByText(/含 1 个文件引用，请在新版工作台核对/).waitFor();
        await page.getByRole("button", { name: "编辑", exact: true }).click();
        await page.getByLabel("编辑等待项").fill("旧版修改");
        const rejected = page.waitForResponse(
          (r) => r.url() === url + "tasks" && r.request().method() === "POST",
        );
        await page
          .getByRole("button", { name: "保存修改", exact: true })
          .click();
        assert.equal((await rejected).status(), 409);
        const board = await (
          await fetch(url + "tasks?files=true&diff=true", { headers })
        ).json();
        const [item] = board.threads[0].queue.items;
        assert.equal(item.prompt, "新等待项");
        assert.deepEqual(item.files, files);
      },
    );

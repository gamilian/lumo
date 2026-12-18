import assert from "node:assert/strict";
import { test } from "node:test";
import { access } from "node:fs/promises";
import { chromium } from "playwright";
import { fixture } from "./fixture.mjs";
import { connect, send, until } from "./tasks-client.mjs";
import { join } from "node:path";
import { git, repo } from "./git-fixture.mjs";

test("Web creates an isolated checkout, requires one-time confirmation to share, then resets to independent", async (t) => {
  const { start, home, opts } = await fixture(t, [
    "--demo-agent",
    "--disable-codex",
  ]);
  opts.env.PATH = process.env.PATH;
  const source = await repo(home, "前端 项目");
  await git(source, "branch", "release");
  const server = await start(),
    c = await connect(server);
  assert.equal((await c.add(source)).status, 200);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(8000);
  await page.goto(server.base);
  await page.getByLabel("配对码").fill(await server.pair());
  await page.getByText("连接主机", { exact: true }).click();
  const project = page.getByLabel("新对话目录"),
    create = page.getByRole("button", { name: "新建对话", exact: true });
  await project.selectOption(source);
  await page.getByText(/Git 工作树 ·/).click();
  await page.getByLabel("基准分支").fill("release");
  await create.click();
  const view = page.getByRole("region", { name: "任务工作区" });
  await view.getByText(/待准备/).waitFor();
  const first = await c.thread();
  assert.equal(first.requestedBase, "release");
  await assert.rejects(access(first.workspace), { code: "ENOENT" });
  await page.getByLabel("任务内容").fill("只读");
  await page.getByRole("button", { name: "发送任务", exact: true }).click();
  await view.getByText(/本地 release/).waitFor();
  await view.getByText("1 / 1 就绪", { exact: false }).waitFor();
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
    0,
  );
  const select = page.getByLabel("工作树来源");
  await select.selectOption(first.id);
  assert.ok(await create.isDisabled());
  const consent = page.getByRole("checkbox", { name: /确认共享文件/ });
  await consent.check();
  await project.selectOption("");
  await project.selectOption(source);
  await page.getByText(/Git 工作树 ·/).click();
  assert.equal(await select.inputValue(), "");
  await select.selectOption(first.id);
  assert.ok(await create.isDisabled());
  await consent.check();
  async function createGitThread() {
    const response = page.waitForResponse(
      (res) =>
        res.url() === server.base + "api/v1/tasks" &&
        res.request().method() === "POST" &&
        res.request().postDataJSON().action.kind === "createGit",
    );
    await create.click();
    const res = await response;
    assert.equal(res.status(), 200);
    return (await res.json()).threadId;
  }
  const sharedId = await createGitThread();
  await view.getByText(/共用检出/).waitFor();
  // A completed run moves the original conversation ahead of the shared one.
  const owner = await until(async () => {
    const v = (await c.board()).threads.find((t) => t.id === first.id);
    return v.runs.at(-1)?.phase === "completed" && v;
  });
  if ((await c.thread()).id !== first.id)
    await c.issue(c.command(send(owner, "排序变化")));
  const { threads } = await c.board();
  assert.equal(threads[0].id, first.id);
  const second = threads.find((t) => t.id === sharedId);
  assert.ok(second);
  assert.equal(second.workspace, first.workspace);
  assert.equal(second.sharedFrom, first.id);
  assert.equal(second.runs.length, 0);
  assert.equal(await select.inputValue(), "");
  const thirdId = await createGitThread();
  await view.getByText(/待准备/).waitFor();
  const third = (await c.board()).threads.find((t) => t.id === thirdId);
  assert.ok(third);
  assert.equal(third.sharedFrom, null);
  assert.notEqual(third.workspace, first.workspace);
});
test("multi-repository Web scope starts empty and only the selected repository is checked out", async (t) => {
  const { start, home, opts } = await fixture(t, [
    "--demo-agent",
    "--disable-codex",
  ]);
  opts.env.PATH = process.env.PATH;
  const root = join(home, "pair"),
    a = await repo(root, "one"),
    b = await repo(root, "two");
  const server = await start(),
    c = await connect(server);
  assert.equal((await c.add(root)).status, 200);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const p = await browser.newPage({ viewport: { width: 360, height: 780 } });
  p.setDefaultTimeout(9000);
  const btn = (name) => p.getByRole("button", { name, exact: true });
  await p.goto(server.base);
  await p.getByLabel("配对码").fill(await server.pair());
  await btn("连接主机").click();
  await p.getByLabel("新对话目录").selectOption(root);
  await p.getByLabel(b).waitFor();
  assert.ok(await btn("新建对话").isDisabled());
  await p.getByLabel(a).check();
  await btn("新建对话").click();
  await p.getByLabel("任务内容").fill("只读");
  await btn("发送任务").click();
  await p.getByText(/1 \/ 1 就绪/).waitFor();
  const state = await c.thread();
  assert.deepEqual(
    state.repositories.map((r) => r.source),
    [a],
  );
  assert.equal(
    (await git(b, "worktree", "list", "--porcelain")).split("worktree ").length,
    2,
  );
});
test("Web keeps a new draft through failed fetch, explicit local selection and manual send", async (t) => {
  const { start, home, opts } = await fixture(t, [
    "--demo-agent",
    "--disable-codex",
  ]);
  opts.env.PATH = process.env.PATH;
  const project = await repo(home, "source");
  await git(project, "remote", "add", "origin", join(home, "missing"));
  const oid = await git(project, "rev-parse", "HEAD");
  const server = await start(),
    c = await connect(server);
  assert.equal((await c.add(project)).status, 200);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const p = await browser.newPage({ viewport: { width: 360, height: 780 } });
  p.setDefaultTimeout(9000);
  const btn = (name) => p.getByRole("button", { name, exact: true });
  await p.goto(server.base);
  await p.getByLabel("配对码").fill(await server.pair());
  await btn("连接主机").click();
  await p.getByLabel("新对话目录").selectOption(project);
  await btn("新建对话").click();
  const input = p.getByLabel("任务内容");
  await input.fill("待发送");
  await btn("发送任务").click();
  await btn("重试拉取").waitFor();
  await input.fill("新草稿");
  await p.getByText("改用本地提交").click();
  await p.getByText(oid, { exact: true }).waitFor();
  await btn("确认使用此提交").click();
  await p.getByText("基准已固定，尚未发送").waitFor();
  assert.equal(await input.inputValue(), "新草稿");
  assert.ok(await btn("取回到空输入框").isDisabled());
  const state = await c.thread();
  assert.equal(state.runs.length, 1);
  await assert.rejects(access(state.workspace), { code: "ENOENT" });
  await input.fill("");
  await btn("取回到空输入框").click();
  await btn("发送任务").click();
  await p.getByText("模拟回复 · 待发送").waitFor();
  assert.equal(await git(state.workspace, "rev-parse", "HEAD"), oid);
});

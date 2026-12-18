import assert from "node:assert/strict";
import { test } from "node:test";
import { join } from "node:path";
import { access, readFile, writeFile } from "node:fs/promises";
import { chromium } from "playwright";
import { fixture } from "./fixture.mjs";
import { repo } from "./git-fixture.mjs";
import { connect } from "./tasks-client.mjs";

async function open(t) {
  const { home, opts, start } = await fixture(t, [
    "--demo-agent",
    "--disable-codex",
  ]);
  opts.env.PATH = process.env.PATH;
  const source = await repo(home, "初始化 项目");
  const s = await start();
  const c = await connect(s);
  assert.equal((await c.add(source)).status, 200);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const p = await browser.newPage({ viewport: { width: 360, height: 780 } });
  p.setDefaultTimeout(9000);
  const errors = [];
  p.on("pageerror", (e) => errors.push(e.message));
  t.after(() => assert.deepEqual(errors, []));
  const button = (name) => p.getByRole("button", { name, exact: true });
  await p.goto(s.base);
  await p.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await p.getByLabel("新对话目录").selectOption(source);
  await p.getByText("项目设置 · 工作树初始化").click();
  const command = p.getByLabel("初始化命令", { exact: true }),
    consent = p.getByLabel("我已核对复制范围和本机命令");
  await command.waitFor();
  const save = async () => {
    await consent.check();
    await button("保存初始化设置").click();
    await p.getByText("已保存初始化设置 v1").waitFor();
    assert.ok(await button("保存初始化设置").isDisabled());
  };
  const startTask = async () => {
    await button("新建对话").click();
    await p.getByLabel("任务内容").fill("继续开发");
    await button("发送任务").click();
  };
  return { p, c, button, source, command, consent, save, startTask };
}

test("Web validates consent and recovers a lost setup receipt, then repairs in place without dispatch", async (t) => {
  const { p, c, button, source, command, consent, save, startTask } =
    await open(t);
  assert.equal(await command.inputValue(), "");
  assert.ok(await button("保存初始化设置").isDisabled());
  await p.getByLabel(/复制文件/).fill("local.config");
  await consent.check();
  await command.fill("test -e local.config && echo ran >>count");
  assert.ok(await button("保存初始化设置").isDisabled());
  const writes = [];
  await p.route("**/api/v1/setup", async (route) => {
    if (route.request().method() !== "POST") return route.continue();
    writes.push(route.request().postDataJSON().requestId);
    await route.fetch();
    return route.abort();
  });
  await save();
  assert.equal(writes.length, 1);
  await startTask();
  await button("重试初始化").waitFor();
  const failed = await c.thread();
  assert.ok(failed.queue.paused);
  assert.ok(await button("继续队列").isDisabled());
  await writeFile(join(source, "local.config"), "copy");
  await button("重试初始化").click();
  await p.getByText("初始化已处理，尚未发送").waitFor();
  const fixed = await c.thread();
  assert.equal(fixed.workspace, failed.workspace);
  assert.ok(fixed.queue.paused);
  assert.ok(fixed.runs.every((r) => !r.nativeTurn));
  assert.equal(await readFile(join(fixed.workspace, "count"), "utf8"), "ran\n");
  await button("取回到空输入框").click();
  await button("发送任务").click();
  await p.getByText("模拟回复 · 继续开发").waitFor();
  assert.equal(await readFile(join(fixed.workspace, "count"), "utf8"), "ran\n");
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
});
test("Web can cancel a setup, confirm skip, then manually release an untouched queued item", async (t) => {
  const { p, c, button, command, save, startTask } = await open(t);
  await command.fill("exec sleep 45");
  await save();
  await startTask();
  await p.getByText("初始化命令执行中", { exact: true }).waitFor();
  await p.getByLabel("任务内容").fill("排队测试");
  await button("加入队列").click();
  await button("取消初始化").click();
  await button("重试初始化").waitFor();
  await p.getByText("跳过初始化", { exact: true }).click();
  await button("确认跳过").click();
  await p.getByText("初始化已处理，尚未发送").waitFor();
  const thread = await c.thread();
  assert.ok(thread.queue.paused);
  assert.equal(thread.queue.items[0].prompt, "排队测试");
  await button("继续队列").click();
  await p.getByText("模拟回复 · 排队测试").waitFor();
  await assert.rejects(access(join(thread.workspace, "count")), {
    code: "ENOENT",
  });
});

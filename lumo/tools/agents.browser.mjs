import { test } from "node:test";
import { mkdir, writeFile, readFile, appendFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fixture } from "./fixture.mjs";
import { chromium } from "playwright";
import assert from "node:assert/strict";
import { setup, piHistory } from "./agent-fixture.mjs";
import { connect, until } from "./tasks-client.mjs";
test("native import: scope reset, visible transcript and linked conversation in a narrow workbench", async (t) => {
  const fx = await setup(t),
    project = join(fx.home, "project"),
    other = join(fx.home, "other");
  await mkdir(project);
  await mkdir(other);
  await piHistory(fx, project);
  fx.opts.env.PATH = process.env.PATH;
  const s = await fx.start(),
    c = await connect(s);
  assert.ok((await c.add(project)).ok);
  assert.ok((await c.add(other, "1")).ok);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(7000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  const panel = page
    .locator("details")
    .filter({ has: page.getByText("导入原生历史", { exact: true }) })
    .last();
  await panel.locator("summary").first().click();
  const directory = panel.getByLabel("项目目录");
  await directory.selectOption(project);
  await panel.getByLabel("来源实例").selectOption("pi");
  const scan = async () => {
    await button("扫描会话").click();
    await panel.getByRole("button", { name: /Original/ }).click();
    await panel.getByText("visible answer").waitFor();
    assert.doesNotMatch(await panel.innerText(), /internal|abandoned|hidden/);
  };
  await scan();
  await directory.selectOption(other);
  assert.ok(await button("导入所选会话").isDisabled());
  await button("扫描会话").click();
  await panel.getByText("此目录没有可导入的会话").waitFor();
  await directory.selectOption(project);
  await scan();
  await panel.getByLabel("搜索历史").fill("absent");
  await panel.getByText("没有匹配的会话").waitFor();
  await panel.getByLabel("搜索历史").fill("from-pi");
  await panel.getByRole("button", { name: /Original/ }).click();
  assert.equal(
    await panel.getByLabel("续聊模型").inputValue(),
    "local/fixture",
  );
  await button("导入所选会话").click();
  await button("打开已关联对话").click();
  await panel.locator("summary").first().click();
  await page.getByText(/导入时的历史/).click();
  await page
    .getByText("visible answer", { exact: true })
    .filter({ visible: true })
    .waitFor();
  assert.deepEqual((await c.thread()).runs, []);
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
    0,
  );
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  await page.getByLabel("任务内容").fill("from browser");
  await button("发送任务").click();
  await until(async () => (await c.thread()).runs[0]?.phase === "completed");
  assert.equal((await c.board()).threads.length, 1);
});
test("native import: two windows can fill a missing transcript just once", async (t) => {
  const fx = await setup(t),
    project = join(fx.home, "project");
  await mkdir(project);
  const file = await piHistory(fx, project);
  const original = await readFile(file, "utf8");
  await appendFile(file, "broken\n");
  const s = await fx.start(),
    c = await connect(s);
  assert.ok((await c.add(project)).ok);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const context = await browser.newContext({
    viewport: { width: 360, height: 780 },
  });
  context.setDefaultTimeout(8000);
  const page = await context.newPage();
  const button = (p, name) => p.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button(page, "连接主机").click();
  const open = async (p) => {
    await p.getByText("导入原生历史", { exact: true }).click();
    const panel = p
      .locator("details")
      .filter({ has: p.getByText("导入原生历史", { exact: true }) })
      .last();
    await panel.getByLabel("项目目录").selectOption(project);
    await panel.getByLabel("来源实例").selectOption("pi");
  };
  const scan = async (p) => {
    await button(p, "扫描会话").click();
    await p.getByRole("button", { name: /from-pi/ }).click();
  };
  await open(page);
  await scan(page);
  await page.getByText(/仅元数据/).waitFor();
  await button(page, "导入所选会话").click();
  await button(page, "打开已关联对话").waitFor();
  await writeFile(file, original);
  const peer = await context.newPage();
  await peer.goto(s.base);
  await open(peer);
  await Promise.all([scan(page), scan(peer)]);
  const fill = (p) => button(p, "补录缺失历史");
  await Promise.all([fill(page).waitFor(), fill(peer).waitFor()]);
  await fill(peer).click();
  for (const p of [page, peer]) {
    await fill(p).waitFor({ state: "detached" });
    await p.getByText(/导入时的历史.*2 条可见消息/).waitFor();
  }
  const board = await c.read("tasks?imports=true&rewind=true");
  assert.equal(board.threads.length, 1);
  assert.deepEqual(board.threads[0].runs, []);
  assert.equal(board.threads[0].history.needsSession, true);
});
test("native import: standalone Codex requires preview and consent, then starts supervised in a new session", async (t) => {
  const fx = await fixture(t, ["--codex-agent"]),
    project = join(fx.home, "project"),
    dir = join(fx.home, ".codex", "sessions", "2026", "01", "02");
  await mkdir(project);
  await mkdir(dir, { recursive: true });
  await mkdir(join(fx.home, "bin"));
  await writeFile(
    join(fx.home, "bin", "codex"),
    '#!/bin/sh\nexec "' +
      process.execPath +
      '" "' +
      resolve("tools/fixtures/codex.mjs") +
      '"\n',
    { mode: 0o700 },
  );
  fx.opts.env.SCENARIO = "attachments";
  fx.opts.env.CODEX_HOME = join(fx.home, ".codex");
  const id = crypto.randomUUID();
  const rows = [
    {
      type: "session_meta",
      payload: { id, cwd: project, base_instructions: "PRIVATE_FIXTURE_BODY" },
    },
    {
      type: "response_item",
      payload: {
        type: "message",
        role: "user",
        content: [{ type: "input_text", text: "INTERNAL_FIXTURE_TEXT" }],
      },
    },
    {
      type: "event_msg",
      payload: {
        type: "item_completed",
        thread_id: id,
        item: {
          type: "UserMessage",
          content: [
            { type: "text", text: "prior question" },
            { type: "image", image_url: "PRIVATE_FIXTURE_BODY" },
          ],
        },
      },
    },
    {
      type: "event_msg",
      payload: {
        type: "item_completed",
        thread_id: id,
        item: {
          type: "AgentMessage",
          content: [{ type: "Text", text: "prior answer" }],
        },
      },
    },
  ];
  await writeFile(
    join(dir, "rollout-" + id + ".jsonl"),
    rows.map((row) => JSON.stringify(row)).join("\n") + "\n",
  );
  const s = await fx.start(),
    c = await connect(s);
  assert.ok((await c.add(project)).ok);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(7000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByText("导入原生历史", { exact: true }).click();
  const panel = page
    .locator("details")
    .filter({ has: page.getByText("导入原生历史", { exact: true }) })
    .last();
  await panel.getByLabel("项目目录").selectOption(project);
  await panel.getByLabel("来源实例").selectOption("codex");
  await button("扫描会话").click();
  await panel.getByRole("button", { name: new RegExp(id) }).click();
  await panel.getByText("prior answer").waitFor();
  assert.doesNotMatch(
    await panel.getByLabel("原生历史预览").innerText(),
    /INTERNAL_FIXTURE_TEXT|PRIVATE_FIXTURE_BODY/,
  );
  await button("导入所选会话").click();
  await button("核对新会话").click();
  assert.equal((await c.thread()).supervised, true);
  assert.equal(await page.getByLabel("目标权限").inputValue(), "true");
  await page.getByLabel("任务内容").fill("follow-up");
  await button("预览交接").click();
  await page.getByLabel("将交接的历史").waitFor();
  assert.ok(await button("交接并发送").isDisabled());
  assert.deepEqual((await c.thread()).runs, []);
  await page.getByLabel(/同意本次交接/).check();
  await button("交接并发送").click();
  await until(async () => (await c.thread()).runs[0]?.phase === "completed");
  assert.notEqual((await c.thread()).runs[0].nativeThread, id);
  const text = JSON.parse(
    await readFile(join(fx.home, "input.json"), "utf8"),
  )[0].text;
  assert.match(text, /prior question.*prior answer.*follow-up/s);
  assert.doesNotMatch(text, /PRIVATE_FIXTURE_BODY|INTERNAL_FIXTURE_TEXT/);
});
test("native import: explicit ACP listing only and metadata import without opening a session", async (t) => {
  const fx = await setup(t),
    project = join(fx.home, "project"),
    home = join(fx.home, "dsh");
  await mkdir(project);
  await writeFile(
    join(home, "catalog"),
    JSON.stringify({ name: "DSH archive" }),
  );
  const s = await fx.start(),
    c = await connect(s);
  assert.ok((await c.add(project)).ok);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(8000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByText("导入原生历史", { exact: true }).click();
  const panel = page
    .locator("details")
    .filter({ has: page.getByText("导入原生历史", { exact: true }) })
    .last();
  await panel.getByLabel("项目目录").selectOption(project);
  await panel.getByLabel("来源实例").selectOption("dsh");
  const calls = () => readFile(join(home, "calls"), "utf8");
  await assert.rejects(calls(), { code: "ENOENT" });
  await button("启动实例并查询会话").click();
  await panel.getByRole("button", { name: /DSH archive/ }).click();
  await panel.getByText(/仅元数据。未加载/).waitFor();
  await button("导入所选会话").click();
  await button("核对新会话").waitFor();
  assert.deepEqual((await c.thread()).runs, []);
  assert.deepEqual(
    (await calls())
      .trim()
      .split("\n")
      .map((x) => JSON.parse(x).method),
    Array(2).fill(["initialize", "session/list", "session/list"]).flat(),
  );
});
test("models: delayed results stay with their instance, unavailable choice needs explicit replacement", async (t) => {
  const fx = await setup(t),
    pi = fx.entries.find((x) => x.id === "pi");
  pi.models.push("local/alternative");
  await fx.save();
  await writeFile(
    join(pi.home, "probe.json"),
    JSON.stringify([
      { provider: "local", id: "alternative", name: "Alternative" },
    ]),
  );
  const s = await fx.start(),
    c = await connect(s);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(7000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  const agent = page.getByLabel("Agent 实例", { exact: true }),
    model = page.getByLabel("新对话模型");
  await agent.selectOption("pi");
  await button("新建对话").click();
  await until(async () => (await c.thread())?.model === "local/fixture");
  let release;
  const pause = new Promise((r) => (release = r));
  await page.route("**/agent-models", async (route) => {
    const response = await route.fetch();
    await pause;
    await route.fulfill({ response });
  });
  await button("查询可用模型").click();
  await agent.selectOption("claude");
  const result = page.waitForResponse((r) => r.url().endsWith("/agent-models"));
  release();
  await result;
  assert.equal(await model.inputValue(), "fixture");
  await agent.selectOption("pi");
  await page.getByText("原模型不可用，请明确改选。").waitFor();
  assert.equal(await model.inputValue(), "local/fixture");
  assert.ok(await button("新建对话").isDisabled());
  await model.selectOption("local/alternative");
  await button("新建对话").click();
  await until(async () => (await c.board()).threads.length === 2);
  assert.deepEqual(
    (await c.board()).threads.map((t) => t.model),
    ["local/alternative", "local/fixture"],
  );
});
test("model change: preserve both windows' drafts and keep the new conversation choice", async (t) => {
  const fx = await setup(t);
  fx.entries
    .find((x) => x.id === "pi")
    .models.push("local/second", "other/third");
  await fx.save();
  const s = await fx.start(),
    c = await connect(s);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const context = await browser.newContext({
    viewport: { width: 360, height: 780 },
  });
  context.setDefaultTimeout(7000);
  const page = await context.newPage();
  const button = (name, p = page) =>
    p.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByLabel("Agent 实例", { exact: true }).selectOption("pi");
  await button("新建对话").click();
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  await page.getByText("当前对话已确认接收方。").waitFor();
  const peer = await context.newPage();
  await peer.goto(s.base);
  await peer.getByLabel("任务内容").fill("peer input");
  await page.getByLabel("任务内容").fill("current input");
  await page.getByText("更换本对话模型").click();
  const next = page.getByLabel("下一轮模型");
  assert.doesNotMatch(await next.innerText(), /other/);
  await next.selectOption("local/second");
  await button("确认更换模型").click();
  for (const p of [page, peer]) {
    await button("在当前对话版本使用草稿", p).waitFor();
    assert.equal(
      await p.getByLabel("任务内容").inputValue(),
      p === page ? "current input" : "peer input",
    );
    assert.ok(await button("发送任务", p).isDisabled());
  }
  assert.equal(
    await page.getByLabel("新对话模型").inputValue(),
    "local/fixture",
  );
  assert.deepEqual((await c.thread()).runs, []);
  await button("在当前对话版本使用草稿").click();
  await button("发送任务").click();
  await until(async () => (await c.thread()).runs[0]?.phase === "completed");
  assert.equal(await peer.getByLabel("任务内容").inputValue(), "peer input");
});
test("ACP: visible approval withdrawal and required form fields in the workbench", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(8000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  const draft = page.getByLabel("任务内容");
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByLabel("Agent 实例", { exact: true }).selectOption("claude");
  await button("新建对话").click();
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  await draft.fill("ask browser cancel");
  await button("发送任务").click();
  await button("允许一次").waitFor();
  await page.getByText(/Generate report/).waitFor();
  assert.doesNotMatch(await page.locator("body").innerText(), /PRIVATE_BODY/);
  await writeFile(join(fx.home, "claude", "withdraw"), "go");
  await button("允许一次").waitFor({ state: "detached" });
  await page.getByText(/请求已失效/).waitFor();
  await button("发送任务").waitFor();
  await draft.fill("ask form");
  await button("发送任务").click();
  await button("提交回答").waitFor();
  assert.ok(await button("提交回答").isDisabled());
  await page.getByLabel(/Style \(style\)/).selectOption("bold");
  await page.getByLabel(/Note \(note\)/).fill("new note");
  await button("提交回答").click();
  await button("提交回答").waitFor({ state: "detached" });
  await until(async () => (await c.thread()).runs[1]?.phase === "completed");
  await page.getByText(/已回答.*投递未确认/).waitFor();
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
    0,
  );
});
test("goal: two editors preserve conflicting changes and a stale draft", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const context = await browser.newContext({
    viewport: { width: 360, height: 780 },
  });
  context.setDefaultTimeout(8000);
  const page = await context.newPage();
  const button = (name, p = page) =>
    p.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByLabel("Agent 实例", { exact: true }).selectOption("claude");
  await button("新建对话").click();
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  const peer = await context.newPage();
  await peer.goto(s.base);
  await button("设置目标", peer).click();
  await peer.getByLabel("目标说明").fill("other edit");
  await peer.getByLabel("任务内容").fill("other input");
  await button("设置目标").click();
  await page.getByLabel("目标说明").fill("scope one");
  await button("保存目标").click();
  await button("已核对新目标", peer).waitFor();
  assert.ok(await button("保存目标", peer).isDisabled());
  assert.ok(await button("发送任务", peer).isDisabled());
  assert.equal(await peer.getByLabel("目标说明").inputValue(), "other edit");
  assert.equal(await peer.getByLabel("任务内容").inputValue(), "other input");
  await button("已核对新目标", peer).click();
  await button("保存目标", peer).click();
  await page.getByText("other edit", { exact: true }).waitFor();
  assert.equal((await c.thread()).runs.length, 0);
  await button("在当前对话版本使用草稿", peer).click();
  await button("发送任务", peer).click();
  await until(async () => (await c.thread()).runs[0]?.phase === "completed");
  assert.match((await c.thread()).runs[0].output, /other edit/);
  await button("编辑目标").click();
  await button("清除目标").click();
  await button("设置目标").waitFor();
  assert.equal((await c.thread()).runs.length, 1);
});
test("skills: select, search, preview, cancel, persist, consume and clear", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  for (const name of ["red", "blue"]) {
    const directory = join(fx.home, "claude", ".claude", "skills", name);
    await mkdir(directory, { recursive: true });
    await writeFile(
      join(directory, "SKILL.md"),
      "---\nname: " + name + "\n---\nprivate " + name,
    );
  }
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(8000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  const draft = page.getByLabel("任务内容");
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByLabel("Agent 实例", { exact: true }).selectOption("claude");
  await button("新建对话").click();
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  await draft.fill("apply");
  await button("选择技能").click();
  const search = page.getByLabel("搜索技能");
  await search.fill("blue");
  const blue = page.getByRole("checkbox", { name: /blue/ }),
    red = page.getByRole("checkbox", { name: /red/ });
  await blue.click();
  await button("预览技能").click();
  await page.getByText(/private blue/).waitFor();
  assert.equal(await red.count(), 0);
  assert.ok(await blue.isChecked());
  await blue.click();
  await until(async () => (await button("预览技能").count()) === 0);
  await search.fill("");
  await red.click();
  await button("预览技能").waitFor();
  await blue.click();
  await button("预览技能").nth(1).waitFor();
  await page.reload();
  await button("预览技能").nth(1).waitFor();
  assert.equal(await draft.inputValue(), "apply");
  await page.getByLabel("添加附件").setInputFiles([
    {
      name: "guide.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("team rules"),
    },
    {
      name: "pixel.png",
      mimeType: "image/png",
      buffer: Buffer.from(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
        "base64",
      ),
    },
  ]);
  await button("预览附件").nth(1).waitFor();
  await button("发送任务").click();
  await page
    .getByText(/pixel.png.*图片能力/)
    .first()
    .waitFor();
  assert.equal((await c.thread()).runs.length, 0);
  assert.equal(await draft.inputValue(), "apply");
  assert.equal(await button("预览技能").count(), 2);
  assert.equal(await button("预览附件").count(), 2);
  await button("移除引用").last().click();
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
    0,
  );
  await button("发送任务").click();
  await until(async () => (await c.thread()).runs[0]?.phase === "completed");
  await until(async () => (await draft.inputValue()) === "");
  await button("选择技能").click();
  await blue.waitFor();
  assert.ok(!(await blue.isChecked()));
  assert.ok(!(await red.isChecked()));
  const text = (await c.thread()).runs[0].output;
  assert.match(text, /private blue/);
  assert.match(text, /team rules/);
  assert.match(text, /private red/);
  await button("回退到这条消息之前").click();
  await button("确认回退并取回输入").click();
  await button("核对新会话").click();
  await button("预览交接").click();
  await page.getByLabel(/同意本次交接/).check();
  assert.ok(await button("交接并发送").isDisabled());
  await page.getByLabel(/确认将以上引用/).check();
  await button("交接并发送").click();
  await page.getByText(/claude → claude · 已交接/).waitFor();
  await until(async () => (await c.thread()).runs[0]?.phase === "completed");
  assert.match((await c.thread()).runs[0].output, /private red/);
  assert.match((await c.thread()).runs[0].output, /team rules/);
});
test("context: Pi feedback and manual compression preserve the current draft", async (t) => {
  const fx = await setup(t),
    s = await fx.start();
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(8000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  const draft = page.getByLabel("任务内容");
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByLabel("Agent 实例", { exact: true }).selectOption("pi");
  await button("新建对话").click();
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  await draft.fill("auto");
  await button("发送任务").click();
  await page.getByText(/上下文压缩 · 失败/).waitFor();
  await page.getByText(/上下文压缩 · 已停止/).waitFor();
  await draft.fill("keep this draft");
  await button("压缩上下文").click();
  await page.getByText(/压缩后约 2900 Token/).waitFor();
  assert.equal(await draft.inputValue(), "keep this draft");
  await draft.fill("/compact");
  await button("压缩上下文").click();
  await until(
    async () => (await page.getByText(/压缩后约 2900 Token/).count()) === 2,
  );
  assert.equal(await draft.inputValue(), "");
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
    0,
  );
});
test("fork: preview and return selected text to an existing draft, old origin cannot write across rewind", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 360, height: 780 } });
  page.setDefaultTimeout(8000);
  const button = (name) => page.getByRole("button", { name, exact: true });
  const draft = page.getByLabel("任务内容");
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  await page.getByLabel("Agent 实例", { exact: true }).selectOption("claude");
  await button("新建对话").click();
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  await draft.fill("original question");
  await button("发送任务").click();
  await button("从这里分叉").waitFor();
  const source = await c.thread();
  await draft.fill("existing draft");
  await button("旁路提问").click();
  await page.getByLabel("分叉历史").waitFor();
  assert.doesNotMatch(
    await page.getByLabel("分叉历史").innerText(),
    /existing draft/,
  );
  await page.getByLabel("旁路问题").fill("why this approach");
  await button("创建旁路并提问").click();
  await page.getByText("带回主对话", { exact: true }).click();
  const side = await c.thread();
  assert.notEqual(side.id, source.id);
  await page.getByLabel("选择旁路回答").selectOption(side.runs[0].id);
  await page.getByLabel("带回的文字").fill("selected answer");
  await button("加入主对话草稿").click();
  await until(
    async () => (await page.locator("#thread").inputValue()) === source.id,
  );
  assert.match(await draft.inputValue(), /^existing draft.*selected answer$/s);
  assert.equal(
    (await c.board()).threads.find((v) => v.id === source.id).runs.length,
    1,
  );
  await button("回退到这条消息之前").click();
  await button("确认回退并取回输入").click();
  await button("核对新会话").waitFor();
  assert.match(await draft.inputValue(), /^existing draft/);
  await page.getByLabel("已取回的原输入").waitFor();
  await page.locator("#thread").selectOption(side.id);
  await page.getByText(/暂停带回/).waitFor();
  assert.equal(await button("加入主对话草稿").count(), 0);
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
    0,
  );
});
test("agents: external-only browser pins recipient across new thread choices", async (t) => {
  const fx = await setup(t),
    s = await fx.start(),
    c = await connect(s);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const context = await browser.newContext({
    viewport: { width: 360, height: 780 },
  });
  const page = await context.newPage();
  // Force HTTP receipt delivery before the rewind snapshot, without delaying the peer.
  await page.addInitScript(() => {
    const handler = Object.getOwnPropertyDescriptor(
      WebSocket.prototype,
      "onmessage",
    );
    Object.defineProperty(WebSocket.prototype, "onmessage", {
      ...handler,
      set(fn) {
        handler.set.call(this, (event) => {
          if (window.heldFrames)
            window.heldFrames.push(() => fn.call(this, event));
          else fn.call(this, event);
        });
      },
    });
  });
  page.setDefaultTimeout(6500);
  const button = (name) => page.getByRole("button", { name, exact: true });
  await page.goto(s.base);
  await page.getByLabel("配对码").fill(await s.pair());
  await button("连接主机").click();
  const profile = page.getByLabel("Agent 实例", { exact: true });
  await profile.selectOption("pi");
  await button("新建对话").click();
  await page.getByText(/pi · pi ·/).waitFor();
  const first = (await c.read("tasks?instances=true")).threads[0];
  assert.equal(first.instance, "pi");
  await page.getByLabel("任务内容").fill("hello");
  await profile.selectOption("claude");
  await button("重新核对接收方").click();
  await page.getByText(/pi · pi ·/).waitFor();
  await page.getByLabel("已核对本对话接收方和后续发送范围").check();
  await button("确认接收方").click();
  await button("发送任务").click();
  await page.getByText("pi hello", { exact: true }).waitFor();
  await button("新建对话").click();
  await page.getByText(/claude · claude ·/).waitFor();
  assert.equal(
    (await c.read("tasks?instances=true")).threads[0].instance,
    "claude",
  );
  await page.locator("#thread").selectOption(first.id);
  await page.getByText(/pi · pi ·/).waitFor();
  const draft = page.getByLabel("任务内容");
  await draft.fill("handoff task");
  for (const cancel of [true, false]) {
    await button("换 Agent 继续").click();
    await page.getByLabel("交接目标").selectOption("dsh");
    await button("预览交接").click();
    await page.getByLabel("将交接的历史").waitFor();
    assert.match(await page.getByLabel("将交接的历史").innerText(), /pi hello/);
    assert.equal(await button("交接并发送").isEnabled(), false);
    assert.equal(await button("发送任务").count(), 0);
    if (cancel) {
      await button("取消交接").click();
      assert.equal(await draft.inputValue(), "handoff task");
      continue;
    }
    await page.getByLabel(/同意本次交接/).check();
    await button("交接并发送").click();
  }
  await page.getByText(/pi → dsh · 已交接/).waitFor();
  await page.getByText(/dsh · dsh ·/).waitFor();
  assert.equal(await draft.inputValue(), "");
  await page.getByText(/交接授权（1）/).click();
  await button("撤销 dsh 授权").click();
  await button("撤销 dsh 授权").waitFor({ state: "detached" });
  const peer = await page.context().newPage();
  peer.setDefaultTimeout(6500);
  await peer.goto(s.base);
  await peer.locator("#thread").selectOption(first.id);
  await peer.getByLabel("任务内容").fill("peer draft");
  const beforeRewind = page
    .getByRole("button", { name: "回退到这条消息之前", exact: true })
    .first();
  await beforeRewind.click();
  await button("取消回退").click();
  assert.equal(await draft.inputValue(), "");
  await beforeRewind.click();
  await page.evaluate(() => {
    window.heldFrames = [];
  });
  await button("确认回退并取回输入").click();
  await until(async () => (await draft.inputValue()) === "handoff task");
  await page.waitForFunction(() => window.heldFrames.length > 0);
  await page.evaluate(() => {
    const frames = window.heldFrames;
    delete window.heldFrames;
    for (const deliver of frames) deliver();
  });
  await button("核对新会话").waitFor();
  assert.equal(await button("在当前对话版本使用草稿").count(), 0);
  await peer.getByRole("button", { name: "在当前对话版本使用草稿" }).waitFor();
  assert.equal(await peer.getByLabel("任务内容").inputValue(), "peer draft");
  await button("核对新会话").click();
  await button("预览交接").click();
  await page.getByLabel("将交接的历史").waitFor();
  assert.doesNotMatch(
    await page.getByLabel("将交接的历史").innerText(),
    /handoff task/,
  );
  await button("取消交接").click();
  assert.equal(await draft.inputValue(), "handoff task");
  await draft.fill("revised input");
  await button("核对新会话").click();
  await button("预览交接").click();
  await page.getByLabel(/同意本次交接/).check();
  await button("交接并发送").click();
  await page.getByText(/dsh → dsh · 已交接/).waitFor();
  await button("发送任务").waitFor();
  await peer.getByRole("button", { name: "发送任务" }).waitFor();
  assert.equal(
    await peer.getByRole("button", { name: "发送任务" }).isEnabled(),
    false,
  );
  await peer.getByRole("button", { name: "在当前对话版本使用草稿" }).click();
  await until(() => peer.getByRole("button", { name: "发送任务" }).isEnabled());
  assert.equal(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
    0,
  );
});

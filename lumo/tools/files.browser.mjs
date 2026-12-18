import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { writeFile, access, mkdir } from "node:fs/promises";
import { chromium } from "playwright";
import { fixture } from "./fixture.mjs";
import { repo, git } from "./git-fixture.mjs";
import { connect, send, until, stop } from "./tasks-client.mjs";

async function open(t) {
  const fx = await fixture(t, ["--demo-agent", "--disable-codex"]);
  fx.opts.env.PATH = process.env.PATH;
  const s = await fx.start();
  const c = await connect(s);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const context = await browser.newContext({
    viewport: { width: 360, height: 780 },
  });
  const p = await context.newPage();
  p.setDefaultTimeout(8000);
  const errors = [];
  p.on("pageerror", (e) => errors.push(e.message));
  p.on("console", (m) => {
    if (/Content Security Policy|Refused to apply/.test(m.text()))
      errors.push(m.text());
  });
  t.after(() => assert.deepEqual(errors, []));
  const pair = async () => {
    await p.goto(s.base);
    await p.getByLabel("配对码").fill(await s.pair());
    await p.getByRole("button", { name: "连接主机" }).click();
    await p.getByText("工作区文件 · 只读").click();
  };
  return {
    ...fx,
    p,
    c,
    pair,
    button: (name) => p.getByRole("button", { name, exact: true }),
    preview: p.getByRole("textbox", { name: "只读文件内容" }),
  };
}
test("library: filtering and archiving keep the active draft pinned to its original conversation", async (t) => {
  const { p, c, pair, button } = await open(t);
  const first = await c.create(),
    second = await c.create();
  await pair();
  const select = p.locator("#thread");
  await select.selectOption(first.threadId);
  await p.locator("#prompt").fill("only here");
  await button("重命名").click();
  await p.getByLabel("对话标题").fill("对话标题甲");
  await button("保存标题").click();
  await p.getByText(/正在查看 · 对话标题甲/).waitFor();
  await button("置顶").click();
  await button("取消置顶").waitFor();
  assert.equal(
    await select.locator("option").first().getAttribute("value"),
    first.threadId,
  );
  await button("归档对话").click();
  await button("恢复对话").waitFor();
  assert.equal(
    await select.locator('option[value="' + first.threadId + '"]').count(),
    0,
  );
  assert.equal(await p.locator("#prompt").inputValue(), "only here");
  await select.selectOption(second.threadId);
  assert.equal(await p.locator("#prompt").inputValue(), "");
  await p.getByRole("button", { name: /查看归档/ }).click();
  await p.getByLabel("搜索对话").fill("标题甲");
  await select.selectOption(first.threadId);
  assert.equal(await p.locator("#prompt").inputValue(), "only here");
  await button("恢复对话").click();
  await button("归档对话").waitFor();
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
});
test("inbox: locate a completed run in a different conversation without sending a draft", async (t) => {
  const { p, c, pair } = await open(t);
  await c.create();
  const first = await c.thread();
  const sent = await c.issue(c.command(send(first, "第一条")));
  const other = await c.create();
  await pair();
  await p.locator("#thread").selectOption(other.threadId);
  await p.getByLabel("任务内容").fill("保留草稿");
  await p.getByText(/任务提醒 · 待处理 0 · 结果 1/).click();
  const entry = p.getByRole("button", { name: /任务完成 · 对话/ });
  await entry.click();
  assert.equal(await p.locator("#thread").inputValue(), first.id);
  assert.equal(
    await p.evaluate(() => document.activeElement.id),
    "run-" + sent.runId,
  );
  await p.locator("#thread").selectOption(other.threadId);
  assert.equal(await p.getByLabel("任务内容").inputValue(), "保留草稿");
  assert.equal((await c.board()).threads.flatMap((t) => t.runs).length, 1);
  await p.getByLabel("任务完成", { exact: true }).uncheck();
  await p.reload();
  await p.getByText(/任务提醒 · 待处理 0 · 结果 0/).click();
  assert.equal(await entry.count(), 0);
  await p.getByLabel("任务完成", { exact: true }).check();
  await entry.waitFor();
  assert.equal(await entry.count(), 1);
});
test("cleanup: narrow review, cancellation, lost receipt and restored checkout", async (t) => {
  const { home, c, p, pair, button } = await open(t);
  const src = await repo(home, "project");
  await c.add(src);
  await c.create(src);
  await c.issue(c.command(send(await c.thread())));
  await pair();
  const v = await until(async () => {
    const v = await c.thread();
    return v.runs[0]?.phase === "completed" && v;
  });
  await button("结项并保留目录").click();
  await p.getByText("已结项，目录保留", { exact: true }).waitFor();
  const manager = p.getByText("工作树管理", { exact: true });
  await manager.click();
  await button("预览清理").click();
  assert.ok(await button("确认移除工作树").isDisabled());
  await button("取消清理").click();
  await access(v.workspace);
  let attempts = 0;
  await p.route("**/api/v1/cleanups", async (route) => {
    attempts++;
    const reply = await route.fetch();
    assert.equal(reply.status(), 200);
    await route.abort();
  });
  await button("预览清理").click();
  await p.getByLabel("我已核对目录并停止外部写入").check();
  await button("确认移除工作树").click();
  await p.getByText(/已清理目录，任务分支/).waitFor();
  await assert.rejects(access(v.workspace));
  await p.reload();
  await manager.click();
  await p.getByText(/已清理目录，任务分支/).waitFor();
  assert.equal(attempts, 1);
  await p.getByText("已结项，存在已清理的工作树", { exact: true }).waitFor();
  await assert.rejects(access(v.workspace));
  await p.getByLabel("任务内容").fill("recreate");
  await button("发送任务").click();
  await p.getByText("模拟回复 · recreate", { exact: true }).waitFor();
  assert.equal(
    await git(v.workspace, "branch", "--show-current"),
    v.repositories[0].branch,
  );
});
const pixel = {
  name: "截图.png",
  mimeType: "image/png",
  buffer: Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
    "base64",
  ),
};
test("review: failures survive switching, unrelated uploads and reload, block queue replacement", async (t) => {
  const { c, p, pair, button } = await open(t);
  const other = await c.create(),
    a = await c.create();
  await pair();
  const select = p.locator("#thread");
  await select.selectOption(a.threadId);
  const picker = p.getByLabel("添加附件"),
    input = p.getByLabel("任务内容");
  await input.fill("等待项");
  await button("暂停队列").click();
  await button("加入暂停队列").click();
  await button("编辑").click();
  await input.fill("请对比两个文件");
  const good = (name) => ({
    name,
    mimeType: "text/plain",
    buffer: Buffer.from("hello"),
  });
  await picker.setInputFiles([
    good("one.txt"),
    { ...pixel, buffer: Buffer.from("invalid") },
  ]);
  await button("忽略失败项").waitFor();
  assert.ok(await button("用草稿引用替换").isDisabled());
  await select.selectOption(other.threadId);
  assert.ok(!(await button("忽略失败项").isVisible()));
  await select.selectOption(a.threadId);
  assert.ok(await button("发送任务").isDisabled());
  await picker.setInputFiles(good("third.txt"));
  await p.getByText(/已引用 2/).waitFor();
  await p.reload();
  await button("忽略失败项").waitFor();
  assert.ok(await button("发送任务").isDisabled());
  await picker.setInputFiles(pixel);
  await p.getByText(/已引用 3/).waitFor();
  assert.ok(await button("发送任务").isEnabled());
  assert.equal(await input.inputValue(), "请对比两个文件");
});
test("review: recheck capacity after project reference added during upload", async (t) => {
  const { c, p, pair, button } = await open(t);
  await c.create();
  await writeFile(join((await c.thread()).workspace, "project.txt"), "test");
  await pair();
  await button("project.txt").click();
  const picker = p.getByLabel("添加附件");
  await picker.setInputFiles(
    Array.from({ length: 7 }, (_, i) => ({
      name: "a" + i + ".txt",
      mimeType: "text/plain",
      buffer: Buffer.from("hello"),
    })),
  );
  await p.getByText(/已引用 7/).waitFor();
  const hold = Promise.withResolvers(),
    go = Promise.withResolvers();
  await p.route(
    "**/api/v1/attachments?*",
    async (route) => {
      const response = await route.fetch();
      hold.resolve();
      await go.promise;
      await route.fulfill({ response });
    },
    { times: 1 },
  );
  await picker.setInputFiles(pixel);
  await hold.promise;
  await button("引用到草稿").click();
  await p.getByText(/已引用 8/).waitFor();
  go.resolve();
  await button("忽略失败项").waitFor();
  assert.equal(await button("移除引用").count(), 8);
  assert.ok(await button("发送任务").isDisabled());
});
test("review: isolate damaged references and retain text", async (t) => {
  const { p, pair, c, button } = await open(t);
  const { threadId } = await c.create();
  await pair();
  await p.getByLabel("任务内容").fill("keep");
  await p.getByLabel("添加附件").setInputFiles(pixel);
  await p.getByText(/已引用 1/).waitFor();
  await p.evaluate((id) => {
    const k = Object.keys(sessionStorage).find((k) => k.includes("lumo.tasks"));
    const v = JSON.parse(sessionStorage[k]);
    delete v.references[id][0].digest;
    sessionStorage[k] = JSON.stringify(v);
  }, threadId);
  await p.reload();
  await button("忽略失败项").waitFor();
  assert.equal(await p.getByLabel("任务内容").inputValue(), "keep");
  assert.ok(await button("发送任务").isDisabled());
});
test("attachments: preview on narrow screens, mixed draft reload, image-only queue and editing", async (t) => {
  const { c, p, pair, button } = await open(t);
  await c.create();
  await pair();
  const picker = p.getByLabel("添加附件");
  await picker.setInputFiles([
    pixel,
    {
      name: "注释.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("预览正文 <b>不渲染</b>"),
    },
  ]);
  await p.getByText(/已引用 2/).waitFor();
  await button("预览附件").first().click();
  await p.waitForFunction(
    () => document.querySelector('img[alt="截图.png"]')?.naturalWidth === 1,
  );
  await button("预览附件").click();
  await p.getByText("预览正文 <b>不渲染</b>", { exact: true }).waitFor();
  assert.ok(
    await p.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
  );
  assert.ok(
    await p.evaluate(
      () =>
        !JSON.stringify(sessionStorage).includes("预览正文") &&
        !JSON.stringify(sessionStorage).includes("iVBOR"),
    ),
  );
  await p.reload();
  await p.getByText(/已引用 2/).waitFor();
  await button("移除引用").last().click();
  await button("暂停队列").click();
  await button("加入暂停队列").click();
  await button("编辑").click();
  await p.getByLabel("编辑等待项").fill("请看图");
  await button("保存修改").click();
  await button("保存修改").waitFor({ state: "hidden" });
  const { queue } = (await c.read("tasks?files=true&attachments=true"))
    .threads[0];
  assert.equal(queue.items[0].prompt, "请看图");
  assert.equal(queue.items[0].files[0].path, "截图.png");
  await button("继续队列").click();
  await p.getByText(/模拟回复 · 请看图/).waitFor();
  await button("预览附件").click();
  await p.getByAltText("截图.png").waitFor();
});
test("attachments: failed upload keeps text, pending upload cannot follow a thread switch", async (t) => {
  const { c, p, pair, button } = await open(t);
  const other = await c.create(),
    a = await c.create();
  await pair();
  const select = p.locator("#thread");
  await select.selectOption(a.threadId);
  const picker = p.getByLabel("添加附件"),
    input = p.getByLabel("任务内容");
  await input.fill("保留文字");
  await picker.setInputFiles({ ...pixel, buffer: Buffer.from("not an image") });
  await button("忽略失败项").waitFor();
  assert.ok(await button("发送任务").isDisabled());
  assert.equal(await input.inputValue(), "保留文字");
  await button("忽略失败项").click();
  const waiting = Promise.withResolvers(),
    resume = Promise.withResolvers(),
    done = Promise.withResolvers();
  await p.route(
    "**/api/v1/attachments?*",
    async (route) => {
      const res = await route.fetch();
      waiting.resolve();
      await resume.promise;
      await route.fulfill({ response: res });
      done.resolve();
    },
    { times: 1 },
  );
  await picker.setInputFiles(pixel);
  await waiting.promise;
  assert.ok(await button("发送任务").isDisabled());
  await select.selectOption(other.threadId);
  await input.fill("另一条");
  resume.resolve();
  await done.promise;
  await button("发送任务").click();
  const run = await until(
    async () =>
      (await c.read("tasks?files=true&attachments=true")).threads.find(
        (v) => v.id === other.threadId,
      ).runs[0],
  );
  assert.ok(!run.files);
  assert.equal(run.prompt, "另一条");
  await select.selectOption(a.threadId);
  assert.equal(await input.inputValue(), "保留文字");
});
test("receipt: missing send leaves another thread controllable and closes only the old id", async (t) => {
  const { c, p, pair, button } = await open(t);
  const other = await c.create(),
    original = await c.create();
  await pair();
  const input = p.getByLabel("任务内容"),
    select = p.locator("#thread");
  await select.selectOption(original.threadId);
  let lost;
  await p.route(
    "**/api/v1/tasks",
    (route) => {
      lost = route.request().postDataJSON();
      return route.abort();
    },
    { times: 1 },
  );
  await input.fill("保留我");
  await button("发送任务").click();
  await button("查询原请求").waitFor();
  const b = (await c.board()).threads.find((v) => v.id === other.threadId);
  await c.issue(c.command(send(b, "B")));
  await select.selectOption(other.threadId);
  await p.getByText("运行中", { exact: true }).waitFor();
  await button("停止任务").waitFor();
  assert.equal(await button("停止任务").isDisabled(), false);
  const stopping = p.waitForResponse(
    (r) =>
      r.url().endsWith("/api/v1/tasks") &&
      r.request().postDataJSON().action.kind === "stop",
  );
  await button("停止任务").click();
  const res = await stopping;
  assert.equal(res.status(), 200, await res.text());
  await until(
    async () =>
      (await c.board()).threads.find((v) => v.id === b.id).runs[0]?.phase ===
      "stopped",
  );
  await select.selectOption(original.threadId);
  await button("查询原请求").click();
  await button("核实并关闭原请求").click();
  await p.getByText(original.threadId, { exact: true }).first().waitFor();
  await button("确认关闭未受理请求").click();
  await button("查询原请求").waitFor({ state: "hidden" });
  assert.equal(await input.inputValue(), "保留我");
  assert.equal((await c.issue(lost, 409)).code, "closed");
  assert.equal(
    (await c.board()).threads.find((v) => v.id === original.threadId).runs
      .length,
    0,
  );
  await button("发送任务").click();
  await p.getByText("保留我", { exact: true }).first().waitFor();
});
test("receipt: two outstanding sends survive reload, and a missing enqueue does not block stop", async (t) => {
  const { p, c, pair, button } = await open(t),
    a = await c.create(),
    b = await c.create();
  await pair();
  const select = p.locator("#thread"),
    input = p.getByLabel("任务内容");
  const lost = [];
  const gate = Promise.withResolvers();
  const lookups = new Map();
  p.on("response", (response) => {
    const id = new URL(response.url()).pathname.split("/api/v1/tasks/")[1];
    if (id && lost.some((cmd) => cmd.requestId === id))
      lookups.set(id, response.status());
  });
  let aborted = 0;
  await p.route("**/api/v1/tasks", async (route) => {
    lost.push(route.request().postDataJSON());
    if (lost.length === 1) await gate.promise;
    await route.abort();
    aborted++;
  });
  await select.selectOption(a.threadId);
  await input.fill("first");
  await button("发送任务").click();
  await until(() => lost.length === 1);
  await select.selectOption(b.threadId);
  await input.fill("second");
  await button("发送任务").click();
  await until(() => lost.length === 2);
  gate.resolve();
  await until(() => aborted === 2);
  await p.unroute("**/api/v1/tasks");
  try {
    await p.getByText(/尚未确认结果/).waitFor();
  } catch (error) {
    t.diagnostic(
      JSON.stringify({
        selected: await select.inputValue(),
        requests: lost.map((cmd) => ({
          id: cmd.requestId,
          thread: cmd.action.threadId,
          lookup: lookups.get(cmd.requestId) ?? null,
        })),
        alerts: await p.getByRole("alert").allTextContents(),
      }),
    );
    throw error;
  }
  await p.reload();
  await button("查询原请求").waitFor();
  for (const [i, thread] of [a, b].entries()) {
    await select.selectOption(thread.threadId);
    await p.getByText(lost[i].requestId, { exact: true }).waitFor();
    assert.equal(await input.inputValue(), lost[i].action.prompt);
    await button("查询原请求").click();
    await button("核实并关闭原请求").click();
    if (i === 0) {
      await c.issue(lost[i]);
      await input.fill("newer");
    } else
      await p.route(
        "**/api/v1/requests/close",
        async (route) => {
          assert.equal((await route.fetch()).status(), 200);
          return route.abort();
        },
        { times: 1 },
      );
    await button("确认关闭未受理请求").click();
    if (i === 1) {
      await button("查询原请求").click();
    }
    await button("查询原请求").waitFor({ state: "hidden" });
    assert.equal(await input.inputValue(), i === 0 ? "newer" : "second");
  }
  await select.selectOption(a.threadId);
  await button("停止任务").waitFor();
  await p.route("**/api/v1/tasks", (route) => route.abort(), { times: 1 });
  await button("加入队列").click();
  await p.getByText(/尚未确认结果/).waitFor();
  assert.equal(await button("停止任务").isEnabled(), true);
  await button("停止任务").click();
  await until(
    async () =>
      (await c.board()).threads.find((v) => v.id === a.threadId).runs[0]
        .phase === "stopped",
  );
  await button("查询原请求").waitFor();
  assert.equal(await input.inputValue(), "newer");
});
test("receipt: unavailable tab storage warns without blocking a stop", async (t) => {
  const { c, p, pair, button } = await open(t);
  await c.create();
  await pair();
  await p.evaluate(() => {
    Storage.prototype.setItem = () => {
      throw new DOMException("full", "QuotaExceededError");
    };
  });
  await p.getByLabel("任务内容").fill("keep locally");
  await button("发送任务").click();
  assert.equal((await c.thread()).runs.length, 0);
  const started = await c.issue(c.command(send(await c.thread())));
  // A prep target is superseded at claim. Test storage failure against the running attempt.
  await p.getByText("运行中", { exact: true }).waitFor();
  const response = p.waitForResponse(
    (r) =>
      r.url().endsWith("/api/v1/tasks") &&
      r.request().method() === "POST" &&
      r.request().postDataJSON()?.action?.kind === "stop",
  );
  await button("停止任务").click();
  const stopped = await response;
  assert.equal(stopped.status(), 200, await stopped.text());
  assert.equal((await stopped.json()).runId, started.runId);
  await until(async () => (await c.thread()).runs[0].phase === "stopped");
  await p.getByText(/刷新可能丢失/).waitFor();
  assert.equal(await p.getByLabel("任务内容").inputValue(), "keep locally");
});
test("attachments: image only draft survives a lost take receipt and reload", async (t) => {
  const { home, c, p, pair, button } = await open(t);
  const src = await repo(home, "project");
  await writeFile(join(src, "README.md"), "changed");
  await c.add(src);
  await c.create(src);
  await pair();
  await button("README.md").click();
  await button("引用到草稿").click();
  await p.getByLabel("添加附件").setInputFiles(pixel);
  await p.getByText(/已引用 2/).waitFor();
  await button("发送任务").click();
  await button("取回到空输入框").waitFor();
  await p.route(
    "**/api/v1/tasks",
    async (route) => {
      assert.equal((await route.fetch()).status(), 200);
      await route.abort();
    },
    { times: 1 },
  );
  await p.route("**/api/v1/tasks/*", (route) => route.abort(), { times: 1 });
  await button("取回到空输入框").click();
  // The button appears during the POST. Wait for the failed recovery GET too.
  await p.getByText(/尚未确认结果，请查询原请求/).waitFor();
  await p.reload();
  await button("查询原请求").click();
  await p.getByText(/已引用 2/).waitFor();
  await button("移除引用").first().click();
  assert.equal(await p.getByLabel("任务内容").inputValue(), "");
  await button("发送任务").click();
  await p.getByText(/模拟回复 ·.*模拟附件/s).waitFor();
});
test("attachments: a large JPEG round trips outside the task body limit", async (t) => {
  const { c, p, pair, button } = await open(t);
  await c.create();
  await pair();
  const base64 = await p.evaluate(() => {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 520;
    const ctx = canvas.getContext("2d");
    const data = ctx.createImageData(520, 520);
    for (let i = 0; i < data.data.length; i += 65536)
      crypto.getRandomValues(data.data.subarray(i, i + 65536));
    ctx.putImageData(data, 0, 0);
    return canvas.toDataURL("image/jpeg", 0.98).split(",")[1];
  });
  const buffer = Buffer.from(base64, "base64");
  assert.ok(buffer.length > 65536);
  await p
    .getByLabel("添加附件")
    .setInputFiles({ name: "图片.jpg", mimeType: "image/jpeg", buffer });
  await button("预览附件").click();
  await p.waitForFunction(
    () => document.querySelector('img[alt="图片.jpg"]')?.naturalWidth === 520,
  );
  await button("发送任务").click();
  await p.getByText(/模拟附件 · 图片.jpg/).waitFor();
  assert.equal(
    (await c.read("tasks?files=true&attachments=true")).threads[0].runs[0]
      .files[0].attachment.size,
    String(buffer.length),
  );
});
test("v12 lost take survives closing the originating tab without persisting the draft body", async (t) => {
  const { home, c, p, pair, button } = await open(t);
  const src = await repo(home, "project");
  await writeFile(join(src, "README.md"), "changed");
  await c.add(src);
  await c.create(src);
  await pair();
  await button("README.md").click();
  await button("引用到草稿").click();
  await p.getByLabel("任务内容").fill("lost-input");
  await button("发送任务").click();
  await button("取回到空输入框").waitFor();
  let requestId;
  await p.route(
    "**/api/v1/tasks",
    async (route) => {
      requestId = route.request().postDataJSON().requestId;
      assert.equal((await route.fetch()).status(), 200);
      await route.abort();
    },
    { times: 1 },
  );
  await p.route("**/api/v1/tasks/*", (route) => route.abort(), { times: 1 });
  await button("取回到空输入框").click();
  await button("查询原请求").waitFor();
  const next = await p.context().newPage(),
    url = p.url();
  await p.close();
  next.setDefaultTimeout(5000);
  await next.goto(url);
  await next.getByText(requestId).waitFor();
  assert.ok(
    !(await next.evaluate(() => JSON.stringify(localStorage))).includes(
      "lost-input",
    ),
  );
  await next.getByLabel("任务内容").fill("new");
  await next.getByRole("button", { name: "查询原请求" }).click();
  const restore = next.getByRole("button", { name: "放入空输入框" });
  await restore.waitFor();
  assert.equal(await next.getByLabel("任务内容").inputValue(), "new");
  await next.getByLabel("任务内容").fill("");
  await restore.click();
  assert.equal(await next.getByLabel("任务内容").inputValue(), "lost-input");
  await next.getByRole("button", { name: "移除引用" }).waitFor();
  assert.equal((await c.thread()).runs.length, 1);
});
test("receipt: a late take and its files stay separate from a new draft", async (t) => {
  const { home, c, p, pair, button } = await open(t);
  const src = await repo(home, "project");
  await writeFile(join(src, "README.md"), "changed");
  await c.add(src);
  await c.create(src);
  await pair();
  const input = p.getByLabel("任务内容");
  await button("README.md").click();
  await button("引用到草稿").click();
  await input.fill("原输入");
  await button("发送任务").click();
  await button("取回到空输入框").waitFor();
  await p.route(
    "**/api/v1/tasks",
    async (route) => {
      assert.equal((await route.fetch()).status(), 200);
      await route.abort();
    },
    { times: 1 },
  );
  await p.route("**/api/v1/tasks/*", (route) => route.abort(), { times: 1 });
  await button("取回到空输入框").click();
  await button("查询原请求").waitFor();
  await input.fill("新草稿");
  await button("查询原请求").click();
  await button("查询原请求").waitFor({ state: "hidden" });
  assert.equal(await input.inputValue(), "新草稿");
  assert.equal(await button("移除引用").count(), 0);
  await p.reload();
  const restore = button("放入空输入框");
  await restore.waitFor();
  assert.equal(await input.inputValue(), "新草稿");
  assert.equal(await restore.isDisabled(), true);
  await input.fill("");
  await restore.click();
  assert.equal(await input.inputValue(), "原输入");
  await button("移除引用").waitFor();
  assert.equal(await restore.count(), 0);
});
test("receipt: missing commit survives reload and requires a new preview after closing", async (t) => {
  const { home, c, p, pair, button } = await open(t),
    src = await repo(home, "project");
  await git(src, "config", "user.name", "Fixture");
  await git(src, "config", "user.email", "test@example.invalid");
  await c.add(src);
  await c.create(src);
  await c.issue(c.command(send(await c.thread())));
  await until(async () => (await c.thread()).runs[0].phase === "running");
  await c.issue(c.command(stop(await c.thread())));
  await until(async () => (await c.thread()).runs[0].phase === "stopped");
  const dir = (await c.thread()).workspace;
  await writeFile(join(dir, "README.md"), "selected");
  await git(dir, "add", "README.md");
  await pair();
  const panel = p.getByText("当前未提交变更", { exact: true });
  await panel.click();
  const input = p.getByLabel("提交信息", { exact: true });
  await input.fill("old");
  await button("预览本地提交").click();
  let lost,
    writes = 0;
  await p.route(
    "**/api/v1/commits",
    (route) => {
      writes++;
      lost = route.request().postDataJSON();
      return route.abort();
    },
    { times: 1 },
  );
  await button("确认本地提交").click();
  await button("查询提交回执").waitFor();
  await p.reload();
  await button("退出登录").click();
  await p.getByLabel("配对码").waitFor();
  await pair();
  await panel.click();
  await button("查询提交回执").click();
  await p.getByText(/尚未查到/).waitFor();
  assert.equal(await button("核实并关闭原请求").count(), 1);
  await button("核实并关闭原请求").click();
  await button("确认关闭未受理请求").click();
  await input.waitFor();
  assert.equal(await button("确认本地提交").count(), 0);
  assert.equal(writes, 1);
  assert.equal(await git(dir, "rev-list", "--count", "HEAD"), "1");
  const status = await p.evaluate(async (body) => {
    const h = await (await fetch("/api/v1/hello")).json();
    return (
      await fetch("/api/v1/commits", {
        method: "POST",
        headers: { "Content-Type": "application/json", "x-lumo-csrf": h.csrf },
        body: JSON.stringify(body),
      })
    ).status;
  }, lost);
  assert.equal(status, 409);
  await input.fill("new");
  await button("预览本地提交").click();
  await button("确认本地提交").click();
  await p.getByText("本地提交成功", { exact: true }).waitFor();
  assert.equal(await git(dir, "rev-list", "--count", "HEAD"), "2");
});
test("preview is read-only, segmented and switches to the checkout without losing the draft", async (t) => {
  const { home, c, p, pair, button, preview } = await open(t);
  const src = await repo(home, "原项目");
  await writeFile(join(src, "README.md"), "仅原目录可见");
  await writeFile(join(src, "long.txt"), "a".repeat(32767) + "🌊剩余内容");
  await writeFile(join(src, "binary"), Buffer.from([0, 1]));
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  const empty = await c.thread();
  await pair();
  await p.getByText("原目录 · 尚未检出").waitFor();
  await p.getByLabel("任务内容").fill("保留我的输入");
  await button("binary").click();
  await p.getByText(/二进制或非/).waitFor();
  await button("返回上一步").click();
  await button("long.txt").click();
  await preview.waitFor();
  await p.getByText(/含超长行/).waitFor();
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
  await button("下一段").click();
  await preview.getByText("🌊剩余内容").waitFor();
  assert.equal(await preview.getAttribute("contenteditable"), "false");
  assert.equal(await preview.getAttribute("aria-readonly"), "true");
  await preview.focus();
  await p.keyboard.type("never");
  assert.equal(await preview.innerText(), "🌊剩余内容");
  await button("返回上一步").click();
  await button("返回上一步").click();
  await button("README.md").click();
  await preview.getByText("仅原目录可见").waitFor();
  await assert.rejects(access(empty.workspace), { code: "ENOENT" });
  assert.equal(await p.getByLabel("任务内容").inputValue(), "保留我的输入");
  await button("发送任务").click();
  await p.getByText("任务工作树", { exact: true }).waitFor();
  await button("README.md").click();
  await preview.getByText("first", { exact: true }).waitFor();
  assert.ok(!(await p.getByText("仅原目录可见").count()));
});
test("recover and replace a mismatched project reference without sending the source text", async (t) => {
  const { home, c, p, pair, button, preview } = await open(t);
  const src = await repo(home, "项目");
  await writeFile(join(src, "README.md"), "未提交文件");
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  await pair();
  await button("README.md").click();
  await preview.getByText("未提交文件").waitFor();
  await button("引用到草稿").click();
  await p.getByLabel("任务内容").fill("核对引用");
  await button("发送任务").click();
  await button("取回到空输入框").waitFor();
  assert.equal((await c.thread()).runs[0].phase, "failed");
  await button("取回到空输入框").click();
  await p.getByText(/已引用 1/).waitFor();
  assert.equal(await p.getByLabel("任务内容").inputValue(), "核对引用");
  await button("README.md").click();
  await preview.getByText("first").waitFor();
  await button("对比原预览").click();
  await p.getByText(/首处差异在第 1 行/).waitFor();
  await p.locator("pre").filter({ hasText: "未提交文件" }).waitFor();
  await p.locator("pre").filter({ hasText: "first" }).waitFor();
  await button("更新草稿引用").click();
  await button("发送任务").click();
  await p.getByText(/模拟回复 · 核对引用/).waitFor();
  const state = await c.thread();
  assert.equal(state.runs.length, 2);
  assert.deepEqual(state.queue.drafts, []);
  assert.ok(state.runs[1].output.includes('["README.md"]'));
  assert.ok(!state.runs[1].output.includes(src));
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
});
test("the composer keeps a stale reference and lets the user explicitly remove it before enqueue", async (t) => {
  const { c, p, pair, button } = await open(t);
  await c.create();
  const file = join((await c.thread()).workspace, "file.txt");
  await writeFile(file, "first");
  await pair();
  await button("file.txt").click();
  await button("引用到草稿").click();
  await p.getByLabel("任务内容").fill("输入保留");
  await writeFile(file, "second");
  await button("发送任务").click();
  await p
    .getByRole("alert")
    .filter({ hasText: /file.txt/ })
    .waitFor();
  assert.equal((await c.thread()).runs.length, 0);
  assert.equal(await p.getByLabel("任务内容").inputValue(), "输入保留");
  await button("移除引用").click();
  await button("暂停队列").click();
  await button("加入暂停队列").click();
  await button("编辑").waitFor();
  assert.equal((await c.thread()).queue.items[0].prompt, "输入保留");
});
test("push: preview, cancel and recover lost response on a clean checkout", async (t) => {
  const { home, c, p, pair, button } = await open(t),
    src = await repo(home, "推送测试"),
    dest = join(home, "remote.git");
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  await pair();
  await p.getByLabel("任务内容").fill("准备");
  await button("发送任务").click();
  await p.getByText("模拟回复 · 准备", { exact: true }).waitFor();
  const dir = (await c.thread()).workspace,
    head = await git(dir, "rev-parse", "HEAD"),
    branch = await git(dir, "branch", "--show-current");
  await git(src, "init", "--bare", dest);
  await git(src, "remote", "add", "origin", dest);
  const panel = p.getByText("当前未提交变更", { exact: true }),
    region = p.getByRole("region", { name: "推送任务分支" });
  await panel.click();
  await button("预览推送").click();
  await button("确认推送").waitFor();
  for (const v of [head, dest, "refs/heads/" + branch])
    assert.ok((await region.innerText()).includes(v));
  await button("取消推送预览").click();
  assert.equal(await git(dest, "for-each-ref"), "");
  await button("预览推送").click();
  await button("确认推送").waitFor();
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
  let writes = 0,
    queries = 0;
  await p.route("**/api/v1/pushes", async (route) => {
    writes++;
    assert.equal((await route.fetch()).status(), 200);
    await route.abort();
  });
  await p.route("**/api/v1/pushes/*?*", async (route) => {
    queries++;
    await route.continue();
  });
  await button("确认推送").click();
  const done = region.getByText(/远端已接受/).last();
  await done.waitFor();
  assert.equal(await git(dest, "rev-parse", branch), head);
  assert.ok(queries > 0);
  await p.reload();
  await panel.click();
  await done.waitFor();
  assert.equal(writes, 1);
});
test("index: review partial file, recover lost stage reply and invalidate preview without losing message", async (t) => {
  const { home, c, p, pair, button } = await open(t),
    src = await repo(home, "暂存测试");
  await git(src, "config", "user.name", "Fixture");
  await git(src, "config", "user.email", "fixture@example.invalid");
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  await pair();
  await p.getByLabel("任务内容").fill("准备");
  await button("发送任务").click();
  await p.getByText("模拟回复 · 准备", { exact: true }).waitFor();
  const dir = (await c.thread()).workspace,
    file = join(dir, "README.md");
  await writeFile(file, "selected");
  await git(dir, "add", "README.md");
  await writeFile(file, "working");
  const panel = p.getByText("当前未提交变更", { exact: true });
  await panel.click();
  const pick = (layer) =>
    p
      .getByRole("group", { name: layer, exact: true })
      .getByRole("button", { name: /README/ })
      .click();
  const input = p.getByLabel("提交信息", { exact: true });
  await input.fill("保留信息");
  await button("预览本地提交").click();
  await button("确认本地提交").waitFor();
  await pick("未暂存");
  await button("暂存整文件").click();
  await p.getByText(/原暂存内容将被替换/).waitFor();
  await button("返回变更").click();
  assert.equal(await git(dir, "show", ":README.md"), "selected");
  let writes = 0,
    queries = 0;
  await p.route("**/api/v1/stages", async (route) => {
    writes++;
    const response = await route.fetch();
    assert.equal(response.status(), 200);
    await route.abort();
  });
  await p.route("**/api/v1/stages/*?*", async (route) => {
    queries++;
    await route.continue();
  });
  await button("暂存整文件").click();
  await button("确认暂存整文件").click();
  const region = p.getByRole("region", { name: "文件暂存" });
  await region.getByText("已暂存", { exact: true }).waitFor();
  await button("预览本地提交").waitFor();
  assert.equal(await input.inputValue(), "保留信息");
  assert.equal(await button("确认本地提交").count(), 0);
  assert.ok(queries);
  assert.equal(writes, 1);
  assert.equal(await git(dir, "show", ":README.md"), "working");
  await pick("已暂存");
  await button("取消整文件暂存").click();
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
  await button("确认取消整文件暂存").click();
  await region.getByText("已取消暂存", { exact: true }).waitFor();
  await p.getByText("暂存区为空。", { exact: true }).waitFor();
  assert.equal(await git(dir, "diff", "--cached", "--name-only"), "");
  // A lock can outlive the process. Receipt queries must not depend on listing changes.
  await writeFile(
    join(await git(dir, "rev-parse", "--absolute-git-dir"), "index.lock"),
    "external",
  );
  await p.reload();
  await panel.click();
  await region.getByText("已取消暂存", { exact: true }).waitFor();
  assert.equal(writes, 2);
  assert.equal(await git(dir, "rev-list", "--count", "HEAD"), "1");
});
test("local commit remembers the message after a stale preview and recovers a lost response by id", async (t) => {
  const { home, c, p, pair, button } = await open(t),
    src = await repo(home, "提交测试");
  await git(src, "config", "user.name", "Fixture");
  await git(src, "config", "user.email", "fixture@example.invalid");
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  await pair();
  await p.getByLabel("任务内容").fill("准备");
  await button("发送任务").click();
  await p.getByText("模拟回复 · 准备", { exact: true }).waitFor();
  const dir = (await c.thread()).workspace,
    file = join(dir, "README.md");
  const stage = async (text) => {
    await writeFile(file, text);
    await git(dir, "add", "README.md");
  };
  const panel = p.getByText("当前未提交变更", { exact: true });
  await stage("first selected");
  await panel.click();
  const input = p.getByLabel("提交信息", { exact: true }),
    preview = button("预览本地提交"),
    confirm = button("确认本地提交");
  await input.fill("保存一次");
  await preview.click();
  await confirm.waitFor();
  const a = await confirm.boundingBox();
  const b = await button("取消预览").boundingBox();
  assert.ok(b.x >= a.x + a.width + 8 || b.y >= a.y + a.height + 8);
  const item = p
    .getByRole("region", { name: "本地提交" })
    .getByRole("listitem");
  assert.ok((await item.boundingBox()).height < 50);
  await input.fill("校验信息");
  assert.equal(await confirm.count(), 0);
  await preview.click();
  await confirm.waitFor();
  await stage("new selection");
  await confirm.click();
  await p
    .getByRole("alert")
    .filter({ hasText: /变化|刷新/ })
    .waitFor();
  assert.equal(await input.inputValue(), "校验信息");
  await button("刷新变更").click();
  await preview.click();
  await confirm.waitFor();
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
  let writes = 0,
    queries = 0;
  await p.route("**/api/v1/commits", async (route) => {
    writes++;
    const response = await route.fetch();
    assert.equal(response.status(), 200);
    await route.abort();
  });
  await p.route("**/api/v1/commits/*?*", async (route) => {
    queries++;
    await route.continue();
  });
  await confirm.click();
  await p.getByText("本地提交成功", { exact: true }).waitFor();
  assert.ok(queries > 0);
  assert.equal(writes, 1);
  assert.equal(await git(dir, "show", "HEAD:README.md"), "new selection");
  assert.equal(await git(dir, "rev-list", "--count", "HEAD"), "2");
  await p.reload();
  await panel.click();
  await p.getByText("本地提交成功", { exact: true }).waitFor();
  assert.equal(writes, 1);
});
test("Git panel keeps opposing layers separate, refuses stale patches and shows detached HEAD", async (t) => {
  const { home, c, p, pair, button } = await open(t);
  const src = await repo(home, "Git 项目");
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  await pair();
  const panel = p.getByText("当前未提交变更", { exact: true });
  assert.equal(await panel.count(), 0);
  await p.getByLabel("任务内容").fill("准备");
  await button("发送任务").click();
  await p.getByText("模拟回复 · 准备", { exact: true }).waitFor();
  const dir = (await c.thread()).workspace;
  const file = join(dir, "README.md");
  await writeFile(file, "index-version\n");
  await git(dir, "add", "README.md");
  await writeFile(file, "first");
  await writeFile(join(dir, "local only"), "data");
  await panel.click();
  const pick = (layer) =>
    p
      .getByRole("group", { name: layer, exact: true })
      .getByRole("button", { name: /README/ })
      .click();
  const diff = p.getByRole("textbox", { name: "只读 Git 差异" });
  await pick("已暂存");
  await diff.getByText("+index-version", { exact: true }).waitFor();
  await p.getByLabel("任务内容").fill("对比两层");
  const lineButton = (name) =>
    p.locator(".diff-lines").getByText(name, { exact: true });
  await lineButton("+1").click();
  assert.equal(await p.getByLabel("变更区间").inputValue(), "1");
  await button("引用差异到草稿").click();
  await p.getByText(/已暂存 · 新侧第 1–1 行/).waitFor();
  await pick("未暂存");
  await diff.getByText("-index-version", { exact: true }).waitFor();
  await p.getByLabel("结束行").fill("2");
  assert.equal(await button("引用差异到草稿").isDisabled(), true);
  await p.getByLabel("结束行").fill("1");
  await button("引用差异到草稿").click();
  await p.getByText(/未暂存 · 旧侧第 1–1 行/).waitFor();
  assert.equal(await button("移除引用").count(), 2);
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
  await writeFile(file, "updated");
  await button("发送任务").click();
  await p.getByText(/请刷新变更列表.*预览不符/).waitFor();
  assert.equal(await p.getByLabel("任务内容").inputValue(), "对比两层");
  assert.equal(await button("移除引用").count(), 2);
  await button("移除引用").first().click();
  await button("移除引用").click();
  await pick("未暂存");
  await p.getByRole("alert").filter({ hasText: "刷新变更列表" }).waitFor();
  assert.equal(await diff.count(), 0);
  await button("刷新变更").click();
  await pick("未暂存");
  await diff.getByText("+updated", { exact: true }).waitFor();
  await writeFile(
    file,
    Array.from({ length: 300 }, (_, i) => "line " + (i + 1)).join("\n"),
  );
  await button("刷新变更").click();
  await pick("未暂存");
  await diff.getByText("+line 1", { exact: true }).waitFor();
  const scroller = p.locator(".cm-scroller");
  await scroller.scrollIntoViewIfNeeded();
  await scroller.evaluate((el) => (el.scrollTop = el.scrollHeight));
  await lineButton("+299").click();
  assert.equal(await p.getByLabel("起始行").inputValue(), "299");
  await p.getByLabel("结束行").fill("300");
  await button("引用差异到草稿").click();
  await p.getByText(/未暂存 · 新侧第 299–300 行/).waitFor();
  await git(dir, "switch", "--detach");
  await button("刷新变更").click();
  await p.getByText(/实际分支 · detached HEAD/).waitFor();
  await p.getByRole("alert").filter({ hasText: "任务分支不符" }).waitFor();
  assert.equal(await git(src, "status", "--porcelain"), "");
});
test("paged Git diff uses source line numbers after moving between windows and refuses stale navigation", async (t) => {
  const { home, c, p, pair, button } = await open(t);
  const src = await repo(home, "长补丁");
  assert.equal((await c.add(src)).status, 200);
  await c.create(src);
  await pair();
  await c.issue(c.command(send(await c.thread())));
  const v = await until(async () => {
    const v = await c.thread();
    return v.runs[0]?.phase === "running" && v;
  });
  await c.issue(c.command(stop(v)));
  await until(async () => (await c.thread()).runs[0].phase === "stopped");
  const file = join(v.workspace, "README.md");
  await writeFile(
    file,
    Array.from({ length: 1800 }, (_, n) => "行" + (n + 1)).join("\n"),
  );
  await p.getByText("当前未提交变更", { exact: true }).click();
  await p
    .getByRole("group", { name: "未暂存", exact: true })
    .getByRole("button", { name: /README/ })
    .click();
  await p.getByText(/第 1 \/ 2 段/).waitFor();
  assert.equal(await button("上一段补丁").isDisabled(), true);
  await button("下一段补丁").click();
  await p.getByText(/第 2 \/ 2 段/).waitFor();
  const marker = p.locator(".diff-lines button").first();
  await marker.waitFor();
  const label = await marker.innerText();
  assert.ok(Number(label) > 1000);
  await marker.click();
  await button("引用差异到草稿").click();
  assert.equal(
    await p.getByLabel("起始行").inputValue(),
    String(Number(label)),
  );
  await button("上一段补丁").click();
  await p.getByText(/第 1 \/ 2 段/).waitFor();
  await writeFile(file, "new");
  await button("下一段补丁").click();
  await p.getByRole("alert").filter({ hasText: "刷新变更列表" }).waitFor();
  assert.equal(
    await p.getByRole("textbox", { name: "只读 Git 差异" }).count(),
    0,
  );
  assert.equal(await button("移除引用").count(), 1);
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
});
test("narrow history separates observed commits, dirty starting files and live uncommitted status", async (t) => {
  const { home, c, p, pair, button } = await open(t);
  const project = await repo(home, "轮次对比");
  assert.equal((await c.add(project)).status, 200);
  await c.create(project);
  await pair();
  async function begin() {
    await c.issue(c.command(send(await c.thread())));
    return until(async () => {
      const v = await c.thread();
      return v.runs.at(-1)?.phase === "running" && v;
    });
  }
  async function end(v) {
    await c.issue(c.command(stop(v)));
    await until(async () => (await c.thread()).runs.at(-1).phase === "stopped");
  }
  const first = await begin(),
    dir = first.workspace;
  await writeFile(join(dir, "README.md"), "external");
  await end(first);
  const second = await begin();
  await git(dir, "commit", "-am", "mixed");
  await end(second);
  const cards = p.locator("article > details").filter({ hasText: "本轮变更" });
  await cards.nth(1).waitFor();
  const recent = cards.first();
  await recent.locator(":scope > summary").click();
  await recent.getByText("期间新增提交 · 1").waitFor();
  await recent.getByText("文件净变化 · 0").waitFor();
  await recent.getByText(/可能包含混合来源/).waitFor();
  await cards.nth(1).locator("summary").click();
  await cards.nth(1).getByText("文件净变化 · 1").waitFor();
  await p.getByText("当前未提交变更", { exact: true }).click();
  await p.getByText("当前没有未提交变更。").waitFor();
  await writeFile(join(dir, "README.md"), "later");
  await button("刷新变更").click();
  await p.getByRole("group", { name: "未暂存", exact: true }).waitFor();
  await recent.getByText("文件净变化 · 0").waitFor();
  await recent.getByText("查看本轮提交差异").click();
  await recent.getByRole("button", { name: /README/ }).click();
  const history = recent.getByRole("textbox", { name: "只读历史提交差异" });
  await history.getByText("+external", { exact: true }).waitFor();
  assert.doesNotMatch(await history.innerText(), /later/);
  assert.equal(
    await recent.getByRole("button", { name: "引用差异到草稿" }).count(),
    0,
  );
  assert.equal(
    await p.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    0,
  );
});
test("late file results never cross a repository or thread switch", async (t) => {
  const { home, c, p, pair, button, preview } = await open(t);
  const project = join(home, "project");
  await mkdir(project);
  const a = await repo(project, "a"),
    b = await repo(project, "b");
  await writeFile(join(a, "README.md"), "A source");
  await writeFile(join(b, "README.md"), "B source");
  const scratch = await c.create();
  await writeFile(
    join((await c.thread()).workspace, "README.md"),
    "scratch text",
  );
  assert.equal((await c.add(project)).status, 200);
  await c.issue(
    c.command({
      kind: "createGit",
      project,
      repositories: [a, b],
      model: null,
      supervised: false,
    }),
  );
  await pair();
  for (const target of ["repository", "thread"]) {
    await button("README.md").waitFor();
    const gate = Promise.withResolvers(),
      fetched = Promise.withResolvers(),
      done = Promise.withResolvers();
    await p.route(
      "**/api/v1/files",
      async (route) => {
        const response = await route.fetch();
        fetched.resolve(route.request().postDataJSON().path);
        await gate.promise;
        await route.fulfill({ response });
        done.resolve();
      },
      { times: 1 },
    );
    await button("README.md").click();
    assert.equal(await fetched.promise, "README.md");
    if (target === "repository")
      await p.getByLabel("查看仓库").selectOption({ label: b });
    else {
      await p.getByLabel("当前对话").selectOption(scratch.threadId);
      await p.getByText("工作区文件 · 只读").click();
    }
    await button("README.md").click();
    const expected = target === "repository" ? "B source" : "scratch text";
    await preview.getByText(expected).waitFor();
    gate.resolve();
    await done.promise;
    await p.evaluate(
      () =>
        new Promise((r) =>
          requestAnimationFrame(() => requestAnimationFrame(r)),
        ),
    );
    assert.equal(await preview.innerText(), expected);
    if (target === "repository") await button("返回上一步").click();
  }
});

import { test } from "node:test";
import assert from "node:assert/strict";
import { fixture } from "./fixture.mjs";
import { connect, until, send } from "./tasks-client.mjs";
import { repo } from "./git-fixture.mjs";
import { chromium } from "playwright";
import { join } from "node:path";
import { readFile, access } from "node:fs/promises";
async function setup(t, git = false) {
  const x = await fixture(t, ["--demo-agent", "--disable-codex", "--terminal"]);
  x.opts.env.PATH = "/usr/bin:/bin";
  const server = await x.start(),
    c = await connect(server);
  const project = git ? await repo(x.home, "source") : null;
  if (project) await c.add(project);
  await c.create(project);
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_PATH,
  });
  t.after(() => browser.close());
  const context = await browser.newContext({
    viewport: { width: 800, height: 780 },
  });
  const errors = [];
  t.after(() => assert.deepEqual(errors, []));
  async function open(pair = false) {
    const p = await context.newPage();
    p.setDefaultTimeout(8000);
    p.on("pageerror", (e) => errors.push(e.message));
    p.on("console", (m) => {
      if (/Content Security Policy|Refused to apply/.test(m.text()))
        errors.push(m.text());
    });
    await p.goto(server.base);
    const button = (name) => p.getByRole("button", { name, exact: true });
    if (pair) {
      await p.getByLabel("配对码").fill(await server.pair());
      await button("连接主机").click();
    }
    await p.getByText("交互式终端", { exact: true }).click();
    await button("刷新终端状态").waitFor();
    const live = () => p.getByText("终端已连接", { exact: true }).waitFor();
    const type = async (line) => {
      await p.locator(".xterm-helper-textarea").focus();
      await p.keyboard.insertText(line);
      await p.keyboard.press("Enter");
    };
    return { p, button, live, type };
  }
  return { c, open, project, ...(await open(true)) };
}
test("settlement: two windows observe terminal activity, settlement and resuming with an intact draft", async (t) => {
  const { button, p, live, open } = await setup(t);
  const b = await open();
  await b.p.getByLabel("任务内容").fill("original draft");
  const settle = b.button("结项并保留目录");
  await settle.waitFor();
  await button("新建终端").click();
  await live();
  await until(() => settle.isDisabled());
  await button("结束终端").click();
  await until(() => settle.isEnabled());
  await button("结项并保留目录").click();
  await b.p.getByText("已结项，目录保留", { exact: true }).waitFor();
  await b.p.reload();
  await b.p.getByText("已结项，目录保留", { exact: true }).waitFor();
  assert.equal(await b.p.getByLabel("任务内容").inputValue(), "original draft");
  await b.button("发送任务").click();
  await button("结项并保留目录").waitFor();
  await p.getByText("模拟回复 · original draft", { exact: true }).waitFor();
});
const read = async (path) => readFile(path, "utf8").catch(() => null);
test("terminal: real shell, offline output, half line, Ctrl+C, takeover and end", async (t) => {
  const { p, button, live, type, c, open } = await setup(t);
  const dir = (await c.thread()).workspace;
  const result = join(dir, "log");
  await button("新建终端").click();
  await live();
  await type("echo first >> log; sleep 1; echo offline-output");
  await until(async () => (await read(result)) === "first\n");
  await button("断开终端").click();
  await p.waitForTimeout(1250);
  await button("连接终端").click();
  await live();
  await p
    .locator(".xterm-rows")
    .getByText("offline-output", { exact: true })
    .first()
    .waitFor();
  await p.locator(".xterm-helper-textarea").focus();
  await p.keyboard.insertText("echo second >> log");
  await p.waitForTimeout(120);
  await button("断开终端").click();
  await p.waitForTimeout(120);
  assert.equal(await read(result), "first\n");
  await button("连接终端").click();
  await live();
  await p.keyboard.press("Enter");
  await until(async () => (await read(result)) === "first\nsecond\n");
  await type("echo waiting >> log; sleep 30");
  await until(async () => (await read(result))?.includes("waiting"));
  await button("中断前台命令").click();
  await type("echo done >> log");
  await until(async () => (await read(result))?.includes("done"));
  const b = await open();
  await b.button("连接终端").click();
  await b.button("接管终端").click();
  await b.live();
  await button("接管终端").waitFor();
  await b.type("echo third >> log");
  await until(async () => (await read(result))?.includes("third"));
  assert.equal(await read(result), "first\nsecond\nwaiting\ndone\nthird\n");
  await b.button("结束终端").click();
  await b.p.getByText("终端已结束", { exact: true }).waitFor();
});
test("terminal: missing create response, replay gap and explicit reset", async (t) => {
  const { p, button, live, type, c } = await setup(t);
  let writes = 0;
  await p.route(
    "**/api/v1/terminals",
    async (route) => {
      writes++;
      assert.equal((await route.fetch()).status(), 200);
      await route.abort();
    },
    { times: 1 },
  );
  await button("新建终端").click();
  await button("查询终端请求").click();
  await button("连接终端").click();
  await live();
  assert.equal(writes, 1);
  const dir = (await c.thread()).workspace;
  await type(
    'sleep 0.4; head -c 1200000 /dev/zero | tr "\\000" x; echo yes > finished',
  );
  await button("断开终端").click();
  await until(
    async () => (await read(join(dir, "finished")))?.trim() === "yes",
  );
  await button("连接终端").click();
  await button("从现在显示").click();
  await live();
  await type("echo fresh > new");
  await until(async () => (await read(join(dir, "new")))?.trim() === "fresh");
  await button("结束终端").click();
});
test("terminal: takeover after replay gap can start at current output", async (t) => {
  const { button, live, type, c, open } = await setup(t);
  const dir = (await c.thread()).workspace;
  await button("新建终端").click();
  await live();
  await type(
    'sleep 0.4; head -c 1100000 /dev/zero | tr "\\000" x; echo ready > overflow',
  );
  await button("断开终端").click();
  await until(async () => await read(join(dir, "overflow")));
  await button("连接终端").click();
  await button("从现在显示").click();
  await live();
  const b = await open();
  await b.button("连接终端").click();
  await b.button("接管终端").click();
  await b.button("接管并从现在显示").click();
  await b.live();
  await button("接管终端").waitFor();
  await b.type("echo ok > new");
  await until(async () => await read(join(dir, "new")));
  await b.button("结束终端").click();
});
test("terminal: surviving background job keeps directory occupied", async (t) => {
  const { p, button, live, type, c } = await setup(t);
  const dir = (await c.thread()).workspace;
  await button("新建终端").click();
  await live();
  await type(
    "(trap '' HUP; echo ok > ready; sleep 3) </dev/null >/dev/null 2>&1 &",
  );
  await until(async () => await read(join(dir, "ready")));
  await button("结束终端").click();
  await p.getByText(/旧终端退出情况待核实/).waitFor();
  assert.ok(await button("新建终端").isDisabled());
});
test("terminal: linked checkout only, no history responses or input after reload", async (t) => {
  const { p, button, live, type, c, project } = await setup(t, true);
  assert.ok(await button("新建终端").isDisabled());
  await c.issue(c.command(send(await c.thread())));
  const v = await until(async () => {
    const v = await c.thread();
    return v.runs[0]?.phase === "completed" && v;
  });
  const dir = v.repositories[0].path;
  await button("新建终端").click();
  await live();
  await type('pwd > where; printf "\\033[6n"');
  await until(async () => (await read(join(dir, "where")))?.trim() === dir);
  await assert.rejects(access(join(project, "where")));
  await p.reload();
  await p.getByText("交互式终端", { exact: true }).click();
  const frames = [];
  p.on("websocket", (s) => {
    if (s.url().endsWith("/terminals/stream"))
      s.on("framesent", ({ payload }) => {
        if (Buffer.isBuffer(payload) && payload[0] === 0) frames.push(payload);
      });
  });
  await button("连接终端").click();
  await live();
  await p.waitForTimeout(300);
  assert.equal(frames.length, 0);
  await button("结束终端").click();
});

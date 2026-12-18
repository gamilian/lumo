// Exercise the installed CLI against a loopback Responses fixture without a user account.
import { createHash } from "node:crypto";
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { once } from "node:events";
import { join } from "node:path";
import { chromium } from "playwright";
import { connect } from "./tasks-client.mjs";
import { repo, git } from "./git-fixture.mjs";
import { access, mkdir, writeFile, readFile } from "node:fs/promises";
import { setTimeout as delay } from "node:timers/promises";
import { fixture, login, post } from "./fixture.mjs";
async function api(server) {
  const { hello, headers, url } = await login(server);
  const { serverId, epoch, bootId } = hello;
  async function get(path) {
    const res = await fetch(url + path, { headers });
    assert.equal(res.status, 200);
    return res.json();
  }
  async function send(action) {
    const cmd = {
      serverId,
      epoch,
      bootId,
      requestId: crypto.randomUUID(),
      action,
    };
    const r = await post(url + "tasks", cmd, headers);
    const body = await r.json();
    assert.equal(r.status, 200, JSON.stringify(body));
    return body;
  }
  async function thread() {
    return (await get("tasks")).threads[0];
  }
  async function confirm() {
    const { id: threadId, version, boundary, queue } = await thread();
    const { fingerprint, boot } = await get("recipient");
    assert.equal(boot, bootId);
    await send({
      kind: "control",
      threadId,
      boundary,
      operation: {
        kind: "confirmRecipient",
        fingerprint,
        boot,
        version,
        queueVersion: queue.version,
      },
    });
  }
  async function upload(name, bytes) {
    const { id: threadId } = await thread();
    const digest = createHash("sha256").update(bytes).digest("hex");
    const params = new URLSearchParams({
      serverId,
      epoch,
      bootId,
      threadId,
      name,
      size: String(bytes.length),
      digest,
    });
    const r = await fetch(url + "attachments?" + params, {
      headers,
      method: "POST",
      body: bytes,
    });
    assert.equal(r.status, 200);
    return r.json();
  }
  async function run(prompt, files) {
    const { id, version, boundary } = await thread();
    return send({
      kind: "send",
      threadId: id,
      version,
      boundary,
      prompt,
      files,
    });
  }
  async function until(check) {
    const limit = Date.now() + 16000;
    let last;
    while (Date.now() < limit) {
      last = (await thread()).runs.at(-1);
      if (check(last)) return last;
      await delay(40);
    }
    throw Error(JSON.stringify(last));
  }
  return { send, get, thread, run, until, confirm, upload };
}
test("installed Codex starts and resumes a native conversation with local SSE", async (t) => {
  const { home, db, opts, start } = await fixture(t, ["--codex-agent"]);
  opts.env.PATH = process.env.PATH;
  // A fresh Codex home can launch unrelated Git sync helpers. This fixture
  // needs only local repositories and the loopback Responses service.
  opts.env.GIT_ALLOW_PROTOCOL = "file";
  opts.env.GIT_CONFIG_NOSYSTEM = "1";
  opts.env.CODEX_HOME = join(home, ".codex");
  await mkdir(opts.env.CODEX_HOME);
  const inputs = [];
  let release;
  let unblock = new Promise((r) => (release = r));
  const local = createServer(async (req, res) => {
    if (!req.url.endsWith("/responses")) {
      res.writeHead(404).end();
      return;
    }
    let data = "";
    for await (const buf of req) data += buf;
    inputs.push(data);
    res.writeHead(200, {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
    });
    const event = (type, extra) =>
      res.write("data: " + JSON.stringify({ type, ...extra }) + "\n\n");
    const id = "resp_" + inputs.length;
    event("response.created", { response: { id, status: "in_progress" } });
    if (inputs.length === 3 || inputs.length === 4) {
      const question = inputs.length === 4;
      const call = {
        id: "fc_" + inputs.length,
        type: "function_call",
        call_id: "call_" + inputs.length,
        name: question ? "request_user_input" : "exec_command",
        arguments: JSON.stringify(
          question
            ? {
                questions: [
                  {
                    id: "color",
                    header: "颜色",
                    question: "选择颜色",
                    options: [
                      { label: "蓝色", description: "蓝" },
                      { label: "绿色", description: "绿" },
                    ],
                  },
                ],
              }
            : {
                cmd: "printf 'lumo-test' > local-test.txt && test -s local-test.txt",
              },
        ),
      };
      event("response.output_item.done", { item: call, output_index: 0 });
      event("response.completed", {
        response: { id, status: "completed", output: [call] },
      });
      res.end();
      return;
    }
    if ([6, 10, 11].includes(inputs.length)) return;
    if (inputs.length === 8) {
      const call = {
        id: "fc_patch",
        type: "custom_tool_call",
        name: "apply_patch",
        call_id: "call_patch",
        input:
          "*** Begin Patch\n*** Add File: reviewed.txt\n+已批准\n*** End Patch\n",
      };
      event("response.output_item.done", { item: call, output_index: 0 });
      event("response.completed", {
        response: { id, status: "completed", output: [call] },
      });
      res.end();
      return;
    }
    const item = {
      type: "message",
      id: "msg_" + inputs.length,
      role: "assistant",
      content: [],
      phase: "final_answer",
    };
    event("response.output_item.added", { item, output_index: 0 });
    const text = "你好，第" + inputs.length + "轮";
    event("response.output_text.delta", {
      delta: text,
      item_id: item.id,
      output_index: 0,
      content_index: 0,
    });
    if (inputs.length === 1) await unblock;
    item.content.push({ type: "output_text", text });
    event("response.output_item.done", { item, output_index: 0 });
    event("response.completed", {
      response: {
        id,
        status: "completed",
        output: [item],
        usage: {
          input_tokens: 100,
          input_tokens_details: { cached_tokens: 0 },
          output_tokens: 23,
          output_tokens_details: { reasoning_tokens: 0 },
          total_tokens: 123,
        },
      },
    });
    res.end();
  });
  local.listen(0, "127.0.0.1");
  await once(local, "listening");
  t.after(() => {
    release();
    local.closeAllConnections();
    local.close();
  });
  await writeFile(
    join(opts.env.CODEX_HOME, "config.toml"),
    `model = "gpt-5.4"
model_provider = "localtest"
[features]
default_mode_request_user_input = true
[model_providers.localtest]
name = "Lumo local fixture"
base_url = "http://127.0.0.1:${local.address().port}/v1"
wire_api = "responses"
requires_openai_auth = false
request_max_retries = 0
stream_max_retries = 0
`,
  );
  let server = await start();
  let c = await api(server);
  const settings = await c.get("settings");
  t.diagnostic(
    JSON.stringify([
      settings.codex,
      settings.instance?.version,
      settings.instance?.models.length,
    ]),
  );
  assert.equal(settings.codex, "ready");
  const model = settings.instance.models.includes("gpt-5.4")
    ? "gpt-5.4"
    : settings.instance.models[0];
  await c.send({ kind: "createCodex", project: null, model, supervised: true });
  await c.confirm();
  const png =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
  await c.run("第一条中文消息", [
    await c.upload("note.txt", Buffer.from("附件原文已送达")),
    await c.upload("shot.png", Buffer.from(png, "base64")),
  ]);
  const done = (r) =>
    ["completed", "failed", "stopped", "unknown"].includes(r.phase);
  const live = await c.until((r) => done(r) || r.output.includes("你好"));
  assert.equal(live.phase, "running", JSON.stringify(live));
  release();
  const first = await c.until(done);
  assert.equal(first.output, "你好，第1轮");
  assert.ok(first.nativeTurn);
  const importedDir = (await c.thread()).workspace;
  const user = JSON.parse(inputs[0])
    .input.filter((i) => i.role === "user")
    .flatMap((i) => i.content);
  assert.ok(
    user.some(
      (i) => i.type === "input_text" && i.text.includes("附件原文已送达"),
    ),
  );
  assert.ok(
    user.some(
      (i) =>
        i.type === "input_image" &&
        i.image_url === "data:image/png;base64," + png,
    ),
  );
  await server.stop();
  server = await start();
  c = await api(server);
  assert.equal(
    (await c.get("tasks?recipient=true")).threads[0].confirmed,
    false,
  );
  if (process.env.LUMO_CODEX_BROWSER) {
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    try {
      const guard = await browser.newPage({
        viewport: { width: 360, height: 780 },
      });
      guard.setDefaultTimeout(8000);
      await guard.goto(server.base);
      await guard.getByLabel("配对码").fill(await server.pair());
      await guard.getByText("连接主机", { exact: true }).click();
      const button = guard.getByRole("button", {
        name: "确认接收方",
        exact: true,
      });
      await button.waitFor();
      await guard.getByLabel("任务内容").fill("不自动发送");
      assert.ok(
        await guard
          .getByRole("button", { name: "发送任务", exact: true })
          .isDisabled(),
      );
      assert.ok(await button.isDisabled());
      await guard.getByLabel("已核对本对话接收方和后续发送范围").check();
      await button.click();
      await guard.getByText("当前对话已确认接收方。").waitFor();
      assert.equal(
        await guard.getByLabel("任务内容").inputValue(),
        "不自动发送",
      );
      assert.equal((await c.thread()).runs.length, 1);
      assert.equal(inputs.length, 1);
    } finally {
      await browser.close();
    }
  } else await c.confirm();
  await c.run("接着聊");
  const second = await c.until(done);
  assert.equal(second.phase, "completed", JSON.stringify(second));
  assert.equal(second.output, "你好，第2轮");
  const usage = (await c.get("tasks?usage=true")).threads[0].runs.at(-1).usage;
  assert.equal(usage?.last, "123", JSON.stringify(usage));
  assert.equal(usage.input, "100");
  assert.equal(usage.output, "23");
  assert.equal(second.nativeThread, first.nativeThread);
  assert.notEqual(second.nativeTurn, first.nativeTurn);
  assert.equal(inputs.length, 2);
  assert.match(inputs[1], /第一条中文消息/);
  assert.match(inputs[1], /接着聊/);
  let page;
  if (process.env.LUMO_CODEX_BROWSER) {
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    page = await browser.newPage({ viewport: { width: 360, height: 780 } });
    page.setDefaultTimeout(7000);
    await page.goto(server.base);
    await page.getByLabel("配对码").fill(await server.pair());
    await page.getByText("连接主机", { exact: true }).click();
    await page.getByText("你好，第2轮", { exact: true }).waitFor();
    const row = page.locator("#run-" + second.id);
    await row.getByText(/Codex 用量/).click();
    await row.getByText(/输入 100 · 输出 23 · 合计 123 Token/).waitFor();
    await row.getByText(/账号额度未知/).waitFor();
    assert.equal(
      await page
        .getByLabel("新对话权限")
        .locator("option:checked")
        .textContent(),
      "完全访问",
    );
    await page.getByText("当前对话 · " + model + " · 监督").waitFor();
  }
  if (page) await page.getByLabel("任务内容").fill("保留的独立输入");
  await c.run("测试审批");
  const request = async (previous) => {
    const run = await c.until(
      (r) => done(r) || r.requests.some((q) => q.key !== previous),
    );
    if (!run.requests.length)
      t.diagnostic(
        JSON.stringify(JSON.parse(inputs.at(-1)).input.slice(-2)).slice(0, 700),
      );
    assert.equal(run.phase, "running", JSON.stringify(run));
    return {
      runId: run.id,
      target: run.target,
      key: run.requests[0].key,
      threadId: (await c.thread()).id,
    };
  };
  const approval = await request();
  if (page) {
    await page.getByText("加入队列", { exact: true }).waitFor();
    await page.getByText(/任务提醒 · 待处理 1/).click();
    await page.getByRole("button", { name: /待审批 · 对话/ }).click();
    assert.equal(
      await page.evaluate(() => document.activeElement.id),
      "run-" + approval.runId,
    );
    assert.equal((await c.thread()).runs.at(-1).requests[0].key, approval.key);
    assert.equal(
      await page.getByText("追加到当前轮", { exact: true }).count(),
      0,
    );
  }
  if (process.env.LUMO_CHECK_IDLE) {
    await delay(42000);
    assert.equal((await c.thread()).runs.at(-1).requests[0]?.key, approval.key);
  }
  if (page) await page.getByRole("button", { name: "允许一次" }).click();
  else await c.send({ ...approval, kind: "approve", allow: true });
  const question = await request(approval.key);
  if (page) {
    await page.getByRole("button", { name: /待回答 · 对话/ }).waitFor();
    assert.equal(
      await page.getByRole("button", { name: /待审批 · 对话/ }).count(),
      0,
    );
    const input = page.getByLabel("选择颜色");
    await input.waitFor();
    if ((await input.evaluate((el) => el.tagName)) === "SELECT")
      await input.selectOption({ label: "蓝色" });
    else await input.fill("蓝色");
    await page.getByText("提交回答").click();
  } else await c.send({ ...question, kind: "answer", answers: ["蓝色"] });
  const result = await c.until(done);
  assert.equal(result.phase, "completed");
  assert.match(inputs[4], /蓝色/);
  const decisions = (await c.get("tasks?decisions=true")).threads[0].runs.at(
    -1,
  ).decisions;
  assert.deepEqual(
    decisions.map((d) => [d.key, d.decision]),
    [
      [approval.key, "allowed"],
      [question.key, "answered"],
    ],
  );
  assert.ok(
    decisions.every((d) => ["resolved", "unconfirmed"].includes(d.delivery)),
  );
  t.diagnostic(decisions.map((d) => d.delivery).join(","));
  if (page) {
    const panel = page.getByRole("region", { name: "审批与回答记录" });
    await panel.getByText(/已允许一次/).waitFor();
    await panel.getByText(/已回答/).waitFor();
  }
  assert.match(result.tools.join(" "), /local-test/);
  const evidence = (await c.get("tasks?commands=true")).threads[0].runs.at(
    -1,
  ).commands;
  assert.equal(evidence.length, 1);
  assert.equal(evidence[0].exitCode, "0");
  assert.match(evidence[0].command, /test -s local-test.txt/);
  assert.equal(evidence[0].cwd, join(db, "scratch-" + approval.threadId));
  if (page) {
    await page.getByText(/命令 · 已结束 · 退出码 0/).waitFor();
    await page
      .getByText(/本轮暂无命令执行记录/)
      .first()
      .waitFor();
  }
  assert.equal(
    await readFile(
      join(db, "scratch-" + approval.threadId, "local-test.txt"),
      "utf8",
    ),
    "lumo-test",
  );
  if (page) {
    await page.getByText("你好，第5轮", { exact: true }).waitFor();
    assert.equal(
      await page.evaluate(
        () => document.documentElement.scrollWidth - innerWidth,
      ),
      0,
    );
  }
  await c.run("请停止");
  const active = await c.until(
    (r) => r.phase === "running" && inputs.length === 6,
  );
  if (page) {
    await page.getByText("追加到当前轮", { exact: true }).waitFor();
    const primary = page
      .locator("form")
      .filter({ has: page.getByLabel("任务内容") })
      .locator("button:not([type])");
    assert.equal((await primary.innerText()).trim(), "加入队列");
    await page.getByLabel("任务内容").fill("");
    await page.getByLabel("任务内容").fill("新追问");
    assert.equal((await primary.innerText()).trim(), "追加到当前轮");
    const defaults = page.getByText("Codex 实例与项目默认设置", {
      exact: true,
    });
    await defaults.click();
    const queue = page.getByLabel("运行中追问默认排队");
    const save = page.getByRole("button", {
      name: "保存默认设置",
      exact: true,
    });
    await queue.check();
    await save.click();
    await page.getByText("已保存默认设置 v1", { exact: true }).waitFor();
    assert.equal((await primary.innerText()).trim(), "追加到当前轮");
    await page.getByLabel("任务内容").fill("");
    await page.getByLabel("任务内容").fill("使用新偏好");
    assert.equal((await primary.innerText()).trim(), "加入队列");
    await queue.uncheck();
    await save.click();
    await page.getByText("已保存默认设置 v2", { exact: true }).waitFor();
    assert.equal((await primary.innerText()).trim(), "加入队列");
    assert.equal((await c.thread()).runs.at(-1).id, active.id);
  }
  const thread = await c.thread();
  await c.send({
    kind: "stop",
    threadId: thread.id,
    version: thread.version,
    boundary: thread.boundary,
    runId: active.id,
    target: active.target,
  });
  assert.equal((await c.until(done)).phase, "stopped");
  await c.send({
    kind: "createCodex",
    model,
    project: null,
    supervised: false,
  });
  await c.confirm();
  await c.run("验证完全访问会话");
  const full = await c.until(done);
  assert.equal(full.phase, "completed", JSON.stringify(full));
  assert.notEqual(full.nativeThread, first.nativeThread);
  assert.equal(JSON.parse(inputs[6]).model, model);
  const project = await repo(home, "项目 源");
  assert.equal((await (await connect(server)).add(project)).status, 200);
  if (page) {
    await page.reload();
    const permissions = page.getByLabel("新对话权限");
    const projectChoice = page.getByLabel("新对话目录");
    const panel = page.getByText("Codex 实例与项目默认设置", { exact: true });
    await panel.click();
    await permissions.selectOption({ label: "监督" });
    await page.getByLabel("新对话模型").selectOption({ label: model });
    await page.getByLabel("运行中追问默认排队").check();
    const trace = [];
    page.on("request", (r) => {
      if (r.url().includes("/api/v1/defaults"))
        trace.push(["request", r.method(), new URL(r.url()).pathname]);
    });
    page.on("response", (r) => {
      if (r.url().includes("/api/v1/defaults"))
        trace.push(["response", r.status()]);
    });
    page.on("requestfailed", (r) => {
      if (r.url().includes("/api/v1/defaults"))
        trace.push(["failed", r.failure()?.errorText]);
    });
    await page.route(
      "**/api/v1/defaults",
      async (route) => {
        assert.equal(route.request().method(), "POST");
        const response = await route.fetch();
        assert.equal(response.status(), 200);
        await route.abort();
      },
      { times: 1 },
    );
    const saved = page.getByText("已保存默认设置 v3", { exact: true });
    const save = page.getByRole("button", {
      name: "保存默认设置",
      exact: true,
    });
    await save.click();
    try {
      await saved.waitFor();
    } catch (e) {
      t.diagnostic(
        JSON.stringify({
          trace,
          notice: await panel
            .locator("..")
            .getByRole("status")
            .allTextContents(),
          disabled: await save.isDisabled(),
        }),
      );
      throw e;
    }
    await projectChoice.selectOption(project);
    assert.equal(await permissions.inputValue(), "true");
    await permissions.selectOption({ label: "完全访问" });
    await page.getByLabel("运行中追问默认排队").uncheck();
    await save.click();
    await page.getByText("已保存默认设置 v1", { exact: true }).waitFor();
    await page.reload();
    await page.locator('select[aria-label="新对话权限"]:enabled').waitFor();
    assert.equal(await permissions.inputValue(), "true");
    await panel.click();
    assert.ok(await page.getByLabel("运行中追问默认排队").isChecked());
    await projectChoice.selectOption(project);
    assert.equal(await permissions.inputValue(), "false");
    assert.ok(!(await page.getByLabel("运行中追问默认排队").isChecked()));
    assert.equal((await c.thread()).supervised, false);
  }
  await c.send({ kind: "createCodex", model, project, supervised: true });
  await c.confirm();
  const workspace = (await c.thread()).workspace;
  assert.notEqual(workspace, project);
  await assert.rejects(access(workspace), { code: "ENOENT" });
  const gitThread = await c.thread();
  const paired = await login(server);
  const { serverId, epoch, bootId } = paired.hello;
  const filePage = async (path, version) => {
    const res = await post(
      paired.url + "files",
      {
        serverId,
        epoch,
        bootId,
        threadId: gitThread.id,
        original: true,
        repository: project,
        path,
        offset: "0",
        version,
      },
      paired.headers,
    );
    assert.equal(res.status, 200);
    return res.json();
  };
  const path = "README.md";
  const { version } = (await filePage("", null)).entries.find(
    (e) => e.name === path,
  );
  const { digest } = await filePage(path, version);
  await c.send({
    kind: "send",
    threadId: gitThread.id,
    version: gitThread.version,
    boundary: gitThread.boundary,
    prompt: "测试文件修改审批",
    files: [{ repository: project, original: true, path, version, digest }],
  });
  const patch = await request();
  assert.match(inputs[7], /项目文件引用/);
  assert.match(inputs[7], /README[.]md/);
  assert.ok(!inputs[7].includes(project));
  const pending = (await c.thread()).runs.at(-1).requests[0];
  assert.match(pending.detail, /reviewed.txt/);
  await c.send({ ...patch, kind: "approve", allow: true });
  assert.equal((await c.until(done)).phase, "completed");
  assert.equal(
    (await readFile(join(workspace, "reviewed.txt"), "utf8")).trim(),
    "已批准",
  );

  await assert.rejects(access(join(project, "reviewed.txt")), {
    code: "ENOENT",
  });
  assert.equal(await git(project, "status", "--porcelain"), "");
  assert.match(await git(workspace, "status", "--porcelain"), /reviewed.txt/);
  await git(workspace, "add", "reviewed.txt");
  const changes = async (selection = null) => {
    const res = await post(
      paired.url + "changes",
      {
        serverId,
        epoch,
        bootId,
        threadId: gitThread.id,
        repository: project,
        selection,
      },
      paired.headers,
    );
    assert.equal(res.status, 200);
    return res.json();
  };
  const list = await changes(),
    entry = list.entries.find((e) => e.path === "reviewed.txt");
  const diff = await changes({ key: entry.key, version: list.version });
  assert.deepEqual(
    diff.lines.map((b) => [b.old, b.start, b.end]),
    [[false, "1", "1"]],
  );
  const state = await c.thread();
  await c.send({
    kind: "send",
    threadId: state.id,
    version: state.version,
    boundary: state.boundary,
    prompt: "准备追加",
    files: [
      {
        repository: project,
        original: false,
        path: entry.path,
        version: list.version,
        digest: diff.digest,
        diff: {
          head: list.head,
          previous: null,
          staged: true,
          key: entry.key,
          old: false,
          start: "1",
          end: "1",
        },
      },
    ],
  });
  const original = await c.until(
    (r) => done(r) || (r.phase === "running" && inputs.length === 10),
  );
  assert.equal(original.phase, "running", JSON.stringify(original));
  assert.ok(inputs[9].includes(diff.digest));
  assert.match(inputs[9], /HEAD -> index/);
  assert.ok(!inputs[9].includes(project));
  const control = async (operation) => {
    const { id: threadId, boundary } = await c.thread();
    return c.send({ kind: "control", threadId, boundary, operation });
  };
  await control({
    kind: "steer",
    runId: original.id,
    target: original.target,
    prompt: "仅补充这一条",
  });
  const confirmed = await c.until(
    (r) =>
      done(r) || (r.steers[0]?.status === "Accepted" && inputs.length >= 11),
  );
  assert.equal(
    confirmed.steers[0]?.status,
    "Accepted",
    JSON.stringify(confirmed),
  );
  assert.equal(confirmed.nativeTurn, original.nativeTurn);
  await control({ kind: "enqueue", prompt: "保留在队列" });
  const activeView = await c.thread();
  assert.match(inputs[10], /仅补充这一条/);
  await control({
    kind: "stopAndSend",
    run: {
      runId: original.id,
      target: original.target,
      version: activeView.version,
    },
    prompt: "组成新一轮",
  });
  const replacement = await c.until(
    (r) => done(r) && (r.id !== original.id || r.phase !== "stopped"),
  );
  assert.equal(replacement.phase, "completed", JSON.stringify(replacement));
  assert.equal(replacement.prompt, "组成新一轮");
  assert.equal(replacement.nativeThread, original.nativeThread);
  assert.notEqual(replacement.nativeTurn, original.nativeTurn);
  const final = await c.thread();
  assert.ok(final.queue.paused);
  assert.deepEqual(
    final.queue.items.map((i) => i.prompt),
    ["保留在队列"],
  );
  assert.equal(final.queue.pending, null);
  const manual = await control({ kind: "compact", version: final.version });
  const compressed = await c.until((r) => r.id === manual.runId && done(r));
  assert.equal(compressed.phase, "completed", JSON.stringify(compressed));
  assert.equal(compressed.nativeThread, replacement.nativeThread);
  const context = (await c.get("tasks?context=true")).threads[0].runs.at(
    -1,
  ).context;
  assert.equal(context.manual, true);
  assert.equal(context.events.at(-1)?.state, "completed");
  await c.run("压缩后继续");
  const continued = await c.until(done);
  assert.equal(continued.phase, "completed", JSON.stringify(continued));
  assert.equal(continued.nativeThread, compressed.nativeThread);
  assert.ok((await (await connect(server)).add(importedDir, "1")).ok);
  const historyPage = await c.get(
    "native-history?" +
      new URLSearchParams({ instance: "codex", project: importedDir }),
  );
  const scannedEntry = historyPage.items.find(
    (x) => x.session === first.nativeThread,
  );
  assert.ok(scannedEntry);
  assert.equal(scannedEntry.threadId, approval.threadId);
  assert.deepEqual(
    scannedEntry.messages.slice(0, 2).map((m) => m.text),
    ["第一条中文消息", "你好，第1轮"],
  );
  assert.doesNotMatch(
    JSON.stringify(scannedEntry),
    /附件原文已送达|base64|AGENTS.md/,
  );
  assert.ok((await c.thread()).queue.paused);
});

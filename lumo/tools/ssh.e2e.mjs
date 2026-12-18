import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:net";
import { createInterface } from "node:readline";
import { chromium } from "playwright";
import { fixture } from "./fixture.mjs";
import { connect, until } from "./tasks-client.mjs";

// The server is independent of both the SSH service and the forwarding process.
test(
  "disconnecting OpenSSH after a browser submit leaves one completed run",
  { timeout: 25000 },
  async (t) => {
    const { start, home } = await fixture(t, [
      "--demo-agent",
      "--disable-codex",
    ]);
    const server = await start();
    const observer = await connect(server);
    const sshd = spawn(
      process.env.LUMO_TEST_PYTHON || "python3",
      ["tools/fixtures/ssh.py", String(server.port)],
      {
        env: { ...process.env, TMPDIR: home },
        stdio: ["pipe", "pipe", "inherit"],
      },
    );
    const closed = once(sshd, "exit");
    t.after(async () => {
      sshd.stdin.end();
      await closed;
    });
    const line = (
      await createInterface({ input: sshd.stdout })
        [Symbol.asyncIterator]()
        .next()
    ).value;
    assert.ok(line, "start the Python fixture with asyncssh installed");
    const split = line.indexOf(" "),
      port = line.slice(0, split),
      dir = line.slice(split + 1);
    const listener = createServer().listen(0, "127.0.0.1");
    await once(listener, "listening");
    const browserPort = listener.address().port;
    await new Promise((resolve) => listener.close(resolve));
    const base = "http://127.0.0.1:" + browserPort + "/";
    const tunnel = async () => {
      const proc = spawn(
        "ssh",
        [
          "-F",
          "/dev/null",
          "-N",
          "-o",
          "BatchMode=yes",
          "-o",
          "IdentitiesOnly=yes",
          "-o",
          "IdentityAgent=none",
          "-o",
          "ExitOnForwardFailure=yes",
          "-o",
          "StrictHostKeyChecking=yes",
          "-o",
          'UserKnownHostsFile="' + dir + '/hosts"',
          "-o",
          "GlobalKnownHostsFile=/dev/null",
          "-i",
          dir + "/id",
          "-p",
          port,
          "-L",
          "127.0.0.1:" + browserPort + ":127.0.0.1:" + server.port,
          "fixture@127.0.0.1",
        ],
        { stdio: ["ignore", "ignore", "inherit"] },
      );
      const exit = once(proc, "exit");
      const stop = async () => {
        if (proc.exitCode === null && !proc.signalCode) proc.kill("SIGTERM");
        await exit;
      };
      t.after(stop);
      await until(async () => {
        assert.equal(proc.exitCode, null);
        try {
          const res = await fetch(base, { signal: AbortSignal.timeout(500) });
          await res.body?.cancel();
          return true;
        } catch {
          return false;
        }
      });
      return stop;
    };
    const code = await server.pair(browserPort);
    const disconnect = await tunnel();
    const browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_PATH,
    });
    t.after(() => browser.close());
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto(base);
    await page.getByLabel("配对码").fill(code);
    await page.getByText("连接主机", { exact: true }).click();
    await page.getByText("新建对话").click();
    await page.getByLabel("任务内容").fill("断线后完成");
    await page.getByText("发送任务").click();
    await page.getByText("运行中", { exact: true }).waitFor();
    await disconnect();
    await page.getByText("正在连接…").waitFor();
    const phase = async () => (await observer.thread()).runs[0].phase;
    assert.equal(await phase(), "running");
    await until(async () => (await phase()) === "completed");
    await tunnel();
    await page.getByText("模拟回复 · 断线后完成", { exact: true }).waitFor();
    assert.equal((await observer.thread()).runs.length, 1);
    assert.equal(await page.locator("article").count(), 1);
  },
);

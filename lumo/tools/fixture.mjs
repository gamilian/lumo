import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, realpath } from "node:fs/promises";
import { createInterface } from "node:readline";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";
const binary = resolve(
  process.env.LUMO_TEST_BINARY || "target/release/lumo-server",
);
async function fixture(t, args = [], hooks = false) {
  const home = await realpath(await mkdtemp(join(tmpdir(), "lumo-test-")));
  const db = join(home, "private");
  const opts = { cwd: home, env: { HOME: home, PATH: join(home, "bin") } };
  if (hooks) opts.env.LUMO_TEST_STEPS = home;
  const children = new Set();
  async function stop(p) {
    if (p.exitCode === null && !p.signalCode) {
      const exit = once(p, "exit");
      p.kill("SIGKILL");
      await exit;
    }
    children.delete(p);
  }
  t.after(async () => {
    for (const p of children) await stop(p);
    await rm(home, { recursive: true, force: true });
  });
  async function start(program = binary) {
    const p = spawn(program, ["--data-dir", db, "--port", "0", ...args], {
      ...opts,
      stdio: ["pipe", "pipe", "inherit"],
    });
    children.add(p);
    const lines = createInterface({ input: p.stdout })[Symbol.asyncIterator]();
    const base = (await lines.next()).value.split(" ")[1];
    await lines.next();
    const port = Number(new URL(base).port);
    async function pair(browserPort = port) {
      p.stdin.write("pair " + browserPort + "\n");
      const line = (await lines.next()).value;
      return line.split(" ").at(-1);
    }
    async function terminal(command) {
      p.stdin.write(command + "\n");
      return (await lines.next()).value;
    }
    return { p, base, port, pair, terminal, stop: () => stop(p) };
  }
  return { home, db, opts, start };
}
const post = (url, body, headers = {}) =>
  fetch(url, {
    method: "POST",
    body: JSON.stringify(body),
    headers: { "Content-Type": "application/json", ...headers },
  });
async function login(server) {
  const url = server.base + "api/v1/";
  const origin = new URL(url).origin,
    code = await server.pair();
  const result = await post(url + "pair", { code }, { origin });
  assert.equal(result.status, 200);
  const value = result.headers.get("set-cookie");
  assert.match(value, /HttpOnly; SameSite=Strict/);
  const cookie = value.split(";")[0];
  const hello = await (
    await fetch(url + "hello", { headers: { cookie } })
  ).json();
  return {
    hello,
    url,
    code,
    origin,
    cookie,
    headers: { cookie, origin, "x-lumo-csrf": hello.csrf },
  };
}

export { binary, fixture, post, login };

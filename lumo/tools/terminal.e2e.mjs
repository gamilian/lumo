import { test } from "node:test";
import assert from "node:assert/strict";
import { fixture, login, post } from "./fixture.mjs";
import { connect, until } from "./tasks-client.mjs";
import { repo } from "./git-fixture.mjs";
import { once } from "node:events";
async function setup(t, git = false) {
  const x = await fixture(t, ["--demo-agent", "--disable-codex", "--terminal"]);
  x.opts.env.PATH = "/usr/bin:/bin";
  const s = await x.start(),
    c = await connect(s);
  const project = git ? await repo(x.home, "project") : null;
  if (project) await c.add(project);
  const { threadId } = await c.create(project);
  const {
    url,
    headers,
    hello: { serverId, epoch, bootId, capabilities },
  } = await login(s);
  assert.ok(capabilities.includes("terminal"));
  const view = await c.thread();
  const req = {
    serverId,
    epoch,
    bootId,
    threadId,
    requestId: crypto.randomUUID(),
    repository: project,
    path: view.workspace,
  };
  const open = async (body = req, status = 200) => {
    const res = await post(url + "terminals", body, headers);
    const value = await res.json();
    assert.equal(res.status, status, JSON.stringify(value));
    return value;
  };
  const latest = async () =>
    (
      await (
        await fetch(
          url +
            "terminals?" +
            new URLSearchParams({ serverId, epoch, threadId }),
          { headers },
        )
      ).json()
    ).record;
  return { x, s, c, req, open, latest, url, headers };
}
test("terminal: creation reserves a single handle, repeated end is safe, old id cannot relaunch", async (t) => {
  const { req, open, latest, url, headers } = await setup(t);
  await open({ ...req, path: "/" }, 409);
  const a = await open();
  assert.equal(a.id, req.requestId);
  assert.equal(a.state, "live");
  assert.deepEqual(await open(), a);
  await open({ ...req, requestId: crypto.randomUUID() }, 409);
  for (let i = 0; i < 2; i++)
    assert.equal((await post(url + "terminals/end", req, headers)).status, 200);
  await until(async () => (await latest()).state === "ended");
  assert.equal((await open()).state, "ended");
});
test("terminal: git cannot fall back to original before checkout", async (t) => {
  const { req, open, latest } = await setup(t, true);
  await open({ ...req, path: req.repository }, 409);
  assert.equal(await latest(), null);
});
test("terminal: graceful shutdown reaps the active shell and releases its directory", async (t) => {
  const { s, x, req, open } = await setup(t);
  await open();
  const exit = once(s.p, "exit");
  s.p.kill("SIGTERM");
  assert.equal((await exit)[0], 0);
  const { url, headers, hello } = await login(await x.start());
  const { serverId, epoch, threadId } = req;
  const latest = await (
    await fetch(
      url + "terminals?" + new URLSearchParams({ serverId, epoch, threadId }),
      { headers },
    )
  ).json();
  assert.equal(latest.record.state, "ended");
  const fresh = {
    ...req,
    bootId: hello.bootId,
    requestId: crypto.randomUUID(),
  };
  assert.equal((await post(url + "terminals", fresh, headers)).status, 200);
  assert.equal((await post(url + "terminals/end", fresh, headers)).status, 200);
});
test("terminal: a killed server keeps the old handle unknown", async (t) => {
  const { s, x, req, open } = await setup(t);
  await open();
  await s.stop();
  const next = await x.start();
  const { headers, url, hello } = await login(next);
  const { serverId, epoch, threadId } = req;
  const v = await (
    await fetch(
      url + "terminals?" + new URLSearchParams({ threadId, serverId, epoch }),
      { headers },
    )
  ).json();
  assert.equal(v.record.state, "unknown");
  assert.equal((await post(url + "terminals", req, headers)).status, 409);
  assert.equal(
    (
      await post(
        url + "terminals",
        { ...req, requestId: crypto.randomUUID(), bootId: hello.bootId },
        headers,
      )
    ).status,
    409,
  );
  const exit = once(next.p, "exit");
  next.p.kill("SIGTERM");
  assert.equal((await exit)[0], 0);
});

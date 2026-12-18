// Real ACP, fresh profile, no prompts or user credentials.
import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { realpath, readdir } from "node:fs/promises";
import { setup } from "./agent-fixture.mjs";
import { login, post } from "./fixture.mjs";
import { connect } from "./tasks-client.mjs";
test("DSH: ACP discovery keeps the temporary session out of the instance history", async (t) => {
  const fx = await setup(t),
    p = fx.entries.find((x) => x.driver === "dsh");
  p.executable = await realpath(process.env.LUMO_DSH_BINARY);
  p.args = ["--profile", "acp"];
  const current = JSON.stringify(["deepseek-official", "deepseek-v4-flash"]);
  p.models = [current, "not-installed"];
  await fx.save();
  fx.opts.env.PATH = process.env.PATH;
  const server = await fx.start();
  const { url, hello, headers } = await login(server),
    { serverId, epoch, bootId } = hello;
  const res = await post(
    url + "agent-models",
    { serverId, epoch, bootId, instance: "dsh" },
    headers,
  );
  const result = await res.json();
  assert.equal(res.status, 200, JSON.stringify(result));
  assert.deepEqual(
    result.models.map((x) => x.id),
    [current],
  );
  assert.ok(result.models[0].thinking.includes("high"));
  assert.equal(result.models[0].name, "deepseek-v4-flash");
  const paths = await readdir(p.home, { recursive: true });
  assert.ok(
    !paths.some((path) =>
      /session\.v\d|session\.lock|session_projcache/.test(path),
    ),
  );
  assert.deepEqual((await (await connect(server)).board()).threads, []);
});

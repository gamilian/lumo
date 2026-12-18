import assert from "node:assert/strict";
import { setTimeout as wait } from "node:timers/promises";
import { post, login } from "./fixture.mjs";
const id = () => crypto.randomUUID();
async function until(check) {
  const end = Date.now() + 7000;
  while (Date.now() < end) {
    const result = await check();
    if (result) return result;
    await wait(10);
  }
  throw Error("timeout: " + check);
}
async function connect(server) {
  const {
    url,
    headers,
    hello: { serverId, epoch, bootId },
  } = await login(server);
  const read = async (path) => {
    const res = await fetch(url + path, { headers });
    assert.equal(res.status, 200);
    return res.json();
  };
  const command = (action) => ({
    serverId,
    epoch,
    bootId,
    requestId: id(),
    action,
  });
  const issue = async (cmd, status = 200) => {
    const res = await post(url + "tasks", cmd, headers);
    const body = await res.json();
    assert.ok([status].flat().includes(res.status), JSON.stringify(body));
    return body;
  };
  const thread = async () => (await read("tasks")).threads[0];
  return {
    command,
    issue,
    read,
    async confirmRecipient() {
      const { id: threadId, boundary, version, queue } = await thread();
      const { fingerprint, boot } = await read("recipient");
      return issue(
        command({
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
        }),
      );
    },
    thread,
    board: () => read("tasks"),
    create: (project = null, status = 200) =>
      issue(command({ kind: "create", project }), status),
    add: (path, expectedVersion = "0") =>
      post(
        url + "commands",
        { serverId, epoch, requestId: id(), expectedVersion, path },
        headers,
      ),
    receipt: (request) =>
      read("tasks/" + request + "?" + new URLSearchParams({ serverId, epoch })),
  };
}
function send(t, prompt = "你好") {
  return {
    kind: "send",
    threadId: t.id,
    version: t.version,
    boundary: t.boundary,
    prompt,
  };
}
function stop(t) {
  const run = t.runs.at(-1);
  return {
    kind: "stop",
    threadId: t.id,
    version: t.version,
    boundary: t.boundary,
    runId: run.id,
    target: run.target,
  };
}
export { id, until, connect, send, stop };

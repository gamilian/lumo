import { expect, it, vi } from "vitest";
import { client } from "./index";
const host = {
  protocol: 1,
  serverId: "server",
  bootId: "boot",
  epoch: "one",
  csrf: "secret",
  capabilities: ["projects.add"],
};
it("desktop pins host, epoch, boot, agent and terminal on every connection", async () => {
  const target = { ...host, mode: "demo", terminal: false };
  const hello = { ...host, capabilities: ["projects.add", "tasks.demo"] };
  const connect = (extra: Partial<typeof hello>) =>
    client(
      async () => Response.json({ ...hello, ...extra }),
      undefined,
      target,
    ).connect();
  await expect(connect({})).resolves.toEqual(hello);
  for (const change of [
    { serverId: "other" },
    { bootId: "later" },
    { epoch: "two" },
    { capabilities: ["projects.add", "tasks.codex"] },
    { capabilities: [...hello.capabilities, "terminal"] },
  ])
    await expect(connect(change)).rejects.toMatchObject({ code: "protocol" });
});
it("desktop checks multi-instance mode with and without Codex", async () => {
  for (const capabilities of [
    ["projects.add", "tasks.instances"],
    ["projects.add", "tasks.instances", "tasks.codex"],
  ]) {
    const hello = { ...host, capabilities };
    const connect = (mode: string) =>
      client(async () => Response.json(hello), undefined, {
        ...host,
        mode,
        terminal: false,
      }).connect();
    await expect(connect("instances")).resolves.toEqual(hello);
    await expect(connect("codex")).rejects.toMatchObject({ code: "protocol" });
  }
});
it("rejects incompatible payloads before displaying settings", async () => {
  const api = client(async () => Response.json({ protocol: 1 }));
  await expect(api.connect()).rejects.toMatchObject({ code: "protocol" });
  await expect(api.settings()).rejects.toMatchObject({ code: "protocol" });
});
it("checks the receipt in the original epoch after a lost response without repeating a write", async () => {
  let id = "";
  const send = vi.fn<typeof fetch>(async (input, init) => {
    if (init?.method === "POST") {
      id = JSON.parse(String(init.body)).requestId;
      throw new Error("offline");
    }
    expect(String(input)).toBe(
      "/api/v1/receipts/" + id + "?serverId=server&epoch=one",
    );
    return Response.json({ requestId: id, version: "1", path: "/test" });
  });
  const saved = await client(send).add(host, "0", "/test");
  expect(saved.requestId).toBe(id);
  expect(send).toHaveBeenCalledTimes(2);
});
it("never treats a missing receipt as permission to resubmit", async () => {
  const send = vi.fn<typeof fetch>(async () =>
    Response.json({ code: "missing", message: "missing" }, { status: 404 }),
  );
  await expect(client(send).add(host, "0", "/test")).rejects.toMatchObject({
    code: "unknown",
  });
  expect(send).toHaveBeenCalledTimes(2);
});
it("checks stage receipts against the reviewed layer and original request", async () => {
  const selection = {
    requestId: "id",
    threadId: "t",
    repository: "/repo",
    branch: "task",
    head: "1".repeat(40),
    version: "a".repeat(64),
    key: "2".repeat(64),
    unstage: true,
  };
  const receipt = {
    ...selection,
    path: "file",
    state: "applied",
    detail: "ok",
  };
  const api = client(async () => Response.json(receipt));
  await expect(api.stage(host, selection)).resolves.toEqual(receipt);
  await expect(
    api.stage(host, { ...selection, unstage: false }),
  ).rejects.toMatchObject({ code: "protocol" });
  await expect(
    api.readStage(host, "t", "/repo", "other"),
  ).rejects.toMatchObject({ code: "protocol" });
  await expect(api.readStage(host, "t", "/other", "id")).rejects.toMatchObject({
    code: "protocol",
  });
});
it("only accepts a complete commit result from the reviewed repository and thread", async () => {
  const plan = {
    threadId: "t",
    repository: "/repo",
    branch: "lumo/task",
    version: "a".repeat(64),
    tree: "b".repeat(40),
    parent: "c".repeat(40),
    message: "reviewed",
    sign: false,
    confirmation: "d".repeat(64),
  };
  const oid = "e".repeat(40);
  const record = {
    requestId: "id",
    plan,
    oid,
    candidate: oid,
    state: "committed",
    detail: "ok",
  };
  for (const wrong of [
    { requestId: "another" },
    { plan: { ...plan, threadId: "peer" } },
    { plan: { ...plan, repository: "/another" } },
    { oid: null },
    { oid: plan.parent },
    { oid: "short", candidate: "short" },
    { state: "unknown" },
  ]) {
    const api = client(async () => Response.json({ ...record, ...wrong }));
    await expect(
      api.readCommit(host, "t", "/repo", "id"),
    ).rejects.toMatchObject({ code: "protocol" });
  }
  const mismatch = client(async () =>
    Response.json({ ...record, plan: { ...plan, tree: "f".repeat(40) } }),
  );
  await expect(mismatch.confirmCommit(host, plan, "id")).rejects.toMatchObject({
    code: "protocol",
  });
  const api = client(async () => Response.json(record));
  await expect(api.readCommit(host, "t", "/repo", "id")).resolves.toEqual(
    record,
  );
});

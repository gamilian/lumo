import { expect, it, vi } from "vitest";
import { client } from "./index";
import { assembler, mergeBoard, watchBoard } from "./watch";
const host = {
  protocol: 1,
  serverId: "s",
  epoch: "e",
  bootId: "b",
  csrf: "csrf",
  capabilities: ["tasks.demo"],
};
const board = {
  serverId: "s",
  epoch: "e",
  bootId: "b",
  cursor: "9007199254740993",
  threads: [],
};
it("preserves the file-specific rejection without looking up a missing receipt", async () => {
  const send = vi.fn<typeof fetch>(async () =>
    Response.json(
      { code: "attachment", message: "附件 a.png 已变化" },
      { status: 409 },
    ),
  );
  await expect(
    client(send).task(
      host,
      {
        kind: "send",
        threadId: "t",
        version: "1",
        boundary: "0",
        prompt: "说明",
      },
      "id",
    ),
  ).rejects.toMatchObject({ code: "attachment", message: "附件 a.png 已变化" });
  expect(send).toHaveBeenCalledOnce();
});
it("rejects a mismatched attachment receipt and changed preview bytes", async () => {
  const remote = { ...host, capabilities: ["attachments"] };
  const file = {
    attachment: { mime: "text/plain", size: "1" },
    path: "a.txt",
    version: "a".repeat(64),
    digest: "0".repeat(64),
    original: false,
  };
  const send = vi.fn<typeof fetch>(async (url) =>
    String(url).endsWith("preview")
      ? new Response("Z", {
          headers: { "content-length": "1", "content-type": "text/plain" },
        })
      : Response.json(file),
  );
  await expect(
    client(send).upload(remote, "t", new File(["X"], "a.txt")),
  ).rejects.toMatchObject({ code: "protocol" });
  await expect(
    client(send).previewAttachment(remote, "t", file),
  ).rejects.toMatchObject({ code: "protocol" });
  expect(send).toHaveBeenCalledTimes(2);
});
it("uses the route and lifecycle supplied by a non-browser host", async () => {
  const send = vi.fn<typeof fetch>(async () =>
    Response.json({ ...host, capabilities: ["projects.add"] }),
  );
  await client(send, "https://example.invalid/").connect();
  expect(send.mock.calls[0]?.[0]).toBe("https://example.invalid/api/v1/hello");
  const detached = vi.fn(),
    socket = vi.fn(() => {
      throw new Error("offline");
    });
  const close = watchBoard(host, async () => host, vi.fn(), vi.fn(), vi.fn(), {
    baseUrl: "https://example.invalid/",
    socket,
    onOffline: () => detached,
  });
  await Promise.resolve();
  close();
  expect(socket).toHaveBeenCalledWith(
    new URL("wss://example.invalid/api/v1/events"),
  );
  expect(detached).toHaveBeenCalledOnce();
});
it("closes only the requested id on a supporting host, never retries on a mismatched receipt", async () => {
  const send = vi.fn<typeof fetch>(async (url, opts) => {
    expect(url).toBe("/api/v1/requests/close");
    expect(JSON.parse(String(opts?.body))).toEqual({
      serverId: "s",
      epoch: "e",
      bootId: "b",
      requestId: "id",
    });
    return Response.json({ requestId: "other", closed: true });
  });
  await expect(client(send).closeRequest(host, "id")).rejects.toMatchObject({
    code: "protocol",
  });
  expect(send).not.toHaveBeenCalled();
  await expect(
    client(send).closeRequest(
      { ...host, capabilities: ["requests.close"] },
      "id",
    ),
  ).rejects.toMatchObject({ code: "protocol" });
  expect(send).toHaveBeenCalledTimes(1);
});
it("returns closed when the receipt proves a lost task was closed", async () => {
  const calls: string[] = [];
  const send = vi.fn<typeof fetch>(async (url, opts) => {
    calls.push(String(opts?.method));
    if (String(url).endsWith("/tasks")) throw Error("lost");
    if (String(url).endsWith("/tasks/id?serverId=s&epoch=e"))
      return Response.json(
        { code: "closed", message: "closed" },
        { status: 409 },
      );
    throw Error(String(url));
  });
  await expect(
    client(send).task(host, { kind: "create" }, "id"),
  ).rejects.toMatchObject({ code: "closed" });
  expect(calls).toEqual(["POST", "GET"]);
});
it("publishes complete snapshots only and rejects mixed or missing parts", () => {
  const assemble = assembler();
  const data = JSON.stringify(board);
  const first = {
    cursor: board.cursor,
    part: "0",
    last: false,
    data: data.slice(0, 20),
  };
  const last = {
    cursor: board.cursor,
    part: "1",
    last: true,
    data: data.slice(20),
  };
  expect(() => assemble(last)).toThrow();
  expect(assemble(first)).toBeUndefined();
  expect(() => assemble({ ...last, cursor: "5" })).toThrow();
  expect(assemble(last)).toEqual(board);
});
it("rejects long multi-byte input before sending or checking a receipt", async () => {
  const send = vi.fn<typeof fetch>();
  await expect(
    client(send).task(host, {
      kind: "send",
      threadId: "t",
      version: "1",
      boundary: "0",
      prompt: "你".repeat(3000),
    }),
  ).rejects.toMatchObject({ code: "invalid" });
  expect(send).not.toHaveBeenCalled();
});
it("merges complete revisions without losing integer precision or accepting a different boot", () => {
  for (const cursor of ["9007199254740992", board.cursor])
    expect(mergeBoard(host, board, { ...board, cursor })).toBe(board);
  const next = { ...board, cursor: "9007199254740994" };
  expect(mergeBoard(host, board, next)).toBe(next);
  for (const changed of [
    { serverId: "other" },
    { epoch: "other" },
    { bootId: "other" },
    { cursor: "-1" },
  ])
    expect(() => mergeBoard(host, board, { ...next, ...changed })).toThrow();
});
it("queries the original id once and leaves missing task receipts unresolved", async () => {
  const send = vi.fn<typeof fetch>(async (url, opts) => {
    if (opts?.method === "POST") throw Error("dropped");
    expect(url).toBe("/api/v1/tasks/id?serverId=s&epoch=e");
    return Response.json(
      { code: "missing", message: "missing" },
      { status: 404 },
    );
  });
  await expect(
    client(send).task(host, { kind: "create" }, "id"),
  ).rejects.toMatchObject({ code: "unknown" });
  expect(send.mock.calls.map(([, init]) => init?.method)).toEqual([
    "POST",
    "GET",
  ]);
});

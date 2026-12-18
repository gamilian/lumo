import {
  isBoard,
  isSnapshotPart,
  type SnapshotPart,
  type Board,
  type Hello,
  type Watch,
  type Ack,
} from "@lumo/contracts";
function matches(a: Watch, b: Watch) {
  return (
    a.serverId === b.serverId && a.epoch === b.epoch && a.bootId === b.bootId
  );
}
export function mergeBoard(
  host: Hello,
  previous: Board | undefined,
  next: Board,
) {
  if (!matches(host, next) || !/^([1-9]\d*|0)$/.test(next.cursor))
    throw new Error("主机或同步位置不匹配");
  if (
    previous &&
    matches(previous, next) &&
    BigInt(previous.cursor) >= BigInt(next.cursor)
  )
    return previous;
  return next;
}
// Receipts for intermediate parts only release the next frame. Publish a cursor
// once the final part has been validated and applied to the local view.
export function assembler() {
  let parts: string[] = [];
  let cursor: string | undefined;
  return (frame: SnapshotPart) => {
    if (
      frame.part !== String(parts.length) ||
      (cursor !== undefined && frame.cursor !== cursor)
    )
      throw new Error("快照片段不连续");
    cursor = frame.cursor;
    parts.push(frame.data);
    if (!frame.last) return;
    const next: unknown = JSON.parse(parts.join(""));
    if (!isBoard(next) || next.cursor !== cursor)
      throw new Error("快照版本不匹配");
    parts = [];
    cursor = undefined;
    return next;
  };
}
export function watchBoard(
  host: Hello,
  connect: () => Promise<Hello>,
  apply: (snapshot: Board) => void,
  offline: () => void,
  expired: () => void,
  transport: {
    baseUrl: string;
    socket: (url: URL) => WebSocket;
    onOffline?: (f: () => void) => () => void;
  },
) {
  let closed = false,
    socket: WebSocket | undefined,
    delay = 250,
    timer: ReturnType<typeof setTimeout> | undefined,
    board: Board | undefined;
  function retry() {
    if (closed) return;
    offline();
    timer = setTimeout(open, delay);
    delay = Math.min(5000, delay * 2);
  }
  async function open() {
    try {
      const hello = await connect();
      if (closed) return;
      if (!matches(hello, host) || hello.csrf !== host.csrf) {
        expired();
        return;
      }
      const url = new URL("/api/v1/events", transport.baseUrl);
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      if (hello.capabilities.includes("feishu.review"))
        url.searchParams.set("live", "true");
      if (hello.capabilities.includes("feishu.replay"))
        url.searchParams.set("replay", "true");
      if (hello.capabilities.includes("codex.usage"))
        url.searchParams.set("usage", "true");
      if (hello.capabilities.includes("git.cleanup"))
        url.searchParams.set("cleanup", "true");
      if (
        hello.capabilities.includes("tasks.instances") ||
        hello.capabilities.includes("thread.library")
      )
        url.searchParams.set("instances", "true");
      if (hello.capabilities.includes("tasks.goal"))
        url.searchParams.set("goal", "true");
      if (hello.capabilities.includes("tasks.context"))
        url.searchParams.set("context", "true");
      if (hello.capabilities.includes("thread.fork"))
        url.searchParams.set("forks", "true");
      if (hello.capabilities.includes("thread.rewind"))
        url.searchParams.set("rewind", "true");
      if (hello.capabilities.includes("tasks.handoff"))
        url.searchParams.set("handoff", "true");
      if (hello.capabilities.includes("thread.library"))
        url.searchParams.set("library", "true");
      if (hello.capabilities.includes("thread.settle"))
        url.searchParams.set("settlement", "true");
      if (hello.capabilities.includes("tasks.imports"))
        url.searchParams.set("imports", "true");
      if (hello.capabilities.includes("tasks.skills"))
        url.searchParams.set("skills", "true");
      if (hello.capabilities.includes("attachments"))
        url.searchParams.set("attachments", "true");
      if (hello.capabilities.includes("files.read"))
        url.searchParams.set("files", "true");
      if (hello.capabilities.includes("git.reference"))
        url.searchParams.set("diff", "true");
      if (hello.capabilities.includes("codex.recipient"))
        url.searchParams.set("recipient", "true");
      if (hello.capabilities.includes("decisions.evidence"))
        url.searchParams.set("decisions", "true");
      if (hello.capabilities.includes("commands.evidence"))
        url.searchParams.set("commands", "true");
      if (hello.capabilities.includes("git.rounds"))
        url.searchParams.set("rounds", "true");
      const ws = transport.socket(url);
      socket = ws;
      const assemble = assembler();
      let deadline = setTimeout(() => ws.close(), 10000);
      ws.onopen = () => {
        const { serverId, epoch, bootId } = hello;
        ws.send(JSON.stringify({ serverId, epoch, bootId } satisfies Watch));
      };
      ws.onmessage = ({ data }) => {
        if (closed || ws !== socket || ws.readyState !== ws.OPEN) return;
        try {
          const frame: unknown = JSON.parse(data);
          if (!isSnapshotPart(frame)) throw new Error("无效快照");
          const next = assemble(frame);
          clearTimeout(deadline);
          if (next) {
            const merged = mergeBoard(host, board, next);
            apply(merged);
            board = merged;
            delay = 250;
          } else deadline = setTimeout(() => ws.close(), 10000);
          ws.send(
            JSON.stringify({
              cursor: frame.cursor,
              part: frame.part,
            } satisfies Ack),
          );
        } catch {
          ws.close();
        }
      };
      ws.onclose = () => {
        clearTimeout(deadline);
        if (ws === socket) retry();
      };
    } catch (e) {
      if (closed) return;
      if (
        e instanceof Error &&
        "code" in e &&
        (e.code === "session" || e.code === "origin")
      ) {
        expired();
        return;
      }
      retry();
    }
  }
  function disconnect() {
    offline();
    socket?.close();
  }
  const unsubscribe = transport.onOffline?.(disconnect);
  void open();
  return () => {
    unsubscribe?.();
    closed = true;
    clearTimeout(timer);
    socket?.close();
  };
}

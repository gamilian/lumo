// Only the adapter's private channel accepts platform messages. Never use Web credentials.
import type { ReplayItem } from "@lumo/contracts";
export type IncomingText = Pick<
  ReplayItem,
  | "appId"
  | "tenant"
  | "actor"
  | "group"
  | "chat"
  | "topic"
  | "created"
  | "messageId"
  | "text"
>;
export type Source = { appId: string; tenant: string; bot: string };
export type Result = "stored" | "duplicate" | "ignored" | "conflict";
// The SDK may invoke handlers concurrently. Match results in wire order and
// backpressure the platform instead of retaining unbounded message bodies.
export function connectionChannel(write: (data: unknown) => void) {
  let seq = 0;
  const pending = new Map<number, (r: Result) => void>();
  return {
    receive(event: IncomingText | null) {
      if (pending.size >= 32) throw Error("busy");
      const id = seq++;
      return new Promise<Result>((resolve) => {
        pending.set(id, resolve);
        write({ kind: "message", seq: id, event });
      });
    },
    ack(line: string) {
      const { seq, result } = JSON.parse(line);
      const resolve = pending.get(seq);
      if (
        !resolve ||
        !["stored", "duplicate", "ignored", "conflict"].includes(result)
      )
        throw Error("unknown receipt");
      pending.delete(seq);
      resolve(result);
    },
  };
}
type Packet = { protocol: 1; previous: Result | "ready" } & (
  { end: true } | { end?: false; seq: number; source: Source; raw: string }
);
export async function replayChannel(
  lines: AsyncIterable<string>,
  send: (s: string) => void,
  invoke: (
    raw: string,
    source: Source,
    receive: (m: IncomingText | null) => Promise<Result>,
  ) => Promise<void>,
) {
  const input = lines[Symbol.asyncIterator]();
  async function read(): Promise<Packet> {
    const { done, value } = await input.next();
    if (done) throw Error("channel closed");
    const frame = JSON.parse(value);
    if (frame?.protocol !== 1) throw Error("protocol");
    return frame;
  }
  let packet = await read();
  if (packet.previous !== "ready") throw Error("handshake");
  for (let seq = 0; !packet.end; seq++) {
    const current = packet;
    if (current.seq !== seq) throw Error("sequence");
    let submitted = false;
    await invoke(current.raw, current.source, async (event) => {
      if (submitted) throw Error("duplicate submission");
      submitted = true;
      send(JSON.stringify({ seq, event }) + "\n");
      packet = await read();
      const result = packet.previous;
      if (
        result === "ready" ||
        !(event ? ["stored", "duplicate", "conflict"] : ["ignored"]).includes(
          result,
        )
      )
        throw Error("missing receipt");
      return result;
    });
    if (!submitted) throw Error("incomplete");
  }
}

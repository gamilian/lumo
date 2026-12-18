import type { AttachTerminal, Hello, TerminalView } from "@lumo/contracts";
// One stream belongs to one parser and one server-side terminal generation.
export function terminalStream(
  host: Hello,
  record: TerminalView,
  transport: {
    baseUrl: string;
    socket: (url: URL) => WebSocket;
    write: (bytes: Uint8Array, done: () => void) => void;
    resize: (rows: number, cols: number) => void;
    state: (
      value:
        | "connecting"
        | "live"
        | "offline"
        | "closed"
        | "busy"
        | "gap"
        | "overflow",
    ) => void;
  },
) {
  let current: WebSocket | undefined,
    sequence = 0,
    live = false,
    writing = false,
    queued: (() => void) | undefined;
  function disconnect() {
    queued = undefined;
    live = false;
    const old = current;
    current = undefined;
    old?.close();
  }
  function connect(takeover = false, reset = false) {
    disconnect();
    transport.state("connecting");
    if (writing) {
      queued = () => connect(takeover, reset);
      return;
    }
    const { serverId, epoch, bootId, csrf } = host;
    if (record.bootId !== bootId || record.state !== "live") {
      transport.state("closed");
      return;
    }
    const url = new URL("/api/v1/terminals/stream", transport.baseUrl);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const socket = transport.socket(url);
    current = socket;
    socket.binaryType = "arraybuffer";
    let started = false,
      replay = -1;
    function fail(reason: "closed" | "gap" | "busy" | "offline") {
      if (current !== socket) return;
      disconnect();
      transport.state(reason);
    }
    socket.onopen = () => {
      if (current === socket)
        socket.send(
          JSON.stringify({
            serverId,
            epoch,
            bootId,
            csrf,
            id: record.id,
            threadId: record.threadId,
            sequence: String(sequence),
            takeover,
            reset,
          } satisfies AttachTerminal),
        );
    };
    socket.onclose = () => fail("offline");
    socket.onerror = () => fail("offline");
    socket.onmessage = ({ data }: { data: unknown }) => {
      if (current !== socket) return;
      if (typeof data === "string") {
        if (data === "busy" || data === "gap" || data === "closed")
          return fail(data);
        if (data === "live" && started && sequence === replay && !writing) {
          live = true;
          transport.state("live");
          return;
        }
        const parts = data.split(" ");
        const [start, end, rows, cols] = parts.slice(1).map(Number);
        if (
          started ||
          parts.length !== 5 ||
          parts[0] !== "start" ||
          start === undefined ||
          end === undefined ||
          !rows ||
          !cols ||
          ![start, end, rows, cols].every(Number.isSafeInteger) ||
          (!reset && start !== sequence) ||
          end < start
        )
          return fail("offline");
        sequence = start;
        replay = end;
        started = true;
        if (reset) transport.resize(rows, cols);
        return;
      }
      if (!started || writing || !(data instanceof ArrayBuffer))
        return fail("offline");
      const frame = new Uint8Array(data);
      writing = true;
      function done() {
        const ack = sequence++;
        writing = false;
        if (current === socket && socket.readyState === 1)
          socket.send("ack " + ack);
        const next = queued;
        queued = undefined;
        next?.();
      }
      if (frame[0] === 0) transport.write(frame.subarray(1), done);
      else if (frame[0] === 1 && frame.length === 5) {
        const size = new DataView(data);
        transport.resize(size.getUint16(1), size.getUint16(3));
        done();
      } else {
        writing = false;
        fail("offline");
      }
    };
  }
  function input(bytes: Uint8Array) {
    if (!current || !live || current.readyState !== 1) return;
    if (bytes.length > 16383 || current.bufferedAmount > 65536) {
      disconnect();
      transport.state("overflow");
      return;
    }
    const frame = new Uint8Array(bytes.length + 1);
    frame.set(bytes, 1);
    current.send(frame);
  }
  function resize(rows: number, cols: number) {
    if (!current || !live || current.readyState !== 1) return;
    const frame = new DataView(new ArrayBuffer(5));
    frame.setUint8(0, 1);
    frame.setUint16(1, rows);
    frame.setUint16(3, cols);
    current.send(frame.buffer);
  }
  return { connect, disconnect, input, resize };
}

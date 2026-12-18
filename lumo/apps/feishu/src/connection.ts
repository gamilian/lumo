import { createInterface } from "node:readline";
import type { HttpInstance } from "@larksuiteoapi/node-sdk";
import { connectionChannel, type Source } from "@lumo/client-runtime/feishu";
import { clicks } from "./cards.ts";
import { socket } from "./socket.ts";

export type Credentials = { source: Source; secret: string };
type Delivery = ReturnType<typeof import("./reply.ts").replies>;
export function run(
  discover: (c: Credentials) => Promise<HttpInstance>,
  outbound?: (c: Credentials, write: (v: unknown) => void) => Delivery,
) {
  let delivery: Delivery | undefined;
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
  let client: ReturnType<typeof socket> | undefined;
  const write = (value: unknown) =>
    process.stdout.write(JSON.stringify(value) + "\n");
  const channel = connectionChannel(write);
  const cards = clicks(write);
  const drops: number[] = [];
  let stopped = false,
    initialized = false,
    ready = false;
  function stop() {
    stopped = true;
    client?.close();
    process.exit(0);
  }
  function fail(reason: string) {
    if (stopped) return;
    stopped = true;
    delivery?.online(false);
    write({ kind: "failed", reason });
    client?.close();
    setTimeout(stop, 100);
  }
  lines.once("close", stop);
  process.stdout.on("error", stop);
  const timer = setInterval(() => {
    if (!stopped) write({ kind: "heartbeat" });
  }, 3000);
  timer.unref();
  async function start(line: string) {
    const init = JSON.parse(line);
    if ((init.protocol === 3 || init.protocol === 4) && outbound)
      delivery = outbound(init, write);
    else if (init.protocol !== 2) throw Error("protocol");
    const { source, secret } = init as Credentials;
    const http = await discover({ source, secret });
    if (stopped) return;
    client = socket(
      source,
      http,
      secret,
      async (message) => {
        if (!ready || stopped) throw Error("offline");
        return channel.receive(
          message?.text.trim() === "/link" ? null : message,
        );
      },
      () => {
        if (!stopped) {
          ready = true;
          write({ kind: "ready" });
          delivery?.online(true);
        }
      },
      () => fail("network"),
      () => {
        if (stopped) return;
        ready = false;
        delivery?.online(false);
        // SDK reconnect counters reset on every successful handshake.
        const now = performance.now();
        while (drops.length && now - drops[0]! >= 60000) drops.shift();
        drops.push(now);
        if (drops.length >= 4) return fail("unstable");
        write({ kind: "reconnecting" });
      },
      init.protocol === 4
        ? async (click) => {
            if (!ready || stopped) throw Error("offline");
            return cards.handle(click);
          }
        : undefined,
    );
    await client.start();
  }
  lines.on("line", (line) => {
    if (!initialized) {
      initialized = true;
      void start(line).catch((e) =>
        fail(
          e?.message === "identity"
            ? "identity"
            : e?.message === "auth"
              ? "auth"
              : "network",
        ),
      );
      return;
    }
    try {
      const packet = JSON.parse(line);
      if (packet.kind === "clickAck") cards.ack(packet.seq, packet.result);
      else if (delivery && packet.kind)
        void delivery.handle(packet).catch(() => fail("protocol"));
      else channel.ack(line);
    } catch {
      fail("network");
    }
  });
}

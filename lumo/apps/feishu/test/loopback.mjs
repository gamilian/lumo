// Test-only SDK endpoint. No app secret and no external network requests.
import { createInterface } from "node:readline";
import { socket } from "../src/socket.ts";
import { replayChannel } from "@lumo/client-runtime/feishu";
const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
let client,
  slot,
  closed = false;
function stop() {
  closed = true;
  client?.close();
  slot?.reject(Error("closed"));
}
lines.once("close", () => {
  if (!slot?.sent) stop();
});
try {
  await replayChannel(
    lines,
    (line) => process.stdout.write(line),
    async (raw, source, receive) => {
      const { port } = JSON.parse(raw);
      if (!Number.isInteger(port) || port < 1024 || port > 65535 || closed)
        throw Error("port");
      const pending = Promise.withResolvers();
      slot = { ...pending, receive, sent: false };
      if (!client) {
        const http = {
          request: async () => ({
            code: 0,
            data: {
              URL:
                "ws://127.0.0.1:" + port + "/?x=1&service_id=1&device_id=local",
              ClientConfig: {
                PingInterval: 30,
                ReconnectCount: 2,
                ReconnectInterval: 1,
                ReconnectNonce: 0,
              },
            },
          }),
        };
        client = socket(
          source,
          http,
          "local-fixture-only",
          async (event) => {
            const current = slot;
            if (!current || current.sent) throw Error("busy");
            current.sent = true;
            try {
              const result = await current.receive(event);
              current.resolve();
              return result;
            } catch {
              current.reject(Error("not committed"));
              throw Error("not committed");
            }
          },
          () => {},
          () => slot.reject(Error("connect")),
        );
        await client.start();
      }
      await pending.promise;
    },
  );
} catch {
  process.exitCode = 1;
} finally {
  setTimeout(() => {
    stop();
    lines.close();
  }, 150);
}

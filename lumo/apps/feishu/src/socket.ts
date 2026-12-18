import { WSClient, type HttpInstance } from "@larksuiteoapi/node-sdk";
import type { IncomingText, Result, Source } from "@lumo/client-runtime/feishu";
import { dispatcher, logger } from "./event.ts";

// Endpoint discovery is injected. A transport must supply its own host-authorized
// client. Nothing is started while loading the adapter package.
export function socket(
  source: Source,
  httpInstance: HttpInstance,
  appSecret: string,
  receive: (event: IncomingText | null) => Promise<Result>,
  ready: () => void,
  failed: () => void,
  reconnecting?: () => void,
  click?: import("./cards.ts").ClickHandler,
) {
  let closed = false;
  const client = new WSClient({
    appId: source.appId,
    appSecret,
    logger,
    httpInstance,
    handshakeTimeoutMs: 5000,
    onReady: ready,
    onReconnected: ready,
    ...(reconnecting
      ? { onReconnecting: reconnecting, wsConfig: { pingTimeout: 10 } }
      : {}),
    onError: failed,
  });
  const eventDispatcher = dispatcher(
    source,
    async (message) => {
      if (closed) throw Error("adapter closed");
      const result = await receive(message);
      if (closed) throw Error("adapter closed");
      return result;
    },
    click,
  );
  return {
    start: () => client.start({ eventDispatcher }),
    close() {
      closed = true;
      client.close({ force: true });
    },
  };
}

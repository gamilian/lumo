// Private discovery fixture. No real application or external network.
import { run } from "../src/connection.ts";
run(async ({ secret }) => {
  if (!/^synthetic-[0-9]{4,5}$/.test(secret)) throw Error("auth");
  const port = Number(secret.split("-")[1]);
  return {
    request: async () => ({
      code: 0,
      data: {
        URL: "ws://127.0.0.1:" + port + "/?x=1&service_id=1&device_id=fixture",
        ClientConfig: {
          PingInterval: 30,
          ReconnectCount: 2,
          ReconnectInterval: 1,
          ReconnectNonce: 0,
        },
      },
    }),
  };
});

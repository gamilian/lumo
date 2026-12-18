import type { HttpInstance } from "@larksuiteoapi/node-sdk";
import { run, type Credentials } from "./connection.ts";
import { replies, Rejected } from "./reply.ts";
const origin = "https://open.feishu.cn";
async function call(
  path: string,
  body?: object,
  token?: string,
  method?: "PATCH",
) {
  const r = await fetch(origin + path, {
    method: method ?? (body ? "POST" : "GET"),
    redirect: "error",
    headers: {
      "Content-Type": "application/json",
      ...(token ? { Authorization: "Bearer " + token } : {}),
    },
    ...(body ? { body: JSON.stringify(body) } : {}),
    signal: AbortSignal.timeout(7000),
  });
  if (r.status === 401 || r.status === 403) throw new Rejected("auth");
  if (!r.ok) throw Error("network");
  const data = await r.json();
  if (typeof data.code !== "number") throw Error("network");
  if (data.code !== 0) throw new Rejected("auth");
  return data;
}
// Credentials only go to fixed Feishu endpoints. No browser-supplied URL or proxy.
async function authenticate({ source, secret }: Credentials): Promise<string> {
  const token = await call("/open-apis/auth/v3/tenant_access_token/internal", {
    app_id: source.appId,
    app_secret: secret,
  });
  if (
    typeof token.tenant_access_token !== "string" ||
    !token.tenant_access_token
  )
    throw Error("auth");
  const info = await call(
    "/open-apis/bot/v3/info",
    undefined,
    token.tenant_access_token,
  );
  if (info.bot?.open_id !== source.bot) throw Error("identity");
  return token.tenant_access_token;
}
run(
  async ({ source, secret }) => {
    await authenticate({ source, secret });
    const unsupported = async (): Promise<never> => {
      throw Error("unsupported");
    };
    const http: HttpInstance = {
      get: unsupported,
      delete: unsupported,
      head: unsupported,
      options: unsupported,
      post: unsupported,
      put: unsupported,
      patch: unsupported,
      async request() {
        const result = await call("/callback/ws/endpoint", {
          AppID: source.appId,
          AppSecret: secret,
        });
        const url = new URL(result.data.URL);
        if (
          url.protocol !== "wss:" ||
          url.username ||
          url.password ||
          !url.hostname.endsWith(".feishu.cn")
        )
          throw Error("network");
        return result;
      },
    };
    return http;
  },
  (credentials, write) =>
    replies(credentials.source, () => authenticate(credentials), call, write),
);

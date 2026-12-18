import { parseClick, type ClickHandler } from "./cards.ts";
import { EventDispatcher } from "@larksuiteoapi/node-sdk";
import type { Source, IncomingText, Result } from "@lumo/client-runtime/feishu";
const silent = () => {};
export const logger = {
  info: silent,
  warn: silent,
  error: silent,
  debug: silent,
  trace: silent,
};
const id = (v: unknown): v is string =>
  typeof v === "string" && /^[a-zA-Z0-9_-]{1,160}$/.test(v);
const object = (v: unknown): v is Record<string, unknown> =>
  v !== null && typeof v === "object" && !Array.isArray(v);
export function parse(raw: unknown, source: Source): IncomingText | null {
  if (!object(raw) || !object(raw.sender) || !object(raw.message)) return null;
  const sender = raw.sender,
    m = raw.message;
  if (
    sender.sender_type !== "user" ||
    !object(sender.sender_id) ||
    !id(sender.sender_id.open_id) ||
    sender.sender_id.open_id === source.bot ||
    (sender.tenant_key !== undefined && sender.tenant_key !== source.tenant)
  )
    return null;
  if (
    m.message_type !== "text" ||
    typeof m.content !== "string" ||
    !id(m.message_id) ||
    !id(m.chat_id) ||
    typeof m.create_time !== "string" ||
    !/^\d{13}$/.test(m.create_time)
  )
    return null;
  let body: unknown;
  try {
    body = JSON.parse(m.content);
  } catch {
    return null;
  }
  if (!object(body) || typeof body.text !== "string") return null;
  let text = body.text;
  const group = m.chat_type === "group";
  if (!group && m.chat_type !== "p2p") return null;
  if (m.thread_id !== undefined && (!group || !id(m.thread_id))) return null;
  if (group) {
    if (!Array.isArray(m.mentions)) return null;
    const mention = m.mentions.find(
      (v: unknown) => object(v) && object(v.id) && v.id.open_id === source.bot,
    );
    if (
      !mention ||
      typeof mention.key !== "string" ||
      !/^@_user_\d+$/.test(mention.key)
    )
      return null;
    const start = text.trimStart();
    if (
      !start.startsWith(mention.key) ||
      !/^\s/.test(start.slice(mention.key.length))
    )
      return null;
    text = start.slice(mention.key.length).trimStart();
  }
  if (
    !text.trim() ||
    text.includes("\0") ||
    (text.trimStart().startsWith("/") && (group || text.trim() !== "/link")) ||
    Buffer.byteLength(text) > 8192
  )
    return null;
  return {
    appId: source.appId,
    tenant: source.tenant,
    messageId: m.message_id,
    created: m.create_time,
    chat: m.chat_id,
    actor: sender.sender_id.open_id,
    group,
    topic: m.thread_id ?? null,
    text,
  };
}
function validEnvelope(data: unknown, source: Source) {
  if (
    !object(data) ||
    data.schema !== "2.0" ||
    !object(data.header) ||
    !object(data.event) ||
    data.header.event_type !== "im.message.receive_v1" ||
    data.header.app_id !== source.appId ||
    data.header.tenant_key !== source.tenant ||
    !id(data.header.event_id) ||
    Object.hasOwn(data, "encrypt") ||
    Object.keys(data.event).some((k) => k !== "sender" && k !== "message")
  ) {
    return false;
  }
  return true;
}
// SDK merges header and event properties. Check the original envelope first.
class MessageDispatcher extends EventDispatcher {
  private readonly source: Source;
  private readonly click: ClickHandler | undefined;
  constructor(source: Source, click?: ClickHandler) {
    super({ logger });
    this.source = source;
    this.click = click;
  }
  override async invoke(data: unknown, params?: { needCheck?: boolean }) {
    if (this.click) {
      const click = parseClick(data, this.source);
      if (click) return this.click(click);
    }
    if (!validEnvelope(data, this.source))
      throw Error("invalid message envelope");
    return super.invoke(data, params);
  }
}
export function dispatcher(
  source: Source,
  receive: (event: IncomingText | null) => Promise<Result>,
  click?: ClickHandler,
) {
  return new MessageDispatcher(source, click).register({
    "im.message.receive_v1": async (event) => {
      if (
        event.app_id !== source.appId ||
        event.tenant_key !== source.tenant ||
        !id(event.event_id)
      )
        throw Error("event origin");
      const result = await receive(parse(event, source));
      if (result === "conflict") throw Error("message conflict");
    },
  });
}
// Synthetic fixtures only. No webhook endpoint and no access to platform credentials.
export async function replay(
  raw: string,
  source: Source,
  receive: (event: IncomingText | null) => Promise<Result>,
) {
  if (!id(source.appId) || !id(source.tenant) || !id(source.bot))
    throw Error("source");
  let data: unknown;
  try {
    data = JSON.parse(raw);
  } catch {
    await receive(null);
    return;
  }
  if (!validEnvelope(data, source)) {
    await receive(null);
    return;
  }
  await dispatcher(source, async (event) => {
    const result = await receive(event);
    return result === "conflict" ? "ignored" : result;
  }).invoke(data, { needCheck: false });
}

import type { IncomingText, Source } from "@lumo/client-runtime/feishu";
import { type Card, render } from "./cards.ts";
import { parse } from "./event.ts";

type Call = (
  path: string,
  body?: object,
  token?: string,
  method?: "PATCH",
) => Promise<unknown>;
type Check = {
  kind: "check";
  id: string;
  event: IncomingText;
  card?: boolean;
  remote?: string | null;
};
type Send = { kind: "send"; id: string; body?: string; card?: Card };
const object = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);
const messageId = (s: unknown): s is string =>
  typeof s === "string" && /^[A-Za-z0-9_-]{1,160}$/.test(s);
function samePosition(
  data: Record<string, unknown>,
  event: IncomingText,
  type = "text",
) {
  return (
    data.chat_id === event.chat &&
    (data.thread_id ?? null) === event.topic &&
    data.msg_type === type &&
    data.deleted === false
  );
}
// Reconstruct the same normalized input as the inbound event, including the bot mention.
function original(result: unknown, event: IncomingText, source: Source) {
  if (
    !object(result) ||
    !object(result.data) ||
    !Array.isArray(result.data.items) ||
    result.data.items.length !== 1
  )
    return false;
  const msg: unknown = result.data.items[0];
  if (
    !object(msg) ||
    !samePosition(msg, event) ||
    msg.updated !== false ||
    !object(msg.sender) ||
    msg.sender.id_type !== "open_id" ||
    msg.sender.tenant_key !== source.tenant ||
    !object(msg.body)
  )
    return false;
  const mentions = Array.isArray(msg.mentions)
    ? msg.mentions.map((m: unknown) =>
        object(m) && m.id_type === "open_id"
          ? { key: m.key, id: { open_id: m.id } }
          : null,
      )
    : [];
  const parsed = parse(
    {
      sender: {
        sender_type: msg.sender.sender_type,
        sender_id: { open_id: msg.sender.id },
        tenant_key: msg.sender.tenant_key,
      },
      message: {
        ...msg,
        message_type: msg.msg_type,
        chat_type: event.group ? "group" : "p2p",
        content: msg.body.content,
        mentions,
      },
    },
    source,
  );
  return (
    parsed &&
    parsed.actor === event.actor &&
    parsed.messageId === event.messageId &&
    parsed.created === event.created &&
    parsed.text === event.text &&
    parsed.appId === event.appId &&
    parsed.tenant === event.tenant
  );
}
export class Rejected extends Error {}
export function replies(
  source: Source,
  credentials: () => Promise<string>,
  call: Call,
  write: (v: unknown) => void,
) {
  let current:
    | {
        id: string;
        event: IncomingText;
        token: string;
        epoch: number;
        card: boolean;
        remote: string | null;
      }
    | undefined;
  let active = false,
    epoch = 0,
    polling = false;
  function poll() {
    if (active && !polling) {
      polling = true;
      write({ kind: "poll" });
    }
  }
  async function handle(frame: Check | Send | { kind: "idle" }) {
    if (frame.kind === "idle") {
      current = undefined;
      polling = false;
      setTimeout(poll, 750).unref();
      return;
    }
    if (!polling || !messageId(frame.id)) throw Error("protocol");
    const id = frame.id;
    if (frame.kind === "check") {
      const event = frame.event,
        started = epoch;
      if (current || !messageId(event.messageId)) throw Error("protocol");
      try {
        const token = await credentials();
        const result = await call(
          "/open-apis/im/v1/messages/" +
            event.messageId +
            "?user_id_type=open_id",
          undefined,
          token,
        );
        if (original(result, event, source)) {
          const remote = frame.remote ?? null;
          if (remote !== null && !messageId(remote))
            throw Error("invalid card");
          current = {
            id,
            event,
            token,
            epoch: started,
            card: !!frame.card,
            remote,
          };
        }
      } catch {
        /* No write has been attempted. */
      }
      if (!active || started !== epoch) {
        current = undefined;
        write({ kind: "abandon", id });
        return;
      }
      write({ kind: "verified", id, valid: !!current });
      return;
    }
    if (
      frame.kind !== "send" ||
      !current ||
      id !== current.id ||
      (current.card
        ? !frame.card || frame.card.remote !== current.remote
        : frame.card !== undefined || typeof frame.body !== "string")
    )
      throw Error("protocol");
    const { token, event, epoch: checked } = current;
    current = undefined;
    let state = "unknown",
      remote: string | null = null;
    if (active && epoch === checked) {
      try {
        if (frame.card?.remote) {
          const result = await call(
            "/open-apis/im/v1/messages/" + frame.card.remote,
            { content: render(frame.card) },
            token,
            "PATCH",
          );
          if (object(result) && result.code === 0) {
            state = "sent";
            remote = frame.card.remote;
          }
        } else {
          const type = frame.card ? "interactive" : "text";
          const result = await call(
            "/open-apis/im/v1/messages/" + event.messageId + "/reply",
            {
              content: frame.card
                ? render(frame.card)
                : JSON.stringify({ text: frame.body }),
              msg_type: type,
              reply_in_thread: event.topic !== null,
              uuid: id,
            },
            token,
          );
          if (
            object(result) &&
            object(result.data) &&
            samePosition(result.data, event, type) &&
            result.data.parent_id === event.messageId &&
            messageId(result.data.message_id) &&
            result.data.message_id !== event.messageId
          ) {
            state = "sent";
            remote = result.data.message_id;
          }
        }
      } catch (e) {
        if (e instanceof Rejected) state = "rejected";
      }
    }
    write({ kind: "result", id, state, remote });
  }
  return {
    handle,
    online(value: boolean) {
      active = value;
      epoch++;
      if (value) poll();
    },
  };
}

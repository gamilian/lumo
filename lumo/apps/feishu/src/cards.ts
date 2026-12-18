import type { Source } from "@lumo/client-runtime/feishu";

export type Card = {
  revision: string;
  title: string;
  lines: string[];
  buttons: string[];
  remote: string | null;
};
const plain = (content: string) => ({ tag: "plain_text", content });
export function render(card: Card) {
  const elements: unknown[] = [
    { tag: "div", text: plain(card.lines.join("\n")) },
  ];
  for (let i = 0; i < card.buttons.length; i += 3) {
    elements.push({
      tag: "action",
      actions: card.buttons.slice(i, i + 3).map((label, n) => ({
        tag: "button",
        text: plain(label),
        type: label.startsWith("停止") ? "danger" : "default",
        value: { revision: card.revision, button: i + n },
      })),
    });
  }
  return JSON.stringify({
    config: { update_multi: true },
    header: { title: plain("Lumo · " + card.title) },
    elements,
  });
}
const id = (v: unknown): v is string =>
  typeof v === "string" && /^[a-zA-Z0-9_-]{1,160}$/.test(v);
const obj = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);
export type Click = {
  event: string;
  actor: string;
  chat: string;
  message: string;
  revision: string;
  button: number;
};
export function parseClick(data: unknown, source: Source): Click | undefined {
  if (
    !obj(data) ||
    data.schema !== "2.0" ||
    Object.hasOwn(data, "encrypt") ||
    !obj(data.header) ||
    !obj(data.event)
  )
    return;
  const {
    header,
    event: { operator, context, action },
  } = data;
  if (
    header.event_type !== "card.action.trigger" ||
    header.app_id !== source.appId ||
    header.tenant_key !== source.tenant ||
    !id(header.event_id) ||
    !obj(operator) ||
    !id(operator.open_id) ||
    operator.open_id === source.bot ||
    (operator.tenant_key !== undefined &&
      operator.tenant_key !== source.tenant) ||
    !obj(context) ||
    !id(context.open_message_id) ||
    !id(context.open_chat_id) ||
    !obj(action) ||
    action.tag !== "button" ||
    !obj(action.value)
  )
    return;
  const { revision, button } = action.value;
  if (
    !id(revision) ||
    typeof button !== "number" ||
    !Number.isSafeInteger(button) ||
    button < 0 ||
    button > 7 ||
    Object.keys(action.value).length !== 2
  )
    return;
  return {
    event: header.event_id,
    actor: operator.open_id,
    chat: context.open_chat_id,
    message: context.open_message_id,
    revision,
    button,
  };
}
export type ClickHandler = (
  click: Click,
) => Promise<{ toast: { type: string; content: string } }>;
export function clicks(write: (v: unknown) => void) {
  let sequence = 0;
  const pending = new Map<number, (result: string) => void>();
  const handle: ClickHandler = async (click) => {
    if (pending.size >= 32) throw Error("busy");
    const seq = sequence++;
    const result = await new Promise<string>((resolve) => {
      const timer = setTimeout(() => {
        pending.delete(seq);
        resolve("unknown");
      }, 2300);
      pending.set(seq, (value) => {
        clearTimeout(timer);
        resolve(value);
      });
      write({ kind: "click", seq, click });
    });
    if (result === "accepted")
      return { toast: { type: "success", content: "操作已受理" } };
    return {
      toast: {
        type: "warning",
        content:
          result === "stale"
            ? "卡片已更新或无权操作，请查看自己的最新任务卡"
            : "操作结果待核实，请查看工作台",
      },
    };
  };
  return {
    handle,
    ack(seq: number, result: string) {
      pending.get(seq)?.(result);
      pending.delete(seq);
    },
  };
}

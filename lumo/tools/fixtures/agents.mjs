import { createInterface } from "node:readline";
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
const send = (v) => console.log(JSON.stringify(v));
const name = process.argv[2];
const v2 = name === "claude" || name === "acp";
const pi = name === "pi";
let session = process.argv.includes("--session")
  ? process.argv[process.argv.indexOf("--session") + 1]
  : crypto.randomUUID();
const file = pi && session.startsWith("/") ? session : undefined;
const entries = file
  ? readFileSync(file, "utf8")
      .trim()
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line))
  : [];
if (file) session = entries.shift().id;
const append = (data, external = false) => {
  if (!file) return;
  const record = {
    ...data,
    id: crypto.randomUUID(),
    parentId: entries.at(-1).id,
  };
  if (!external) entries.push(record);
  appendFileSync(file, JSON.stringify(record) + "\n");
};
let held = false,
  last,
  model = "fixture";
const update = (update, sessionId = session) =>
  send({
    jsonrpc: "2.0",
    method: "session/update",
    params: { sessionId, update },
  });
for await (const line of createInterface({ input: process.stdin })) {
  const m = JSON.parse(line);
  const { id, method, params: p, type } = m;
  const reply = (result, key = id) => send({ jsonrpc: "2.0", id: key, result });
  const ok = (data) =>
    send({ id, type: "response", command: type, success: true, data });
  if (pi) {
    if (type === "get_available_models") {
      if (
        !["--no-session", "--offline", "--no-tools", "--no-extensions"].every(
          (flag) => process.argv.includes(flag),
        )
      )
        process.exit(3);
      const file = join(process.env.HOME, "probe.json");
      const models = existsSync(file)
        ? JSON.parse(readFileSync(file, "utf8"))
        : [{ provider: "local", id: "fixture", name: "Fixture" }];
      ok({ models });
      continue;
    }
    if (type === "get_state")
      ok({
        sessionId: session,
        sessionFile: existsSync(join(process.env.HOME, "wrong-file"))
          ? file + ".other"
          : file,
        isStreaming: false,
        model: { provider: "local", id: model },
      });
    if (type === "get_entries") {
      const index =
        m.since === undefined
          ? -1
          : entries.findIndex((row) => row.id === m.since);
      ok({ entries: entries.slice(index + 1), leafId: entries.at(-1)?.id });
    }
    if (type === "set_model") {
      append({
        type: "model_change",
        provider: m.provider,
        modelId: m.modelId,
      });
      if (existsSync(join(process.env.HOME, "drift")))
        append(
          {
            type: "message",
            message: { role: "user", content: "another client" },
          },
          true,
        );
      model = m.modelId;
      ok({ id: model, provider: "local" });
    }
    if (type === "compact" || type === "prompt")
      appendFileSync(
        join(process.env.HOME, "operations"),
        JSON.stringify({
          type,
          session,
          model,
          file,
          cwd: process.cwd(),
          message: m.message,
        }) + "\n",
      );
    if (type === "compact") {
      append({
        type: "compaction",
        summary: "internal summary",
        tokensBefore: 10300,
      });
      send({ type: "compaction_start", reason: "manual" });
      if (existsSync(join(process.env.HOME, "lost"))) process.exit(2);
      if (existsSync(join(process.env.HOME, "hold"))) continue;
      const result = {
        summary: "internal summary",
        tokensBefore: 10300,
        estimatedTokensAfter: 2900,
      };
      setTimeout(() => {
        send({
          type: "compaction_end",
          reason: "manual",
          aborted: false,
          result,
        });
        ok(result);
      }, 180);
    }
    if (type === "prompt") {
      if (m.message === "disconnect") process.exit(2);
      ok({ disposition: "started" });
      send({ type: "agent_start" });
      append({
        type: "message",
        message: { role: "user", content: [{ type: "text", text: m.message }] },
      });
      append({
        type: "message",
        message: {
          role: "assistant",
          stopReason: "stop",
          content: [{ type: "text", text: "pi " + m.message }],
        },
      });
      if (m.message === "concurrent edit")
        append(
          {
            type: "message",
            message: { role: "user", content: "external text" },
          },
          true,
        );
      if (m.message === "auto") {
        send({ type: "compaction_start", reason: "overflow" });
        send({
          type: "compaction_end",
          reason: "overflow",
          aborted: false,
          errorMessage: "internal secret",
        });
        send({ type: "compaction_start", reason: "threshold" });
        send({ type: "compaction_end", reason: "threshold", aborted: true });
      }
      send({
        type: "message_end",
        message: {
          role: "assistant",
          stopReason: "stop",
          content: [{ type: "text", text: "pi " + m.message }],
        },
      });
      send({ type: "agent_end" });
      if (m.message !== "wait")
        setTimeout(() => send({ type: "agent_settled", aborted: false }), 450);
    }
    if (type === "abort") {
      ok({});
      if (existsSync(join(process.env.HOME, "hold")))
        send({ type: "compaction_end", reason: "manual", aborted: true });
      send({ type: "agent_settled", aborted: true });
    }
    continue;
  }
  if (m.jsonrpc !== "2.0") process.exit(2);
  const catalog = join(process.env.HOME, "catalog");
  const listing = existsSync(catalog);
  if (listing)
    appendFileSync(
      join(process.env.HOME, "calls"),
      JSON.stringify({ method, cwd: process.cwd() }) + "\n",
    );
  if (method === "session/list" && listing) {
    const data = JSON.parse(readFileSync(catalog, "utf8"));
    const sessions = p.cursor
      ? [
          {
            sessionId: "second",
            cwd: p.cwd,
            title: data.name,
            _meta: { raw: "INTERNAL" },
          },
        ]
      : [
          { sessionId: "first", cwd: p.cwd },
          { sessionId: "other", cwd: "/outside", title: "OTHER_DIRECTORY" },
          {
            sessionId: "multi",
            cwd: p.cwd,
            additionalDirectories: ["/outside"],
          },
        ];
    reply({ sessions, nextCursor: !p.cursor || data.loop ? "opaque" : null });
    continue;
  }
  if (method === "initialize")
    reply({
      protocolVersion: v2 ? 2 : 1,
      info: { name, version: "1" },
      capabilities: { session: { resume: {} } },
      agentCapabilities: {
        sessionCapabilities: {
          resume: {},
          ...(listing && !existsSync(join(process.env.HOME, "unsupported"))
            ? { list: {} }
            : {}),
        },
      },
    });
  const reuse = join(process.env.HOME, "reuse");
  if (method === "session/new" && existsSync(reuse))
    session = readFileSync(reuse, "utf8");
  if (method === "initialize" && existsSync(join(process.env.HOME, "refuse")))
    process.exit(2);
  if (
    method === "session/new" &&
    existsSync(join(process.env.HOME, "reject"))
  ) {
    send({
      jsonrpc: "2.0",
      id,
      error: { code: -32602, message: "Invalid params" },
    });
    continue;
  }
  if (method === "session/resume") session = p.sessionId;
  if (method === "session/new" || method === "session/resume")
    reply({
      sessionId: session,
      configOptions: [
        {
          category: "model",
          type: "select",
          configId: "model",
          currentValue: model,
        },
      ],
    });
  if (!method && id === "ask") {
    appendFileSync(
      join(process.env.HOME, "decision"),
      JSON.stringify(m) + "\n",
    );
    if (m.error && held) continue;
    if (v2)
      update({
        sessionUpdate: "state_update",
        state: "idle",
        stopReason: "end_turn",
      });
    else reply({ stopReason: "end_turn" }, last);
    continue;
  }
  if (method === "session/prompt") {
    const text = p.prompt[0].text;
    last = id;
    appendFileSync(
      join(process.env.HOME, "evidence"),
      JSON.stringify({ text, session: p.sessionId, cwd: process.cwd() }) + "\n",
    );
    if (text.startsWith("ask ")) {
      if (v2) {
        reply({});
        update({ sessionUpdate: "state_update", state: "running" });
      }
      const options = [
        { optionId: "once", name: "Allow once", kind: "allow_once" },
        { optionId: "no", name: "Reject once", kind: "reject_once" },
        {
          optionId: text === "ask ambiguous" ? "once" : "always",
          name: "Always allow",
          kind: "allow_always",
        },
      ];
      if (!v2)
        update({
          sessionUpdate: "tool_call",
          toolCallId: "tool",
          title: "Write",
          kind: "other",
          status: "in_progress",
          rawInput: { path: "target.md", content: "PRIVATE_BODY" },
        });
      const form = text === "ask form";
      const params = form
        ? {
            sessionId: session,
            mode: "form",
            message: "Choose a style",
            requestedSchema: {
              type: "object",
              properties: {
                style: {
                  title: "Style",
                  type: "string",
                  enum: ["plain", "bold"],
                },
                note: { title: "Note", type: "string" },
              },
              required: ["style", "note"],
            },
          }
        : {
            sessionId: session,
            options,
            ...(v2
              ? {
                  title: "Approve command",
                  description: "Generate report",
                  subject: {
                    type: "command",
                    command: "echo report",
                    cwd: process.cwd(),
                    _meta: { opaque: "PRIVATE_BODY" },
                  },
                }
              : { toolCall: { toolCallId: "tool" } }),
          };
      send({
        jsonrpc: "2.0",
        id: "ask",
        method: form ? "elicitation/create" : "session/request_permission",
        params,
      });
      if (text === "ask browser cancel") {
        const timer = setInterval(() => {
          if (!existsSync(join(process.env.HOME, "withdraw"))) return;
          clearInterval(timer);
          send({
            jsonrpc: "2.0",
            method: "$/cancel_request",
            params: { requestId: "ask" },
          });
          update({
            sessionUpdate: "state_update",
            state: "idle",
            stopReason: "end_turn",
          });
        }, 30);
      }
      held = [
        "ask cancel",
        "ask change",
        "ask reuse",
        "ask duplicate",
      ].includes(text);
      if (held)
        setTimeout(() => {
          if (text === "ask change")
            update({
              sessionUpdate: "tool_call_update",
              toolCallId: "tool",
              rawInput: { path: "another.md" },
            });
          else if (text !== "ask duplicate")
            send({
              jsonrpc: "2.0",
              method: "$/cancel_request",
              params: { requestId: "ask" },
            });
          if (text === "ask reuse" || text === "ask duplicate")
            send({
              jsonrpc: "2.0",
              id: "ask",
              method: "session/request_permission",
              params: { ...params, title: "Second command" },
            });
          update({
            sessionUpdate: "agent_message_chunk",
            messageId: "status",
            content: { type: "text", text: "cancelled request" },
          });
        }, 250);
      continue;
    }
    if (text === "usage" || text === "usage disconnect") {
      update({ sessionUpdate: "usage_update", used: 4500, size: 8192 });
      update({ sessionUpdate: "usage_update", used: 2100, size: 8192 });
      update({ sessionUpdate: "usage_update", used: 20, size: 100 }, "wrong");
    }
    if (text.endsWith("disconnect")) process.exit(2);
    if (v2) {
      reply({});
      update({ sessionUpdate: "state_update", state: "running" });
    }
    update(
      {
        sessionUpdate: "agent_message_chunk",
        messageId: "x",
        content: { type: "text", text: "wrong" },
      },
      "wrong",
    );
    update({
      sessionUpdate: "agent_message_chunk",
      messageId: "m",
      content: { type: "text", text: name + " " + text },
    });
    if (text !== "wait" && !text.endsWith("side wait"))
      setTimeout(
        () =>
          v2
            ? update({
                sessionUpdate: "state_update",
                state: "idle",
                stopReason: "end_turn",
              })
            : reply({ stopReason: "end_turn" }),
        450,
      );
  }
  if (method === "session/cancel")
    v2
      ? update({
          sessionUpdate: "state_update",
          state: "idle",
          stopReason: "cancelled",
        })
      : reply({ stopReason: "cancelled" }, last);
}

// Deterministic App Server peer. Only the test fixture links this file as codex.
import { createInterface } from "node:readline";
import { appendFileSync, existsSync } from "node:fs";
const record = (o) =>
  appendFileSync("observed.jsonl", JSON.stringify(o) + "\n");
let session;
const turn = "turn-a";
const frame = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const notify = (method, params) =>
  frame({ method, params: { threadId: session, turnId: turn, ...params } });
const finish = (status = "completed", id = turn) =>
  notify("turn/completed", { turn: { id, status, items: [] } });
const mode = process.env.SCENARIO;
let outstanding, workdir;
async function background() {
  const { spawn } = await import("node:child_process");
  const code =
    mode === "shortHelper"
      ? "setTimeout(()=>require('node:fs').writeFileSync('helper-finished','ok'),300)"
      : "setTimeout(()=>{},5000)";
  const child = spawn(process.execPath, ["-e", code], {
    stdio: ["ignore", mode === "heldPipe" ? "inherit" : "ignore", "ignore"],
    detached: mode === "heldPipe",
    cwd: workdir,
  });
  child.unref();
}
const dispatched = [];
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, params, result } = JSON.parse(line);
  const ok = (result) => frame({ id, result });
  if (!method) {
    record({ id, result });
    if (mode === "resolveOnStop") continue;
    if (mode === "approvalReceipt") {
      const { existsSync } = await import("node:fs");
      while (!existsSync("resolve.now"))
        await new Promise((resolve) => setTimeout(resolve, 15));
      notify("serverRequest/resolved", { requestId: id });
    }
    finish();
    continue;
  }
  switch (method) {
    case "initialize":
      if (mode === "attachments" && existsSync("hold")) {
        if (existsSync("checked")) {
          appendFileSync("held", "yes");
          await new Promise((resolve) => setTimeout(resolve, 1600));
        } else appendFileSync("checked", "yes");
      }
      ok({ userAgent: "test/0.177.4", codexHome: process.env.HOME });
      break;
    case "config/read":
      ok({
        config: {
          model_provider: existsSync("changed-provider") ? "other" : "fixture",
          model_providers: {
            fixture: {
              base_url: existsSync("changed-url")
                ? "http://localhost:2"
                : "http://localhost:1",
            },
          },
        },
      });
      break;
    case "account/read":
      if (mode.startsWith("identity")) {
        const { readFileSync, existsSync, writeFileSync } =
          await import("node:fs");
        if (mode === "identitySlow" && workdir) {
          writeFileSync("checking", "");
          while (!existsSync("proceed"))
            await new Promise((resolve) => setTimeout(resolve, 10));
        }
        const value = readFileSync("identity", "utf8");
        ok({
          userId: mode === "identityHint" ? null : value,
          account: {
            type: "chatgpt",
            email:
              mode === "identityHint"
                ? value + "@example.invalid"
                : "same@example.invalid",
            workspaceName: "one",
          },
          requiresOpenaiAuth: true,
        });
        break;
      }
      ok({
        account:
          mode === "signedOut" && existsSync("logout")
            ? null
            : { type: "apiKey" },
        requiresOpenaiAuth: true,
      });
      break;
    case "model/list":
      ok({
        data: [
          {
            model: "fixture",
            isDefault: true,
            inputModalities:
              mode === "attachments" && !existsSync("text-only")
                ? ["text", "image"]
                : ["text"],
          },
        ],
      });
      break;
    case "thread/start":
    case "thread/resume": {
      session =
        method === "thread/start" ? crypto.randomUUID() : params.threadId;
      const { model, cwd, approvalPolicy } = params;
      if (mode === "openChild") await background();
      if (
        mode === "openRefused" ||
        mode === "openMixed" ||
        (mode === "resumeRefused" && method === "thread/resume")
      ) {
        record({ method });
        frame({ id, error: { code: -32601, message: "Method not found" } });
        if (mode === "openMixed") finish();
        break;
      }
      workdir = cwd;
      if (mode.startsWith("identity")) {
        record({ method });
        if (mode === "identityLate") {
          const { writeFileSync } = await import("node:fs");
          writeFileSync("identity", "B");
        }
      }
      if (mode === "openStart" || mode === "openResume") {
        record({ method });
        if (
          method === (mode === "openStart" ? "thread/start" : "thread/resume")
        )
          break;
      }
      ok({
        thread: { id: session, cwd },
        model,
        modelProvider: mode === "wrongProvider" ? "other" : "fixture",
        cwd,
        approvalPolicy,
        approvalsReviewer: "user",
        sandbox: {
          type: mode === "mismatch" ? "dangerFullAccess" : "readOnly",
        },
      });
      break;
    }
    case "thread/compact/start": {
      record({ method, threadId: params.threadId });
      ok({});
      const item = { type: "contextCompaction", id: "event-1" };
      notify("item/started", { threadId: "other", turnId: "wrong", item });
      notify("turn/started", {
        turn: { id: "compact-1", status: "inProgress" },
      });
      notify("item/started", { turnId: "compact-1", item });
      if (mode === "compactLost") process.exit(2);
      setTimeout(() => {
        notify("item/completed", { turnId: "compact-1", item });
        finish("completed", "compact-1");
      }, 350);
      break;
    }
    case "thread/turns/list":
      ok({
        data: [
          {
            id:
              mode.startsWith("steer") ||
              mode.startsWith("compact") ||
              mode === "identityUpgrade"
                ? turn
                : "external",
            status: "completed",
          },
        ],
      });
      break;
    case "turn/start": {
      if (mode === "attachments")
        appendFileSync("input.json", JSON.stringify(params.input));
      record({ method });
      if (mode.startsWith("refusal")) {
        const error = { code: -32602, message: "Invalid params" };
        if (mode === "refusalDisconnect") process.exit(7);
        if (mode === "refusalBefore") finish();
        if (mode === "refusalWorker") await background();
        if (mode === "refusalInternal") error.code = -32603;
        if (mode === "refusalMethod") {
          error.code = -32601;
          error.message = "Method not found";
        }
        if (mode === "refusalCustom") error.message = "ambiguous";
        if (mode === "refusalMismatch") frame({ id: id + 1, error });
        else
          frame({
            id,
            error,
            ...(mode === "refusalMixed"
              ? { result: { turn: { id: turn } } }
              : {}),
          });
        if (mode === "refusalAfter") finish();
        if (mode === "refusalMismatch") process.exit(0);
        break;
      }
      process.stderr.write("x".repeat(1024 * 1024));
      notify("item/agentMessage/delta", { itemId: "a", delta: "早到" });
      finish("completed", "old");
      if (
        (mode.startsWith("identity") && !mode.startsWith("identityLive")) ||
        [
          ...(existsSync("keep-running") ? [] : ["attachments"]),
          "settled",
          "compact",
          "compactLost",
          "early",
          "resumeRefused",
          "wrongProvider",
          "provider",
        ].includes(mode) ||
        params.input[0].text === "D"
      )
        finish();
      ok({ turn: { id: turn } });
      if (
        mode === "childComplete" ||
        mode === "heldPipe" ||
        mode === "shortHelper"
      ) {
        await background();
        finish();
        break;
      }
      if (mode === "usage" || mode === "badUsage") {
        const tokenUsage = {
          total: { totalTokens: 345 },
          last: { totalTokens: 123, inputTokens: 100, outputTokens: 23 },
          modelContextWindow: 8192,
        };
        if (mode === "usage")
          notify("thread/tokenUsage/updated", { tokenUsage });
        for (const scope of [{ threadId: "other" }, { turnId: "previous" }])
          notify("thread/tokenUsage/updated", {
            ...scope,
            tokenUsage: { ...tokenUsage, total: { totalTokens: 999 } },
          });
        if (mode === "badUsage")
          notify("thread/tokenUsage/updated", {
            tokenUsage: {
              total: { totalTokens: -1 },
              last: { totalTokens: 0, outputTokens: "23" },
              modelContextWindow: 0,
            },
          });
        finish();
        break;
      }
      if (mode === "evidence" || mode === "evidenceLost") {
        const cmd = {
          id: "one",
          type: "commandExecution",
          command: "cd app\ncargo test",
          cwd: params.cwd,
          status: "inProgress",
          exitCode: null,
        };
        notify("item/started", { item: cmd });
        notify("item/commandExecution/outputDelta", {
          itemId: cmd.id,
          delta: "case A failed",
        });
        notify("item/completed", {
          item: { ...cmd, status: "failed", exitCode: 1, durationMs: 26 },
        });
        if (mode === "evidenceLost") process.exit(7);
        notify("item/completed", {
          item: {
            ...cmd,
            status: "completed",
            exitCode: 0,
            aggregatedOutput: "late",
          },
        });
        notify("item/commandExecution/outputDelta", {
          itemId: cmd.id,
          delta: "late",
        });
        notify("item/started", { item: cmd });
        notify("item/completed", {
          turnId: "old",
          item: { ...cmd, status: "completed", exitCode: 0 },
        });
        notify("item/completed", {
          item: {
            ...cmd,
            id: "two",
            status: "completed",
            command: "go test",
            exitCode: null,
          },
        });
        notify("item/completed", {
          item: {
            ...cmd,
            id: "three",
            status: "declined",
            command: "npm test",
            exitCode: 0,
          },
        });
        notify("item/started", {
          item: { ...cmd, id: "four", command: "pytest", exitCode: 0 },
        });
        notify("item/agentMessage/delta", { itemId: "a", delta: "测试已通过" });
        notify("turn/completed", {
          turn: { id: turn, status: "completed", items: [cmd] },
        });
        break;
      }
      if (mode === "exit") process.exit(7);
      if (mode === "eof") {
        process.stdout.end("{");
        break;
      }
      if (
        mode === "approval" ||
        mode === "resolveOnStop" ||
        mode === "approvalReceipt" ||
        mode === "identityLiveDecision"
      )
        frame({
          method: "item/commandExecution/requestApproval",
          id: 42,
          params: {
            threadId: session,
            turnId: turn,
            itemId: "item",
            command: "echo ok",
          },
        });
      if (mode === "late") {
        notify("item/agentMessage/delta", {
          itemId: "a",
          turnId: "old",
          delta: "旧内容",
        });
        notify("item/agentMessage/delta", { itemId: "a", delta: "续写" });
        finish();
      }
      break;
    }
    case "turn/steer":
      record({ method, params });
      if (mode.startsWith("steerTimeout")) {
        if (mode === "steerTimeoutTerminal") finish();
        const timer = setInterval(() => {
          if (!existsSync("allow-late")) return;
          clearInterval(timer);
          if (mode === "steerTimeoutRefused")
            frame({ id, error: { code: -32602, message: "Invalid params" } });
          else ok({ turnId: turn });
          if (mode !== "steerTimeoutTerminal") finish();
        }, 10);
        timer.unref();
        break;
      }
      if (mode === "identityLiveSteer") {
        ok({ turnId: turn });
        finish();
        break;
      }
      if (mode === "steerMultiple" || mode === "steerRestart")
        dispatched.push(id);
      else if (mode === "steerFallback")
        frame({ id, error: { code: -32601, message: "not supported" } });
      else if (mode === "steerDenied")
        frame({ id, error: { code: -32602, message: "invalid input" } });
      else if (mode === "steerAmbiguous")
        frame({ id, result: { turnId: "different" } });
      else outstanding = id;
      break;
    case "thread/loaded/list":
      if (mode === "heartbeat" && outstanding) {
        finish();
        ok({ data: [session] });
        setTimeout(
          () => frame({ id: outstanding, result: { turnId: turn } }),
          1500,
        );
        break;
      }
      if (mode !== "silent") ok({ data: [session] });
      break;
    case "turn/interrupt":
      record(params);
      ok({});
      if (mode === "resolveOnStop") {
        notify("serverRequest/resolved", { requestId: 42 });
        finish("interrupted");
        break;
      }
      if (mode === "childStop") {
        await background();
        finish("interrupted");
        break;
      }
      if (mode.startsWith("steer")) {
        if (mode === "steerMultiple" || mode === "steerRestart") {
          frame({ id: dispatched[1], result: { turnId: turn } });
          finish("interrupted");
          if (mode === "steerMultiple")
            frame({
              id: dispatched[0],
              error: { code: -32601, message: "unsupported" },
            });
          break;
        }
        if (mode === "steerFirst")
          frame({ id: outstanding, result: { turnId: turn } });
        finish("interrupted");
        if (mode === "steerLast")
          frame({ id: outstanding, result: { turnId: turn } });
        if (mode === "steerLost") process.exit(0);
      } else finish(existsSync("keep-running") ? "interrupted" : "completed");
      break;
  }
}

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fixture } from "./fixture.mjs";
export async function piHistory(fx, cwd) {
  const dir = join(fx.home, "pi", ".pi", "agent", "sessions", "--test--");
  await mkdir(dir, { recursive: true });
  const file = join(dir, "example.jsonl");
  const rows = [
    {
      type: "session",
      version: 3,
      id: "from-pi",
      cwd,
      timestamp: "2026-01-01T00:00:00Z",
    },
    {
      type: "message",
      id: "sys",
      parentId: null,
      message: { role: "system", content: "internal" },
    },
    {
      type: "message",
      id: "a",
      parentId: "sys",
      message: { role: "user", content: "visible user" },
    },
    {
      type: "message",
      id: "b",
      parentId: "a",
      message: {
        role: "assistant",
        content: [{ type: "text", text: "abandoned" }],
      },
    },
    {
      type: "message",
      id: "c",
      parentId: "a",
      message: { role: "toolResult", content: "hidden tool" },
    },
    {
      type: "message",
      id: "d",
      parentId: "c",
      message: {
        role: "assistant",
        stopReason: "stop",
        content: [
          { type: "thinking", thinking: "hidden reasoning" },
          { type: "text", text: "visible answer" },
        ],
      },
    },
    { type: "session_info", id: "e", parentId: "d", name: "Original" },
  ];
  await writeFile(file, rows.map((v) => JSON.stringify(v)).join("\n") + "\n");
  return file;
}
export async function setup(t) {
  const args = ["--disable-codex"];
  const fx = await fixture(t, args);
  const config = join(fx.home, "profiles.json");
  const entries = [];
  for (const name of ["claude", "dsh", "antigravity", "pi"]) {
    const home = join(fx.home, name);
    await mkdir(home, { mode: 0o700 });
    entries.push({
      id: name,
      driver: name,
      home,
      executable: process.execPath,
      args: [resolve("tools/fixtures/agents.mjs"), name],
      models: [name === "pi" ? "local/fixture" : "fixture"],
    });
  }
  const save = () =>
    writeFile(config, JSON.stringify(entries), { mode: 0o600 });
  await save();
  args.push("--agents", config);
  return { ...fx, entries, save };
}

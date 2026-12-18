import { expect, it } from "vitest";
import { reminders } from "./reminders";
it("deduplicates pending items, drops expired decisions, and isolates resumed attempts", () => {
  const req = {
    key: "item",
    title: "secret",
    detail: "private",
    questions: [],
  };
  const run = {
    id: "run",
    target: "first",
    phase: "running" as const,
    terminal: null,
    repairOnly: false,
    requests: [req, req],
  };
  const rows = [
    { id: "a", runs: [run] },
    { id: "b", runs: [run] },
  ];
  const current = reminders(rows);
  expect(current).toHaveLength(2);
  expect(reminders(rows)).toEqual(current);
  expect(JSON.stringify(current)).not.toMatch(/secret|private/);
  expect(
    reminders([{ id: "a", runs: [{ ...run, terminal: "completed" }] }]),
  ).toEqual([]);
  const failed = reminders([
    { id: "a", runs: [{ ...run, phase: "failed", target: "next" }] },
  ]);
  expect(failed.map((r) => r.kind)).toEqual(["failed"]);
  expect(failed).toMatchObject([
    { threadId: "a", runId: "run", target: "next" },
  ]);
  expect(failed.some((f) => current.some((c) => c.id === f.id))).toBe(false);
});

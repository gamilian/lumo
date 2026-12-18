import type { ThreadView } from "@lumo/contracts";
export type Reminder = {
  id: string;
  threadId: string;
  runId: string;
  target: string;
  kind: "approval" | "question" | "completed" | "failed";
};
type Source = {
  id: string;
  runs: Pick<
    ThreadView["runs"][number],
    "id" | "phase" | "target" | "terminal" | "requests" | "repairOnly"
  >[];
};
// Rebuild the inbox from the current authorized snapshot. Never retain request
// contents, expired decisions, or a link to an earlier attempt of a resumed run.
export function reminders(threads: Source[]): Reminder[] {
  const result = new Map<string, Reminder>();
  for (const { id: threadId, runs } of threads)
    for (const run of runs) {
      const add = (kind: Reminder["kind"], key = "") => {
        const id = JSON.stringify([threadId, run.id, run.target, kind, key]);
        result.set(id, {
          id,
          threadId,
          runId: run.id,
          target: run.target,
          kind,
        });
      };
      if (run.phase === "running" && !run.terminal) {
        for (const item of run.requests)
          add(item.questions.length ? "question" : "approval", item.key);
      } else if (
        !run.repairOnly &&
        (run.phase === "completed" || run.phase === "failed")
      )
        add(run.phase);
    }
  return [...result.values()].reverse();
}

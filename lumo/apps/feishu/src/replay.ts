import { createInterface } from "node:readline";
import { replayChannel } from "@lumo/client-runtime/feishu";
import { replay } from "./event.ts";
const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
try {
  await replayChannel(lines, (line) => process.stdout.write(line), replay);
} catch {
  process.exitCode = 1;
} finally {
  lines.close();
}

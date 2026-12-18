import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFile,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  writeFile,
} from "node:fs/promises";
import { join } from "node:path";

const [
  binary = "target/release/lumo-server",
  platform = process.platform + "-" + process.arch,
] = process.argv.slice(2);
if (!/^(linux|darwin)-(arm64|x64)$/.test(platform))
  throw new Error("Unsupported target: " + platform);
const name = "lumo-server-dev-" + platform;
const output = process.env.LUMO_ARTIFACT_DIR || "artifacts";
await mkdir(output, { recursive: true });
const temp = await mkdtemp(join(output, ".stage-"));
try {
  const stage = join(temp, name);
  await mkdir(stage);
  await copyFile(binary, join(stage, "lumo-server"));
  await copyFile("RUN.md", join(stage, "RUN.md"));
  const file = name + ".tar.gz";
  execFileSync("tar", ["-czf", join(output, file), "-C", temp, name], {
    env: { ...process.env, COPYFILE_DISABLE: "1" },
  });
  const hash = createHash("sha256")
    .update(await readFile(join(output, file)))
    .digest("hex");
  await writeFile(join(output, file + ".sha256"), hash + "  " + file + "\n");
  console.log(join(output, file));
} finally {
  await rm(temp, { recursive: true, force: true });
}

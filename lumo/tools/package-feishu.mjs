import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFile,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  writeFile,
  readdir,
  realpath,
} from "node:fs/promises";
import { dirname, join, resolve, sep } from "node:path";
import { rolldown } from "rolldown";
import assert from "node:assert/strict";

const version = (await readFile(".node-version", "utf8")).trim();
assert.equal(process.versions.node, version);
const output = resolve(process.env.LUMO_ARTIFACT_DIR || "artifacts/first-dev");
const name = "lumo-feishu-replay-dev-" + process.platform + "-" + process.arch;
await mkdir(output, { recursive: true });
const temp = await mkdtemp(join(output, ".replay-"));
const stage = join(temp, name);
const remove = (path) => rm(path, { recursive: true, force: true });
try {
  execFileSync(
    "pnpm",
    [
      "--filter",
      "@lumo/feishu",
      "deploy",
      "--prod",
      "--legacy",
      "--offline",
      stage,
    ],
    { stdio: "inherit" },
  );
  const modules = join(stage, "node_modules");
  const store = join(modules, ".pnpm");
  // Bundle the private channel with the entry point. Keep SDK dependencies and licenses intact.
  for (const entry of ["replay", "connect"]) {
    const bundle = await rolldown({
      input: "apps/feishu/src/" + entry + ".ts",
      platform: "node",
      external: ["@larksuiteoapi/node-sdk"],
    });
    try {
      await bundle.write({ file: join(stage, entry + ".mjs"), format: "esm" });
    } finally {
      await bundle.close();
    }
  }
  for (const file of [
    "src",
    "test",
    "package.json",
    "tsconfig.json",
    "node_modules/.modules.yaml",
    "node_modules/.pnpm/lock.yaml",
    "node_modules/@lumo",
    "node_modules/.pnpm/node_modules/@lumo",
  ])
    await remove(join(stage, file));
  for (const file of await readdir(store))
    if (file.startsWith("@lumo+")) await remove(join(store, file));
  for (const file of await readdir(modules, {
    recursive: true,
    withFileTypes: true,
  }))
    if (file.isSymbolicLink())
      assert.ok(
        (await realpath(join(file.parentPath, file.name))).startsWith(
          (await realpath(stage)) + sep,
        ),
      );
  const node = await realpath(process.execPath);
  await copyFile(node, join(stage, "node"));
  await copyFile(
    join(dirname(node), "../LICENSE"),
    join(stage, "NODE-LICENSE"),
  );
  await copyFile("RUN.md", join(stage, "RUN.md"));
  for (const sample of ["example.jsonl", "link.jsonl", "follow.jsonl"])
    await copyFile(join("apps/feishu", sample), join(stage, sample));
  const file = name + ".tar.gz",
    archive = join(output, file);
  execFileSync("tar", ["-czf", archive, "-C", temp, name], {
    env: { ...process.env, COPYFILE_DISABLE: "1" },
  });
  const hash = createHash("sha256")
    .update(await readFile(archive))
    .digest("hex");
  await writeFile(archive + ".sha256", hash + "  " + file + "\n");
  console.log(archive);
} finally {
  await remove(temp);
}

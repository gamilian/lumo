import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { join } from "node:path";
import { mkdir, writeFile } from "node:fs/promises";
const exec = promisify(execFile);
export async function git(cwd, ...args) {
  const env = {
    HOME: cwd,
    PATH: process.env.PATH,
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_TERMINAL_PROMPT: "0",
  };
  const { stdout } = await exec(
    "git",
    [
      "-c",
      "core.hooksPath=/dev/null",
      "-c",
      "user.name=Lumo",
      "-c",
      "user.email=test@example.invalid",
      ...args,
    ],
    { cwd, env },
  );
  return stdout.trimEnd();
}
export async function repo(root, name) {
  const path = join(root, name);
  await mkdir(path, { recursive: true });
  await git(path, "init");
  await git(path, "symbolic-ref", "HEAD", "refs/heads/main");
  await commit(path, "first");
  return path;
}
export async function commit(path, text) {
  await writeFile(join(path, "README.md"), text);
  await git(path, "add", "README.md");
  await git(path, "commit", "-m", text);
  return git(path, "rev-parse", "HEAD");
}

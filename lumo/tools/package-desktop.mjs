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
import assert from "node:assert/strict";

if (process.platform !== "darwin" || process.arch !== "arm64")
  throw Error("Desktop 试用包要求 macOS ARM64 构建环境");
const output = process.env.LUMO_ARTIFACT_DIR || "artifacts/first-dev";
const config = JSON.parse(
  await readFile("apps/desktop/tauri.conf.json", "utf8"),
);
const name = "lumo-desktop-dev-darwin-arm64";
await mkdir(output, { recursive: true });
const temp = await mkdtemp(join(output, ".desktop-"));
const stage = join(temp, name),
  app = join(stage, "Lumo.app"),
  contents = join(app, "Contents"),
  bin = join(contents, "MacOS"),
  resources = join(contents, "Resources");
const exec = (cmd, ...args) =>
  execFileSync("/usr/bin/" + cmd, args, {
    stdio: ["ignore", "ignore", "inherit"],
  });
try {
  await mkdir(bin, { recursive: true });
  await mkdir(resources);
  for (const file of ["lumo-server", "lumo-desktop"]) {
    const src = join("target/release", file);
    const bytes = await readFile(src);
    for (const marker of [
      "LUMO_TEST_STEPS",
      "LUMO_PROBE",
      "desktop-probe failed",
    ])
      assert.ok(!bytes.includes(marker), "拒绝打包测试构建 " + file);
    exec("lipo", src, "-verify_arch", "arm64");
    await copyFile(src, join(bin, file));
  }
  const plist = join(contents, "Info.plist");
  const meta = {
    CFBundleName: config.productName,
    CFBundleDisplayName: config.productName,
    CFBundleIdentifier: config.identifier,
    CFBundlePackageType: "APPL",
    CFBundleVersion: "1",
    CFBundleShortVersionString: config.version,
    CFBundleExecutable: "lumo-desktop",
    CFBundleIconFile: "Lumo.icns",
    LSMinimumSystemVersion: "14.0",
    NSHighResolutionCapable: true,
    NSAppTransportSecurity: { NSAllowsLocalNetworking: true },
  };
  const json = join(temp, "metadata.json");
  await writeFile(json, JSON.stringify(meta));
  exec("plutil", "-convert", "xml1", "-o", plist, json);
  const icons = join(temp, "Lumo.iconset");
  await mkdir(icons);
  for (const size of [16, 32, 128, 256, 512])
    for (const scale of [1, 2]) {
      const px = String(size * scale);
      exec(
        "sips",
        "-z",
        px,
        px,
        "apps/desktop/icons/icon.png",
        "--out",
        join(
          icons,
          "icon_" + size + "x" + size + (scale === 2 ? "@2x" : "") + ".png",
        ),
      );
    }
  exec("iconutil", "-c", "icns", icons, "-o", join(resources, "Lumo.icns"));
  await copyFile("RUN.md", join(stage, "RUN.md"));
  exec("codesign", "--force", "--sign", "-", join(bin, "lumo-server"));
  exec("codesign", "--force", "--sign", "-", app);
  exec("codesign", "--verify", "--deep", "--strict", app);
  const file = name + ".zip",
    archive = join(output, file);
  exec("ditto", "-c", "-k", "--keepParent", "--norsrc", stage, archive);
  const unpacked = join(temp, "verify");
  exec("ditto", "-x", "-k", archive, unpacked);
  exec(
    "codesign",
    "--verify",
    "--deep",
    "--strict",
    join(unpacked, name, "Lumo.app"),
  );
  const digest = createHash("sha256")
    .update(await readFile(archive))
    .digest("hex");
  await writeFile(archive + ".sha256", digest + "  " + file + "\n");
  console.log(archive);
} finally {
  await rm(temp, { recursive: true, force: true });
}

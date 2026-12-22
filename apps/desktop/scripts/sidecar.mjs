// Builds stataxis-mcp in release mode and copies it where Tauri expects the
// sidecar of the installer: src-tauri/binaries/stataxis-mcp-<target triple>.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../..", import.meta.url));
const read = (command, args) => execFileSync(command, args, { cwd: root, encoding: "utf8" });

execFileSync("cargo", ["build", "--release", "--locked", "-p", "stataxis-mcp"], { cwd: root, stdio: "inherit" });

const triple = /^host: (\S+)$/m.exec(read("rustc", ["-vV"]))[1];
const extension = triple.includes("windows") ? ".exe" : "";
const target = JSON.parse(read("cargo", ["metadata", "--format-version", "1", "--no-deps"])).target_directory;
const binaries = join(root, "apps", "desktop", "src-tauri", "binaries");
mkdirSync(binaries, { recursive: true });
copyFileSync(join(target, "release", `stataxis-mcp${extension}`), join(binaries, `stataxis-mcp-${triple}${extension}`));

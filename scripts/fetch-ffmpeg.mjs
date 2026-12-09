#!/usr/bin/env node
/**
 * Fetches the FFmpeg that release builds bundle: `node scripts/fetch-ffmpeg.mjs`.
 * See scripts/README.md.
 */
import { readFile } from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { fetchFfmpeg, targetTriple } from "./lib/ffmpeg-builds.mjs";

const USAGE =
  "Usage: node scripts/fetch-ffmpeg.mjs [--target <triple>] [--manifest <file>] [--out <dir>]";

const repo = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

function options(args) {
  try {
    return parseArgs({
      args,
      options: {
        target: { type: "string" },
        manifest: { type: "string", default: path.join(repo, "scripts", "ffmpeg-builds.json") },
        // The folder `externalBin` in src-tauri/tauri.release.conf.json, the CI cache and
        // crates/vc-ffmpeg/tests/bundled_ffmpeg.rs all read from. Change them together.
        out: { type: "string", default: path.join(repo, "src-tauri", "binaries") },
      },
    }).values;
  } catch (error) {
    throw new Error(`${error.message}\n${USAGE}`, { cause: error });
  }
}

async function readManifest(file) {
  try {
    return JSON.parse(await readFile(file, "utf8"));
  } catch (error) {
    throw new Error(`The manifest ${file} cannot be read: ${error.message}`, { cause: error });
  }
}

try {
  const { target, manifest, out } = options(process.argv.slice(2));
  await fetchFfmpeg({
    manifest: await readManifest(manifest),
    triple: target ?? targetTriple(process.platform, process.arch),
    outDir: path.resolve(out),
    log: (line) => console.log(line),
  });
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}

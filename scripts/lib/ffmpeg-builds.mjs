/**
 * Downloads the pinned FFmpeg build for one platform, checks it and installs `ffmpeg` and
 * `ffprobe` under the names Tauri expects of sidecar binaries. `../fetch-ffmpeg.mjs` is the
 * command line for it; `../ffmpeg-builds.json` says which builds.
 *
 * Nothing here needs a dependency: Node downloads and hashes, the system's `tar` unpacks.
 */
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream, existsSync } from "node:fs";
import {
  chmod,
  copyFile,
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  rename,
  rm,
  writeFile,
} from "node:fs/promises";
import path from "node:path";
import process from "node:process";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import { promisify } from "node:util";

const TOOLS = ["ffmpeg", "ffprobe"];

// `triple()` in crates/vc-ffmpeg/tests/bundled_ffmpeg.rs repeats this list: a platform added
// here only would have that test pass without checking anything.
/** Rust target triples by Node's `process.platform` and `process.arch`. */
const TRIPLES = {
  "darwin/arm64": "aarch64-apple-darwin",
  "darwin/x64": "x86_64-apple-darwin",
  "win32/x64": "x86_64-pc-windows-msvc",
  "linux/x64": "x86_64-unknown-linux-gnu",
};

const SUPPORTED_TRIPLES = Object.values(TRIPLES);

const SHA256 = /^[0-9a-f]{64}$/;

/** No FFmpeg archive is near this size. A download that goes past it is not one. */
const MAX_DOWNLOAD_BYTES = 1024 * 1024 * 1024;
/** Long enough for the largest archive on a slow line, short enough not to hang a CI job. */
const DOWNLOAD_TIMEOUT_MS = 15 * 60 * 1000;

/** The target triple of a machine, as Tauri names sidecars by it. */
export function targetTriple(platform, arch) {
  const triple = TRIPLES[`${platform}/${arch}`];
  if (triple === undefined) {
    throw new Error(
      `There is no FFmpeg build for platform ${platform} on ${arch}. ` +
        `Supported: ${SUPPORTED_TRIPLES.join(", ")}.`,
    );
  }
  return triple;
}

/** The file name Tauri looks for when `externalBin` names `binaries/<tool>`. */
export function sidecarFileName(tool, triple) {
  if (!TOOLS.includes(tool)) {
    throw new Error(`"${tool}" is not one of ${TOOLS.join(" and ")}.`);
  }
  return `${tool}-${triple}${triple.includes("windows") ? ".exe" : ""}`;
}

/** Plain http is for the tests' local server only. Everything real is https. */
function isAllowedUrl(text) {
  const url = URL.canParse(text) ? new URL(text) : null;
  if (url?.protocol === "https:") return true;
  return url?.protocol === "http:" && ["127.0.0.1", "localhost"].includes(url.hostname);
}

/**
 * The manifest's entry for `triple`, checked: a mistake in the manifest should fail here with
 * a sentence, not halfway through a download.
 */
export function buildFor(manifest, triple) {
  const build = manifest.targets?.[triple];
  if (build === undefined) {
    const available = Object.keys(manifest.targets ?? {}).join(", ") || "none";
    throw new Error(`The manifest has no FFmpeg build for ${triple}. It has: ${available}.`);
  }
  const provided = [];
  for (const download of build.downloads ?? []) {
    if (!isAllowedUrl(download.url)) {
      throw new Error(`${triple}: "${download.url}" is not an https URL.`);
    }
    if (!SHA256.test(download.sha256 ?? "")) {
      throw new Error(
        `${triple}: the sha256 of ${download.url} must be 64 lowercase hex characters, ` +
          `not "${download.sha256}".`,
      );
    }
    provided.push(...Object.keys(download.files ?? {}));
  }
  for (const tool of TOOLS) {
    const count = provided.filter((name) => name === tool).length;
    if (count !== 1) {
      throw new Error(
        `${triple}: the downloads must provide ${tool} exactly once, not ${count} times.`,
      );
    }
  }
  const unknown = provided.filter((name) => !TOOLS.includes(name));
  if (unknown.length > 0) {
    throw new Error(
      `${triple}: the downloads name files this script does not install: ${unknown.join(", ")}.`,
    );
  }
  // `installed` may be missing: updating a pin fetches once without it to learn the new
  // digests (scripts/README.md). The repository's own manifest must always have it.
  if (build.installed !== undefined) {
    for (const tool of TOOLS) {
      if (!SHA256.test(build.installed[tool] ?? "")) {
        throw new Error(
          `${triple}: "installed" must give the sha256 of ${tool} as 64 lowercase hex characters.`,
        );
      }
    }
  }
  return build;
}

/** Whether both programs are in place and, where the manifest pins them, still what it pins. */
async function installedAsPinned(build, installed) {
  for (const tool of TOOLS) {
    if (!existsSync(installed[tool])) return false;
    const pinned = build.installed?.[tool];
    if (pinned !== undefined && (await sha256OfFile(installed[tool])) !== pinned) return false;
  }
  return true;
}

export async function sha256OfFile(file) {
  const hash = createHash("sha256");
  await pipeline(createReadStream(file), hash);
  return hash.digest("hex");
}

/** Rejects unless `file` has the SHA-256 digest `expected`. `name` is what the message calls it. */
export async function verifyChecksum(file, expected, name = path.basename(file)) {
  const actual = await sha256OfFile(file);
  if (actual !== expected) {
    throw new Error(
      `Checksum mismatch for ${name}.\n  expected ${expected}\n  actual   ${actual}\n` +
        "The download is not the build the manifest pins. Nothing was installed.",
    );
  }
}

async function download(url, file) {
  // Redirects are followed: GitHub serves release files from another host. The timeout covers
  // the body too. Both limits apply before the checksum can, to a server that stalls or
  // sends without end.
  const response = await fetch(url, { signal: AbortSignal.timeout(DOWNLOAD_TIMEOUT_MS) });
  if (!response.ok || response.body === null) {
    await response.body?.cancel();
    throw new Error(`Downloading ${url} failed with HTTP status ${response.status}.`);
  }
  let received = 0;
  const limit = new Transform({
    transform(chunk, _encoding, done) {
      received += chunk.length;
      done(
        received > MAX_DOWNLOAD_BYTES
          ? new Error(`Downloading ${url} was stopped: it is larger than any FFmpeg build.`)
          : null,
        chunk,
      );
    },
  });
  await pipeline(Readable.fromWeb(response.body), limit, createWriteStream(file));
}

/**
 * The `tar` to unpack with. Windows ships bsdtar, which reads zip archives; the GNU tar that
 * Git puts on the PATH of some shells does not, so the system's copy is named outright.
 */
function tarProgram() {
  if (process.platform !== "win32") return "tar";
  const system = path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
  return existsSync(system) ? system : "tar";
}

async function unpack(archive, intoDir) {
  await mkdir(intoDir);
  // Relative paths from inside the folder: GNU tar takes `C:\…` for a remote host.
  const relative = path.relative(intoDir, archive);
  try {
    await promisify(execFile)(tarProgram(), ["-xf", relative], { cwd: intoDir });
  } catch (error) {
    throw new Error(`Unpacking the download failed: ${error.stderr || error.message}`, {
      cause: error,
    });
  }
}

/**
 * Installs ffmpeg and ffprobe for `triple` into `outDir`.
 *
 * Every download is checked against its pinned SHA-256 before anything of it is unpacked, and
 * the two programs are only put in place once all of it succeeded: a failed download or check
 * leaves `outDir` as it was.
 *
 * Where the manifest also pins the programs themselves (`installed`), they are checked after
 * unpacking and again on every later run. So a program that was swapped in `outDir`, or in a
 * CI cache of it, is noticed and replaced instead of being built into the app.
 */
export async function fetchFfmpeg({ manifest, triple, outDir, log = () => {} }) {
  const build = buildFor(manifest, triple);
  const installed = Object.fromEntries(
    TOOLS.map((tool) => [tool, path.join(outDir, sidecarFileName(tool, triple))]),
  );
  // The stamp holds the manifest entry the installed files came from. A changed pin differs
  // from it, and that is what makes the next run download again.
  const stampFile = path.join(outDir, `fetched-${triple}.json`);
  const stamp = JSON.stringify(build, null, 2);

  // The stamp alone proves nothing about the files: it lies in the same folder, and the same
  // CI cache, as they do. Only the `installed` digests show that the programs are unchanged.
  const stamped = (await readFile(stampFile, "utf8").catch(() => null)) === stamp;
  if (stamped && (await installedAsPinned(build, installed))) {
    log(`FFmpeg ${build.version} for ${triple} is up to date in ${outDir}.`);
    return;
  }

  await mkdir(outDir, { recursive: true });
  // INVARIANT: the work folder lies inside `outDir`, so the renames at the end stay on one
  // file system. From the system's temp folder they could fail halfway (EXDEV).
  const work = await mkdtemp(path.join(outDir, ".fetch-"));
  try {
    const staged = {};
    for (const [index, { url, sha256, files }] of build.downloads.entries()) {
      const archive = path.join(work, `download-${index}`);
      log(`Downloading ${url}`);
      await download(url, archive);
      // INVARIANT: verify before unpack. `tar` must never read bytes the manifest does not pin.
      await verifyChecksum(archive, sha256, url);
      const unpacked = path.join(work, `unpacked-${index}`);
      await unpack(archive, unpacked);
      for (const [tool, inArchive] of Object.entries(files)) {
        const source = path.join(unpacked, ...inArchive.split("/"));
        // A regular file inside the unpacked folder. A link would have the copy follow it to
        // whatever it points at on this machine, and that would end up in the app.
        const inside = !path.relative(unpacked, source).startsWith("..");
        const isFile = await lstat(source).then(
          (entry) => entry.isFile(),
          () => false,
        );
        if (!inside || !isFile) {
          throw new Error(`The download ${url} does not contain the file ${inArchive}.`);
        }
        staged[tool] = path.join(work, sidecarFileName(tool, triple));
        await copyFile(source, staged[tool]);
        await chmod(staged[tool], 0o755);
        if (build.installed !== undefined) {
          await verifyChecksum(staged[tool], build.installed[tool], `${tool} from ${url}`);
        }
      }
    }
    // INVARIANT: rename last, stamp after that. Nothing in `outDir` changes until every download
    // passed its checks, and a run that dies in between leaves no matching stamp, so the next
    // run fetches again.
    for (const tool of TOOLS) {
      await rename(staged[tool], installed[tool]);
      log(`Installed ${installed[tool]}`);
    }
    await writeFile(stampFile, stamp);
  } finally {
    await rm(work, { recursive: true, force: true });
  }
}

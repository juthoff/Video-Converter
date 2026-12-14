/**
 * Scenarios and the attributes they check:
 *
 * targetTriple
 * 1. Each supported platform/arch pair maps to its Rust target triple: return value.
 * 2. An unsupported pair throws, naming the platform and the arch and listing the four supported
 *    triples: error message.
 *
 * sidecarFileName
 * 3. A sidecar is named `<tool>-<triple>`, with `.exe` for a Windows triple: return value.
 * 4. A tool other than ffmpeg or ffprobe throws: thrown Error.
 *
 * buildFor
 * 5. Returns the triple's entry, for one archive with both tools and for two archives with one
 *    tool each: return value.
 * 6. A triple the manifest lacks throws, naming it and the available triples: error message.
 * 7. Downloads without an ffprobe, or with ffmpeg twice, throw naming that tool: error message.
 * 8. A sha256 that is not 64 lowercase hex characters throws, in any of the downloads: thrown
 *    Error.
 * 9. A URL must be https, except http to 127.0.0.1 or localhost (the tests' server); a host that
 *    only starts with 127.0.0.1 is no exception: thrown Error, return value.
 *
 * sha256OfFile and verifyChecksum
 * 10. The digest of a file is its lowercase hex SHA-256, also for an empty file and a file larger
 *     than a read chunk: resolved value.
 * 11. A missing file rejects: rejection.
 * 12. A matching digest resolves: resolution.
 * 13. A different digest rejects naming the file, the expected and the actual digest: error
 *     message.
 *
 * fetchFfmpeg: success
 * 14. One archive with both tools in a subfolder installs both as executable sidecars and leaves
 *     only them and the stamp: entries of outDir, sidecar contents, file mode (not on Windows).
 * 15. Two archives with one tool each install both, also without a `log` function: entries of
 *     outDir, sidecar contents.
 * 16. A Windows triple installs `.exe` sidecars from `bin/ffmpeg.exe`: entries of outDir, sidecar
 *     contents.
 * 17. A download that redirects (as GitHub release downloads do) is followed: sidecar contents.
 *
 * fetchFfmpeg: up to date
 * 18. A second run with the same entry downloads nothing and logs "up to date": number of
 *     requests, log lines, entries of outDir.
 * 19. A missing sidecar or a missing stamp makes the next run download again: number of requests,
 *     entries of outDir.
 * 20. A new build at the same URL (a changed sha256) is downloaded and installed: number of
 *     requests, sidecar contents.
 * 21. A changed URL is downloaded: number of requests to the new URL, entries of outDir.
 *
 * fetchFfmpeg with pinned digests of the installed programs (`installed`)
 * 22. Programs that match their pinned digests are installed: entries of outDir.
 * 23. An unpacked program that differs from its pinned digest rejects naming the tool, the pinned
 *     and the actual digest, and installs nothing: error message, entries of outDir.
 * 24. A second run with intact programs downloads nothing and logs "up to date": number of
 *     requests, log lines, entries of outDir.
 * 25. A program replaced after it was installed is noticed and fetched again: number of requests,
 *     sidecar contents, log lines.
 * 26. buildFor refuses `installed` without a valid digest for both programs: thrown Error.
 *
 * fetchFfmpeg: failures (each leaves no sidecar and no temporary file)
 * 27. A non-2xx status (404, 500) rejects naming the URL and the status: error message, entries
 *     of outDir.
 * 28. A checksum mismatch rejects naming the expected and the actual digest: error message,
 *     entries of outDir.
 * 29. The checksum is verified before unpacking: a body that is no archive fails the checksum,
 *     not tar: error message, entries of outDir.
 * 30. A file the manifest names but the archive lacks rejects naming it: error message, entries
 *     of outDir.
 * 31. A file the manifest names that is a symlink in the archive, to a file inside the archive or
 *     outside it, is refused as "does not contain the file …" (not on Windows): error message,
 *     entries of outDir.
 * 32. A file path that climbs out of the unpacked folder is refused the same way, even where a
 *     file is there: error message, entries of outDir.
 * 33. When the second of two archives fails, the tool from the first is not installed either:
 *     entries of outDir.
 * 34. A failing run leaves the sidecars of an earlier successful run untouched: sidecar contents,
 *     entries of outDir.
 *
 * CLI scripts/fetch-ffmpeg.mjs
 * 35. Installs the target's sidecars into --out from --manifest: exit code, entries of --out,
 *     stdout names the installed files.
 * 36. Accepts the `--target=<triple>` form: exit code, entries of --out.
 * 37. A checksum mismatch exits with 1: exit code, stderr has "checksum", the expected and the
 *     actual digest, no sidecar in --out.
 * 38. A --manifest that is missing or not JSON exits with 1: exit code, stderr has "The manifest
 *     <file> cannot be read", entries of --out.
 * 39. An unknown --target exits non-zero: exit code, stderr lists the supported triples.
 * 40. An unknown option exits non-zero: exit code, a usage line on stderr.
 * 41. An option without its value exits non-zero: exit code, a usage line on stderr.
 *
 * The repository's files
 * 42. scripts/ffmpeg-builds.json has a valid entry for all four triples, only pinned https URLs,
 *     one version, and `.exe` paths exactly for Windows: buildFor, URLs, versions, `files`.
 * 43. src-tauri/tauri.release.conf.json bundles ffmpeg and ffprobe: `bundle.externalBin`.
 * 44. src-tauri/tauri.conf.json bundles no sidecar, so development builds need no download:
 *     absence of `externalBin`.
 * 45. src-tauri/capabilities/default.json grants exactly the core defaults, so the webview cannot
 *     open a dialog by itself: `permissions`.
 * 46. The UI has no dialog and no list of video extensions of its own: `VIDEO_EXTENSIONS` in
 *     ui/src/backend.ts, `@tauri-apps/plugin-dialog` in package.json.
 * 47. src-tauri/Cargo.toml leaves tauri's `protocol-asset` feature off: files reach the UI through
 *     the app's own `media` scheme (issue #119): `features` of the `tauri` dependency.
 * 48. src-tauri/tauri.conf.json has no asset protocol (what the `media` scheme serves is tested
 *     in src-tauri/src/media_scheme.rs): `app.security.assetProtocol` absent.
 * 49. The CSP lets images come from the `media` scheme (`media:` and `http://media.localhost`)
 *     and no longer from the asset protocol: tokens of the `img-src` directive. (The capability
 *     list stays as it is: scenario 45.)
 * 50. The error kinds are the same in Rust and in the UI, `media_timed_out` among the eleven: wire
 *     names in `ErrorKind::as_str` in crates/vc-core/src/error.rs and the `ErrorKind` union in
 *     ui/src/backend.ts.
 * 51. The CSP lets the preview's `<video>` load from the `media` scheme (`media:` and
 *     `http://media.localhost`) and not from the asset protocol: tokens of the `media-src`
 *     directive.
 *
 * Only paths the user dropped or picked (issue #78; src-tauri/src/lib.rs is read as text)
 * 52. Every command that takes a `path` or `paths` as text checks it, except the two that only
 *     name a job to cancel; the five known ones are among them: `.check(` in each body.
 * 53. Paths become chosen in Rust only: `pick_files` and `pick_folders` take no path from the
 *     webview, no other command adds one, and no event the webview could send is listened to:
 *     parameters, `.add(` in the bodies, `listen` calls for `tauri://` events. Only `pick_output`
 *     keeps an export target, the one its Save dialog returned: `.keep(` in the bodies.
 *
 * The webview cannot send data out (issue #94)
 * 54. The CSP forbids forms, another base URL, plug-ins and being framed: tokens of
 *     `form-action`, `base-uri`, `object-src` and `frame-ancestors`.
 * 55. The one window is created by the app, which is where its guards are set, and not from
 *     src-tauri/tauri.conf.json: `app.windows`, its `create`.
 * 56. src-tauri/src/lib.rs guards where the webview goes and that it opens no window and saves no
 *     file: calls to `on_navigation`, `on_new_window` and `on_download`.
 */
import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, readdir, readFile, rm, stat, symlink, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import process from "node:process";
import { describe, it } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

const SCRIPTS = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.dirname(SCRIPTS);
const CLI = path.join(SCRIPTS, "fetch-ffmpeg.mjs");
const LIB = pathToFileURL(path.join(SCRIPTS, "lib", "ffmpeg-builds.mjs")).href;

const MAC_ARM = "aarch64-apple-darwin";
const MAC_INTEL = "x86_64-apple-darwin";
const WINDOWS = "x86_64-pc-windows-msvc";
const LINUX = "x86_64-unknown-linux-gnu";
const SUPPORTED = [MAC_ARM, MAC_INTEL, WINDOWS, LINUX];

const DIGEST_A = "a".repeat(64);
const DIGEST_B = "b".repeat(64);

/** Imported in each test rather than at the top, so that each test fails on its own. */
function builds() {
  return import(LIB);
}

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

/** A fresh directory under the OS temp dir, removed when the test ends. */
async function tempDir(t) {
  const dir = await mkdtemp(path.join(tmpdir(), "vc-fetch-ffmpeg-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

/** A temp root for archives and manifests, with an empty `out` directory beside them. */
async function workspace(t) {
  const root = await tempDir(t);
  const out = path.join(root, "out");
  await mkdir(out);
  return { root, out };
}

async function entries(dir) {
  return (await readdir(dir)).sort();
}

/** What a successful run leaves in outDir: the stamp and the two sidecars. */
function installedEntries(triple, exe = "") {
  return [`fetched-${triple}.json`, `ffmpeg-${triple}${exe}`, `ffprobe-${triple}${exe}`].sort();
}

function readSidecar(out, name) {
  return readFile(path.join(out, name), "utf8");
}

/**
 * Packs `contents` (path inside the archive → file content) into a .tar.gz with the system tar,
 * the way a release is packed, and returns its bytes. The files are not executable, so the
 * installer has to make them so. A content of `{ symlink: target }` packs a symbolic link to
 * `target` instead of a file (not on Windows).
 */
async function packArchive(root, contents) {
  const staging = await mkdtemp(path.join(root, "staging-"));
  for (const [inside, content] of Object.entries(contents)) {
    const file = path.join(staging, ...inside.split("/"));
    await mkdir(path.dirname(file), { recursive: true });
    if (typeof content === "object") await symlink(content.symlink, file);
    else await writeFile(file, content, { mode: 0o644 });
  }
  const topLevel = [...new Set(Object.keys(contents).map((inside) => inside.split("/")[0]))];
  const archive = `${staging}.tar.gz`;
  // Relative paths only: GNU tar reads a Windows drive letter as a remote host.
  execFileSync("tar", ["-czf", `../${path.basename(archive)}`, ...topLevel], {
    cwd: staging,
    // Keeps macOS tar from adding `._*` metadata files.
    env: { ...process.env, COPYFILE_DISABLE: "1" },
  });
  const bytes = await readFile(archive);
  await rm(staging, { recursive: true, force: true });
  await rm(archive, { force: true });
  return bytes;
}

/**
 * The Linux and Windows shape: one archive, both tools in `ffmpeg-build/bin/` next to files the
 * installer must leave alone.
 */
function bundledRelease({ version = "9.1", exe = "" } = {}) {
  const bin = "ffmpeg-build/bin";
  return {
    contents: {
      [`${bin}/ffmpeg${exe}`]: `fake ffmpeg ${version}\n`,
      [`${bin}/ffprobe${exe}`]: `fake ffprobe ${version}\n`,
      [`${bin}/ffplay${exe}`]: `fake ffplay ${version}\n`,
      "ffmpeg-build/LICENSE.txt": "GPL\n",
    },
    files: { ffmpeg: `${bin}/ffmpeg${exe}`, ffprobe: `${bin}/ffprobe${exe}` },
  };
}

/** The macOS shape: one archive per tool, the tool at the top. */
function singleToolRelease(tool, version = "9.1") {
  return { contents: { [tool]: `fake ${tool} ${version}\n` }, files: { [tool]: tool } };
}

function manifestFor(triple, downloads) {
  return { targets: { [triple]: { version: "9.1", downloads } } };
}

/** A local HTTP server for the downloads that counts the requests per path. */
async function startServer(t) {
  const routes = new Map();
  const counts = new Map();
  const server = createServer((request, response) => {
    counts.set(request.url, (counts.get(request.url) ?? 0) + 1);
    const route = routes.get(request.url) ?? { status: 404, headers: {}, body: "not found" };
    response.writeHead(route.status, route.headers).end(route.body);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => {
    server.closeAllConnections();
    return new Promise((resolve) => server.close(resolve));
  });
  const { port } = server.address();
  return {
    url: (urlPath) => `http://127.0.0.1:${port}${urlPath}`,
    serve(urlPath, bytes) {
      routes.set(urlPath, {
        status: 200,
        headers: { "content-type": "application/octet-stream" },
        body: bytes,
      });
    },
    respond(urlPath, status) {
      routes.set(urlPath, { status, headers: {}, body: "" });
    },
    redirect(urlPath, location) {
      routes.set(urlPath, { status: 302, headers: { location }, body: "" });
    },
    requests: (urlPath) => counts.get(urlPath) ?? 0,
  };
}

/** Serves `bytes` at `urlPath` and returns the manifest's download entry for them. */
function serveDownload(server, urlPath, bytes, files) {
  server.serve(urlPath, bytes);
  return { url: server.url(urlPath), sha256: sha256(bytes), files };
}

/** Packs a release, serves it at `urlPath` and returns its download entry. */
async function publish(server, root, urlPath, release) {
  const bytes = await packArchive(root, release.contents);
  return serveDownload(server, urlPath, bytes, release.files);
}

/** Runs the CLI as a child process, without blocking the test's server. */
function runCli(args) {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [CLI, ...args], { cwd: REPO, timeout: 60_000 });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8").on("data", (chunk) => (stdout += chunk));
    child.stderr.setEncoding("utf8").on("data", (chunk) => (stderr += chunk));
    child.on("error", reject);
    child.on("close", (code) => resolve({ code, stdout, stderr }));
  });
}

/** A manifest for buildFor: Linux with one archive, macOS arm with one archive per tool. */
function validManifest() {
  return {
    targets: {
      [LINUX]: {
        version: "9.1",
        downloads: [
          {
            url: "https://example.test/linux.tar.xz",
            sha256: DIGEST_A,
            files: { ffmpeg: "build/bin/ffmpeg", ffprobe: "build/bin/ffprobe" },
          },
        ],
      },
      [MAC_ARM]: {
        version: "9.1",
        downloads: [
          { url: "https://example.test/one.zip", sha256: DIGEST_A, files: { ffmpeg: "ffmpeg" } },
          { url: "https://example.test/two.zip", sha256: DIGEST_B, files: { ffprobe: "ffprobe" } },
        ],
      },
    },
  };
}

describe("targetTriple", () => {
  for (const [platform, arch, triple] of [
    ["darwin", "arm64", MAC_ARM],
    ["darwin", "x64", MAC_INTEL],
    ["win32", "x64", WINDOWS],
    ["linux", "x64", LINUX],
  ]) {
    it(`maps ${platform}/${arch} to ${triple}`, async () => {
      const { targetTriple } = await builds();

      assert.equal(targetTriple(platform, arch), triple);
    });
  }

  // Neither part of these pairs appears in a supported triple, so the message must name them.
  for (const [platform, arch] of [
    ["freebsd", "x64"],
    ["win32", "arm64"],
  ]) {
    it(`throws for ${platform}/${arch}, naming it and listing the supported triples`, async () => {
      const { targetTriple } = await builds();

      assert.throws(
        () => targetTriple(platform, arch),
        (error) => {
          assert.ok(error instanceof Error);
          assert.ok(error.message.includes(platform), error.message);
          assert.ok(error.message.includes(arch), error.message);
          for (const triple of SUPPORTED) assert.ok(error.message.includes(triple), error.message);
          return true;
        },
      );
    });
  }
});

describe("sidecarFileName", () => {
  for (const [tool, triple, name] of [
    ["ffmpeg", MAC_ARM, "ffmpeg-aarch64-apple-darwin"],
    ["ffprobe", MAC_INTEL, "ffprobe-x86_64-apple-darwin"],
    ["ffmpeg", WINDOWS, "ffmpeg-x86_64-pc-windows-msvc.exe"],
    ["ffprobe", WINDOWS, "ffprobe-x86_64-pc-windows-msvc.exe"],
    ["ffprobe", LINUX, "ffprobe-x86_64-unknown-linux-gnu"],
  ]) {
    it(`names ${tool} for ${triple} ${name}`, async () => {
      const { sidecarFileName } = await builds();

      assert.equal(sidecarFileName(tool, triple), name);
    });
  }

  for (const tool of ["ffplay", ""]) {
    it(`throws for the tool ${JSON.stringify(tool)}`, async () => {
      const { sidecarFileName } = await builds();

      assert.throws(() => sidecarFileName(tool, LINUX), Error);
    });
  }
});

describe("buildFor", () => {
  it("returns the entry of a triple with one archive for both tools", async () => {
    const { buildFor } = await builds();
    const manifest = validManifest();

    assert.deepEqual(buildFor(manifest, LINUX), manifest.targets[LINUX]);
  });

  it("returns the entry of a triple with one archive per tool", async () => {
    const { buildFor } = await builds();
    const manifest = validManifest();

    assert.deepEqual(buildFor(manifest, MAC_ARM), manifest.targets[MAC_ARM]);
  });

  it("throws for a triple the manifest lacks, naming it and the available triples", async () => {
    const { buildFor } = await builds();

    assert.throws(
      () => buildFor(validManifest(), WINDOWS),
      (error) => {
        assert.ok(error.message.includes(WINDOWS), error.message);
        assert.ok(error.message.includes(LINUX), error.message);
        assert.ok(error.message.includes(MAC_ARM), error.message);
        return true;
      },
    );
  });

  it("throws naming ffprobe when no download provides it", async () => {
    const { buildFor } = await builds();
    const manifest = validManifest();
    manifest.targets[MAC_ARM].downloads.pop();

    assert.throws(() => buildFor(manifest, MAC_ARM), /ffprobe/);
  });

  it("throws naming ffmpeg when two downloads provide it", async () => {
    const { buildFor } = await builds();
    const manifest = validManifest();
    manifest.targets[MAC_ARM].downloads[1].files = { ffmpeg: "ffmpeg", ffprobe: "ffprobe" };

    assert.throws(() => buildFor(manifest, MAC_ARM), /ffmpeg/);
  });

  for (const [name, digest] of [
    ["uppercase", "A".repeat(64)],
    ["63 characters", "a".repeat(63)],
    ["65 characters", "a".repeat(65)],
    ["not hex", "g".repeat(64)],
  ]) {
    it(`throws for a sha256 that is ${name}, also in the second download`, async () => {
      const { buildFor } = await builds();
      const manifest = validManifest();
      manifest.targets[MAC_ARM].downloads[1].sha256 = digest;

      assert.throws(() => buildFor(manifest, MAC_ARM), Error);
    });
  }

  for (const url of [
    "http://example.test/linux.tar.xz",
    "http://127.0.0.1.example.test/linux.tar.xz",
    "ftp://example.test/linux.tar.xz",
    "file:///srv/linux.tar.xz",
  ]) {
    it(`throws for the URL ${url}`, async () => {
      const { buildFor } = await builds();
      const manifest = validManifest();
      manifest.targets[LINUX].downloads[0].url = url;

      assert.throws(() => buildFor(manifest, LINUX), Error);
    });
  }

  for (const url of ["http://127.0.0.1:8080/linux.tar.gz", "http://localhost:8080/linux.tar.gz"]) {
    it(`accepts the local test URL ${url}`, async () => {
      const { buildFor } = await builds();
      const manifest = validManifest();
      manifest.targets[LINUX].downloads[0].url = url;

      assert.equal(buildFor(manifest, LINUX).downloads[0].url, url);
    });
  }
});

describe("sha256OfFile", () => {
  for (const [name, bytes, digest] of [
    [
      "abc",
      Buffer.from("abc"),
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    ],
    ["an empty file", Buffer.alloc(0), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"],
  ]) {
    it(`digests ${name}`, async (t) => {
      const { sha256OfFile } = await builds();
      const file = path.join(await tempDir(t), "input.bin");
      await writeFile(file, bytes);

      assert.equal(await sha256OfFile(file), digest);
    });
  }

  it("digests a file larger than a read chunk", async (t) => {
    const { sha256OfFile } = await builds();
    const bytes = Buffer.alloc(1024 * 1024 + 1);
    for (let i = 0; i < bytes.length; i++) bytes[i] = i % 251;
    const file = path.join(await tempDir(t), "large.bin");
    await writeFile(file, bytes);

    assert.equal(await sha256OfFile(file), sha256(bytes));
  });

  it("rejects for a missing file", async (t) => {
    const { sha256OfFile } = await builds();
    const file = path.join(await tempDir(t), "missing.bin");

    await assert.rejects(sha256OfFile(file));
  });
});

describe("verifyChecksum", () => {
  it("resolves when the digest matches", async (t) => {
    const { verifyChecksum } = await builds();
    const file = path.join(await tempDir(t), "build.tar.xz");
    await writeFile(file, "abc");

    await verifyChecksum(file, sha256("abc"));
  });

  it("rejects naming the file, the expected and the actual digest", async (t) => {
    const { verifyChecksum } = await builds();
    const file = path.join(await tempDir(t), "build.tar.xz");
    await writeFile(file, "abc");

    await assert.rejects(verifyChecksum(file, DIGEST_A), (error) => {
      assert.ok(error instanceof Error);
      assert.ok(error.message.includes("build.tar.xz"), error.message);
      assert.ok(error.message.includes(DIGEST_A), error.message);
      assert.ok(error.message.includes(sha256("abc")), error.message);
      return true;
    });
  });
});

describe("fetchFfmpeg", () => {
  it("installs both tools from one archive as executable sidecars and leaves only them and the stamp", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const download = await publish(server, root, "/linux.tar.gz", bundledRelease());

    await fetchFfmpeg({
      manifest: manifestFor(LINUX, [download]),
      triple: LINUX,
      outDir: out,
      log: () => {},
    });

    assert.deepEqual(await entries(out), installedEntries(LINUX));
    assert.equal(await readSidecar(out, `ffmpeg-${LINUX}`), "fake ffmpeg 9.1\n");
    assert.equal(await readSidecar(out, `ffprobe-${LINUX}`), "fake ffprobe 9.1\n");
    if (process.platform !== "win32") {
      for (const name of [`ffmpeg-${LINUX}`, `ffprobe-${LINUX}`]) {
        assert.equal((await stat(path.join(out, name))).mode & 0o777, 0o755, name);
      }
    }
  });

  it("installs both tools from one archive per tool, without a log function", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const ffmpeg = await publish(server, root, "/ffmpeg.tar.gz", singleToolRelease("ffmpeg"));
    const ffprobe = await publish(server, root, "/ffprobe.tar.gz", singleToolRelease("ffprobe"));

    await fetchFfmpeg({ manifest: manifestFor(MAC_ARM, [ffmpeg, ffprobe]), triple: MAC_ARM, outDir: out });

    assert.deepEqual(await entries(out), installedEntries(MAC_ARM));
    assert.equal(await readSidecar(out, `ffmpeg-${MAC_ARM}`), "fake ffmpeg 9.1\n");
    assert.equal(await readSidecar(out, `ffprobe-${MAC_ARM}`), "fake ffprobe 9.1\n");
  });

  it("installs .exe sidecars for a Windows triple", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const download = await publish(server, root, "/win64.tar.gz", bundledRelease({ exe: ".exe" }));

    await fetchFfmpeg({ manifest: manifestFor(WINDOWS, [download]), triple: WINDOWS, outDir: out });

    assert.deepEqual(await entries(out), installedEntries(WINDOWS, ".exe"));
    assert.equal(await readSidecar(out, `ffmpeg-${WINDOWS}.exe`), "fake ffmpeg 9.1\n");
    assert.equal(await readSidecar(out, `ffprobe-${WINDOWS}.exe`), "fake ffprobe 9.1\n");
  });

  it("follows a redirect to the archive, as GitHub release downloads need", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const stored = await publish(server, root, "/objects/linux.tar.gz", bundledRelease());
    server.redirect("/releases/download/linux.tar.gz", "/objects/linux.tar.gz");
    const download = { ...stored, url: server.url("/releases/download/linux.tar.gz") };

    await fetchFfmpeg({ manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out });

    assert.equal(server.requests("/objects/linux.tar.gz"), 1);
    assert.equal(await readSidecar(out, `ffmpeg-${LINUX}`), "fake ffmpeg 9.1\n");
  });
});

describe("fetchFfmpeg when the sidecars are already there", () => {
  it("downloads nothing for the same entry and logs that it is up to date", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const download = await publish(server, root, "/linux.tar.gz", bundledRelease());
    const lines = [];
    const options = {
      manifest: manifestFor(LINUX, [download]),
      triple: LINUX,
      outDir: out,
      log: (line) => lines.push(line),
    };
    await fetchFfmpeg(options);
    assert.equal(server.requests("/linux.tar.gz"), 1);
    lines.length = 0;

    await fetchFfmpeg(options);

    assert.equal(server.requests("/linux.tar.gz"), 1);
    assert.ok(
      lines.some((line) => /up to date/i.test(line)),
      `log lines: ${JSON.stringify(lines)}`,
    );
    assert.deepEqual(await entries(out), installedEntries(LINUX));
  });

  for (const [what, name] of [
    ["the ffprobe sidecar", `ffprobe-${LINUX}`],
    ["the stamp", `fetched-${LINUX}.json`],
  ]) {
    it(`downloads again when ${what} is missing`, async (t) => {
      const { fetchFfmpeg } = await builds();
      const { root, out } = await workspace(t);
      const server = await startServer(t);
      const download = await publish(server, root, "/linux.tar.gz", bundledRelease());
      const options = { manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out };
      await fetchFfmpeg(options);
      await rm(path.join(out, name));

      await fetchFfmpeg(options);

      assert.equal(server.requests("/linux.tar.gz"), 2);
      assert.deepEqual(await entries(out), installedEntries(LINUX));
    });
  }

  it("downloads and installs a new build at the same URL when the sha256 changes", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const old = await publish(server, root, "/linux.tar.gz", bundledRelease({ version: "9.1" }));
    await fetchFfmpeg({ manifest: manifestFor(LINUX, [old]), triple: LINUX, outDir: out });
    const rebuilt = await publish(server, root, "/linux.tar.gz", bundledRelease({ version: "9.2" }));
    assert.notEqual(rebuilt.sha256, old.sha256, "premise: the new build differs");

    await fetchFfmpeg({ manifest: manifestFor(LINUX, [rebuilt]), triple: LINUX, outDir: out });

    assert.equal(server.requests("/linux.tar.gz"), 2);
    assert.equal(await readSidecar(out, `ffmpeg-${LINUX}`), "fake ffmpeg 9.2\n");
    assert.equal(await readSidecar(out, `ffprobe-${LINUX}`), "fake ffprobe 9.2\n");
  });

  it("downloads again when the URL changes", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const release = bundledRelease();
    const bytes = await packArchive(root, release.contents);
    const first = serveDownload(server, "/linux.tar.gz", bytes, release.files);
    await fetchFfmpeg({ manifest: manifestFor(LINUX, [first]), triple: LINUX, outDir: out });
    // The same bytes, so only the URL differs.
    const moved = serveDownload(server, "/mirror/linux.tar.gz", bytes, release.files);

    await fetchFfmpeg({ manifest: manifestFor(LINUX, [moved]), triple: LINUX, outDir: out });

    assert.equal(server.requests("/mirror/linux.tar.gz"), 1);
    assert.deepEqual(await entries(out), installedEntries(LINUX));
  });
});

describe("fetchFfmpeg with pinned digests of the installed programs", () => {
  /** A Linux manifest whose entry also pins what the two installed programs must be. */
  async function pinned(t, installed) {
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const download = await publish(server, root, "/linux.tar.gz", bundledRelease());
    const manifest = manifestFor(LINUX, [download]);
    manifest.targets[LINUX].installed = {
      ffmpeg: sha256(Buffer.from("fake ffmpeg 9.1\n")),
      ffprobe: sha256(Buffer.from("fake ffprobe 9.1\n")),
      ...installed,
    };
    return { server, out, options: { manifest, triple: LINUX, outDir: out } };
  }

  it("installs programs that match their pinned digests", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { out, options } = await pinned(t);

    await fetchFfmpeg(options);

    assert.deepEqual(await entries(out), installedEntries(LINUX));
  });

  it("rejects an unpacked program that differs from its pinned digest, and installs nothing", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { out, options } = await pinned(t, { ffprobe: DIGEST_B });

    await assert.rejects(fetchFfmpeg(options), (error) => {
      assert.match(error.message, /ffprobe/);
      assert.ok(error.message.includes(DIGEST_B), error.message);
      assert.ok(error.message.includes(sha256(Buffer.from("fake ffprobe 9.1\n"))), error.message);
      return true;
    });
    assert.deepEqual(await entries(out), []);
  });

  it("downloads nothing and logs that it is up to date when the programs are intact", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { server, out, options } = await pinned(t);
    await fetchFfmpeg(options);
    assert.equal(server.requests("/linux.tar.gz"), 1, "premise: the first run downloaded");
    const lines = [];

    await fetchFfmpeg({ ...options, log: (line) => lines.push(line) });

    assert.equal(server.requests("/linux.tar.gz"), 1);
    assert.ok(
      lines.some((line) => /up to date/i.test(line)),
      `log lines: ${JSON.stringify(lines)}`,
    );
    assert.deepEqual(await entries(out), installedEntries(LINUX));
  });

  it("notices a program that was replaced after it was installed, and fetches again", async (t) => {
    // The stamp alone cannot tell: whoever can replace the program can leave the stamp alone.
    const { fetchFfmpeg } = await builds();
    const { server, out, options } = await pinned(t);
    await fetchFfmpeg(options);
    await writeFile(path.join(out, `ffmpeg-${LINUX}`), "not what was verified\n");
    const lines = [];

    await fetchFfmpeg({ ...options, log: (line) => lines.push(line) });

    assert.equal(server.requests("/linux.tar.gz"), 2);
    assert.equal(await readSidecar(out, `ffmpeg-${LINUX}`), "fake ffmpeg 9.1\n");
    assert.ok(!lines.some((line) => /up to date/i.test(line)), JSON.stringify(lines));
  });

  it("refuses a manifest whose pinned digests do not cover both programs", async () => {
    const { buildFor } = await builds();
    for (const installed of [{ ffmpeg: DIGEST_A }, { ffmpeg: DIGEST_A, ffprobe: "abc" }]) {
      const manifest = validManifest();
      manifest.targets[LINUX].installed = installed;

      assert.throws(() => buildFor(manifest, LINUX), Error, JSON.stringify(installed));
    }
  });
});

describe("fetchFfmpeg failures", () => {
  for (const status of [404, 500]) {
    it(`rejects naming the URL and the status for HTTP ${status}, and installs nothing`, async (t) => {
      const { fetchFfmpeg } = await builds();
      const { out } = await workspace(t);
      const server = await startServer(t);
      server.respond("/linux.tar.gz", status);
      const url = server.url("/linux.tar.gz");
      const download = { url, sha256: DIGEST_A, files: bundledRelease().files };

      await assert.rejects(
        fetchFfmpeg({ manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out }),
        (error) => {
          assert.ok(error.message.includes(url), error.message);
          assert.ok(error.message.includes(String(status)), error.message);
          return true;
        },
      );
      assert.deepEqual(await entries(out), []);
    });
  }

  it("rejects a checksum mismatch naming the expected and the actual digest, and installs nothing", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const served = await publish(server, root, "/linux.tar.gz", bundledRelease());
    const download = { ...served, sha256: DIGEST_A };

    await assert.rejects(
      fetchFfmpeg({ manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out }),
      (error) => {
        assert.ok(error.message.includes(DIGEST_A), error.message);
        assert.ok(error.message.includes(served.sha256), error.message);
        return true;
      },
    );
    assert.deepEqual(await entries(out), []);
  });

  it("verifies the checksum before unpacking", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { out } = await workspace(t);
    const server = await startServer(t);
    // Not an archive: if tar ran first, the run would fail on tar instead of the checksum.
    const garbage = Buffer.from("this is not an archive\n");
    server.serve("/linux.tar.gz", garbage);
    const download = { url: server.url("/linux.tar.gz"), sha256: DIGEST_A, files: bundledRelease().files };

    await assert.rejects(
      fetchFfmpeg({ manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out }),
      (error) => {
        assert.ok(error.message.includes(DIGEST_A), error.message);
        assert.ok(error.message.includes(sha256(garbage)), error.message);
        return true;
      },
    );
    assert.deepEqual(await entries(out), []);
  });

  it("rejects naming a file the archive lacks, and installs nothing", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const release = bundledRelease();
    delete release.contents["ffmpeg-build/bin/ffprobe"];
    const download = await publish(server, root, "/linux.tar.gz", release);

    await assert.rejects(
      fetchFfmpeg({ manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out }),
      // Either separator: the message may name the file as a path on this system.
      /ffmpeg-build[\\/]bin[\\/]ffprobe/,
    );
    assert.deepEqual(await entries(out), []);
  });

  // A link would have the copy follow it to whatever it points at on the building machine.
  for (const [where, target] of [
    ["to a file inside the archive", () => "../LICENSE.txt"],
    ["to a file outside the archive", (root) => path.join(root, "outside.txt")],
  ]) {
    it(
      `refuses a file that is a symlink ${where}, and installs nothing`,
      { skip: process.platform === "win32" && "packing a symlink needs privileges on Windows" },
      async (t) => {
        const { fetchFfmpeg } = await builds();
        const { root, out } = await workspace(t);
        await writeFile(path.join(root, "outside.txt"), "not from the archive\n");
        const server = await startServer(t);
        const release = bundledRelease();
        release.contents["ffmpeg-build/bin/ffmpeg"] = { symlink: target(root) };
        const bytes = await packArchive(root, release.contents);
        const listing = execFileSync("tar", ["-tvzf", "-"], { input: bytes, encoding: "utf8" });
        assert.match(listing, /ffmpeg-build\/bin\/ffmpeg -> /, "premise: the archive holds a link");
        const download = serveDownload(server, "/linux.tar.gz", bytes, release.files);

        await assert.rejects(
          fetchFfmpeg({ manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out }),
          (error) => {
            assert.ok(
              error.message.includes("does not contain the file ffmpeg-build/bin/ffmpeg"),
              error.message,
            );
            return true;
          },
        );
        assert.deepEqual(await entries(out), []);
      },
    );
  }

  it("refuses a file path that climbs out of the unpacked folder, and installs nothing", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const release = bundledRelease();
    // `download-0` is where the archive itself is saved, beside the unpacked folder: a regular
    // file is there, so only the check for climbing out can refuse it.
    release.files.ffmpeg = "../download-0";
    const download = await publish(server, root, "/linux.tar.gz", release);

    await assert.rejects(
      fetchFfmpeg({ manifest: manifestFor(LINUX, [download]), triple: LINUX, outDir: out }),
      (error) => {
        assert.ok(error.message.includes("does not contain the file ../download-0"), error.message);
        return true;
      },
    );
    assert.deepEqual(await entries(out), []);
  });

  it("installs neither tool when the second of two archives fails", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const ffmpeg = await publish(server, root, "/ffmpeg.tar.gz", singleToolRelease("ffmpeg"));
    server.respond("/ffprobe.tar.gz", 404);
    const ffprobe = {
      url: server.url("/ffprobe.tar.gz"),
      sha256: DIGEST_B,
      files: singleToolRelease("ffprobe").files,
    };

    await assert.rejects(
      fetchFfmpeg({ manifest: manifestFor(MAC_ARM, [ffmpeg, ffprobe]), triple: MAC_ARM, outDir: out }),
    );

    assert.equal(server.requests("/ffmpeg.tar.gz"), 1, "premise: the first archive was fetched");
    assert.deepEqual(await entries(out), []);
  });

  it("leaves the sidecars of an earlier successful run untouched", async (t) => {
    const { fetchFfmpeg } = await builds();
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const good = await publish(server, root, "/linux-9.1.tar.gz", bundledRelease({ version: "9.1" }));
    await fetchFfmpeg({ manifest: manifestFor(LINUX, [good]), triple: LINUX, outDir: out });
    const served = await publish(server, root, "/linux-9.2.tar.gz", bundledRelease({ version: "9.2" }));
    const corrupt = { ...served, sha256: DIGEST_A };

    await assert.rejects(
      fetchFfmpeg({ manifest: manifestFor(LINUX, [corrupt]), triple: LINUX, outDir: out }),
    );

    assert.equal(server.requests("/linux-9.2.tar.gz"), 1, "premise: the new build was fetched");
    assert.equal(await readSidecar(out, `ffmpeg-${LINUX}`), "fake ffmpeg 9.1\n");
    assert.equal(await readSidecar(out, `ffprobe-${LINUX}`), "fake ffprobe 9.1\n");
    // The stamp may stay or go; nothing else may be left behind.
    const leftovers = (await entries(out)).filter((name) => !installedEntries(LINUX).includes(name));
    assert.deepEqual(leftovers, []);
  });
});

describe("CLI scripts/fetch-ffmpeg.mjs", () => {
  async function writeManifest(root, manifest) {
    const file = path.join(root, "ffmpeg-builds.json");
    await writeFile(file, JSON.stringify(manifest));
    return file;
  }

  /** A manifest with every supported triple, whose downloads only reach the test server. */
  function unreachableManifest(server) {
    const targets = {};
    for (const triple of SUPPORTED) {
      targets[triple] = manifestFor(triple, [
        { url: server.url("/gone.tar.gz"), sha256: DIGEST_A, files: { ffmpeg: "ffmpeg" } },
        { url: server.url("/gone.tar.gz"), sha256: DIGEST_B, files: { ffprobe: "ffprobe" } },
      ]).targets[triple];
    }
    return { targets };
  }

  it("installs the target's sidecars into --out and names them on stdout", async (t) => {
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const download = await publish(server, root, "/linux.tar.gz", bundledRelease());
    const manifest = await writeManifest(root, manifestFor(LINUX, [download]));

    const result = await runCli(["--target", LINUX, "--manifest", manifest, "--out", out]);

    assert.equal(result.code, 0, `stderr: ${result.stderr}`);
    assert.deepEqual(await entries(out), installedEntries(LINUX));
    assert.ok(result.stdout.includes(`ffmpeg-${LINUX}`), `stdout: ${result.stdout}`);
    assert.ok(result.stdout.includes(`ffprobe-${LINUX}`), `stdout: ${result.stdout}`);
  });

  it("accepts the --target=<triple> form", async (t) => {
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const download = await publish(server, root, "/linux.tar.gz", bundledRelease());
    const manifest = await writeManifest(root, manifestFor(LINUX, [download]));

    const result = await runCli([`--target=${LINUX}`, "--manifest", manifest, "--out", out]);

    assert.equal(result.code, 0, `stderr: ${result.stderr}`);
    assert.deepEqual(await entries(out), installedEntries(LINUX));
  });

  for (const [what, write] of [
    ["is missing", async () => {}],
    ["is not JSON", (file) => writeFile(file, "{ not json")],
  ]) {
    it(`exits with 1 when the --manifest ${what}, naming the file`, async (t) => {
      const { root, out } = await workspace(t);
      const manifest = path.join(root, "ffmpeg-builds.json");
      await write(manifest);

      const result = await runCli(["--target", LINUX, "--manifest", manifest, "--out", out]);

      assert.equal(result.code, 1, `stderr: ${result.stderr}`);
      assert.ok(
        result.stderr.includes(`The manifest ${manifest} cannot be read`),
        `stderr: ${result.stderr}`,
      );
      assert.deepEqual(await entries(out), []);
    });
  }

  it("exits with 1 on a checksum mismatch, naming both digests, and installs nothing", async (t) => {
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const served = await publish(server, root, "/linux.tar.gz", bundledRelease());
    const manifest = await writeManifest(root, manifestFor(LINUX, [{ ...served, sha256: DIGEST_A }]));

    const result = await runCli(["--target", LINUX, "--manifest", manifest, "--out", out]);

    assert.equal(result.code, 1, `stderr: ${result.stderr}`);
    assert.match(result.stderr, /checksum/i);
    assert.ok(result.stderr.includes(DIGEST_A), `stderr: ${result.stderr}`);
    assert.ok(result.stderr.includes(served.sha256), `stderr: ${result.stderr}`);
    const sidecars = (await entries(out)).filter((name) => /^ff(mpeg|probe)-/.test(name));
    assert.deepEqual(sidecars, []);
  });

  it("exits non-zero for an unknown --target and lists the supported triples", async (t) => {
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const manifest = await writeManifest(root, unreachableManifest(server));

    const result = await runCli(["--target", "sparc-sun-solaris", "--manifest", manifest, "--out", out]);

    assert.notEqual(result.code, 0);
    for (const triple of SUPPORTED) {
      assert.ok(result.stderr.includes(triple), `stderr: ${result.stderr}`);
    }
  });

  it("exits non-zero for an unknown option with a usage line", async (t) => {
    const { root, out } = await workspace(t);
    const server = await startServer(t);
    const manifest = await writeManifest(root, unreachableManifest(server));

    // Every other option is given, so even a CLI that ignored --bogus could not reach the network.
    const result = await runCli(["--bogus", "--target", LINUX, "--manifest", manifest, "--out", out]);

    assert.notEqual(result.code, 0);
    assert.match(result.stderr, /usage/i);
  });

  for (const option of ["--target", "--manifest", "--out"]) {
    it(`exits non-zero for ${option} without its value, with a usage line`, async (t) => {
      const { root, out } = await workspace(t);
      const server = await startServer(t);
      const manifest = await writeManifest(root, unreachableManifest(server));
      const given = { "--target": LINUX, "--manifest": manifest, "--out": out };
      delete given[option];

      // The option comes last, so its value is missing rather than taken from the next option.
      const result = await runCli([...Object.entries(given).flat(), option]);

      assert.notEqual(result.code, 0);
      assert.match(result.stderr, /usage/i);
      assert.ok(result.stderr.includes(option), `stderr: ${result.stderr}`);
    });
  }
});

describe("the repository's files", () => {
  it("scripts/ffmpeg-builds.json pins one version of a valid build for every supported triple", async () => {
    const { buildFor } = await builds();
    const manifest = JSON.parse(await readFile(path.join(SCRIPTS, "ffmpeg-builds.json"), "utf8"));

    const versions = new Set();
    for (const triple of SUPPORTED) {
      const build = buildFor(manifest, triple);
      versions.add(build.version);
      // The repository's own builds are pinned down to the installed programs.
      assert.deepEqual(Object.keys(build.installed ?? {}).sort(), ["ffmpeg", "ffprobe"], triple);
      for (const download of build.downloads) {
        assert.ok(download.url.startsWith("https://"), download.url);
        assert.ok(!/latest/i.test(download.url), `not pinned: ${download.url}`);
        for (const inside of Object.values(download.files)) {
          assert.equal(inside.endsWith(".exe"), triple === WINDOWS, `${triple}: ${inside}`);
        }
      }
    }
    assert.equal(versions.size, 1, `versions: ${[...versions].join(", ")}`);
  });

  it("src-tauri/tauri.release.conf.json bundles ffmpeg and ffprobe as sidecars", async () => {
    const config = JSON.parse(
      await readFile(path.join(REPO, "src-tauri", "tauri.release.conf.json"), "utf8"),
    );

    assert.deepEqual(config.bundle.externalBin, ["binaries/ffmpeg", "binaries/ffprobe"]);
  });

  it("src-tauri/tauri.conf.json bundles no sidecar, so development builds need no download", async () => {
    const text = await readFile(path.join(REPO, "src-tauri", "tauri.conf.json"), "utf8");

    assert.equal(JSON.parse(text).bundle.externalBin, undefined);
    assert.ok(!text.includes("externalBin"));
  });

  it("src-tauri/capabilities/default.json grants exactly the core defaults", async () => {
    const capability = JSON.parse(
      await readFile(path.join(REPO, "src-tauri", "capabilities", "default.json"), "utf8"),
    );

    assert.deepEqual(capability.permissions, ["core:default"]);
  });

  it("the UI has no dialog and no list of video extensions of its own", async () => {
    const backend = await readFile(path.join(REPO, "ui", "src", "backend.ts"), "utf8");
    const manifest = JSON.parse(await readFile(path.join(REPO, "package.json"), "utf8"));

    assert.ok(!backend.includes("VIDEO_EXTENSIONS"), "VIDEO_EXTENSIONS in ui/src/backend.ts");
    const dependencies = Object.keys({ ...manifest.dependencies, ...manifest.devDependencies });
    assert.ok(
      !dependencies.includes("@tauri-apps/plugin-dialog"),
      `package.json: ${dependencies.join(", ")}`,
    );
  });

  it("src-tauri/Cargo.toml leaves tauri's protocol-asset feature off", async () => {
    const manifest = await readFile(path.join(REPO, "src-tauri", "Cargo.toml"), "utf8");

    const tauri = /^tauri\s*=\s*\{([^}]*)\}/m.exec(manifest);
    assert.ok(tauri, "no inline `tauri = { … }` dependency in src-tauri/Cargo.toml");
    const features = /features\s*=\s*\[([^\]]*)\]/.exec(tauri[1]);
    assert.ok(features, `no features for tauri: ${tauri[0]}`);
    const names = [...features[1].matchAll(/"([^"]*)"/g)].map((match) => match[1]);
    assert.ok(!names.includes("protocol-asset"), `tauri features: ${JSON.stringify(names)}`);
  });

  it("src-tauri/tauri.conf.json has no asset protocol", async () => {
    const config = JSON.parse(await readFile(path.join(REPO, "src-tauri", "tauri.conf.json"), "utf8"));

    const assetProtocol = config.app.security.assetProtocol;
    assert.equal(assetProtocol, undefined, `assetProtocol: ${JSON.stringify(assetProtocol)}`);
  });

  it("the CSP lets images come from the media scheme and not from the asset protocol", async () => {
    const config = JSON.parse(await readFile(path.join(REPO, "src-tauri", "tauri.conf.json"), "utf8"));

    const directives = config.app.security.csp.split(";").map((directive) => directive.trim().split(/\s+/));
    const imgSrc = directives.find(([name]) => name === "img-src");
    assert.ok(imgSrc, `no img-src in ${config.app.security.csp}`);
    assert.ok(imgSrc.includes("media:"), imgSrc.join(" "));
    assert.ok(imgSrc.includes("http://media.localhost"), imgSrc.join(" "));
    assert.ok(!imgSrc.includes("asset:"), imgSrc.join(" "));
    assert.ok(!imgSrc.includes("http://asset.localhost"), imgSrc.join(" "));
  });

  it("the CSP lets the preview's video load from the media scheme and not from the asset protocol", async () => {
    const config = JSON.parse(await readFile(path.join(REPO, "src-tauri", "tauri.conf.json"), "utf8"));

    const directives = config.app.security.csp.split(";").map((directive) => directive.trim().split(/\s+/));
    const mediaSrc = directives.find(([name]) => name === "media-src");
    assert.ok(mediaSrc, `no media-src in ${config.app.security.csp}`);
    assert.ok(mediaSrc.includes("media:"), mediaSrc.join(" "));
    assert.ok(mediaSrc.includes("http://media.localhost"), mediaSrc.join(" "));
    assert.ok(!mediaSrc.includes("asset:"), mediaSrc.join(" "));
    assert.ok(!mediaSrc.includes("http://asset.localhost"), mediaSrc.join(" "));
  });

  it("the error kinds are the same in Rust and in the UI, export_check_failed among the twelve", async () => {
    const rustFile = path.join("crates", "vc-core", "src", "error.rs");
    const uiFile = path.join("ui", "src", "backend.ts");
    const rustSource = await readFile(path.join(REPO, rustFile), "utf8");
    const uiSource = await readFile(path.join(REPO, uiFile), "utf8");

    // The arms of `as_str`: `ErrorKind::Io => "io",`. The tests' table uses `(kind, "name")`.
    const rust = [...rustSource.matchAll(/ErrorKind::\w+\s*=>\s*"([a-z_]+)"/g)].map((match) => match[1]);
    const union = /export type ErrorKind\s*=([^;]*);/.exec(uiSource);
    assert.ok(union, `no ErrorKind union in ${uiFile}`);
    const ui = [...union[1].matchAll(/"([a-z_]+)"/g)].map((match) => match[1]);

    assert.equal(rust.length, 12, `Rust: ${rust.join(", ")}`);
    assert.ok(rust.includes("export_check_failed"), `Rust: ${rust.join(", ")}`);
    assert.deepEqual([...ui].sort(), [...rust].sort());
  });
});

/** The app's src-tauri/src/lib.rs without its comments, which may name what the code does not do. */
async function shellSource() {
  const source = await readFile(path.join(REPO, "src-tauri", "src", "lib.rs"), "utf8");
  return source
    .replaceAll("\r\n", "\n")
    .replace(/^[ \t]*\/\/.*$/gm, "")
    .replace(/[ \t]\/\/[ \t].*$/gm, "");
}

/**
 * The Tauri commands in the Rust source `code`: the name, the text between the parentheses of the
 * signature, and the body up to the next `}` at the start of a line, as rustfmt writes it.
 */
function tauriCommands(code) {
  const signature =
    /^#\[tauri::command\b[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)[^(]*\(/gm;
  return [...code.matchAll(signature)].map((match) => {
    const paramsStart = match.index + match[0].length;
    let paramsEnd = paramsStart;
    for (let open = 1; open > 0; paramsEnd += 1) {
      assert.ok(paramsEnd < code.length, `${match[1]}: the parameters never end`);
      if (code[paramsEnd] === "(") open += 1;
      if (code[paramsEnd] === ")") open -= 1;
    }
    const end = code.indexOf("\n}", paramsEnd);
    assert.notEqual(end, -1, `${match[1]}: the body never ends`);
    return {
      name: match[1],
      params: code.slice(paramsStart, paramsEnd - 1),
      body: code.slice(paramsEnd, end),
    };
  });
}

/** The names of `commands`, sorted. */
function names(commands) {
  return commands.map((command) => command.name).sort();
}

describe("only paths the user dropped or picked", () => {
  it("every command that takes a path checks it", async () => {
    // These name a job by the path it was asked for, and touch no file.
    const onlyNameAJob = ["cancel_keyframes", "cancel_preview", "cancel_thumbnails"];
    const code = await shellSource();
    const commands = tauriCommands(code);
    // The premise: no command is written in a way the parser does not see.
    assert.equal(commands.length, code.match(/#\[tauri::command\b/g)?.length);

    // A parameter's type ends before the next single colon, the one of the next parameter.
    const takesAPath = /\bpaths?\s*:\s*(?:::|[^:])*?\b(?:String|str|PathBuf|Path)\b/;
    const withPath = commands.filter(({ params }) => takesAPath.test(params));
    for (const known of [
      "expand_paths",
      "find_cover",
      "open_preview",
      "probe_file",
      "request_keyframes",
      "request_thumbnails",
      ...onlyNameAJob,
    ]) {
      assert.ok(names(withPath).includes(known), `${known} not found in ${names(withPath).join(", ")}`);
    }
    const unchecked = withPath.filter(
      ({ name, body }) => !onlyNameAJob.includes(name) && !body.includes(".check("),
    );
    assert.deepEqual(names(unchecked), [], "commands that take a path and do not check it");
  });

  it("paths become chosen in Rust only, never by what the webview sends", async () => {
    const code = await shellSource();
    const commands = tauriCommands(code);

    // Each adds what the user picked in a dialog it opens itself, and takes no path.
    const pickers = ["pick_files", "pick_folders", "project_locate_source"];
    const picking = commands.filter(({ name }) => pickers.includes(name));
    assert.deepEqual(names(picking), pickers);
    for (const { name, params, body } of picking) {
      assert.doesNotMatch(params, /\b(?:String|str|PathBuf|Path)\b/, `${name} takes a path`);
      assert.match(body, /\.blocking_pick_(?:files?|folders)\(\)/, `${name} opens no dialog`);
    }
    // An opened project names its source: it is added only with the shape a dialog's answer has.
    const openProject = code.slice(code.indexOf("fn open_project("));
    const added = openProject.slice(0, openProject.indexOf("\n}"));
    assert.match(added, /SourceState::Same && chosen::is_plain\(/, "open_project adds any source");
    const adding = commands.filter(
      ({ name, body }) => body.includes(".add(") && !names(picking).includes(name),
    );
    assert.deepEqual(names(adding), [], "other commands that add a path");
    // Export targets too: only the Save dialog's answer is kept (`PickedTargets::keep`).
    const keeping = commands.filter(({ body }) => body.includes(".keep("));
    assert.deepEqual(names(keeping), ["pick_output"], "commands that keep an export target");
    assert.match(keeping[0].body, /\.blocking_save_file\(\)/);
    // The webview may emit any event, also one named like Tauri's own drop event.
    assert.ok(
      !/\blisten\w*\(\s*"tauri:\/\//.test(code),
      "src-tauri/src/lib.rs listens to an event the webview can send",
    );
  });
});

describe("the webview cannot send data out", () => {
  it("the CSP forbids forms, another base URL, plug-ins and being framed", async () => {
    const config = JSON.parse(await readFile(path.join(REPO, "src-tauri", "tauri.conf.json"), "utf8"));

    const directives = config.app.security.csp.split(";").map((directive) => directive.trim().split(/\s+/));
    for (const forbidden of ["form-action", "base-uri", "object-src", "frame-ancestors"]) {
      const directive = directives.find(([name]) => name === forbidden);
      assert.deepEqual(directive, [forbidden, "'none'"], `${forbidden} in ${config.app.security.csp}`);
    }
  });

  it("the one window is created by the app, where its guards are set, not from tauri.conf.json", async () => {
    const config = JSON.parse(await readFile(path.join(REPO, "src-tauri", "tauri.conf.json"), "utf8"));

    assert.equal(config.app.windows.length, 1);
    assert.equal(config.app.windows[0].create, false);
  });

  it("src-tauri/src/lib.rs guards where the webview goes and that it opens no window and saves no file", async () => {
    const code = await shellSource();

    for (const guard of [".on_navigation(", ".on_new_window(", ".on_download("]) {
      assert.ok(code.includes(guard), `no call to ${guard}…) in src-tauri/src/lib.rs`);
    }
  });
});

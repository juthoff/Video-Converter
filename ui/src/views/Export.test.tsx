/**
 * Scenarios and the attributes they check (the Export view inside ErrorProvider,
 * LibraryProvider and ExportProvider, with the backend and Tauri's `listen` faked; files are
 * added and selected through `useLibrary()`; `plan_export` answers with `nextPlan`, or with
 * `brokenPlan` when the AC-3 track is to be copied; the library plans each file it read once for
 * its badge (issue #20), so the view's own calls are those after the file was read):
 * 1. With no file selected or opened the view keeps its placeholder and plans nothing: summary
 *    text, the view's calls to `plan_export`, and no more than the library's one in all.
 * 2. With a file selected it plans it with no choices and shows its name, a row per stream with
 *    what happens to it, where it goes, what is done, the estimate and that it will play:
 *    level-2 heading, arguments of `plan_export`, list items of "Streams", value of the
 *    "Save to" field, text of the summary line.
 * 3. A file with the defaults is added in two clicks: the file in the Library, then "Add to
 *    queue": arguments of `add_export`, status text; the opened file stands in for a selected one.
 * 4. The three plan types (nothing to do, remux, full transcode) each say what is done; the full
 *    transcode shows its video options and the others do not: status text, the "Codec",
 *    "Encoder" and "Quality" controls.
 * 5. Copying the AC-3 track, which Media Player refuses, plans again with that choice and turns
 *    the summary into a warning that names the setting: arguments of `plan_export`, the alert's
 *    text, the select's value.
 * 6. The video options send what the user picks: the encoder list holds those of the codec that
 *    work here; quality, codec, height and audio bit rate go into the choices; a codec whose
 *    encoder no longer fits drops the encoder; the quality is planned once the slider is let
 *    go, not while it moves: options of "Encoder", arguments and number of `plan_export` calls,
 *    arguments of `add_export`.
 * 6a. The film's picture offers no "Leave out", and "Advanced" is not there when nothing is
 *    encoded: options of "Stream 1 (video)", the "Advanced" disclosure.
 * 6b. A choice that cannot be planned shows why and keeps the controls; "Undo my changes" plans
 *    the defaults again: alert text, list "Streams", "Add to queue" disabled, arguments of
 *    `plan_export`.
 * 7. "Change…" opens the Save dialog in Rust; the picked name is shown and sent with the export
 *    once, after which the suggested one is back; a cancelled dialog keeps what was there:
 *    arguments of `pick_output` and `add_export`, value of "Save to".
 * 8. The choices outlive a switch to another view: arguments of `plan_export` after mounting
 *    again, the select's value.
 * 9. A file that cannot be converted shows why in the view, and cannot be added: alert text,
 *    "Add to queue" disabled; a failed add goes to the error banner and the form stays: the
 *    banner's text, the list "Streams".
 */
import { invoke } from "@tauri-apps/api/core";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Choices, ExportPlan, ExportPreview, MediaInfo, StreamPlan } from "../backend";
import { ErrorBanner, ErrorProvider } from "../errors";
import { ExportProvider } from "../export/ExportProvider";
import { type Library, LibraryProvider, useLibrary } from "../library/LibraryProvider";
import { Export } from "./Export";
import { VIEWS } from "./views";

const FILM = "/Users/me/Movies/Film.mkv";

const backend = vi.hoisted(() => {
  const stream = (index: number, kind: "video" | "audio", codec: string) => ({
    index,
    kind,
    codec,
    profile: null,
    codecTag: null,
    language: index === 1 ? "eng" : null,
    title: null,
    duration: null,
    bitRate: null,
    dispositions: ["default"],
    tags: [],
    encrypted: false,
    video: null,
    audio: null,
  });
  const probed: MediaInfo = {
    container: "matroska,webm",
    containerName: null,
    duration: 60,
    size: null,
    bitRate: null,
    streams: [stream(0, "video", "h264"), stream(1, "audio", "ac3")],
    tags: [],
    chapters: [],
    mp4Layout: null,
  };
  return {
    probed,
    /** What `plan_export` answers next, unless the AC-3 track is copied. */
    nextPlan: null as ExportPlan | null,
    /** Errors `plan_export` and `add_export` reject with, when set. */
    planError: null as unknown,
    addError: null as unknown,
    /** What `pick_output` answers. */
    picked: null as string | null,
  };
});

/** The plan with the AC-3 track copied, which Media Player refuses. */
const brokenPlan = (plan: ExportPlan): ExportPlan => ({
  ...plan,
  streams: plan.streams.map((stream) =>
    stream.stream === 1 ? { ...stream, action: { type: "copy" } } : stream,
  ),
  brokenBy: [
    {
      stream: 1,
      rule: "audio_codec",
      message: "The main audio track is copied, but Media Player plays AAC only.",
    },
  ],
});

/** The plan with the AC-3 track left out. */
const droppedPlan = (plan: ExportPlan): ExportPlan => ({
  ...plan,
  streams: plan.streams.map((stream) =>
    stream.stream === 1 ? { ...stream, action: { type: "drop", reason: "You left it out." } } : stream,
  ),
});

vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === "expand_paths") {
      return {
        files: args.paths,
        leftOut: null,
        skippedDeep: false,
        maxFiles: 10000,
        maxDepth: 16,
        unreadable: 0,
      };
    }
    if (command === "probe_file") return backend.probed;
    if (command === "request_thumbnails" || command === "cancel_thumbnails") return null;
    if (command === "find_cover") return null;
    if (command === "available_encoders") return ["libx264", "h264_videotoolbox", "libx265", "hevc_videotoolbox"];
    if (command === "plan_export") {
      if (backend.planError !== null) throw backend.planError;
      const choices = args.choices as Choices;
      const plan = backend.nextPlan!;
      const preview: ExportPreview = {
        plan: choices.streams?.[1] === "copy" ? brokenPlan(plan) : choices.streams?.[1] === "drop" ? droppedPlan(plan) : plan,
        target: "/Users/me/Movies/Film.mp4",
      };
      return preview;
    }
    if (command === "pick_output") return backend.picked;
    if (command === "add_export") {
      if (backend.addError !== null) throw backend.addError;
      return {
        id: 1,
        source: args.path,
        target: (args.target as string | null) ?? "/Users/me/Movies/Film.mp4",
        replace: args.target !== null,
        class: "remux",
        lane: "remux",
        state: "waiting",
      };
    }
    throw new Error(`unexpected command ${command}`);
  }),
  convertFileSrc: (path: string) => `asset://localhost/${encodeURIComponent(path)}`,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: vi.fn() }),
}));

const SUMMARY = VIEWS.find((view) => view.id === "export")!.summary;

const COPY_VIDEO: StreamPlan = { stream: 0, action: { type: "copy" }, isDefault: true, language: null };
const AAC_AUDIO: StreamPlan = {
  stream: 1,
  action: { type: "encode_audio", kbps: 160, channels: 2 },
  isDefault: true,
  language: "eng",
};

const REMUX: ExportPlan = {
  class: "audio_transcode",
  streams: [COPY_VIDEO, AAC_AUDIO],
  addSilence: false,
  estimate: 40,
  brokenBy: [],
  reason: "Media Player does not play AC-3 audio.",
};

const FULL: ExportPlan = {
  ...REMUX,
  class: "full_transcode",
  estimate: 5400,
  streams: [
    {
      stream: 0,
      action: {
        type: "encode_video",
        codec: "h264",
        encoder: "h264_videotoolbox",
        quality: 65,
        tenBit: false,
        normalColors: false,
        height: null,
      },
      isDefault: true,
      language: null,
    },
    AAC_AUDIO,
  ],
};

/** The library as the probe component saw it on its latest render. */
let latest: Library | null = null;

function LibraryProbe() {
  latest = useLibrary();
  return null;
}

function library(): Library {
  if (latest === null) throw new Error("the probe component has not rendered");
  return latest;
}

/** Renders the Export view with FILM read into the library; `shown` mounts or unmounts it. */
async function renderExport({ select = true }: { select?: boolean } = {}) {
  const view = (shown: boolean) => (
    <ErrorProvider>
      <ErrorBanner />
      <LibraryProvider>
        <ExportProvider>
          <LibraryProbe />
          {shown && <Export />}
        </ExportProvider>
      </LibraryProvider>
    </ErrorProvider>
  );
  const rendered = render(view(true));
  await act(async () => {
    await library().add([FILM]);
  });
  await waitFor(() => expect(library().entries.map((entry) => entry.status)).toEqual(["ready"]));
  // The library plans each file it read once, for its badge (issue #20); what the view plans
  // comes after.
  libraryPlans = calls("plan_export").length;
  if (select) act(() => library().select(FILM));
  return { show: (shown: boolean) => rendered.rerender(view(shown)) };
}

function calls(command: string) {
  return vi
    .mocked(invoke)
    .mock.calls.filter(([name]) => name === command)
    .map(([, args]) => args);
}

/** How many `plan_export` calls the library made before the file was selected. */
let libraryPlans = 0;

/** The arguments of the `plan_export` calls made since the file was read: the view's own. */
function viewPlans() {
  return calls("plan_export").slice(libraryPlans);
}

/** The text of the summary line once the plan is in. */
async function summaryText() {
  return (await addButton()).closest("footer")!.textContent;
}

/** "Add to queue", once the plan for the current choices is in. */
async function addButton() {
  const button = await screen.findByRole("button", { name: "Add to queue" });
  await waitFor(() => expect(button).toBeEnabled());
  return button;
}

/** The field that shows where the export goes. */
function saveTo() {
  return screen.getByRole("textbox", { name: "Save to" });
}

beforeEach(() => {
  latest = null;
  libraryPlans = 0;
  backend.nextPlan = REMUX;
  backend.planError = null;
  backend.addError = null;
  backend.picked = null;
  vi.mocked(invoke).mockClear();
});

describe("Export", () => {
  it("keeps its placeholder and plans nothing while no file is selected", async () => {
    await renderExport({ select: false });

    expect(screen.getByText(SUMMARY)).toBeInTheDocument();
    expect(viewPlans()).toEqual([]);
    // At most the library's one plan of the file it read, never one of the view's.
    expect(calls("plan_export").length).toBeLessThanOrEqual(1);
  });

  it("plans the selected file with no choices and shows what the export does", async () => {
    await renderExport();

    expect(await screen.findByText("Media Player will play this file.")).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 2, name: "Film.mkv" })).toBeInTheDocument();
    expect(viewPlans()).toEqual([{ path: FILM, choices: {} }]);
    const rows = within(screen.getByRole("list", { name: "Streams" })).getAllByRole("listitem");
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining("H.264, copied without loss"),
      expect.stringContaining("AC-3 → AAC, 2 channels, 160 kbit/s"),
    ]);
    expect(rows[1]?.textContent).toContain("English");
    expect(saveTo()).toHaveValue("/Users/me/Movies/Film.mp4");
    const line = await summaryText();
    expect(line).toContain("The video is copied; the audio is converted.");
    expect(line).toContain("About 40 s.");
  });

  it("adds a file with the defaults in two clicks", async () => {
    await renderExport({ select: false });
    // The opened file is used when none is selected (the Library selects it on opening too).
    act(() => library().open(FILM));

    await userEvent.click(await addButton());

    expect(calls("add_export")).toEqual([{ path: FILM, choices: {}, target: null }]);
    expect(await screen.findByText("Added to the queue as Film.mp4.")).toBeInTheDocument();
  });

  const TYPES: [string, ExportPlan, string, boolean][] = [
    ["nothing to do", { ...REMUX, class: "nothing", streams: [COPY_VIDEO] }, "Media Player plays the file as it is", false],
    ["a remux", { ...REMUX, class: "remux", streams: [COPY_VIDEO] }, "Every stream is copied into a new MP4", false],
    ["a full transcode", FULL, "The video is encoded again", true],
  ];

  it.each(TYPES)("says what %s does, with video options only when the video is encoded", async (_, plan, text, encodes) => {
    backend.nextPlan = plan;
    await renderExport();

    expect(await summaryText()).toContain(text);
    expect(screen.queryByRole("combobox", { name: "Codec" }) !== null).toBe(encodes);
    expect(screen.queryByRole("combobox", { name: "Encoder" }) !== null).toBe(encodes);
    expect(screen.queryByRole("slider", { name: "Quality" }) !== null).toBe(encodes);
  });

  it("warns, naming the setting, when a choice keeps Media Player from playing the file", async () => {
    await renderExport();
    const audio = await screen.findByRole("combobox", { name: "Stream 2 (audio)" });

    await userEvent.selectOptions(audio, "copy");

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Media Player will not play this file. The main audio track is copied, but Media Player plays AAC only.",
    );
    expect(calls("plan_export").at(-1)).toEqual({ path: FILM, choices: { streams: { 1: "copy" } } });
    expect(audio).toHaveValue("copy");
  });

  it("sends the video options the user picks", async () => {
    backend.nextPlan = FULL;
    await renderExport();
    const encoder = await screen.findByRole("combobox", { name: "Encoder" });

    expect(within(encoder).getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Automatic",
      "Processor (x264)",
      "Graphics chip (VideoToolbox)",
    ]);
    await userEvent.selectOptions(encoder, "libx264");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Codec" }), "hevc");
    await userEvent.click(screen.getByText("Advanced"));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Height" }), "720");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Audio bit rate" }), "128");
    const planned = calls("plan_export").length;
    const quality = screen.getByRole("slider", { name: "Quality" });
    // Moving the slider plans nothing; letting go of it plans once.
    fireEvent.change(quality, { target: { value: "70" } });
    fireEvent.change(quality, { target: { value: "80" } });
    expect(calls("plan_export")).toHaveLength(planned);
    fireEvent.keyUp(quality);

    const expected: Choices = { videoCodec: "hevc", encoder: null, maxHeight: 720, audioKbps: 128, quality: 80 };
    await waitFor(() => expect(calls("plan_export").at(-1)).toEqual({ path: FILM, choices: expected }));
    expect(calls("plan_export")).toHaveLength(planned + 1);
    expect(calls("plan_export")).toContainEqual({ path: FILM, choices: { encoder: "libx264" } });
    await userEvent.click(await addButton());
    expect(calls("add_export")).toEqual([{ path: FILM, choices: expected, target: null }]);
  });

  it("offers no 'Leave out' for the film's picture, and no Advanced when nothing is encoded", async () => {
    backend.nextPlan = { ...REMUX, class: "remux", streams: [COPY_VIDEO] };
    await renderExport();

    const picture = await screen.findByRole("combobox", { name: "Stream 1 (video)" });
    expect(within(picture).getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Copy",
      "Re-encode",
    ]);
    expect(screen.queryByText("Advanced")).not.toBeInTheDocument();
  });

  it("keeps the controls when a choice cannot be planned, and undoes the changes on request", async () => {
    await renderExport();
    const audio = await screen.findByRole("combobox", { name: "Stream 2 (audio)" });
    backend.planError = { kind: "invalid_argument", message: "This stream cannot be encoded.", detail: null };

    await userEvent.selectOptions(audio, "drop");

    expect(await screen.findByRole("alert")).toHaveTextContent("This stream cannot be encoded.");
    expect(screen.getByRole("list", { name: "Streams" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add to queue" })).toBeDisabled();
    backend.planError = null;
    await userEvent.click(screen.getByRole("button", { name: "Undo my changes" }));
    expect(calls("plan_export").at(-1)).toEqual({ path: FILM, choices: {} });
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  });

  it("names the export in Rust's Save dialog, and uses the name once", async () => {
    await renderExport();
    await addButton();

    await userEvent.click(screen.getByRole("button", { name: "Change…" }));
    expect(saveTo()).toHaveValue("/Users/me/Movies/Film.mp4");
    backend.picked = "/Users/me/Films/Picked.mp4";
    await userEvent.click(screen.getByRole("button", { name: "Change…" }));
    expect(saveTo()).toHaveValue("/Users/me/Films/Picked.mp4");
    await userEvent.click(await addButton());

    expect(calls("pick_output")).toEqual([{ path: FILM }, { path: FILM }]);
    expect(calls("add_export")).toEqual([{ path: FILM, choices: {}, target: "/Users/me/Films/Picked.mp4" }]);
    await waitFor(() => expect(saveTo()).toHaveValue("/Users/me/Movies/Film.mp4"));
  });

  it("keeps the choices when the user switches to another view and back", async () => {
    const { show } = await renderExport();
    await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Stream 2 (audio)" }), "drop");

    show(false);
    vi.mocked(invoke).mockClear();
    show(true);

    expect(await screen.findByRole("combobox", { name: "Stream 2 (audio)" })).toHaveValue("drop");
    expect(calls("plan_export")).toEqual([{ path: FILM, choices: { streams: { 1: "drop" } } }]);
  });

  it("shows why a file cannot be converted, and why an add failed", async () => {
    backend.planError = {
      kind: "cannot_convert",
      message: "The file has no video Media Player could show.",
      detail: null,
    };
    await renderExport();

    expect(await screen.findByRole("alert")).toHaveTextContent("The file has no video Media Player could show.");
    expect(screen.getByRole("button", { name: "Add to queue" })).toBeDisabled();
  });

  it("reports a failed add in the banner and keeps the form", async () => {
    backend.addError = { kind: "invalid_argument", message: "Ten exports already wait.", detail: null };
    await renderExport();

    await userEvent.click(await addButton());

    expect(await screen.findByRole("alert")).toHaveTextContent("Ten exports already wait.");
    expect(screen.getByRole("list", { name: "Streams" })).toBeInTheDocument();
  });
});

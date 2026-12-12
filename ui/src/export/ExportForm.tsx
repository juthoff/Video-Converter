import { useEffect, useState } from "react";
import {
  addExport,
  availableEncoders,
  type BackendError,
  type Choices,
  type ExportPreview,
  type MediaInfo,
  pickOutput,
  planExport,
  type StreamChoice,
  type StreamPlan,
  type VideoEncode,
  toBackendError,
} from "../backend";
import { useReportError } from "../errors";
import { fileName } from "../format";
import { languageLabel } from "../library/labels";
import { useExportDraft } from "./ExportProvider";
import { actionText, encoderCodec, encoderLabel, estimateText, summary, workText } from "./summary";

/** The heights a film can be scaled down to; the first keeps it as it is. */
const HEIGHTS = [null, 2160, 1440, 1080, 720, 480];
/** Audio bit rates in kbit/s; the first lets the planner choose. */
const AUDIO_RATES = [null, 96, 128, 160, 192, 256];

const STREAM_CHOICES: { value: StreamChoice; label: string }[] = [
  { value: "copy", label: "Copy" },
  { value: "encode", label: "Re-encode" },
  { value: "drop", label: "Leave out" },
];

/** The choice a stream's plan stands for. */
function choiceOf(stream: StreamPlan): StreamChoice {
  if (stream.action.type === "copy") return "copy";
  if (stream.action.type === "drop") return "drop";
  return "encode";
}

/** An optional number from a `<select>`, whose empty value means "not set". */
function optionalNumber(value: string): number | null {
  return value === "" ? null : Number(value);
}

/**
 * The export of one file: the plan per stream with the planner's choices preselected, the video
 * options when the video is encoded, where it goes, and the summary line with "Add to queue".
 */
export function ExportForm({ path, name, media }: { path: string; name: string; media: MediaInfo }) {
  const reportError = useReportError();
  const [draft, change] = useExportDraft(path);
  const { choices, target } = draft;
  /** The latest plan that could be made; kept while another is asked for or fails. */
  const [preview, setPreview] = useState<ExportPreview | null>(null);
  /** Why the plan for the current choices cannot be made. */
  const [planError, setPlanError] = useState<BackendError | null>(null);
  const [planning, setPlanning] = useState(true);
  const [encoders, setEncoders] = useState<string[]>([]);
  /** Where the quality slider is while it is moved; planned once it is let go. */
  const [movingQuality, setMovingQuality] = useState<number | null>(null);
  const [adding, setAdding] = useState(false);
  /** The name of the file the latest export was added as. */
  const [added, setAdded] = useState<string | null>(null);

  useEffect(() => {
    // A plan that cannot be made is this file's answer, shown here and not in the banner, as
    // the Library shows a file it cannot read (ui/README.md). Drops the answer to choices that
    // have changed since.
    let current = true;
    setPlanning(true);
    planExport(path, choices).then(
      (answer) => {
        if (!current) return;
        setPreview(answer);
        setPlanError(null);
        setPlanning(false);
      },
      (error: unknown) => {
        if (!current) return;
        setPlanError(toBackendError(error));
        setPlanning(false);
      },
    );
    return () => {
      current = false;
    };
  }, [path, choices]);

  useEffect(() => {
    let current = true;
    availableEncoders().then(
      (names) => current && setEncoders(names),
      (error: unknown) => current && reportError(error),
    );
    return () => {
      current = false;
    };
  }, [reportError]);

  const choose = (more: Choices) => {
    setAdded(null);
    change({ choices: { ...choices, ...more } });
  };

  const commitQuality = () => {
    if (movingQuality === null) return;
    choose({ quality: movingQuality });
    setMovingQuality(null);
  };

  const pick = async () => {
    try {
      const picked = await pickOutput(path);
      if (picked !== null) change({ target: picked });
    } catch (error) {
      reportError(error);
    }
  };

  const add = async () => {
    setAdding(true);
    setAdded(null);
    try {
      const job = await addExport(path, choices, target);
      setAdded(fileName(job.target));
      // A picked name is used once: the dialog asked once.
      if (target !== null) change({ target: null });
    } catch (error) {
      reportError(error);
    } finally {
      setAdding(false);
    }
  };

  const plan = preview?.plan ?? null;
  const video = plan?.streams.find((stream) => stream.action.type === "encode_video")?.action as
    | VideoEncode
    | undefined;
  const encodesAudio = plan?.streams.some((stream) => stream.action.type === "encode_audio") ?? false;
  const codec = choices.videoCodec ?? video?.codec ?? "h264";
  const hasHevc = encoders.some((encoder) => encoderCodec(encoder) === "hevc");
  // The chosen encoder stays listed while the list is not in yet.
  const offered = encoders.filter((encoder) => encoderCodec(encoder) === codec);
  if (choices.encoder != null && !offered.includes(choices.encoder)) offered.unshift(choices.encoder);
  const result = plan === null ? null : summary(plan);

  return (
    <section className="export" aria-busy={planning}>
      <h2 title={path}>{name}</h2>
      <p>Profile: Media Player</p>
      {planError !== null && (
        <div role="alert">
          <p>{planError.message}</p>
          {Object.keys(choices).length > 0 && (
            <button type="button" onClick={() => change({ choices: {} })}>
              Undo my changes
            </button>
          )}
        </div>
      )}
      {plan !== null && (
        <ul aria-label="Streams" className="export-streams">
          {plan.streams.map((stream) => {
            const source = media.streams.find((candidate) => candidate.index === stream.stream);
            const kind = source?.kind ?? "data";
            const language = languageLabel(stream.language);
            // The film's picture cannot be left out: the planner keeps it whatever is chosen.
            const film = kind === "video" && stream.isDefault;
            return (
              <li key={stream.stream}>
                <span>
                  {stream.stream + 1} · {kind}
                  {language === null ? "" : ` · ${language}`}
                  {stream.isDefault && stream.action.type !== "drop" ? " · default" : ""}
                </span>
                <select
                  aria-label={`Stream ${stream.stream + 1} (${kind})`}
                  value={choiceOf(stream)}
                  onChange={(event) =>
                    choose({ streams: { ...choices.streams, [stream.stream]: event.target.value as StreamChoice } })
                  }
                >
                  {STREAM_CHOICES.filter((option) => !(film && option.value === "drop")).map((option) => (
                    <option key={option.value} value={option.value}>
                      {option.label}
                    </option>
                  ))}
                </select>
                <span>{actionText(stream.action, source)}</span>
              </li>
            );
          })}
          {plan.addSilence && <li>A silent audio track is added: Media Player plays no file without one.</li>}
        </ul>
      )}
      {video !== undefined && (
        <fieldset className="export-video">
          <legend>Video</legend>
          <label>
            Codec{" "}
            <select
              value={codec}
              onChange={(event) => {
                const next = event.target.value as "h264" | "hevc";
                const fits = choices.encoder == null || encoderCodec(choices.encoder) === next;
                choose(fits ? { videoCodec: next } : { videoCodec: next, encoder: null });
              }}
            >
              <option value="h264">H.264</option>
              <option value="hevc" disabled={!hasHevc && codec !== "hevc"}>
                HEVC
              </option>
            </select>
          </label>
          <label>
            Encoder{" "}
            <select
              value={choices.encoder ?? ""}
              onChange={(event) => choose({ encoder: event.target.value === "" ? null : event.target.value })}
            >
              <option value="">Automatic</option>
              {offered.map((encoder) => (
                <option key={encoder} value={encoder}>
                  {encoderLabel(encoder)}
                </option>
              ))}
            </select>
          </label>
          <label>
            Quality{" "}
            <input
              type="range"
              min={0}
              max={100}
              value={movingQuality ?? choices.quality ?? video.quality}
              onChange={(event) => setMovingQuality(Number(event.target.value))}
              onPointerUp={commitQuality}
              onKeyUp={commitQuality}
              onBlur={commitQuality}
            />
          </label>
        </fieldset>
      )}
      {(video !== undefined || encodesAudio) && (
        <details>
          <summary>Advanced</summary>
          {video !== undefined && (
            <label>
              Height{" "}
              <select
                value={choices.maxHeight ?? ""}
                onChange={(event) => choose({ maxHeight: optionalNumber(event.target.value) })}
              >
                {HEIGHTS.map((height) => (
                  <option key={height ?? "original"} value={height ?? ""}>
                    {height === null ? "As it is" : `At most ${height} lines`}
                  </option>
                ))}
              </select>
            </label>
          )}
          {encodesAudio && (
            <label>
              Audio bit rate{" "}
              <select
                value={choices.audioKbps ?? ""}
                onChange={(event) => choose({ audioKbps: optionalNumber(event.target.value) })}
              >
                {AUDIO_RATES.map((rate) => (
                  <option key={rate ?? "automatic"} value={rate ?? ""}>
                    {rate === null ? "Automatic" : `${rate} kbit/s`}
                  </option>
                ))}
              </select>
            </label>
          )}
        </details>
      )}
      <p className="export-target">
        <label>
          Save to <input readOnly value={target ?? preview?.target ?? ""} size={50} />
        </label>{" "}
        <button type="button" onClick={pick}>
          Change…
        </button>
      </p>
      {target === null && preview !== null && <p>A number is added to the name when a file has it already.</p>}
      <footer className="export-summary">
        {result !== null &&
          (result.plays ? (
            <p>
              <span aria-hidden="true">✓</span> <span>{result.text}</span>
            </p>
          ) : (
            <p role="alert">
              <span aria-hidden="true">⚠</span> <span>{result.text}</span>
            </p>
          ))}
        {plan !== null && (
          <p>
            {workText(plan.class)} {estimateText(plan.estimate)}
          </p>
        )}
        <button type="button" onClick={add} disabled={plan === null || planError !== null || planning || adding}>
          Add to queue
        </button>
      </footer>
      {added !== null && <p role="status">Added to the queue as {added}.</p>}
    </section>
  );
}

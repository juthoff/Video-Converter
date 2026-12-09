import { useId } from "react";

interface FfmpegNoticeProps {
  /** What is wrong and how to fix it, as the backend words it. */
  message: string;
  /** True while a check is running. */
  checking: boolean;
  /** True once "Check again" was used and FFmpeg is still not usable. */
  checkedAgain: boolean;
  onCheckAgain: () => void;
}

/**
 * Tells the user that the app has no FFmpeg it can use. Most people meet it on the first start.
 *
 * It is a region and not an alert: this is a state to fix, shown for as long as it lasts, and
 * the views stay usable beside it.
 */
export function FfmpegNotice({ message, checking, checkedAgain, onCheckAgain }: FfmpegNoticeProps) {
  const headingId = useId();
  return (
    <section className="ffmpeg-notice" aria-labelledby={headingId}>
      <h2 id={headingId}>FFmpeg is needed</h2>
      <p>{message}</p>
      {/* `aria-disabled` and not `disabled`: a disabled button loses keyboard focus in WebKit,
          and the user would have to find the notice again after every check. */}
      <button
        type="button"
        aria-disabled={checking}
        onClick={() => {
          if (!checking) onCheckAgain();
        }}
      >
        {checking ? "Checking…" : "Check again"}
      </button>
      {/* Tells a screen reader that the button did something, also when the message stays
          the same. It stays rendered while empty: a live region is announced when its content
          changes, not when it appears. */}
      <span className="ffmpeg-progress" role="status">
        {!checking && checkedAgain && "FFmpeg is still not usable."}
      </span>
    </section>
  );
}

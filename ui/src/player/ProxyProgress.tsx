import type { ProxyReason } from "../backend";
import { proxyReasonText } from "./reasons";

/**
 * Shown in place of the player while a file's proxy is made: why it is needed, how far it is,
 * and a way out.
 */
export function ProxyProgress({
  reason,
  fraction,
  onCancel,
}: {
  reason: ProxyReason;
  /** From 0 to 1; `null` while nothing is known yet. */
  fraction: number | null;
  onCancel: () => void;
}) {
  return (
    <div className="proxy-progress">
      <p>{proxyReasonText(reason)}</p>
      <p>A smaller copy is being made for the preview. The file itself is not changed.</p>
      <div className="proxy-progress-bar">
        {/* Without a value the bar shows "working" and no amount. */}
        <progress aria-label="Building preview" max={1} value={fraction ?? undefined} />
        {fraction !== null && <span>{Math.round(fraction * 100)} %</span>}
        <button type="button" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </div>
  );
}

import type { ProxyReason } from "../backend";
import { codecLabel } from "../format";

/** Why a file gets a proxy, in one sentence for the user. */
export function proxyReasonText(reason: ProxyReason): string {
  switch (reason.kind) {
    case "video":
      return `This file's video (${codecLabel(reason.value)}) cannot be played here directly.`;
    case "pixelFormat":
      return `This file's video uses a pixel format (${reason.value}) that cannot be played here directly.`;
    case "audio":
      return `This file's audio (${codecLabel(reason.value)}) cannot be played here directly.`;
    case "container":
      return `This file's container (${reason.value}) cannot be played here directly.`;
  }
}

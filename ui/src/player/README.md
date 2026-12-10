# player

The preview of one file: a `<video>` element with the controls an editor needs.

| File | What it is |
|---|---|
| `Preview.tsx` | Asks the backend what to play for a file, shows the proxy's progress while one is made, then the player |
| `Player.tsx` | The video with play and pause, frame steps, a position slider and the timecode |
| `ProxyProgress.tsx` | Why a proxy is needed, how far it is, and Cancel |
| `timecode.ts` | Seconds to frames and back, and the `HH:MM:SS.mmm` text |
| `reasons.ts` | The sentence for each reason a file needs a proxy |

Rules:

- The video element holds the state. The buttons and the timecode follow its events.
- The timecode names the frame that is shown: it is the start time of that frame. A step seeks
  to the middle of the target frame, which no rounding can turn into its neighbour.
- A file that cannot be previewed is shown here, in place of the player. It does not go to
  the error banner.
- Whether a file plays directly is decided in the backend (`vc_core::preview::playback`,
  ADR 0009), never here.

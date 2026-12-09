# Contributing

## Workflow

1. Pick an issue. Every change belongs to one.
2. Branch from `main`: `<type>/<issue>-<short-name>`, for example `feat/12-ffprobe-wrapper`.
3. Write the test first, then the code that makes it pass.
4. Run the checks listed in the [README](README.md#develop).
5. Open a pull request that says `Closes #<issue>`. Keep it small enough to review in one sitting.

`main` only changes through pull requests.

## Commits

[Conventional Commits](https://www.conventionalcommits.org): `<type>(<scope>): <summary>`.

- Types: `feat`, `fix`, `refactor`, `test`, `docs`, `build`, `ci`, `chore`.
- Scopes: `ui`, `core`, `ffmpeg`, `shell` (for `src-tauri/`), `docs`, `infra`.

Example: `feat(ffmpeg): detect hardware encoders`.

## Issues

- Title: an area tag, then what should be true afterwards. Tags: `[Core]`, `[UI]`, `[FFmpeg]`,
  `[Infra]`, `[Docs]`. Example: `[FFmpeg] Detect hardware encoders and fall back to software`.
- Body: `## Context`, `## Scope`, `## Done when`. Add `## Out of scope` when it prevents a
  misunderstanding.
- Every issue gets one `area:*` label, one `priority:*` label and a milestone.
- Work that is deliberately left for later becomes a new issue, linked from the one it came out of.

## Decisions

A choice that is expensive to reverse, or that someone will later ask "why?" about, gets a short
record in [`docs/decisions/`](docs/decisions/). Copy the shape of an existing one.

## Code

- Domain logic goes into `crates/vc-core` and must not do I/O. Anything that starts a process or
  touches FFmpeg goes into `crates/vc-ffmpeg`. `src-tauri` only connects the two to the UI.
- The UI calls the backend only through `ui/src/backend.ts`.
- Never block the UI on media work. Long operations are jobs that report progress and can be
  cancelled.
- Media files are not committed. Tests generate the clips they need (see `tests/fixtures/`).

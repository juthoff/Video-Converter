# 0006: Editing is non-destructive

Status: accepted (2026-12-09)

## Context

Source videos are large and often irreplaceable. An editor that writes to disk on every trim would
be slow, and one that modifies its source could destroy it.

## Decision

A project is a reference to a source file plus a description of the result: an edit list of kept
time ranges, chapters, tag changes, track choices and export settings. Editing changes only that
description. Media is written once, at export, to a new file. The source is opened read-only and
never modified. Projects are saved as `.vcproj` JSON files with a format version.

## Consequences

- Every edit is instant regardless of file size, and undo is a matter of keeping earlier
  descriptions.
- A crash during export cannot damage the source. Exports go to a temporary name and are renamed
  when complete, so a half-written file is never mistaken for a finished one.
- An export needs free space for the whole output.
- A project breaks if its source is moved or changed. The project stores the source's size and
  modification time, detects a mismatch, and asks the user to locate the file.

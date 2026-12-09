# Test fixtures

Media files are not committed. A test that needs a clip asks `vc-testkit` for it:

```rust
let source = vc_testkit::clip(vc_testkit::Clip::MkvH264Ac3);
```

The first call generates the clip here with FFmpeg's built-in test sources (two seconds, 320x180);
later calls reuse the file. The catalogue of clips, and what each one is for, is the `Clip` enum in
[`crates/vc-testkit`](../../crates/vc-testkit/). FFmpeg must be on your `PATH` to run these tests.

Generated clips in this directory are ignored by git, and deleting them is always safe. Small text
fixtures (ffprobe JSON, chapter files, subtitles) may be committed.

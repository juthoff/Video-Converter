# Test fixtures

Media files are not committed. Tests that need a clip generate one here with FFmpeg's built-in
test sources, a few seconds long, for example:

```sh
ffmpeg -f lavfi -i testsrc2=duration=3:size=320x180:rate=25 \
       -f lavfi -i sine=frequency=440:duration=3 \
       -c:v libx264 -pix_fmt yuv420p -c:a aac -movflags +faststart sample.mp4
```

Generated clips in this directory are ignored by git. Small text fixtures (ffprobe JSON, chapter
files, subtitles) may be committed.

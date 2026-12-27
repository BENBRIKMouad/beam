# The GStreamer that beam is made with

beam encodes and decodes video with GStreamer 1.28.9 if it is chosen as the video engine, and with FFmpeg otherwise. Sound always goes through the Opus that comes along with GStreamer. `get-gstreamer.ps1` downloads the 32 files that beam needs, 19 MB in all.
30 of them are unmodified, from GStreamer's official build and from Microsoft. Two plugins are built from GStreamer's source with small changes:

- **`beamnvidia.dll`** is the HEVC and AV1 encoder of `nvcodec`, with `split-encode-mode`. With it, two encoders in the graphics card share one picture. Without it, a picture with full
  colours at 3440x1440 takes 16 ms instead of 8.
- **`beamamd.dll`** is the HEVC encoder of `amfcodec`, with `vbaq`, `enforce-hrd`, `vbv-buffer-size`, `statistics` and `last-qp`. It also hands out each picture as soon as it is done, and not
  only when the next one goes in.

`vendor/gstreamer` holds the changes as patches, the two small files that register these encoders, and `make.ps1`, which puts everything together.

For a new version:

1. Install the official MSVC build with its development files.
2. Change the version and the checksums in `make.ps1`, and run it. If a patch does not fit any more, fix it by hand.
3. Put the new checksums into `get-gstreamer.ps1`.
4. Upload the zip together with the source of everything in it, as a release of beam's own.

Once GStreamer can do the same by itself, use its own plugins and delete the patches.

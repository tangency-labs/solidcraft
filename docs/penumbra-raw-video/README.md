# Delivering finished frames directly to H.264

This standalone experiment splits image diagnostics from video. It leaves the
display transform and all sample calculations unchanged. The research worker
reserves stdout for complete, row-major RGBA8 frames. Its parent drains exactly
width × height × 4 bytes, hashes the data and writes each frame to a single
FFmpeg process. It waits for success from both workers and verifies the frame
count and rate with ffprobe before renaming a temporary output.

The patch applies to the private tiled renderer used for #32387. This is a
benchmark hook for a dedicated child process only. It returns an empty image
payload in video-only mode. Do not apply it to a UI job expecting a PNG.
A product implementation needs a typed frame sink with cancellation and
explicit success semantics. The reviewed patch is deliberately outside the
compiled source tree.

## Independent delivery test

Given two consecutive 3840 × 2160 sRGB PNGs named 00000.png and 00001.png,
prepare a local replay file outside the timer. Production of this file
stands in for the render worker in the delivery test only.

```sh
ffmpeg -v error -i %05d.png -frames:v 2 -pix_fmt rgba -f rawvideo input.rgba
ffmpeg -v error -framerate 24 -i %05d.png -frames:v 2 -an -c:v libx264 -threads 6 -preset veryfast -crf 16 -pix_fmt yuv420p -movflags +faststart reference.mp4
cat input.rgba | ffmpeg -v error -f rawvideo -pix_fmt rgba -s 3840x2160 -framerate 24 -i pipe:0 -an -c:v libx264 -threads 6 -preset veryfast -crf 16 -pix_fmt yuv420p -x264-params colorprim=bt709:transfer=iec61966-2-1 -movflags +faststart direct.mp4
ffprobe -v error -show_streams -of json direct.mp4
cmp reference.mp4 direct.mp4
```

The timing harness additionally records input hashes and device memory for
raw delivery. Both runs include probing. Repeat in reverse order on the same
host. Use the actual source color metadata for other transforms.

## What changed

For two 4K native views on Radeon RX 9070 XT, the delivery-only test saved
0.188 and 0.187 seconds with matching MP4 bytes. Without explicit primaries
and transfer, the decoded frames and coded packets matched but the sequence
header differed. Alpha was compared before conversion to YUV420p.

A separate combined run with eight sample submissions per host wait, reused
scratch buffers and direct delivery took 283.606 s vs 296.961 s through
diagnostic PNG and EXR. Both used the same experimental RT mode at 32 spp
and depth 8. The timed direct run preceded the metadata fix. No attribution
of that combined difference to encoding alone or to RT is possible.
The GPU still returned 132710400 linear bytes per frame. This is a host
pipe, with no temporal history or GPU surface sharing.

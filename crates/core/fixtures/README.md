# Test fixtures

- `take-aac.mov`: 2 s, 64x36 grey H.264 video with a 440 Hz stereo AAC tone at 48 kHz, standing in
  for a camera file. Made with:

  ```
  ffmpeg -f lavfi -i "color=c=gray:s=64x36:r=24:d=2" -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=2" \
    -shortest -c:v libx264 -pix_fmt yuv420p -c:a aac -b:a 48k -ac 2 -movflags +faststart take-aac.mov
  ```

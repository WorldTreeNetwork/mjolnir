#!/bin/bash
# Encode the counter and the 440 Hz tone once. Publishers only pace this file.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-/tmp/eight-pc-native}
mkdir -p "$out"
font=/System/Library/Fonts/Supplemental/Arial.ttf
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i "color=c=0x203040:size=1280x720:rate=30,format=yuv420p,drawtext=fontfile=${font}:text=%{n}:fontsize=64:fontcolor=white:x=48:y=48" \
  -t 2 -an \
  -c:v libvpx -deadline realtime -cpu-used 8 -b:v 1500k -g 30 -pix_fmt yuv420p -f ivf "$out/counter.ivf"
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i "sine=frequency=440:sample_rate=48000" \
  -t 2 -c:a libopus -b:a 32k -ac 1 "$out/tone.opus"
ffprobe -hide_banner -v error -select_streams v:0 -show_entries stream=codec_name,width,height,nb_frames,r_frame_rate -of default=nw=1 "$out/counter.ivf"
echo "preencoded $out"
ls -l "$out/counter.ivf" "$out/tone.opus"

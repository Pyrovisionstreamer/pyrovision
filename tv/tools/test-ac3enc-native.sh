#!/bin/bash
set -euo pipefail
tv_dir=$(cd "$(dirname "$0")/.." && pwd)
out="$tv_dir/app/build/ffmpeg-ac3-host"
extra=()
while (($#)); do
  case $1 in
    --out) out=$(realpath -m "$2"); shift 2 ;;
    --offline) extra+=(--offline); shift ;;
    *) echo "test-ac3enc-native.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done
jni="$tv_dir/app/src/main/jni/ac3enc"
"$tv_dir/tools/build-ffmpeg-ac3.sh" --host --out "$out" "${extra[@]}" > "$out.log" 2>&1 \
  || { tail -n 20 "$out.log" >&2; exit 1; }
stage="$out/stage/host"
cc -std=c11 -D_POSIX_C_SOURCE=200809L -D_DEFAULT_SOURCE -O2 -Wall -Wextra -Werror -fsanitize=address,undefined \
  -I"$stage/include" -o "$out/ac3enc_test" "$jni/tests/ac3enc_test.c" "$jni/ac3enc_core.c" \
  -L"$stage/lib" -lavcodec -lavutil -lm
LD_LIBRARY_PATH="$stage/lib" "$out/ac3enc_test" "$out/channels.ac3"

if ! command -v ffprobe > /dev/null || ! command -v ffmpeg > /dev/null; then
  echo "SKIP: decode check (no ffprobe/ffmpeg on this PC)"
  exit 0
fi
probe=$(ffprobe -v error -select_streams a:0 -show_entries stream=codec_name,channels,sample_rate,bit_rate \
  -of default=nw=1 "$out/channels.ac3" | sort | tr '\n' ' ')
[[ $probe == "bit_rate=640000 channels=6 codec_name=ac3 sample_rate=48000 " ]] \
  || { echo "FAIL: ffprobe says: $probe" >&2; exit 1; }
ffmpeg -v error -i "$out/channels.ac3" -f s16le -acodec pcm_s16le "$out/channels.raw"
python3 -I - "$out/channels.raw" <<'PY'
import array, math, sys
pcm = array.array('h', open(sys.argv[1], 'rb').read())
ch, seg = 6, 20 * 1536
frames = len(pcm) // ch
for s in range(ch):
    a, b = s * seg + 2048, (s + 1) * seg - 2048
    rms = [math.sqrt(sum(pcm[i * ch + c] ** 2 for i in range(a, b)) / (b - a)) for c in range(ch)]
    loud = max(range(ch), key=lambda c: rms[c])
    others = max(r for c, r in enumerate(rms) if c != s)
    if loud != s or rms[s] < 1000 or others > rms[s] / 30:
        sys.exit(f"FAIL: segment {s}: tone expected on channel {s}, RMS per channel {[round(r) for r in rms]}")
print(f"PASS: decoded as 6-channel AC-3, each tone on its own channel ({frames} samples)")
PY

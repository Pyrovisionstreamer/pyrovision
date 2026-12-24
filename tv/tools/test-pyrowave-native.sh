#!/bin/bash
set -euo pipefail

tv_dir=$(cd "$(dirname "$0")/.." && pwd)
repo_dir=$(cd "$tv_dir/.." && pwd)
jni="$tv_dir/app/src/main/jni"
engine_src="$repo_dir/engine/work/vibepollo/src"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

flags=(-std=c++20 -O1 -g -Wall -Wextra -fsanitize=address,undefined -fno-sanitize-recover=all)
host=()
if [[ -f $engine_src/pyrowave_policy.cpp ]]; then
  host=(-DPV_HOST_PACKER -I"$engine_src" "$engine_src/pyrowave_policy.cpp")
fi

frames="$repo_dir/engine/work/loopback/pyro-frames.bin"
if [[ -z ${PV_FRAMES:-} && -f $frames ]]; then
  export PV_FRAMES=$frames
fi

g++ "${flags[@]}" -fno-exceptions -o "$out/reference_test" "$jni/pyrowave-renderer/tests/reference_test.cpp"
"$out/reference_test"
"$out/reference_test" --dump-source "$out/reference_source_cpp.bin"
python3 -I -B "$tv_dir/tools/pyrowave/reference_tool.py" source "$out/reference_source_py.bin"
cmp "$out/reference_source_cpp.bin" "$out/reference_source_py.bin"
python3 -I -B "$tv_dir/tools/pyrowave/reference_tool.py" check
"$out/reference_test" --sample-scores "$out/reference_sample_scores.txt"
REFERENCE_SAMPLE_SCORES="$out/reference_sample_scores.txt" python3 -I -B "$tv_dir/tools/pyrowave/test_reference_tool.py"

g++ "${flags[@]}" -o "$out/timing_test" "$jni/pyrowave-renderer/tests/timing_test.cpp"
"$out/timing_test"

g++ "${flags[@]}" -o "$out/device_rules_test" "$jni/pyrowave-renderer/tests/device_rules_test.cpp"
"$out/device_rules_test"

g++ "${flags[@]}" -o "$out/teardown_test" "$jni/pyrowave-renderer/tests/teardown_test.cpp"
"$out/teardown_test"

g++ "${flags[@]}" -o "$out/framing_test" \
  "$jni/pyrowave-renderer/tests/framing_test.cpp" "$jni/pyrowave-renderer/pyrowave_framing.cpp" "${host[@]}"
"$out/framing_test"
frames4k="$repo_dir/engine/work/loopback/pyro-frames-4k.bin"
if [[ -f $frames4k ]]; then
  PV_FRAMES=$frames4k PV_FRAMES_SIZE=3840x2160 "$out/framing_test"
fi

if [[ -f $jni/moonlight-core/tests/bridge_test.c ]]; then
  gcc -std=c11 -O1 -g -Wall -Wextra -fsanitize=address,undefined -fno-sanitize-recover=all \
    -I"$jni/moonlight-core" -I"$jni/moonlight-core/moonlight-common-c/src" \
    -o "$out/bridge_test" "$jni/moonlight-core/tests/bridge_test.c" "$jni/moonlight-core/pyrowave_bridge.c"
  "$out/bridge_test"
fi

gcc -std=c11 -O1 -g -Wall -Wextra -fsanitize=address,undefined -fno-sanitize-recover=all \
  -I"$jni/moonlight-core" -o "$out/utf8_text_test" "$jni/moonlight-core/tests/utf8_text_test.c" "$jni/moonlight-core/utf8_text.c"
"$out/utf8_text_test"

mcc="$jni/moonlight-core/moonlight-common-c"
gcc -std=gnu11 -O1 -g -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare -fsanitize=address,undefined -fno-sanitize-recover=all \
  -DHAVE_CLOCK_GETTIME=1 -I"$mcc/src" -I"$mcc/nanors" -I"$mcc/nanors/deps/obl" -I"$mcc/enet/include" \
  -o "$out/rtp_counters_test" "$jni/moonlight-core/tests/rtp_counters_test.c" "$mcc/src/RtpVideoQueue.c" \
  "$mcc/nanors/rs.c" "$mcc/nanors/deps/obl/oblas_common.c" "$mcc/nanors/deps/obl/oblas_lite.c"
"$out/rtp_counters_test"

gcc -std=gnu11 -O1 -g -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare -fsanitize=address,undefined -fno-sanitize-recover=all \
  -DHAVE_CLOCK_GETTIME=1 -I"$mcc/src" -I"$mcc/nanors" -I"$mcc/nanors/deps/obl" -I"$mcc/enet/include" \
  -o "$out/frame_send_test" "$jni/moonlight-core/tests/frame_send_test.c" "$mcc/src/RtpVideoQueue.c" \
  "$mcc/nanors/rs.c" "$mcc/nanors/deps/obl/oblas_common.c" "$mcc/nanors/deps/obl/oblas_lite.c"
"$out/frame_send_test"

gcc -std=gnu11 -O1 -g -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare -fsanitize=address,undefined -fno-sanitize-recover=all \
  -DHAVE_CLOCK_GETTIME=1 -I"$mcc/src" -I"$mcc/enet/include" \
  -o "$out/text_packets_test" "$jni/moonlight-core/tests/text_packets_test.c" "$mcc/src/InputStream.c" \
  "$mcc/src/LinkedBlockingQueue.c" "$mcc/src/Platform.c" "$mcc/src/PlatformCrypto.c" -lcrypto -lpthread
"$out/text_packets_test"

gcc -std=gnu11 -O1 -g -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare -fsanitize=address,undefined -fno-sanitize-recover=all \
  -DHAVE_CLOCK_GETTIME=1 -I"$mcc/src" -I"$mcc/enet/include" \
  -o "$out/input_bounds_test" "$jni/moonlight-core/tests/input_bounds_test.c" "$mcc/src/InputStream.c" \
  "$mcc/src/LinkedBlockingQueue.c" "$mcc/src/Platform.c" "$mcc/src/PlatformCrypto.c" -lcrypto -lpthread
"$out/input_bounds_test"

gcc -std=gnu11 -O1 -g -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare -fsanitize=address,undefined -fno-sanitize-recover=all \
  -DHAVE_CLOCK_GETTIME=1 -I"$mcc/src" -I"$mcc/enet/include" \
  -o "$out/termination_codes_test" "$jni/moonlight-core/tests/termination_codes_test.c"
"$out/termination_codes_test"

python3 -I -B "$tv_dir/tools/pyrowave/test_check_prebuilt.py"
python3 -I -B "$tv_dir/tools/pyrowave/test_granite_wait_audit.py"

python3 -I -B "$tv_dir/tools/pyrowave/test_fetch_cache.py"

python3 -I -B "$tv_dir/tools/pyrowave/test_series.py"

# The public tree has no TV workflow to check
if [[ -f $repo_dir/.gitea/workflows/tv-app.yml ]]; then
  python3 -I -B "$tv_dir/tools/pyrowave/test_tv_workflow.py"
fi

if [[ ${PYROWAVE_ALLOW_PLACEHOLDER:-} == 1 ]]; then
  echo "!!!!!!!! PYROWAVE_ALLOW_PLACEHOLDER=1: a placeholder reference frame is ALLOWED in this run;"
  echo "!!!!!!!! a build with it has no PyroWave on any device. Not for CI or releases."
else
  python3 -I -B "$tv_dir/tools/pyrowave/reference_tool.py" check --require-measured
fi

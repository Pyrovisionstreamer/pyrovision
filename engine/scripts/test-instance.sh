#!/bin/bash
# Run the built engine as a separate test instance on base port 48989 (API on
# https://127.0.0.1:48990), so it never touches the engine service on 47989.
# Needs a dev build (scripts/build.sh --dev), whose assets sit in the build directory.
# PYRO_TEST_CONF_EXTRA adds config lines (e.g. "nvenc_twopass = disabled", as shipped).
# PYRO_TEST_ENCODER picks the encoder (default nvenc_legacy); "auto" writes no encoder line, as
# shipped, so the engine probes the GPU's encoders.
# PYRO_TEST_CAPTURE picks the capture method (default wlr); "auto" writes none, so the engine
# selects one (patch 0230).
# All state lives in $PYRO_TEST_DIR (default engine/work/test-instance), including the XDG_*
# directories, which would otherwise be ~/.config/vibepollo. The engine always gets the config
# file below; without one it uses the user's config directory and overwrites its log, even
# for --version.
set -eu

engine_dir=$(cd "$(dirname "$0")/.." && pwd)
T=${PYRO_TEST_DIR:-$engine_dir/work/test-instance}
BIN=${PYRO_ENGINE_BIN:-$engine_dir/work/build-dev/vibepollo}
mkdir -p "$T/xdg" "$T/data" "$T/state" "$T/cache"
export XDG_CONFIG_HOME=$T/xdg XDG_DATA_HOME=$T/data XDG_STATE_HOME=$T/state XDG_CACHE_HOME=$T/cache
# CONFIGURATION_DIRECTORY would win over XDG_CONFIG_HOME, and the engine moves whatever folder
# it finds there (engine/README.md, "Moving the state folder")
unset CONFIGURATION_DIRECTORY VIBEPOLLO_MIGRATE_CONFIG
encoder_line="encoder = ${PYRO_TEST_ENCODER:-nvenc_legacy}"
[[ ${PYRO_TEST_ENCODER:-} == auto ]] && encoder_line="# encoder: none, the engine probes (PYRO_TEST_ENCODER=auto)"
capture_line="capture = ${PYRO_TEST_CAPTURE:-wlr}"
[[ ${PYRO_TEST_CAPTURE:-} == auto ]] && capture_line="# capture: none, the engine selects (PYRO_TEST_CAPTURE=auto)"

cat > "$T/vibepollo.conf" <<EOF
$capture_line
$encoder_line
output_name = ${PYRO_TEST_OUTPUT:-DP-1}
pyrowave = enabled
system_tray = disabled
virtual_display_mode = disabled
update_check_interval = 0
origin_web_ui_allowed = pc
min_log_level = debug
port = 48989
file_apps = $T/apps.json
file_state = $T/sunshine_state.json
credentials_file = $T/credentials.json
log_path = $T/vibepollo.log
pkey = $T/credentials/cakey.pem
cert = $T/credentials/cacert.pem
session_connect_cmd = sh -c "exec $T/hook.sh"
session_disconnect_cmd = sh -c "exec $T/hook.sh"
${PYRO_TEST_CONF_EXTRA:-}
EOF
cat > "$T/hook.sh" <<'HOOK'
#!/bin/sh
echo "$(date +%T) $SUNSHINE_SESSION_EVENT client=[$SUNSHINE_CLIENT_NAME] address=[$SUNSHINE_CLIENT_ADDRESS] app=[$SUNSHINE_APP_NAME]" >> "$(dirname "$0")/hooks.log"
HOOK
chmod +x "$T/hook.sh"
[[ -f $T/apps.json ]] || printf '{"env":{},"apps":[{"name":"Desktop","image-path":"desktop.png"}]}\n' > "$T/apps.json"

# The API has no login: the engine writes its key to $T/pyrovision-control.json at each start

exec "$BIN" "$T/vibepollo.conf"

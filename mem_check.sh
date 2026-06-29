#!/usr/bin/env bash
# mem_check.sh — memory profiler for wa_gpui
# Usage: ./mem_check.sh [--release] [--samples N] [--interval S]
#
# Runs wa_gpui with heap logging enabled, samples RSS every N seconds,
# and prints a summary when the app exits or you Ctrl-C.

set -euo pipefail

# ── defaults ──────────────────────────────────────────────────────────────────
PROFILE="dev"
BUILD_ARGS=()
BINARY="./target/debug/wa_gpui"
SAMPLE_INTERVAL=2      # seconds between RSS samples
MAX_SAMPLES=600        # safety cap (~20 min at 2s interval)
LOG_FILE=$(mktemp /tmp/wa_gpui_mem_XXXXXX.log)

usage() {
  cat <<'EOF'
Usage: ./mem_check.sh [--release] [--samples N] [--interval S]

Options:
  --release      Profile target/release/wa_gpui instead of target/debug/wa_gpui
  --samples N    Stop after N RSS samples (default: 600)
  --interval S   Seconds between RSS samples (default: 2)
EOF
}

need_value() {
  local option=$1
  local value=${2:-}
  if [[ -z "$value" || "$value" == --* ]]; then
    echo "Missing value for ${option}"
    usage
    exit 1
  fi
}

# ── arg parsing ───────────────────────────────────────────────────────────────
while [[ $# -gt 0 ]]; do
  case $1 in
    --release)  PROFILE="release"; BUILD_ARGS=(--release); BINARY="./target/release/wa_gpui" ;;
    --samples)  need_value "$1" "${2:-}"; MAX_SAMPLES="$2"; shift ;;
    --interval) need_value "$1" "${2:-}"; SAMPLE_INTERVAL="$2"; shift ;;
    -h|--help)  usage; exit 0 ;;
    *) echo "Unknown arg: $1"; usage; exit 1 ;;
  esac
  shift
done

if ! [[ "$MAX_SAMPLES" =~ ^[0-9]+$ ]] || (( MAX_SAMPLES < 1 )); then
  echo "--samples must be a positive integer"
  exit 1
fi

if ! [[ "$SAMPLE_INTERVAL" =~ ^[0-9]+([.][0-9]+)?$ ]]; then
  echo "--interval must be a positive number"
  exit 1
fi

if ! awk -v interval="$SAMPLE_INTERVAL" 'BEGIN { exit !(interval > 0) }'; then
  echo "--interval must be greater than 0"
  exit 1
fi

# ── colours ───────────────────────────────────────────────────────────────────
bold=$'\e[1m'; cyan=$'\e[36m'; green=$'\e[32m'; yellow=$'\e[33m'; reset=$'\e[0m'

echo ""
echo "${bold}${cyan}══════════════════════════════════════════${reset}"
echo "${bold}  wa_gpui memory profiler  [profile: ${PROFILE}]${reset}"
echo "${bold}${cyan}══════════════════════════════════════════${reset}"
echo ""

# ── build ─────────────────────────────────────────────────────────────────────
echo "${bold}▶ Building...${reset}"
BUILD_LOG=$(mktemp /tmp/wa_gpui_build_XXXXXX.log)
if cargo build "${BUILD_ARGS[@]}" --bin wa_gpui >"${BUILD_LOG}" 2>&1; then
  grep -E "^(error|warning|[[:space:]]+Compiling|[[:space:]]+Finished)" "${BUILD_LOG}" || true
else
  cat "${BUILD_LOG}"
  rm -f "${BUILD_LOG}"
  exit 1
fi
rm -f "${BUILD_LOG}"
echo ""

# ── launch app ────────────────────────────────────────────────────────────────
echo "${bold}▶ Launching app (close it when done, or Ctrl-C here)...${reset}"
echo "   Log → ${LOG_FILE}"
echo ""

RUST_LOG=whatsapp_text_viewer::app_state::memory=debug \
  "$BINARY" >"${LOG_FILE}.stdout" 2>"${LOG_FILE}" &
APP_PID=$!
echo "   PID: ${APP_PID}"
echo ""

# ── RSS sampling loop ─────────────────────────────────────────────────────────
RSS_VALUES=()
PEAK_RSS=0
SAMPLE_N=0

cleanup() {
  trap - EXIT INT TERM
  if [[ -n "${APP_PID:-}" ]] && kill -0 "$APP_PID" 2>/dev/null; then
    echo ""
    echo "${bold}▶ Stopping app (PID ${APP_PID})...${reset}"
    kill "$APP_PID" 2>/dev/null || true
  fi
  wait "$APP_PID" 2>/dev/null || true
  print_summary
  rm -f "${LOG_FILE}.stdout"
}
trap cleanup EXIT INT TERM

print_summary() {
  echo ""
  echo "${bold}${cyan}══════════════════════════════════════════${reset}"
  echo "${bold}  Results${reset}"
  echo "${bold}${cyan}══════════════════════════════════════════${reset}"
  echo ""

  if [[ ${#RSS_VALUES[@]} -eq 0 ]]; then
    echo "  ${yellow}No RSS samples collected (app may not have started).${reset}"
  else
    local first="${RSS_VALUES[0]}"
    local last_index=$((${#RSS_VALUES[@]} - 1))
    local last="${RSS_VALUES[$last_index]}"
    local avg=0
    for v in "${RSS_VALUES[@]}"; do (( avg += v )); done
    (( avg = avg / ${#RSS_VALUES[@]} ))

    printf "  %-25s %s\n" "Samples collected:"   "${#RSS_VALUES[@]}"
    printf "  %-25s %s\n" "First RSS:"            "$(kb_to_mb $first)"
    printf "  %-25s %s\n" "Last RSS:"             "$(kb_to_mb $last)"
    printf "  %-25s ${bold}${green}%s${reset}\n" "Peak RSS:"  "$(kb_to_mb $PEAK_RSS)"
    printf "  %-25s %s\n" "Average RSS:"          "$(kb_to_mb $avg)"
  fi

  echo ""
  echo "${bold}  Chat-store heap log lines:${reset}"
  if grep -q "estimated_heap_bytes" "$LOG_FILE" 2>/dev/null; then
    grep "estimated_heap_bytes" "$LOG_FILE" | while IFS= read -r line; do
      chats=""
      messages=""
      heap=""
      [[ "$line" =~ chats=([0-9]+) ]] && chats="${BASH_REMATCH[1]}"
      [[ "$line" =~ messages=([0-9]+) ]] && messages="${BASH_REMATCH[1]}"
      [[ "$line" =~ estimated_heap_bytes=([0-9]+) ]] && heap="${BASH_REMATCH[1]}"
      heap_mb=$(bytes_to_mb "$heap")
      printf "    chats=%-6s  messages=%-8s  heap=%-10s (%s MB)\n" \
        "$chats" "$messages" "$heap" "$heap_mb"
    done
  else
    echo "    ${yellow}(none — app may not have loaded any chats)${reset}"
  fi

  echo ""
  echo "  Full log: ${LOG_FILE}"
  echo ""
}

kb_to_mb() {
  local kb=$1
  awk -v kb="$kb" 'BEGIN { printf "%s KB  (~%.1f MB)", kb, kb / 1024 }'
}

bytes_to_mb() {
  local bytes=${1:-0}
  awk -v bytes="$bytes" 'BEGIN { printf "%.2f", bytes / 1048576 }'
}

# wait for app to be ready
sleep 1

echo "${bold}  Sampling RSS every ${SAMPLE_INTERVAL}s  (close the app window to finish)...${reset}"
echo ""
printf "  %-6s  %s\n" "Sample" "RSS"
printf "  %-6s  %s\n" "------" "---"

while kill -0 "$APP_PID" 2>/dev/null && [[ $SAMPLE_N -lt $MAX_SAMPLES ]]; do
  RSS=$(ps -o rss= -p "$APP_PID" 2>/dev/null | tr -d ' ' || echo "")
  if [[ -n "$RSS" && "$RSS" =~ ^[0-9]+$ ]]; then
    RSS_VALUES+=("$RSS")
    (( RSS > PEAK_RSS )) && PEAK_RSS=$RSS
    (( SAMPLE_N++ ))
    printf "  %-6d  %s KB  (~%s MB)\n" \
      "$SAMPLE_N" "$RSS" "$(awk -v rss="$RSS" 'BEGIN { printf "%.1f", rss / 1024 }')"
  fi
  sleep "$SAMPLE_INTERVAL"
done

#!/usr/bin/env bash
# mem_check.sh — memory profiler for wa_gpui
# Usage: ./mem_check.sh [--release] [--samples N] [--interval S]
#
# Runs wa_gpui with heap logging enabled, samples RSS every N seconds,
# and prints a summary when the app exits or you Ctrl-C.

set -euo pipefail

# ── defaults ──────────────────────────────────────────────────────────────────
PROFILE="dev"
BUILD_FLAG=""
BINARY="./target/debug/wa_gpui"
SAMPLE_INTERVAL=2      # seconds between RSS samples
MAX_SAMPLES=600        # safety cap (~20 min at 2s interval)
LOG_FILE=$(mktemp /tmp/wa_gpui_mem_XXXXXX.log)

# ── arg parsing ───────────────────────────────────────────────────────────────
while [[ $# -gt 0 ]]; do
  case $1 in
    --release)  PROFILE="release"; BUILD_FLAG="--release"; BINARY="./target/release/wa_gpui" ;;
    --samples)  MAX_SAMPLES="$2"; shift ;;
    --interval) SAMPLE_INTERVAL="$2"; shift ;;
    *) echo "Unknown arg: $1"; exit 1 ;;
  esac
  shift
done

# ── colours ───────────────────────────────────────────────────────────────────
bold=$'\e[1m'; cyan=$'\e[36m'; green=$'\e[32m'; yellow=$'\e[33m'; reset=$'\e[0m'

echo ""
echo "${bold}${cyan}══════════════════════════════════════════${reset}"
echo "${bold}  wa_gpui memory profiler  [profile: ${PROFILE}]${reset}"
echo "${bold}${cyan}══════════════════════════════════════════${reset}"
echo ""

# ── build ─────────────────────────────────────────────────────────────────────
echo "${bold}▶ Building...${reset}"
cargo build $BUILD_FLAG --bin wa_gpui 2>&1 | grep -E "^(error|warning\[|Compiling|Finished)" || true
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
  echo ""
  echo "${bold}▶ Stopping app (PID ${APP_PID})...${reset}"
  kill "$APP_PID" 2>/dev/null || true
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
    local last="${RSS_VALUES[-1]}"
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
      # extract fields
      chats=$(echo "$line"      | grep -oP 'chats=\K[0-9]+')
      messages=$(echo "$line"   | grep -oP 'messages=\K[0-9]+')
      heap=$(echo "$line"       | grep -oP 'estimated_heap_bytes=\K[0-9]+')
      heap_mb=$(echo "scale=2; $heap / 1048576" | bc)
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
  local mb=$(echo "scale=1; $kb / 1024" | bc)
  printf "%s KB  (~%s MB)" "$kb" "$mb"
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
      "$SAMPLE_N" "$RSS" "$(echo "scale=1; $RSS/1024" | bc)"
  fi
  sleep "$SAMPLE_INTERVAL"
done

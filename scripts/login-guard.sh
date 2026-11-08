#!/usr/bin/env bash
# zDesk login guard (user service helper; never run with sudo).
#
#   check       ExecCondition: skip autostart while a previous attempt is pending.
#   wait-ready  ExecStartPre: wait until GNOME reports that the session has
#               finished starting, instead of a blind fixed delay.
#   arm         ExecStartPre: write the recovery marker for this boot.
#   stopped     ExecStopPost: clear the marker after a clean stop.
#   reset       Manual: clear a pending marker so the next autostart may run.
#   status      Print "pending <boot>" or "clear" (used by zDesk Settings).
set -euo pipefail

umask 077
state_dir="${HOME:?}/.cache/zdesk"
marker="$state_dir/startup-pending"
boot_id=$(< /proc/sys/kernel/random/boot_id)

# Tunables in seconds; override with Environment= in a service drop-in.
ready_timeout="${ZDESK_READY_TIMEOUT:-90}"
# Without org.gnome.SessionManager (another desktop), fall back to the old
# fixed delay.
fallback_delay="${ZDESK_FALLBACK_DELAY:-30}"
# Extra time after GNOME reports "running", only when the guard had to wait.
settle_delay="${ZDESK_SETTLE_DELAY:-3}"
# Xwayland must already be up this long. zDesk must never be the client that
# wakes on-demand Xwayland: v0.1.3 did so right after login and Xwayland
# crashed during startup, which ended the whole GNOME session.
xwayland_min_age="${ZDESK_XWAYLAND_MIN_AGE:-10}"

log() {
  printf 'zdesk login guard: %s\n' "$*" >&2
}

pending() {
  [[ -e "$marker" || -L "$marker" ]]
}

marked_boot() {
  local value="unknown"
  if [[ -r "$marker" ]]; then
    IFS= read -r value < "$marker" || true
  fi
  printf '%s\n' "$value"
}

# GNOME imports DISPLAY, WAYLAND_DISPLAY and XAUTHORITY into the user
# manager shortly after login. This process keeps the environment it was
# started with, so read the manager's current one; zdesk itself is started
# afterwards and receives the updated variables.
display_ready() {
  local line display="" wayland="" xauth=""
  while IFS= read -r line; do
    case "$line" in
      DISPLAY=*) display=${line#DISPLAY=} ;;
      WAYLAND_DISPLAY=*) wayland=${line#WAYLAND_DISPLAY=} ;;
      XAUTHORITY=*) xauth=${line#XAUTHORITY=} ;;
    esac
  done < <(systemctl --user show-environment 2> /dev/null || true)
  [[ -n "$display" && -n "$wayland" && -n "$xauth" && -r "$xauth" ]]
}

# Seconds since this user's Xwayland started; fails if it is not running.
# Checking the process never connects to the X socket, so it cannot wake it.
xwayland_age() {
  local pid
  pid=$(pgrep -o -u "$UID" -x Xwayland) || return 1
  ps -o etimes= -p "$pid" | tr -d ' '
}

# Prints: running | starting | absent
gnome_session_state() {
  local reply
  if ! command -v gdbus > /dev/null 2>&1; then
    echo absent
    return
  fi
  if ! reply=$(timeout 3 gdbus call --session \
    --dest org.gnome.SessionManager \
    --object-path /org/gnome/SessionManager \
    --method org.gnome.SessionManager.IsSessionRunning 2> /dev/null); then
    echo absent
    return
  fi
  if [[ "$reply" == "(true,)" ]]; then
    echo running
  else
    echo starting
  fi
}

case "${1:-}" in
  check)
    if pending; then
      log "automatic start skipped: previous attempt is pending (boot $(marked_boot)); open zDesk Settings or run '$0 reset' to retry"
      exit 1
    fi
    ;;
  wait-ready)
    start=$SECONDS
    state=absent
    waited=0
    while :; do
      elapsed=$((SECONDS - start))
      if display_ready; then
        state=$(gnome_session_state)
        if [[ "$state" == running ]]; then
          age=$(xwayland_age) || age=-1
          if ((age >= xwayland_min_age)); then
            break
          fi
          state="running, Xwayland $([[ $age -lt 0 ]] && echo 'not started' || echo "up ${age}s")"
        fi
        if [[ "$state" == absent ]] && ((elapsed >= fallback_delay)); then
          break
        fi
      fi
      if ((elapsed >= ready_timeout)); then
        log "desktop not ready after ${ready_timeout}s (session: $state); start skipped"
        exit 1
      fi
      waited=1
      sleep 1
    done
    if [[ "$state" == absent ]]; then
      log "GNOME session manager not found; continuing after the ${fallback_delay}s fallback delay"
    elif ((waited)); then
      log "GNOME session and Xwayland ready after $((SECONDS - start))s; starting in ${settle_delay}s"
      sleep "$settle_delay"
    fi
    ;;
  arm)
    mkdir -p -- "$state_dir"
    temp=$(mktemp "$state_dir/.startup.XXXXXXXX")
    trap 'rm -f -- "$temp"' EXIT
    printf '%s\n' "$boot_id" > "$temp"
    if ! ln -- "$temp" "$marker" 2> /dev/null; then
      log 'automatic start skipped: an attempt is already pending'
      exit 1
    fi
    rm -f -- "$temp"
    trap - EXIT
    log "startup armed (boot $boot_id)"
    ;;
  stopped)
    if ! pending; then
      exit 0
    fi
    if [[ "${SERVICE_RESULT:-}" != success ]]; then
      log "service ended with result ${SERVICE_RESULT:-unknown}; keeping recovery marker"
      exit 0
    fi
    if [[ "$(marked_boot)" != "$boot_id" ]]; then
      log 'recovery marker belongs to another attempt; keeping it'
      exit 0
    fi
    rm -- "$marker"
    log 'service stopped cleanly; recovery marker cleared'
    ;;
  reset)
    if pending; then
      rm -- "$marker"
      log 'recovery marker cleared; the next automatic start may run'
    else
      log 'no recovery marker exists'
    fi
    ;;
  status)
    if pending; then
      printf 'pending %s\n' "$(marked_boot)"
    else
      printf 'clear\n'
    fi
    ;;
  *)
    printf 'usage: %s {check|wait-ready|arm|stopped|reset|status}\n' "$0" >&2
    exit 2
    ;;
esac

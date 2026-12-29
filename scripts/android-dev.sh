#!/usr/bin/env bash
# Run the app on Android in dev mode: find the toolchain, reuse a connected
# device or start an emulator, then run `tauri android dev`.
#
# Usage: scripts/android-dev.sh [--tablet] [tauri android dev options]
#   --tablet  run on the tablet emulator, creating its AVD on first use
# Env:   JAVA_HOME            JDK for Gradle (default: Android Studio's jbr)
#        ANDROID_HOME         Android SDK (default ~/Android/Sdk)
#        NDK_HOME             NDK (default: the newest one in the SDK)
#        ZEIMA_AVD            emulator to start (default: the first non-tablet AVD)
#        ZEIMA_TABLET_AVD     tablet emulator (default Zeima_Tablet)
#        ZEIMA_EMULATOR_ARGS  extra emulator flags, e.g. "-no-window"
#
# The emulator keeps running after this script ends.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

die() { printf 'android-dev: %s\n' "$*" >&2; exit 1; }

tablet=0
if [[ "${1:-}" == --tablet ]]; then tablet=1; shift; fi
tablet_avd=${ZEIMA_TABLET_AVD:-Zeima_Tablet}

# Vite's port is fixed (vite.config.ts), so only one dev run works at a time.
for host in 127.0.0.1 ::1; do
  if (exec 3<>"/dev/tcp/$host/1420") 2>/dev/null; then
    die "Port 1420 is in use: stop the other dev run first (phone and tablet cannot run at once)."
  fi
done

# Gradle does not work with every system JDK, so only an explicit JAVA_HOME or
# Android Studio's bundled one is used.
find_jbr() {
  local cmd path dir
  for cmd in studio studio.sh android-studio; do
    path=$(command -v "$cmd") || continue
    dir=$(dirname "$(dirname "$(readlink -f "$path")")")
    if [[ -x "$dir/jbr/bin/java" ]]; then echo "$dir/jbr"; return; fi
  done
  for dir in "$HOME/android-studio" /opt/android-studio /usr/local/android-studio \
    "$HOME/.local/share/android-studio" \
    "$HOME/.local/share/JetBrains/Toolbox/apps/android-studio" \
    /snap/android-studio/current /snap/android-studio/current/android-studio; do
    if [[ -x "$dir/jbr/bin/java" ]]; then echo "$dir/jbr"; return; fi
  done
  return 1
}

if [[ -z "${JAVA_HOME:-}" || ! -x "$JAVA_HOME/bin/java" ]]; then
  JAVA_HOME=$(find_jbr) || die "Android Studio's JDK not found. Set JAVA_HOME to its jbr directory."
fi

ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
[[ -d "$ANDROID_HOME" ]] || die "Android SDK not found at $ANDROID_HOME. Set ANDROID_HOME."

if [[ -z "${NDK_HOME:-}" ]]; then
  NDK_HOME=$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -n 1)
fi
[[ -n "$NDK_HOME" && -d "$NDK_HOME" ]] || die "Android NDK not found. Install it with the SDK manager or set NDK_HOME."

export JAVA_HOME ANDROID_HOME NDK_HOME
export PATH="$ANDROID_HOME/platform-tools:$PATH"
command -v adb >/dev/null || die "adb not found. Install the SDK platform-tools."

emulator="$ANDROID_HOME/emulator/emulator"
avd_home=${ANDROID_AVD_HOME:-$HOME/.android/avd}

list_avds() { "$emulator" -list-avds | grep -v '^INFO' || true; }

avd_of() { timeout 5 adb -s "$1" emu avd name 2>/dev/null | head -n 1 | tr -d '\r'; }

# Serials by state: "device" only, or any state.
serials() { adb devices | awk -v want="${1:-}" 'NR > 1 && NF >= 2 && (want == "" || $2 == want) { print $1 }'; }

# The running emulator for AVD $1, booted or not.
serial_of_avd() {
  local s
  for s in $(serials); do
    if [[ $s == emulator-* && "$(avd_of "$s")" == "$1" ]]; then echo "$s"; return; fi
  done
  return 1
}

create_tablet_avd() {
  local name=$1 image="" first config avdmanager="$ANDROID_HOME/cmdline-tools/latest/bin/avdmanager"
  [[ -e "$avd_home/$name.ini" || -e "$avd_home/$name.avd" ]] &&
    die "AVD files for $name exist in $avd_home but the emulator does not list it."

  # The image an existing AVD uses, else the newest installed x86_64 one.
  for first in $(list_avds); do
    config=$(sed -n 's/^path=//p' "$avd_home/$first.ini" 2>/dev/null)/config.ini
    image=$(sed -n 's/^image\.sysdir\.1 *= *//p' "$config" 2>/dev/null)
    image=${image%/}
    [[ $image == */x86_64 && -d "$ANDROID_HOME/$image" ]] && break
    image=""
  done
  if [[ -z $image ]]; then
    image=$(cd "$ANDROID_HOME" && find system-images -mindepth 3 -maxdepth 3 -type d -name x86_64 2>/dev/null | sort -V | tail -n 1)
  fi
  [[ -n $image ]] || die "No x86_64 system image installed. Install one with the SDK manager."

  echo "android-dev: creating tablet AVD $name from $image"
  config="$avd_home/$name.avd/config.ini"
  local target tag
  target=$(cut -d/ -f2 <<<"$image")
  tag=$(cut -d/ -f3 <<<"$image")
  if [[ -x $avdmanager ]]; then
    echo no | ANDROID_AVD_HOME="$avd_home" "$avdmanager" create avd -n "$name" \
      -k "${image//\//;}" -d pixel_tablet >/dev/null || die "avdmanager could not create $name."
  else
    mkdir -p "$avd_home/$name.avd"
    printf '%s\n' avd.ini.encoding=UTF-8 "path=$avd_home/$name.avd" "target=$target" >"$avd_home/$name.ini"
    printf '%s\n' "AvdId=$name" avd.ini.encoding=UTF-8 abi.type=x86_64 hw.cpu.arch=x86_64 \
      "image.sysdir.1=$image/" "tag.id=$tag" hw.lcd.width=2560 hw.lcd.height=1600 hw.lcd.density=320 \
      hw.gpu.enabled=yes disk.dataPartition.size=6G >"$config"
  fi
  # avdmanager can write target=android-0 for images newer than itself. The
  # emulator then drops graphics features and Android crashes while booting.
  sed -i "s/^target=.*/target=$target/" "$avd_home/$name.ini"
  sed -i -E '/^(target|hw\.(keyboard|ramSize|initialOrientation)) *=/d' "$config"
  printf '%s\n' "target=$target" hw.keyboard=yes hw.ramSize=3072 hw.initialOrientation=landscape >>"$config"
}

# Start AVD $1 unless it already runs, wait for it to boot and set $serial.
use_emulator() {
  local avd=$1 log="" pid="" deadline
  local -a extra
  if ! serial=$(serial_of_avd "$avd"); then
    read -ra extra <<<"${ZEIMA_EMULATOR_ARGS:-}"
    log=$(mktemp "${TMPDIR:-/tmp}/zeima-emulator.XXXXXX")
    echo "android-dev: starting emulator $avd (log: $log)"
    # Its own session, so Ctrl+C here does not reach it. Only -gpu host works
    # reliably; other modes can segfault.
    setsid nohup "$emulator" -avd "$avd" -gpu host "${extra[@]}" >"$log" 2>&1 </dev/null &
    pid=$!
  fi

  deadline=$((SECONDS + 180))
  until serial=$(serial_of_avd "$avd") &&
    [[ "$(timeout 5 adb -s "$serial" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" == 1 ]]; do
    if [[ -n $pid ]] && ! kill -0 "$pid" 2>/dev/null; then
      tail -n 20 "$log" >&2
      die "The emulator exited. Log: $log"
    fi
    ((SECONDS < deadline)) || die "Emulator $avd did not boot within 180 s. ${log:+Log: $log}"
    sleep 2
  done
}

adb start-server >/dev/null
serial=""
if ((tablet)); then
  [[ -x "$emulator" ]] || die "No emulator at $emulator."
  list_avds | grep -qxF "$tablet_avd" || create_tablet_avd "$tablet_avd"
  use_emulator "$tablet_avd"
else
  # A real device wins, then any running emulator other than the tablet.
  serial=$(serials device | grep -v '^emulator-' | head -n 1 || true)
  if [[ -z $serial ]]; then
    for s in $(serials device); do
      if [[ "$(avd_of "$s")" != "$tablet_avd" ]]; then serial=$s; break; fi
    done
  fi
  if [[ -n $serial ]]; then
    echo "android-dev: using the connected device $serial"
  else
    [[ -x "$emulator" ]] || die "No device connected and no emulator at $emulator."
    avd=${ZEIMA_AVD:-$(list_avds | grep -vxF "$tablet_avd" | head -n 1 || true)}
    [[ -n "$avd" ]] || die "No device connected and no phone AVD. Create one in Android Studio's Device Manager."
    use_emulator "$avd"
  fi
fi

# With several devices `tauri android dev` would ask, so name ours the way the
# CLI does: the AVD name, or a real device's Bluetooth name (else its model).
device=()
if ((tablet || $(serials device | wc -l) > 1)); then
  if [[ $serial == emulator-* ]]; then
    name=$(avd_of "$serial")
  else
    name=$(adb -s "$serial" shell dumpsys bluetooth_manager 2>/dev/null | tr -d '\r' |
      sed -n 's/.*\bname: //p' | head -n 1 || true)
    [[ -n $name ]] || name=$(adb -s "$serial" shell getprop ro.product.model | tr -d '\r')
  fi
  # Unless a device name was passed in.
  [[ -n $name && ( -z ${1:-} || $1 == -* ) ]] && device=("$name")
fi

exec bunx tauri android dev "${device[@]}" "$@"

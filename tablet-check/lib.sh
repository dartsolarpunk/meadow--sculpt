export PATH="$ANDROID_HOME/emulator:$ANDROID_HOME/platform-tools:$PATH"
OUT="$PWD/out"; mkdir -p "$OUT"; PKG=com.dartmeadow.sculpt; D=/data/data/$PKG/files; N=0
say() { echo "[$(date +%T)] $*" | tee -a "$OUT/log.txt"; }
shot() { adb exec-out screencap -p > "$OUT/$1.png"; say "shot $1"; }
tap() { adb shell input tap "$1" "$2"; sleep "${3:-1.5}"; }
drag() { adb shell input swipe "$1" "$2" "$3" "$4" "${5:-600}"; sleep "${6:-1}"; }
key() { adb shell input keyevent "$1"; sleep 1; }
boot() {
  emulator -avd t -no-window -no-audio -no-boot-anim -no-snapshot -gpu "${GPU:-swiftshader_indirect}" -memory 6144 -cores 4 -partition-size 6144 > "$OUT/emulator.log" 2>&1 &
  for i in $(seq 90); do [ "$(timeout 5 adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ] && break; sleep 2; done
  [ "$i" -lt 90 ] || { say "no boot"; exit 1; }
  adb root; sleep 3; adb wait-for-device
  adb shell settings put global window_animation_scale 0; adb shell settings put global transition_animation_scale 0
  adb shell settings put secure immersive_mode_confirmations confirmed; adb shell settings put system accelerometer_rotation 0
  adb shell settings put system screen_off_timeout 1800000; adb shell wm dismiss-keyguard
  say "booted: $(adb shell getprop ro.build.version.release) sdk $(adb shell getprop ro.build.version.sdk)"
}
size() { adb shell wm size "$1"; adb shell wm density "$2"; adb shell settings put system user_rotation "${3:-0}"; sleep 2; }
start() { adb shell am start -W -n $PKG/.MeadowActivity | tee -a "$OUT/log.txt"; sleep "${1:-12}"; }
stop() { adb shell am force-stop $PKG; sleep 1; }
# Tap something in Android's own screens (file picker) by its text.
taptext() {
  adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1; adb exec-out cat /sdcard/ui.xml > /tmp/ui.xml
  xy=$(python3 - "$1" <<'PY'
import re,sys,xml.etree.ElementTree as E
want=sys.argv[1].lower()
for n in E.parse('/tmp/ui.xml').iter('node'):
    if want in (n.get('text','')+'|'+n.get('content-desc','')).lower():
        a=list(map(int,re.findall(r'\d+',n.get('bounds')))); print((a[0]+a[2])//2,(a[1]+a[3])//2); break
PY
)
  say "text '$1' at: $xy"; [ -n "$xy" ] && tap $xy "${2:-2}"
}

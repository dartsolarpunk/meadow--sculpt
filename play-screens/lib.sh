export PATH="$ANDROID_HOME/emulator:$ANDROID_HOME/platform-tools:$PATH"
OUT="$PWD/out"; mkdir -p "$OUT"; PKG=com.dartmeadow.sculpt; D=/data/data/$PKG/files; N=0
say() { echo "[$(date +%T)] $*" | tee -a "$OUT/log.txt"; }
shot() { adb exec-out screencap -p > "$OUT/$1.png"; say "shot $1"; }
tap() { adb shell "input motionevent DOWN $1 $2; sleep 0.25; input motionevent UP $1 $2"; sleep "${3:-1.5}"; }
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
start() { adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER $PKG | tee -a "$OUT/log.txt"; sleep "${1:-12}"; }
stop() { adb shell am force-stop $PKG; sleep 1; }
own() { local u; u=$(adb shell stat -c %u /data/data/$PKG | tr -d '\r'); adb shell "chown -R $u:$u $D; restorecon -R $D"; }
getapk() {  # RUN=<Android APK run id>: that run's file (same code, before its release is out); else the latest release
  if [ -n "$RUN" ]; then gh run download "$RUN" -R "$GITHUB_REPOSITORY" -n MeadowSculpt-android-apk -D /tmp/apk; cp "$(find /tmp/apk -name '*.apk' | head -1)" /tmp/app.apk; say "run $RUN"
  else TAG=$(gh release view -R "$GITHUB_REPOSITORY" --json tagName -q .tagName); say "release $TAG"; gh release download "$TAG" -R "$GITHUB_REPOSITORY" -p '*.apk' -O /tmp/app.apk; fi
  adb install -g /tmp/app.apk | tee -a "$OUT/log.txt"
}

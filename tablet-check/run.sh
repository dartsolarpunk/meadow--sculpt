set -x; . tablet-check/lib.sh
boot; adb install -g apk-out/app.apk | tee -a "$OUT/log.txt"
for t in 1 2 3 4 5 6; do
  size 750x1200 150 1; sleep 3; adb exec-out screencap -p > /tmp/s.png
  got=$(python3 -c "import struct;d=open('/tmp/s.png','rb').read(24);print(*struct.unpack('>II',d[16:24]))"); say "screen: $got"
  [ "$got" = "1200 750" ] && break; adb shell wm size reset; sleep 3
done
adb push tablet-check/belt.oxb /sdcard/Download/belt.oxb
adb shell content call --method scan_volume --uri content://media --arg external_primary; sleep 2
C=$D/config/oxybrush
start 8; key KEYCODE_HOME; sleep 2; stop
adb shell "S=$C/settings.txt; sed -i '/^show_splash/d;/^welcome_at_startup/d' \$S; printf 'show_splash = false\nwelcome_at_startup = false\n' >> \$S"
id=$(adb shell "content query --uri content://media/external/file --projection _id --where \"_display_name='belt.oxb'\"" | grep -o '_id=[0-9]*' | cut -d= -f2 | head -1); say "file id $id"
start 9; shot 01-start
# The shell user can hand over a file it put there; root can't.
adb unroot; sleep 4; adb wait-for-device
adb shell am start -W -a android.intent.action.VIEW -d content://media/external/file/$id -t application/octet-stream --grant-read-uri-permission -n $PKG/.MeadowActivity | tee -a "$OUT/log.txt"; sleep 8; shot 02-opened
. tablet-check/steps.sh
adb root; sleep 3; adb wait-for-device
adb logcat -d -s MeadowSculpt:* AndroidRuntime:* DEBUG:* System.err:* | tail -300 > "$OUT/logcat.txt"

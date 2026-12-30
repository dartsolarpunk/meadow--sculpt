set -x; . tablet-check/lib.sh
DOCS="/sdcard/Documents/Meadow Sculpt"
# Places are given in the tablet's own 1920x1200; the emulator draws in software, so it runs smaller.
tap() { adb shell input tap $(($1*5/8)) $(($2*5/8)); sleep "${3:-5}"; }
sys() { adb shell input tap $1 $2; sleep "${3:-3}"; }
boot; adb install -g apk-out/app.apk | tee -a "$OUT/log.txt"
for t in 1 2 3 4 5 6; do
  size 750x1200 150 1; sleep 3; adb exec-out screencap -p > /tmp/s.png
  got=$(python3 -c "import struct;d=open('/tmp/s.png','rb').read(24);print(*struct.unpack('>II',d[16:24]))"); say "screen: $got"
  [ "$got" = "1200 750" ] && break; adb shell wm size reset; sleep 3
done
adb push tablet-check/ref.jpg /sdcard/Pictures/ref.jpg; adb push tablet-check/clip.mp4 /sdcard/Movies/clip.mp4
adb shell content call --method scan_volume --uri content://media --arg external_primary
C=$D/config/oxybrush
start 8; key KEYCODE_HOME; sleep 2; stop
adb shell "S=$C/settings.txt; sed -i '/^show_splash/d;/^welcome_at_startup/d' \$S; printf 'show_splash = false\nwelcome_at_startup = false\n' >> \$S"
# A made-up key: the chat opens, and sending shows how an error looks.
adb shell "printf 'sk-ant-api03-not-a-real-key-000000' > $C/claude_api_key; printf 'enabled = true\nmodel = claude-opus-5-6\neffort = medium\nremote = false\nrelay_url = \n' > $C/claude.txt; chown \$(stat -c %u:%g $C/settings.txt) $C/claude_api_key $C/claude.txt; restorecon -R $C; ls -laZ $C" | tee -a "$OUT/log.txt"
ime() { adb shell dumpsys input_method | grep -E "mInputShown|inputType=|initialSel|mCurMethodId|mServedView|fieldId" | head -12 | sed "s/^/$1: /" | tee -a "$OUT/log.txt"; }
start 9; shot 01-start
tap 1772 38 7; shot 02-claude
tap 480 1016 9; shot 03-keyboard; ime box
sys 973 572 2; sys 1031 519 3; sys 473 677 2; shot 04-screen-keys
sys 1143 471 8; shot 05-mic
taptext "While using" 6; shot 05b-mic-allowed; key KEYCODE_BACK; sleep 4
shot 06-keyboard-down
key KEYCODE_HOME; sleep 2; start 6; shot 07-back-again
tap 208 1102 8; shot 08-picker
adb shell input swipe 101 267 101 267 1200; sleep 3; sys 268 267 3; shot 09-two-picked
taptext "Select" 10; shot 10-attached
adb shell uiautomator dump /sdcard/ui.xml; adb exec-out cat /sdcard/ui.xml > "$OUT/picker.xml"
tap 216 906 8; shot 11-claude-app; key KEYCODE_BACK; sleep 3; shot 11b-back
tap 708 1102 12; shot 12-sent
adb logcat -d -s MeadowSculpt:* AndroidRuntime:* DEBUG:* System.err:* | tail -300 > "$OUT/logcat.txt"

set -x; . tablet-check/lib.sh
DOCS="/sdcard/Documents/Meadow Sculpt"
boot; adb install -g apk-out/app.apk | tee -a "$OUT/log.txt"
size 1200x1920 240 1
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
adb shell input text "hello"; sleep 5; shot 04-typed
key KEYCODE_HOME; sleep 2; start 6; shot 05-back-again; ime back
# Keys of the on-screen keyboard itself, found by eye from 03: the middle of the letter rows.
sys 600 560 3; sys 700 560 3; shot 06-screen-keys
adb shell uiautomator dump /sdcard/ui.xml; adb exec-out cat /sdcard/ui.xml > "$OUT/keyboard.xml"
taptext "voice" 6; shot 07-mic
taptext "Allow" 3 ; taptext "While using" 5; shot 08-mic-allowed
key KEYCODE_BACK; sleep 3; shot 09-keyboard-down
tap 208 1102 8; shot 10-picker
adb shell uiautomator dump /sdcard/ui.xml; adb exec-out cat /sdcard/ui.xml > "$OUT/picker.xml"
taptext "Photo" 5; shot 11-picked-one; taptext "Video" 4; shot 12-picked-two; taptext "Add" 9; taptext "Done" 9; shot 13-attached
adb logcat -d -s MeadowSculpt:* AndroidRuntime:* DEBUG:* System.err:* | tail -300 > "$OUT/logcat.txt"

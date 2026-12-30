set -x; . play-screens/lib.sh
boot; getapk
size 1440x2560 280 1
start 15; shot a-first; sleep 10; shot a-first2
key KEYCODE_BACK; sleep 2; shot b-after-back
adb shell dumpsys window | grep -i "mCurrentFocus" | tee -a "$OUT/log.txt"
stop
adb shell "find $D -type f | head -50; cat $D/config/oxybrush/settings.txt" > "$OUT/files.txt"
adb shell "ls -la '/sdcard/Documents/Meadow Sculpt'" >> "$OUT/files.txt"
gunzip -k play-screens/coral.obj.gz
# file test: a mesh put in the app's folder by something other than the app
adb shell "su 2000 mkdir -p '/sdcard/Documents/Meadow Sculpt'"; adb push play-screens/coral.obj "/sdcard/Documents/Meadow Sculpt/from-other-app.obj"
adb shell "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d 'file:///sdcard/Documents/Meadow Sculpt/from-other-app.obj'"
adb shell "ls -la '/sdcard/Documents/Meadow Sculpt'; run-as $PKG ls; content query --uri content://media/external/file --projection _data:owner_package_name --where \"_data like '%Meadow Sculpt%'\"" >> "$OUT/files.txt" 2>&1
# open Coral from the app's own storage through Open recent
adb push play-screens/coral.obj $D/coral.obj
adb shell "echo 'recent = $D/coral.obj' >> $D/config/oxybrush/settings.txt; sed -i 's/^show_splash.*/show_splash = false/' $D/config/oxybrush/settings.txt; grep -q show_splash $D/config/oxybrush/settings.txt || echo 'show_splash = false' >> $D/config/oxybrush/settings.txt"
own; start 12; shot c-main
tap 40 40 2; shot d-menu1; key KEYCODE_BACK
adb logcat -d -s MeadowSculpt:* AndroidRuntime:* DEBUG:* | tail -200 > "$OUT/logcat.txt"

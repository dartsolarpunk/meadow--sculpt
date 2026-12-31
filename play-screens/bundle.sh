PKG=com.dm.meadowsculpt; . play-screens/lib.sh
boot
java -jar bt.jar install-apks --apks=/tmp/t.apks --adb="$(which adb)" 2>&1 | tee -a "$OUT/log.txt"
size 1440x2560 280 1
start 30; shot t1-start
adb shell dumpsys package $PKG | grep -E "versionCode|versionName|targetSdk" | tee -a "$OUT/log.txt"
key KEYCODE_BACK; sleep 8; shot t2-after-back          # Back must reach the app: it closes the splash card
adb shell dumpsys window | grep mCurrentFocus | tee -a "$OUT/log.txt"
tap 108 45 3; shot t3-menu
adb shell "mkdir -p '/sdcard/Documents/Meadow Sculpt'"; key KEYCODE_BACK; sleep 6; shot t4-back-again
adb shell pidof $PKG | tee -a "$OUT/log.txt"; adb shell logcat -d -b events | grep -E "am_anr|am_crash" | tail -5 | tee -a "$OUT/log.txt"
stop
printf fake > /tmp/k; F=$D/config/oxybrush
adb push /tmp/k $F/claude_api_key; adb push /tmp/k $F/claude_connector_device; own
adb shell "bmgr enable true; bmgr transport com.android.localtransport/.LocalTransport; settings put secure backup_local_transport_parameters 'is_encrypted=true'; bmgr backupnow --monitor-verbose $PKG" | tee -a "$OUT/log.txt"
adb shell "find /data -path '*localtransport*' -name '*sculpt*' 2>/dev/null; cd /data/data/com.android.localtransport/files 2>/dev/null && find . -type f | head" | tee -a "$OUT/log.txt"
f=$(adb shell "find /data -type f -name '$PKG' 2>/dev/null | grep -i full | head -1" | tr -d '\r'); [ -n "$f" ] && adb pull "$f" /tmp/b.tar && tar tf /tmp/b.tar | tee "$OUT/backup-list.txt"
adb logcat -d -s MeadowSculpt:* AndroidRuntime:E DEBUG:* | tail -60 > "$OUT/logcat.txt"

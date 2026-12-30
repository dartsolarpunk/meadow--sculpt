. play-screens/lib.sh; . play-screens/prep.sh
boot; getapk
T10="1440x2560 280 1"; T7="1080x1920 280 1"; PH="1080x1920 400 1"
size $T10
prep "'show_splash = false'"
adb push play-screens/cloth.txt $D/projects/Cloth.obj; own
go() { stop; adb shell "find $D -name 'autosave*' -print -exec rm -rf {} +" | tee -a "$OUT/log.txt"; rm -f /tmp/mcp.json; start 7; m connect; }
all() { shot "$1-tab10"; size $T7; sleep 7; shot "$1-tab7"; size $PH; sleep 7; shot "$1-phone"; size $T10; sleep 6; }
lt() { adb shell input tap $(($1*5/8)) $(($2*5/8)); sleep "${3:-3}"; }
coral() { m open "{\"path\":\"$D/projects/Coral.obj\",\"discard\":true}"; sleep 1; m delete_piece '{"name":"Sphere"}'; m select_piece '{"name":"Coral"}'; m set_camera '{"yaw_deg":40,"pitch_deg":8,"frame":true}'; m set_camera '{"distance":12.5}'; sleep 3; }
size 900x1600 175 1
go; coral
m run_menu '{"path":"View > Materials panel"}'; sleep 3; lt 2296 901 3; shot z1-fur
for k in 2 3 4 5; do adb shell input swipe 1500 700 1500 350 900; sleep 3; shot z$k-fur; done
size $T10
go; coral; m run_menu '{"path":"Tools > Transform > Move"}'; sleep 7; shot z6-move
m run_menu '{"path":"Tools > Transform > All"}'; sleep 6; all k2-transform
stop; adb shell "sed -i -e '/^show_splash/d' -e '/^recent/d' $D/config/oxybrush/settings.txt; find $D -name 'autosave*' -exec rm -rf {} +"; own; start 75; all k5-splash

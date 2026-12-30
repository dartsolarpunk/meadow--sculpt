. play-screens/lib.sh; . play-screens/prep.sh
boot; getapk
T10="1440x2560 280 1"; T7="1080x1920 280 1"; PH="1080x1920 400 1"
size $T10
prep "'show_splash = false'"
adb push play-screens/cloth.txt $D/projects/Cloth.obj; own
go() { stop; adb shell "find $D -name 'autosave*' -print -exec rm -rf {} +" | tee -a "$OUT/log.txt"; rm -f /tmp/mcp.json; start 7; m connect; }
all() { shot "$1-tab10"; size $T7; sleep 7; shot "$1-tab7"; size $PH; sleep 7; shot "$1-phone"; size $T10; sleep 6; }
itap() { adb shell input tap "$1" "$2"; sleep "${3:-5}"; }
ltap() { adb shell "input motionevent DOWN $1 $2; sleep 1; input motionevent UP $1 $2"; sleep "${3:-5}"; }
go
m open "{\"path\":\"$D/projects/Coral.obj\",\"discard\":true}"; sleep 2; m delete_piece '{"name":"Sphere"}'; m select_piece '{"name":"Coral"}'
m set_camera '{"yaw_deg":40,"pitch_deg":8,"frame":true}'; m set_camera '{"distance":12.5}'; sleep 6
itap 2505 280 7; shot y1-transform
ltap 2505 400 7; shot y2-select
m run_menu '{"path":"View > Materials panel"}'; sleep 6; itap 2296 901 7; shot y3-fur
ltap 2296 901 7; shot y4-fur
drag 2200 1250 2200 450 700 6; shot y5-scrolled
m run_menu '{"path":"View > Show settings panel"}'; sleep 5; shot y6-nopanel

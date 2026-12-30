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
two() { size $T7; sleep 5; [ -n "$2" ] && m set_camera "{\"distance\":$2}"; sleep 6; shot "$1-tab7"; size $PH; sleep 6; shot "$1-phone"; size $T10; sleep 4; }
size 900x1600 175 1
go; coral
m run_menu '{"path":"View > Materials panel"}'; sleep 3; lt 2296 901 3
adb shell input swipe 1500 700 1500 350 900; sleep 3; adb shell input tap 1260 710; sleep 14; shot z1-grown
m save "{\"path\":\"$D/projects/CoralFur.oxb\"}" full; sleep 2; shot z2-saved; adb shell ls -la $D/projects | tee -a "$OUT/log.txt"
size $T10
go; m open "{\"path\":\"$D/projects/CoralFur.oxb\",\"discard\":true}"; sleep 3
m set_camera '{"yaw_deg":40,"pitch_deg":8,"distance":12.5}'; sleep 12; shot k4-fur-tab10; two k4-fur
m set_camera '{"yaw_deg":62,"pitch_deg":6,"distance":7}'; sleep 12; shot z3-furclose
go; coral; m run_menu '{"path":"Tools > Transform > All"}'; sleep 6; two k2-transform 21
go
m open "{\"path\":\"$D/projects/Cloth.obj\",\"discard\":true}"; sleep 1
m transform_piece '{"name":"Cloth","translate":[0,1.12,0]}'; m run_menu '{"path":"View > Material > Jade"}'
m physics_set '{"name":"Cloth","role":"cloth","options":{"preset":0,"self_collision":true}}'
m physics_set '{"name":"Sphere","role":"collider"}'; m physics_set '{"settings":{"end":36,"floor":false,"wind":false}}'
m set_camera '{"yaw_deg":28,"pitch_deg":14,"distance":8.5}'
m physics_bake '{"op":"bake"}'
for i in $(seq 24); do sleep 5; timeout 20 python3 play-screens/mcp.py physics_get '{}' full > "$OUT/phys.json" 2>&1; grep -q '"baking":null' "$OUT/phys.json" && break; done; say "bake wait $i"
m physics_playback '{"op":"frame","frame":32}'; m run_menu '{"path":"View > Show settings panel"}'; sleep 5; shot z4-cloth; two k3-cloth 9.5

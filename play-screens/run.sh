. play-screens/lib.sh; . play-screens/prep.sh
boot; getapk
T10="1440x2560 280 1"; T7="1080x1920 280 1"; PH="1080x1920 400 1"
size $T10
prep "'show_splash = false'"
adb push play-screens/cloth.txt $D/projects/Cloth.obj; own
go() { stop; adb shell "find $D -type d \( -iname '*recover*' -o -iname '*autosave*' \) | head; rm -rf \$(find $D -type d \( -iname '*recover*' -o -iname '*autosave*' \))"; rm -f /tmp/mcp.json; start 7; m connect; }
all() { shot "$1-tab10"; size $T7; sleep 7; shot "$1-tab7"; size $PH; sleep 7; shot "$1-phone"; size $T10; sleep 6; }
go
m open "{\"path\":\"$D/projects/Coral.obj\",\"discard\":true}"; sleep 2; m delete_piece '{"name":"Sphere"}'
m set_camera '{"yaw_deg":40,"pitch_deg":8,"frame":true}'; m set_camera '{"distance":12.5}'; sleep 7; all k1-coral
tap 2505 280 6; all k2-transform; tap 2505 280 4
m select_piece '{"name":"Coral"}'; m run_menu '{"path":"View > Materials panel"}'; sleep 5; tap 2297 901 6; shot x1-furtab
drag 2200 1250 2200 450 700 5; shot x2-furtab
go
m open "{\"path\":\"$D/projects/Cloth.obj\",\"discard\":true}"; sleep 1
m transform_piece '{"name":"Cloth","translate":[0,1.12,0]}'; m run_menu '{"path":"View > Material > Jade"}'
m physics_set '{"name":"Cloth","role":"cloth","options":{"preset":0,"self_collision":true}}'
m physics_set '{"name":"Sphere","role":"collider"}'; m physics_set '{"settings":{"end":36,"floor":false,"wind":false}}'
m set_camera '{"yaw_deg":28,"pitch_deg":14,"distance":8.5}'
m physics_bake '{"op":"bake"}'
for i in $(seq 24); do sleep 5; timeout 20 python3 play-screens/mcp.py physics_get '{}' full > "$OUT/phys.json" 2>&1; grep -q '"baking":null' "$OUT/phys.json" && break; done; say "bake wait $i"
m physics_playback '{"op":"frame","frame":32}'; sleep 6; all k3-cloth

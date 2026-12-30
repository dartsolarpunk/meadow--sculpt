. play-screens/lib.sh; . play-screens/prep.sh
boot; RUN=52693435846; getapk
size 1440x2560 280 1
prep "'show_splash = false'"
adb push play-screens/cloth.txt $D/projects/Cloth.obj; own
go() { stop; rm -f /tmp/mcp.json; start 7; m connect; }
go
m open "{\"path\":\"$D/projects/Cloth.obj\",\"discard\":true}"; sleep 1
m transform_piece '{"name":"Cloth","translate":[0,1.15,0]}'
m run_menu '{"path":"View > Material > Crimson clay"}'
m physics_set '{"name":"Cloth","role":"cloth","options":{"preset":0,"self_collision":true}}' full
m physics_set '{"name":"Sphere","role":"collider"}'
m physics_set '{"settings":{"end":48,"floor":false}}'
m physics_bake '{"op":"bake"}'
for i in 1 2 3 4 5 6 7 8; do sleep 5; timeout 20 python3 play-screens/mcp.py physics_get '{}' full > "$OUT/phys.json" 2>&1; tr -d '\n ' < "$OUT/phys.json" | grep -oE '"(bak|state|progress|frames)[^,]*,[^,]*' | tr '\n' ' '; echo; done | tee -a "$OUT/log.txt"
m set_camera '{"yaw_deg":28,"pitch_deg":14,"distance":6.5}'; m physics_playback '{"op":"frame","frame":44}'; sleep 6; shot i1-cloth
go
m open "{\"path\":\"$D/projects/Coral.obj\",\"discard\":true}"; sleep 2; m delete_piece '{"name":"Sphere"}'
m set_camera '{"yaw_deg":40,"pitch_deg":8,"frame":true}'; m set_camera '{"distance":11.5}'; sleep 6; shot i2-coral
tap 2505 280 6; shot i3-transform
m select_piece '{"name":"Coral"}'; m run_menu '{"path":"View > Materials panel"}'; sleep 5; tap 2297 901 5; shot i4-furtab
drag 2200 1200 2200 500 600 4; shot i5-furtab2
stop; adb shell "sed -i -e '/^show_splash/d' $D/config/oxybrush/settings.txt"; own; start 28; shot i6-splash

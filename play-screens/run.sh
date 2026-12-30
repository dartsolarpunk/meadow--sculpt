. play-screens/lib.sh; . play-screens/prep.sh
boot; RUN=52693435846; getapk
size 1440x2560 280 1
prep "'show_splash = false'"
start 8; m connect; [ -f /tmp/mcp.json ] || exit 1
full list_menus '{}' menus.json
C="{\"path\":\"$D/projects/Coral.obj\",\"discard\":true}"
m open "$C"; sleep 2; m delete_piece '{"name":"Sphere"}'
m set_camera '{"yaw_deg":40,"pitch_deg":10,"frame":true,"distance":12}'; sleep 6; shot h1-coral
m run_menu '{"path":"View > Materials panel"}'; sleep 6; shot h2-materials
stop; rm -f /tmp/mcp.json; start 8; m connect
m add_primitive '{"kind":"plane"}'; m transform_piece '{"name":"Plane","scale":2.2,"translate":[0,1.6,0]}'
m subdivide '{"smooth":false}'; sleep 2
full scene_summary '{}' cloth0.json
m physics_set '{"name":"Plane","role":"cloth","options":{"preset":0,"self_collision":true}}' full
m physics_set '{"name":"Sphere","role":"collider"}' full
m physics_set '{"settings":{"end":45,"floor":false}}' full
m physics_bake '{"op":"bake"}' full; sleep 15; full physics_get '{}' phys.json
m physics_playback '{"op":"frame","frame":38}'; m set_camera '{"yaw_deg":30,"pitch_deg":18,"frame":true}'; sleep 6; shot h3-cloth
stop; adb shell "sed -i -e '/^show_splash/d' $D/config/oxybrush/settings.txt"; own; start 14; shot h4-splash
# 10

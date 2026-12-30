. play-screens/lib.sh; . play-screens/prep.sh
boot; getapk
size 1440x2560 280 1
prep "'show_splash = false'"
start 8; m connect
[ -f /tmp/mcp.json ] || exit 1
adb shell "mkdir -p '/sdcard/Documents/Meadow Sculpt'"; adb push play-screens/coral.obj "/sdcard/Documents/Meadow Sculpt/from-other-app.obj"
m import '{"path":"/storage/emulated/0/Documents/Meadow Sculpt/from-other-app.obj"}' full; m undo '{}'
full list_menus '{}' menus.json; full list_commands '{}' commands.json
m open "{\"path\":\"$D/projects/Coral.obj\",\"discard\":true}"; sleep 3
full scene_state '{}' state.json
m set_camera '{"frame":true}'; sleep 2; shot g1-frame
m set_camera '{"yaw_deg":35,"pitch_deg":12,"frame":true}'; sleep 2; shot g2-yaw
m run_menu '{"path":"Tools > Drape garment"}'; sleep 3; shot g3-drape
m run_menu '{"path":"View > Materials panel"}'; sleep 3; shot g4-materials
full scene_summary '{}' summary.json

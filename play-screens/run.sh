. play-screens/lib.sh; . play-screens/prep.sh
boot; getapk
size 1440x2560 280 1
prep "'show_splash = false'"
start 8; m connect
[ -f /tmp/mcp.json ] || exit 1
adb shell "mkdir -p '/sdcard/Documents/Meadow Sculpt'"; adb push play-screens/coral.obj "/sdcard/Documents/Meadow Sculpt/from-other-app.obj"
m import '{"path":"/storage/emulated/0/Documents/Meadow Sculpt/from-other-app.obj"}' full
full list_menus '{}' menus.json; full list_commands '{}' commands.json
m open "{\"path\":\"$D/projects/Coral.obj\",\"discard\":true}"; sleep 3
full scene_state '{}' state.json
m delete_piece '{"index":0}'
m set_camera '{"yaw_deg":35,"pitch_deg":12,"frame":true}'; sleep 2; shot g1-coral
m run_menu '{"path":"View > Materials panel"}'; sleep 3; shot g2-materials
tap 2505 152 2; shot g3-right
m run_command '{"id":"new_sphere"}'; m add_primitive '{"kind":"plane"}'; sleep 1
m run_menu '{"path":"Tools > Drape garment"}'; sleep 3; shot g4-drape
full scene_summary '{}' summary.json
# run 8

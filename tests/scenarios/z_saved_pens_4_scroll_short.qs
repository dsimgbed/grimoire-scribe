# settings: status_mode=1
# settings: current_tool=0
# settings: draw_tool=0
# rust-only
# env: GRIMOIRE_SIM_SIZE=1264x1680
# settings: saved_pen.1.name=Sketch
# settings: saved_pen.1.tool=pencil
# settings: saved_pen.2.name=Notes
# settings: saved_pen.2.tool=ballpoint
# settings: saved_pen.3.name=Felt
# settings: saved_pen.3.tool=marker
# settings: saved_pen.4.name=Smudge
# settings: saved_pen.4.tool=charcoal
# settings: saved_pen.5.name=Broad
# settings: saved_pen.5.tool=calligraphy
# settings: saved_pen.6.name=Wet
# settings: saved_pen.6.tool=inkpen
# settings: saved_pen.7.name=Mist
# settings: saved_pen.7.tool=spray
# settings: saved_pen.8.name=Edge
# settings: saved_pen.8.tool=highlighter
# settings: saved_pen.9.name=Wash
# settings: saved_pen.9.tool=shader
# settings: saved_pen.10.name=Fine
# settings: saved_pen.10.tool=mech
# settings: saved_pen.11.name=Dark
# settings: saved_pen.11.tool=pencil
# settings: saved_pen.12.name=Gray
# settings: saved_pen.12.tool=marker
# Saved pens (2.4, #397) scrolling on a screen too short for their rows (the owner's yes of 2026-12-07): a 1264 x 1680
# screen with the twelve kept. Upright every row shows (0 3 3). Sideways (1264 px tall, 1244 inside the margins) the
# picker has room for one row of pens under its header: it shows that row, 1124 px tall, with a bar at its right
# (editor.saved_rows "top shown total": 0 1 3). A drag over the row past the slop scrolls it a row for every row
# pitch (126 px), held to the rows there are, and picks nothing; a tap (a contact that stays within the slop) still
# picks the pen under it; a hold still shows Rename, Delete and Done. The picker opens at the first row again; in Pin
# mode the rows scroll too; a pen saved goes in the last row, which is then the one shown.
clock 1700000000
wait 300
expect size is 1264x1680
tap library add
wait 200
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
pentap panel tool-picker
wait 200
expect editor.saved_rows is 0 3 3
expect editor.tools_rect is 138 37 1116 1376
pentap 300 1500
wait 200
expect editor.modal is none
rotate 1
wait 500
expect size is 1680x1264
pentap panel tool-picker
wait 300
expect editor.modal is tools
expect editor.saved_rows is 0 1 3
expect editor.tools_rect is 204 130 1116 1124
expect editor.at.picker.saved:1 is 360 1149
expect editor.at.picker.saved:4 is 1164 1149
expect editor.at.picker.saved:5 is
shot 01-sideways-one-row
# A drag up a row's pitch and more: the second row, nothing picked
drag touch 360 1149 360 1000 3
wait 200
expect editor.modal is tools
expect editor.saved_rows is 1 1 3
expect editor.at.picker.saved:1 is
expect editor.at.picker.saved:5 is 360 1149
expect editor.tool is pencil
expect editor.saved_focus is
shot 02-second-row
# Far up: held at the last row
drag touch 600 1149 600 700 4
wait 200
expect editor.saved_rows is 2 1 3
expect editor.at.picker.saved:9 is 360 1149
# Down a row
drag touch 600 1149 600 1240 2
wait 200
expect editor.saved_rows is 1 1 3
# A tap that rolls within the slop: picks the pen under it
touch down 360 1149
touch move 370 1160
touch up 370 1160
wait 200
expect editor.modal is none
expect editor.tool is calligraphy
expect editor.saved_in_use is 5:Broad
# Open again: the first row
pentap panel tool-picker
wait 300
expect editor.saved_rows is 0 1 3
# A hold: Rename, Delete and Done for that pen
touch down 360 1149
wait 700
touch up 360 1149
wait 200
expect editor.saved_focus is 1:Sketch
pentap editor picker.saved.done
wait 200
expect editor.saved_focus is
# Pin mode: scrolled to the last row, its last pen pinned
pentap editor picker.pin-mode
wait 200
drag touch 600 1149 600 800 3
wait 200
expect editor.saved_rows is 2 1 3
pentap editor picker.saved:12
wait 200
expect editor.saved_pins is 12:Gray
pentap editor picker.pin-mode
wait 200
expect editor.saved_rows is 2 1 3
# Deleted (held, Delete): eleven pens, still three rows
touch down 1164 1149
wait 700
touch up 1164 1149
wait 200
expect editor.saved_focus is 12:Gray
pentap editor picker.saved.delete
wait 200
expect editor.saved_pins is
expect editor.saved_rows is 2 1 3
# Back to the first row, then the pen in use saved: its row, the last, is the one shown
drag touch 600 1149 600 1240 2
wait 200
drag touch 600 1149 600 1240 2
wait 200
expect editor.saved_rows is 0 1 3
pentap editor picker.save
wait 200
expect editor.modal is saved-name
pentap editor savedpen.key.done
wait 300
expect editor.modal is tools
expect editor.saved_pens is 1:Sketch|2:Notes|3:Felt|4:Smudge|5:Broad|6:Wet|7:Mist|8:Edge|9:Wash|10:Fine|11:Dark|12:Calligraphy pen 1
expect editor.saved_rows is 2 1 3
expect editor.at.picker.saved:12 is 1164 1149
shot 03-saved-last-row
quit

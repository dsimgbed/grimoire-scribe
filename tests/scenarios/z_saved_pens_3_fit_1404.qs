# settings: status_mode=1
# settings: current_tool=0
# settings: draw_tool=0
# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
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
# Saved pens (2.4, #397) on a 1404 x 1872 screen, upright and sideways, with the twelve kept. The picker shows every
# row both ways: 998 px tall with none, 1376 with three rows, so sideways it fits the 1384 px inside the margins since
# the pens are three rows of three again (#400). Nothing scrolls (editor.saved_rows "0 3 3", no bar): a drag over the
# rows moves nothing and picks nothing, a tap picks (sideways the saved Shader, which makes the Shader the
# Highlighter's tip, #400). The section scrolls only on a screen too short for its rows (z_saved_pens_4_scroll_short).
clock 1700000000
wait 300
expect size is 1404x1872
tap library add
wait 200
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
expect editor.tool is pencil
expect editor.saved_pens is 1:Sketch|2:Notes|3:Felt|4:Smudge|5:Broad|6:Wet|7:Mist|8:Edge|9:Wash|10:Fine|11:Dark|12:Gray
# (the two pencils saved with no feel are the pencil's defaults: in use)
expect editor.saved_in_use is 1:Sketch|11:Dark
pentap panel tool-picker
wait 200
expect editor.modal is tools
expect editor.saved_rows is 0 3 3
expect editor.tools_rect is 112 138 1116 1376
expect editor.at.picker.saved:1 is 268 1157
expect editor.at.picker.saved:12 is 1072 1409
shot 01-upright-every-row
# A drag up over the rows: nothing scrolls, nothing is picked
drag touch 268 1409 268 1100 4
wait 200
expect editor.modal is tools
expect editor.saved_rows is 0 3 3
expect editor.at.picker.saved:12 is 1072 1409
expect editor.tool is pencil
# A tap picks
tap editor picker.saved:2
wait 200
expect editor.modal is none
expect editor.tool is ballpoint
expect editor.saved_in_use is 2:Notes
# Sideways: every row still
rotate 1
wait 500
expect size is 1872x1404
pentap panel tool-picker
wait 200
expect editor.modal is tools
expect editor.saved_rows is 0 3 3
expect editor.tools_rect is 351 18 1116 1376
expect editor.at.picker.saved:1 is 507 1037
expect editor.at.picker.saved:12 is 1311 1289
shot 02-sideways-every-row
drag touch 507 1289 507 1000 4
wait 200
expect editor.modal is tools
expect editor.saved_rows is 0 3 3
expect editor.tool is ballpoint
# The saved Shader: the Highlighter's tip again
tap editor picker.saved:9
wait 200
expect editor.modal is none
expect editor.tool is shader
expect settings.highlighter_tip is shader
expect editor.saved_in_use is 9:Wash
quit

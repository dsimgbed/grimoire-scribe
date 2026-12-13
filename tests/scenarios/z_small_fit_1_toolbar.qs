# rust-only
# root: b_library
# env: GRIMOIRE_SIM_SIZE=1404x1872
# settings: mirror_pdf=0
# The toolbar on a 1404x1872 screen at 300 dpi (#365). Upright its one column: at full size with up to two pens
# pinned, and with three its buttons 94 px (the one column gives up to PANEL_MIN_BUTTON, 88 px, as three pens take
# 93 px sideways on the 1860x2480 screen, z_tool_9_fit). Sideways, where the one column's buttons would shrink to
# 84 px (70 px with three pins), two columns at full size, 242 px wide and inside the screen with its 12 px margins:
# the pens, the eraser, shapes and Pen feel, then undo, redo and clear on the left; the page chip, next, links,
# widgets, paper, settings and the library on the right, its first row level with the tool button. Every button is
# found by name and takes its tap; the tool picker opens beside the panel, not over it; collapsed and expanded the
# panel keeps its right edge; turned the other way it is the same. (A notebook b_library made, opened from its
# folder.)
wait 300
expect size is 1404x1872
pentap library card.1
wait 300
expect library.folder is School
tap library card.1
wait 500
expect screen is editor
expect editor.pins is
expect editor.panel_fits is 1
expect editor.panel_button is 100
expect editor.panel_rect is 1248 138 128 1734
rotate 1
wait 300
expect size is 1872x1404
expect editor.panel_fits is 1
expect editor.panel_button is 100
expect editor.panel_rect is 1487 220 242 938
expect editor.at.tool-picker is 1551 358
expect editor.at.eraser is 1551 466
expect editor.at.clear is 1551 1026
expect editor.at.pages is 1665 446
expect editor.at.next is 1665 534
expect editor.at.settings is 1665 986
expect editor.at.library is 1665 1094
pentap panel tool-picker
wait 300
expect editor.modal is tools
# (998 tall with no saved pen since 2.4: the nine pens in three rows and the inks, 768, then the Symmetry row, #401,
# and the Saved pens header, #397)
expect editor.tools_rect is 351 220 1116 998
pentap panel picker.pin-mode
wait 200
pentap panel picker.tool:highlighter
wait 200
pentap panel picker.tool:inkpen
wait 200
pentap panel picker.tool:marker
wait 200
pentap panel picker.pin-mode
wait 200
pentap 700 700
wait 300
pen leave
expect editor.pins is highlighter,inkpen,marker
expect editor.panel_fits is 1
expect editor.panel_button is 100
expect editor.panel_rect is 1487 210 242 1194
expect editor.at.tool-picker is 1551 348
expect editor.at.tool:marker is 1551 672
expect editor.at.clear is 1551 1340
expect editor.at.pages is 1665 436
expect editor.at.library is 1665 1084
pentap panel tool:marker
wait 200
pen leave
expect editor.tool is marker
pentap panel eraser
wait 200
pen leave
expect editor.tool is eraser
pentap panel tool-picker
wait 300
pen leave
expect editor.tool is calligraphy
shot 01-sideways-three-pins
tap panel pages
wait 400
expect editor.modal is pages
tap panel pages.back
wait 400
expect editor.modal is none
tap panel collapse
wait 300
expect editor.panel is collapsed
expect editor.panel_rect is 1609 210 120 120
tap panel expand
wait 300
expect editor.panel is expanded
expect editor.panel_rect is 1487 210 242 1194
rotate 3
wait 300
expect size is 1872x1404
expect editor.panel_fits is 1
expect editor.panel_button is 100
expect editor.panel_rect is 1487 210 242 1194
rotate 0
wait 300
expect size is 1404x1872
expect editor.panel_fits is 0
expect editor.panel_button is 94
expect editor.panel_rect is 1276 34 128 1838
shot 02-upright-three-pins
quit

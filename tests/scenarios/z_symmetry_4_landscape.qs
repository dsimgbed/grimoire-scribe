# settings: status_mode=1
# rust-only
# Symmetry on a landscape notebook (#401), from the tool picker's row: "Symmetry: Off" under the inks, a tap steps it
# and the picker stays open showing the new mode (no toast). The page is 2480x1860: a copy goes to 2480 - x upright
# (the page at 0.75) and sideways (at 100%), and the guide follows the page's middle on the screen.
wait 300
tap library add
tap library add.new-notebook
wait 200
tap library new.landscape
wait 100
tap library create
wait 400
expect screen is editor
expect editor.page_size is 2480x1860
pentap panel tool-picker
wait 200
expect editor.tools_rect is 568 220 1116 998
shot 01-picker-off
pentap panel picker.symmetry
wait 200
expect editor.symmetry is left-right
expect toast is
expect editor.tools_rect is 568 220 1116 998
shot 02-picker-left-right
pentap panel tool-picker
wait 200
expect editor.guide is 928 542 4 1396
pen line 300 700 600 900 20 0.7 0.7
wait 700
expect editor.strokes is 2
expect editor.stroke.0 is 400 210 800 476 inkpen tip 1
expect editor.stroke.1 is 2080 210 1680 476 inkpen tip 1
expect editor.live_matches_render is 1
rotate 1
wait 400
expect editor.zoom is 1.00
expect editor.guide is 1238 0 4 1860
pen line 300 700 600 900 20 0.7 0.7
wait 700
expect editor.strokes is 4
expect editor.stroke.2 is 300 700 598 899 inkpen tip 1
expect editor.stroke.3 is 2180 700 1882 899 inkpen tip 1
expect editor.live_matches_render is 1
shot 03-sideways
rotate 0
wait 400

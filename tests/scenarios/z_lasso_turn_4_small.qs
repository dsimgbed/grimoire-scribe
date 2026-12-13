# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# Turning a lasso selection on a 1404 x 1872 screen (issue #375), Gothic, upright then sideways. The bar's second row
# fits under the first. A selection at the page's left edge, turned a quarter, would reach past it: it is moved onto
# the page by whole pixels, and four turns still give back the very page (each turn is placed from the selection
# before its first, so the box comes back where it was). A selection taller than the page is wide cannot be turned
# a quarter: Rotate left and Rotate right are greyed and a tap on them does nothing; it still flips.
# (the clock corner held still: its minute's refresh would land among the counted ones)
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
action tool:ballpoint
wait 100
pen line 300 300 300 1700 40 0.6
pen line 60 700 60 1000 20 0.6
pen line 80 760 140 900 20 0.6
pen leave
wait 100
expect editor.strokes is 3
expect editor.page_sig_keep is kept
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
# the two strokes at the left edge
pen down 20 650
pen move 200 650
pen move 200 1050
pen move 20 1050
pen up 20 660
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_box is 55 695 90 309
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
shot 01-selected
tap panel select.rotate-right
wait 100
expect editor.sel_turn is right
expect editor.sel_box is 0 804 309 90
expect editor.live_matches_render is 1
shot 02-right-at-the-edge
tap panel select.rotate-right
wait 100
tap panel select.rotate-right
wait 100
tap panel select.rotate-right
wait 100
expect editor.sel_turn is none
expect editor.sel_box is 55 695 90 309
expect editor.page_sig_same is 1
# the tall line: no quarter turn, a flip still
tap panel select.done
wait 100
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
pen down 250 250
pen move 350 250
pen move 350 1750
pen move 250 1750
pen up 250 260
wait 100
expect editor.selected is 1
expect editor.sel_box is 295 295 11 1411
expect editor.sel_turns is flip-h flip-v
shot 03-tall-greyed
tap panel select.rotate-right
wait 100
expect editor.select is selected
expect editor.sel_turn is none
expect editor.page_sig_same is 1
tap panel select.flip-v
wait 100
expect editor.sel_turn is flip-v
expect editor.page_sig_same is 0
expect editor.live_matches_render is 1
# sideways: the bar's two rows under a selection, and a turn
tap panel select.done
wait 100
rotate 1
wait 500
expect size is 1872x1404
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
pen down 420 500
pen move 580 500
pen move 580 770
pen move 420 770
pen up 420 510
wait 100
expect editor.selected is 2
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
shot 04-sideways
tap panel select.rotate-left
wait 100
expect editor.sel_turn is left
expect editor.live_matches_render is 1
shot 05-sideways-left
quit

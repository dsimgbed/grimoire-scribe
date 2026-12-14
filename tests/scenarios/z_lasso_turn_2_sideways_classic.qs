# settings: status_mode=1
# settings: mirror_pdf=0
# settings: theme=classic
# rust-only
# Turning a lasso selection sideways, in Classic (issue #375): the Kindle turned a quarter, the page's width in
# view, the bar's two rows under the selection. The turns go by the page, not the screen: a quarter turn left
# trades the box's width and height about its middle in page pixels. Four of them give back the very page; a flip
# top to bottom keeps the box; one undo step each, and redo.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
pentap panel tool-picker
pentap 872 561
wait 100
expect editor.tool is ballpoint
rotate 1
wait 500
expect size is 2480x1860
expect editor.zoom is 1.00
pen line 1500 500 1700 600 30 0.6
pen curve 800 400 30 50 0.6 3
pen line 720 500 1000 500 30 0.6
pen leave
wait 100
expect editor.strokes is 3
expect editor.page_sig_keep is kept
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
expect editor.select is armed
pen down 680 330
pen move 1100 330
pen move 1100 560
pen move 680 560
pen up 680 340
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_box is 231 488 478 185
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
shot 01-selected
tap panel select.rotate-left
wait 100
expect editor.select is selected
expect editor.sel_turn is left
expect editor.sel_box is 377 341 185 478
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
expect editor.layers is ok
shot 02-left
tap panel select.rotate-left
wait 100
tap panel select.rotate-left
wait 100
tap panel select.rotate-left
wait 100
expect editor.sel_turn is none
expect editor.sel_box is 231 488 478 185
expect editor.page_sig_same is 1
tap panel select.flip-v
wait 100
expect editor.sel_turn is flip-v
expect editor.sel_box is 231 488 478 185
expect editor.page_sig_same is 0
expect editor.live_matches_render is 1
shot 03-flipped
expect editor.stroke_start is 237 494
tap panel select.done
wait 100
pentap panel undo
wait 100
expect editor.page_sig_same is 1
pentap panel redo
wait 100
expect editor.stroke_start is 237 494
expect editor.live_matches_render is 1
quit

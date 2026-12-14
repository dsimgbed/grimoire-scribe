# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# Turning a lasso selection from its bar (issue #375), upright, Gothic, 1860x2480: under a selection the bar has a
# second row, Rotate left, Rotate right, Flip horizontal and Flip vertical. A quarter turn turns the ink about the
# middle of its box, which trades its width and height and keeps its middle, one undo step; the selection, its
# handles and its bar follow it. Four quarter turns give back the very page (every point's bits: each turn puts
# down the selection before its first turn, turned by all of them together; the word is last in the page's order
# and carries no erasing, which a turn, as a move, would leave copies of) and the box where it was; so do two
# flips, and flips and quarter turns that add up to none. Undo takes one turn back, redo does it
# again, and undoing every turn gives back the page as it was drawn. The page drawn live equals a fresh drawing
# after every step.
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
# a neighbour first, then the word to turn (so the word stays last in the page's order: a turn puts the ink it
# turns at the end, as a move does)
pen line 1100 700 1400 820 40 0.6
pen curve 450 700 40 60 0.6 3
pen line 350 820 750 820 40 0.6
pen leave
wait 100
expect editor.strokes is 3
expect editor.page_sig_keep is kept
tap panel tool-picker
wait 100
tap panel picker.select
wait 100
expect editor.select is armed
expect editor.sel_turns is
pen down 280 580
pen move 500 570
pen move 820 580
pen move 830 750
pen move 820 900
pen move 500 910
pen move 280 900
pen move 270 750
pen up 275 600
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_box is 345 655 470 171
expect editor.sel_turns is rotate-left rotate-right flip-h flip-v
expect editor.sel_turn is none
shot 01-selected
# a quarter turn clockwise: the box stands up about its middle, one undo step, the selection on the turned ink
tap panel select.rotate-right
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_turn is right
expect editor.sel_box is 494 505 171 470
expect editor.undo_kind is lasso
expect editor.strokes is 3
expect editor.page_sig_same is 0
expect editor.live_matches_render is 1
expect editor.layers is ok
shot 02-right
tap panel select.rotate-right
wait 100
expect editor.sel_turn is half
expect editor.sel_box is 345 655 470 171
expect editor.page_sig_same is 0
tap panel select.rotate-right
wait 100
expect editor.sel_turn is left
expect editor.sel_box is 494 505 171 470
# the fourth: the very page, and the box where it was
tap panel select.rotate-right
wait 100
expect editor.sel_turn is none
expect editor.sel_box is 345 655 470 171
expect editor.page_sig_same is 1
expect editor.live_matches_render is 1
# a flip left to right, then again: the very page
tap panel select.flip-h
wait 100
expect editor.sel_turn is flip-h
expect editor.sel_box is 345 655 470 171
expect editor.page_sig_same is 0
expect editor.live_matches_render is 1
shot 03-flipped
tap panel select.flip-h
wait 100
expect editor.sel_turn is none
expect editor.page_sig_same is 1
# a flip top to bottom, a quarter turn left, a flip left to right and three quarter turns left add up to none
tap panel select.flip-v
wait 100
expect editor.sel_turn is flip-v
tap panel select.rotate-left
wait 100
expect editor.sel_turn is flip-a
expect editor.sel_box is 494 505 171 470
tap panel select.flip-h
wait 100
expect editor.sel_turn is left
tap panel select.rotate-left
wait 100
expect editor.sel_turn is half
tap panel select.rotate-left
wait 100
expect editor.sel_turn is right
tap panel select.rotate-left
wait 100
expect editor.sel_turn is none
expect editor.page_sig_same is 1
expect editor.live_matches_render is 1
# one more, then undo and redo: one step each way
tap panel select.rotate-left
wait 100
expect editor.sel_turn is left
expect editor.stroke_start is 659 970
tap panel select.done
wait 100
expect editor.select is off
pentap panel undo
wait 100
expect editor.page_sig_same is 1
expect editor.stroke_start is 350 820
expect editor.live_matches_render is 1
pentap panel redo
wait 100
expect editor.page_sig_same is 0
expect editor.stroke_start is 659 970
expect editor.live_matches_render is 1
# every turn undone (thirteen steps): the page as it was drawn, the word in its place in the order
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
pentap panel undo
wait 100
expect editor.page_sig_same is 1
expect editor.undo_kind is add
expect editor.live_matches_render is 1
quit

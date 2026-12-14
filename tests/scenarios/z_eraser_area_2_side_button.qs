# settings: status_mode=1
# settings: mirror_pdf=0
# settings: eraser_mode=2
# settings: side_button=1
# rust-only
# The eraser's Area mode (2.4, issue #399) wherever the eraser mode applies: with the Ink pen picked, the pen's
# button held makes the contact the Area eraser's loop (side_button 1, the eraser), which takes what it goes
# around at the lift, one undo step; let go, the pen draws ink again.
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
pen line 300 700 500 720 20 0.6
pen line 300 1200 600 1200 20 0.6
wait 100
pen leave
expect editor.strokes is 2
# the button held: a loop around the first word, no ink of its own
side on
pen down 250 600
pen move 600 600
pen move 600 800
pen move 250 800
pen move 250 620
wait 200
expect editor.select is lasso
expect editor.strokes is 2
pen up 250 620
wait 100
side off
pen leave
expect editor.select is off
expect editor.strokes is 1
expect editor.stroke_start is 300 1200
expect editor.undo_kind is lasso
expect editor.tool is inkpen
expect editor.live_matches_render is 1
shot 01-side-loop
# let go: the pen draws again
pen line 700 1500 1000 1520 20 0.6
wait 100
pen leave
expect editor.strokes is 2
expect editor.undo_kind is add
# undo twice: the ink, then the loop's erasing
pentap panel undo
wait 100
expect editor.strokes is 1
pentap panel undo
wait 100
expect editor.strokes is 2
expect editor.redo_kind is lasso
expect editor.live_matches_render is 1
quit

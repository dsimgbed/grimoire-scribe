# settings: status_mode=1
# settings: mirror_pdf=0
# settings: panel_tools=inkpen
# settings: eraser_mode=0
# settings: current_tool=0
# settings: draw_tool=0
# env: GRIMOIRE_CHECK_FIT=1
# rust-only
# The eraser's Area mode (2.4, issue #399), picked on the eraser's quick sizes card: the eraser draws a loop with
# no ink of its own, its live preview haloing what will go, and at the lift what the loop encloses is erased as
# the exact-area lasso's Delete takes it, one undo step that undo and redo take back and forth. Nothing of Select
# mode shows. A loop around nothing does nothing and is no step; a loop across a word takes the part inside and
# leaves the rest where it was. The page drawn live equals a fresh drawing after every step.
# (the clock corner held still: its minute's refresh would land among the refreshes)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
# two words in a row and one below, with the pencil
pen line 300 700 500 720 20 0.6
pen line 700 700 900 720 20 0.6
pen line 300 1200 600 1200 20 0.6
wait 100
pen leave
expect editor.strokes is 3
# The eraser's card: its third mode, Area, taps through to settings and the card stays; a finger outside closes it
expect editor.panel_at.1768.574 is eraser
touch down 1768 574
wait 700
touch up 1768 574
wait 200
expect editor.quicksize is eraser
expect editor.quicksize.mode is 0
tap panel quicksize.area
wait 200
expect settings.eraser_mode is 2
expect editor.quicksize is eraser
expect editor.quicksize.mode is 2
shot 01-card-area
tap 1000 2000
wait 200
expect editor.quicksize is 0
expect editor.tool is eraser
expect editor.strokes is 3
# A loop around the two words: the preview halos them as it goes round, nothing goes before the lift
pen down 250 600
pen move 600 600
pen move 1000 600
pen move 1000 700
pen move 1000 800
wait 200
expect editor.select is lasso
expect editor.owner is select pen
expect editor.halo is 1
pen move 600 800
pen move 250 800
wait 200
expect editor.halo is 2
expect editor.strokes is 3
expect editor.live_matches_render is 1
shot 02-loop
pen up 250 620
wait 100
pen leave
expect editor.select is off
expect editor.owner is none
expect editor.strokes is 1
expect editor.stroke_start is 300 1200
expect editor.undo_kind is lasso
expect editor.tool is eraser
expect editor.live_matches_render is 1
shot 03-erased
# undo and redo: one step
pentap panel undo
wait 100
expect editor.strokes is 3
expect editor.redo_kind is lasso
expect editor.live_matches_render is 1
pentap panel redo
wait 100
expect editor.strokes is 1
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
# A loop around nothing: nothing goes, and no step (the next undo is still the loop's)
pen down 900 1500
pen move 1300 1500
pen move 1300 1900
pen move 900 1900
pen move 900 1520
pen up 900 1520
wait 100
pen leave
expect editor.select is off
expect editor.strokes is 1
expect editor.redo_kind is
pentap panel undo
wait 100
expect editor.strokes is 3
pentap panel redo
wait 100
expect editor.strokes is 1
# A loop around the left half of the word below: that half goes, the right half stays where it was
pen down 250 1100
pen move 450 1100
pen move 450 1300
pen move 250 1300
pen move 250 1120
pen up 250 1120
wait 100
pen leave
expect editor.select is off
expect editor.strokes is 1
expect editor.stroke_start not 300 1200
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
shot 04-cut
pentap panel undo
wait 100
expect editor.strokes is 1
expect editor.stroke_start is 300 1200
expect editor.live_matches_render is 1
quit

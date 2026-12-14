# settings: status_mode=1
# settings: mirror_pdf=0
# env: GRIMOIRE_SIM_CLOCK=script
# rust-only
# The pixel editor loses no work (2.4, the owner on 2.4.0-beta.1: "should someone spend 30 minutes on a sticker only
# to accidentally press "place" with palm as they are lifting from the last stroke they did, their progress will
# die"). Upright, 1860x2480, a 32x32 grid, timed by the script's clock. Two pen strokes, then a finger's tap on Place
# as the palm lifting off the last one: 200 ms after the lift with the pen still in range, then 300 ms after it with
# the pen just gone: the editor stays open on the piece, nothing placed. Past the window (PEN_HAND_MS, 700 ms), a
# palm sliding from Save sticker onto Place, and one sliding over Place, tap nothing. Then a deliberate tap on Place:
# the piece on the page, selected, and in its draft (root/pixel-draft.txt); the `pixel` action opens the editor again
# on the piece. Clear empties it as an undo step, and Undo brings it back. z_pixel_5_draft_restart starts again on this
# store.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
wait 200
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
action pixel
wait 300
expect pixel.open is 1
expect pixel.draft is none
# two strokes: rows 15 and 18, cells 2 to 28 of each
drag pen 200 1141 1600 1141 8
drag pen 200 1300 1600 1300 8
wait 200
expect pixel.count is 54
expect pixel.cell.15.15 is 15
expect pixel.cell.15.18 is 15
expect pixel.undo is 2
# the palm lifting off the last stroke: a finger on Place 200 ms after the lift, the pen still in range
tap panel pixel.place
wait 100
expect pixel.open is 1
expect editor.modal is pixel
expect pixel.count is 54
expect editor.strokes is 0
# the pen gone just now, 300 ms after the lift: a finger on Place still does nothing
pen leave
tap panel pixel.place
wait 100
expect pixel.open is 1
expect pixel.count is 54
expect editor.strokes is 0
shot 01-palm-tap-kept
# past the window: a palm sliding from Save sticker onto Place, then one sliding over Place: nothing
wait 800
drag touch 929 2380 1530 2380 6
wait 200
expect pixel.open is 1
expect editor.modal is pixel
drag touch 1450 2380 1610 2380 4
wait 200
expect pixel.open is 1
expect editor.strokes is 0
# a deliberate tap on Place: the piece on the page, selected, and still the draft
tap panel pixel.place
wait 400
expect pixel.open is 0
expect editor.select is selected
expect editor.strokes not 0
expect pixel.draft is 32x32 54
shot 02-placed
action undo
wait 300
expect editor.strokes is 0
# opened again: the piece is there to go on with
action pixel
wait 300
expect pixel.open is 1
expect pixel.count is 54
expect pixel.cell.15.15 is 15
shot 03-reopened-on-the-piece
# Clear empties it, one undo step; Undo brings it back
tap panel pixel.clear
wait 200
expect pixel.count is 0
expect pixel.undo is 3
tap panel pixel.undo
wait 200
expect pixel.count is 54
action back
wait 300
expect pixel.open is 0
expect pixel.draft is 32x32 54
quit

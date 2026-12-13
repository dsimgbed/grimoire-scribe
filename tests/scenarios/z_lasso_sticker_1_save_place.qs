# settings: status_mode=1
# settings: mirror_pdf=0
# settings: eraser_mode=1
# rust-only
# copy: tests/fixtures/stickers-given .
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# Stickers (issue #403), upright, Gothic, 1860x2480. A word written with the ballpoint and the pencil, a precise
# eraser's mark across its first stroke, lassoed: Save sticker in the bar's second row opens its naming keyboard (2.4)
# on "Sticker 1", selected, nothing saved yet; Done saves it into grimoire/stickers as "Sticker 1" and says so; the
# page, the selection and the undo history stay as they were. The
# tool picker's Stickers opens the Stickers sheet on its one tile, whose preview is drawn while it is open; a tap on
# the tile closes the sheet and places the sticker in the middle of the view, selected, the eraser's mark with it:
# one undo step, the page drawn live equal to a fresh drawing. Undo takes it all away. Saved again, the new sticker
# is "Sticker 2", first on the sheet (newest first); Cancel closes the sheet with nothing placed.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
expect stickers.count is 0
action tool:ballpoint
pen line 350 820 750 820 40 0.6
pen leave
eraser line 600 770 600 870 12
action tool:pencil
pen curve 450 700 40 60 0.6 3
pen leave
wait 100
expect editor.strokes is 3
expect editor.page_sig_keep is kept
action select
wait 100
expect editor.select is armed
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
shot 01-selected
tap panel select.save-sticker
wait 100
expect editor.modal is sticker-name
expect editor.keyboard is Name the sticker
expect editor.text is Sticker 1
expect stickers.count is 0
shot 02-naming
tap panel stickername.key.done
wait 100
expect editor.modal is none
expect stickers.count is 1
expect toast is Saved to Stickers as "Sticker 1".
expect editor.select is selected
expect editor.selected is 2
expect editor.strokes is 3
expect editor.page_sig_same is 1
shot 02-saved
tap panel select.done
wait 100
expect editor.select is off
# the sheet, from the tool picker
pentap panel tool-picker
wait 200
shot 03-picker
tap panel picker.stickers
wait 200
expect editor.modal is stickers
expect stickers.sheet is 1
expect stickers.names is Sticker 1
expect stickers.pages is 1
waitfor stickers.ready is 1
expect stickers.failed is 0
shot 04-sheet
tap panel stickers.tile.0
wait 200
expect stickers.sheet is 0
expect editor.modal is none
expect editor.select is selected
expect editor.selected is 2
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
expect editor.layers is ok
shot 05-placed
tap panel select.done
wait 100
pentap panel undo
wait 100
expect editor.page_sig_same is 1
expect editor.strokes is 3
expect editor.redo_kind is lasso
expect editor.live_matches_render is 1
# saved again: Sticker 2, first on the sheet; Cancel places nothing
action select
wait 100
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
tap panel select.save-sticker
wait 100
expect editor.text is Sticker 2
tap panel stickername.key.done
wait 100
expect stickers.count is 2
expect toast is Saved to Stickers as "Sticker 2".
tap panel select.done
wait 100
pentap panel tool-picker
wait 200
tap panel picker.stickers
wait 200
expect stickers.names is Sticker 2|Sticker 1
waitfor stickers.ready is 2
shot 06-two
tap panel stickers.cancel
wait 200
expect stickers.sheet is 0
expect editor.modal is none
expect editor.select is off
expect editor.strokes is 3
quit

# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# copy: tests/fixtures/stickers-given .
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# Stickers (issue #403) on a 1404 x 1872 screen, in Spanish and Gothic, every text checked for fit: the selection's bar's second row with
# Save sticker after Apply pen (six buttons sharing the bar's width, none cut short), the tool picker's title row
# with Stickers left of Select, and the Stickers sheet, empty (the invitation to save one) and with two tiles, upright
# and sideways, its header's count and Edit, Edit's row (Rename, Delete), the question before two are deleted and
# Rename's keyboard over it, and Save sticker's naming keyboard (2.4). A word saved twice, then placed from the sheet
# sideways: selected in the middle of the view, one undo step.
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
# the empty library: the sheet says how a sticker is made
pentap panel tool-picker
wait 200
tap panel picker.stickers
wait 200
expect stickers.sheet is 1
expect stickers.names is
expect stickers.ready is 0
shot 00-empty
tap panel stickers.cancel
wait 200
expect stickers.sheet is 0
action tool:ballpoint
pen line 200 600 600 600 40 0.6
pen line 200 700 600 760 40 0.6
pen leave
wait 100
expect editor.strokes is 2
action select
wait 100
pen down 150 520
pen move 680 520
pen move 680 830
pen move 150 830
pen up 150 530
wait 100
expect editor.select is selected
expect editor.selected is 2
shot 01-bar
tap panel select.save-sticker
wait 100
expect editor.modal is sticker-name
shot 01-naming
tap panel stickername.key.done
wait 100
expect stickers.count is 1
tap panel select.save-sticker
wait 100
tap panel stickername.key.done
wait 100
expect stickers.count is 2
tap panel select.done
wait 100
pentap panel tool-picker
wait 200
shot 02-picker
tap panel picker.stickers
wait 200
expect stickers.sheet is 1
expect stickers.title is Stickers (2)
waitfor stickers.ready is 2
shot 03-sheet
# Edit: two chosen, the question; one chosen, Rename's keyboard
tap panel stickers.edit
wait 200
tap panel stickers.tile.0
wait 100
tap panel stickers.tile.1
wait 100
expect stickers.chosen is Sticker 2|Sticker 1
shot 03a-edit
tap panel stickers.delete
wait 600
expect stickers.asking is 1
shot 03b-ask
tap panel stickers.ask.keep
wait 200
expect stickers.count is 2
tap panel stickers.tile.1
wait 100
tap panel stickers.rename
wait 200
expect stickers.keyboard is 1
shot 03c-rename
tap panel stickers.kb.cancel
wait 200
expect stickers.keyboard is 0
tap panel stickers.edit
wait 200
expect stickers.edit is 0
tap panel stickers.cancel
wait 200
expect stickers.sheet is 0
# sideways: the bar, the picker and the sheet again; the sticker placed
rotate 1
wait 500
expect size is 1872x1404
action select
wait 100
pen down 400 350
pen move 1000 350
pen move 1000 700
pen move 400 700
pen up 400 360
wait 100
expect editor.selected is 2
shot 04-bar-sideways
tap panel select.done
wait 100
pentap panel tool-picker
wait 200
shot 05-picker-sideways
tap panel picker.stickers
wait 200
waitfor stickers.ready is 2
shot 06-sheet-sideways
tap panel stickers.edit
wait 200
tap panel stickers.tile.0
wait 100
tap panel stickers.tile.1
wait 100
tap panel stickers.delete
wait 600
expect stickers.asking is 1
shot 06a-ask-sideways
tap panel stickers.ask.keep
wait 200
tap panel stickers.tile.1
wait 100
tap panel stickers.rename
wait 200
shot 06b-rename-sideways
action back
wait 200
expect stickers.keyboard is 0
action back
wait 200
expect stickers.edit is 0
expect stickers.sheet is 1
tap panel stickers.tile.0
wait 200
expect stickers.sheet is 0
expect editor.select is selected
expect editor.selected is 2
expect editor.strokes is 4
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
shot 07-placed-sideways
quit

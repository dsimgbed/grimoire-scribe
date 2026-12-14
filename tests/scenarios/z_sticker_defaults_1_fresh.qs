# settings: status_mode=1
# settings: mirror_pdf=0
# storage: 1
# rust-only
# The stickers that come with Grimoire (2.4, issue #470): five pixel art pieces the maintainer drew, written into
# grimoire/stickers at the first start on a data root, under the names they were given (Apple, Eye, Flower Pot,
# Fountain Pen, Guitar) in every language, with the data root's record that they were given. The Stickers sheet lists
# them newest first (the order they were written, turned around), each tile drawn; one placed is ink on the page,
# selected. One deleted from the sheet's Edit goes to the trash, and stays deleted at the next start
# (z_sticker_defaults_2_restart, from this data root).
clock 1700000000
wait 300
expect stickers.count is 5
expect storage.names.grimoire/stickers is Apple.qpg|Eye.qpg|Flower Pot.qpg|Fountain Pen.qpg|Guitar.qpg
expect storage.exists.grimoire/.default-stickers is 1
tap library add
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
expect editor.strokes is 0
pentap panel tool-picker
wait 200
tap panel picker.stickers
wait 200
expect stickers.sheet is 1
expect stickers.title is Stickers (5)
expect stickers.names is Guitar|Fountain Pen|Flower Pot|Eye|Apple
waitfor stickers.ready is 5
expect stickers.failed is 0
shot 01-sheet
# Apple placed: on the page, selected, one undo step
tap panel stickers.tile.4
wait 200
expect stickers.sheet is 0
expect editor.select is selected
expect editor.selected is 176
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
shot 02-placed
tap panel select.done
wait 100
# Eye deleted in Edit: to the trash at once
pentap panel tool-picker
wait 200
tap panel picker.stickers
wait 200
tap panel stickers.edit
wait 200
tap panel stickers.tile.3
wait 100
expect stickers.chosen is Eye
tap panel stickers.delete
wait 300
expect toast is Moved to grimoire/trash
expect stickers.count is 4
expect stickers.names is Guitar|Fountain Pen|Flower Pot|Apple
expect storage.names.grimoire/stickers is Apple.qpg|Flower Pot.qpg|Fountain Pen.qpg|Guitar.qpg
action back
wait 200
expect stickers.edit is 0
tap panel stickers.cancel
wait 200
expect stickers.sheet is 0

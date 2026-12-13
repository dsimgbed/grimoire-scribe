# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# copy: tests/fixtures/stickers-given .
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# Pixel art (issue #406) on a 1404 x 1872 screen, in Spanish, every text checked for fit: the Stickers sheet with its
# New pixel art in the header, empty and beside Edit, upright and sideways; the pixel editor upright and sideways
# (the grid, the size chips, the tools, the 16 swatches, Close, Save sticker and Place), its Custom card and the
# question before cells are cropped. A piece of 64 x 64 painted and placed sideways: selected, one undo step; opened
# again, the piece is still there (2.4: its draft).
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
pentap panel tool-picker
wait 200
pentap panel picker.stickers
wait 200
expect stickers.sheet is 1
shot 00-sheet-empty
pentap panel stickers.pixel
wait 300
expect pixel.open is 1
shot 01-editor
pentap panel pixel.size.64
wait 200
expect pixel.grid is 64x64
pentap panel pixel.cell.10.10
pentap panel pixel.cell.63.63
wait 100
expect pixel.count is 2
pentap panel pixel.size.custom
wait 200
expect pixel.card is custom
expect pixel.custom is 64x64
shot 02-custom
pentap panel pixel.w-8
pentap panel pixel.w-1
pentap panel pixel.h+8
wait 100
expect pixel.custom is 55x72
pentap panel pixel.ok
wait 200
expect pixel.card is lose
shot 03-lose
pentap panel pixel.cancel
wait 200
expect pixel.card is none
expect pixel.grid is 64x64
rotate 1
wait 500
shot 04-sideways
pentap panel pixel.save
wait 300
expect editor.modal is sticker-name
shot 04-naming-sideways
pentap panel stickername.key.done
wait 300
expect stickers.count is 1
pentap panel pixel.place
wait 400
expect pixel.open is 0
expect editor.select is selected
expect editor.selected is 4
expect editor.strokes is 4
pentap panel select.done
wait 200
pentap panel tool-picker
wait 200
pentap panel picker.stickers
wait 300
expect stickers.sheet is 1
expect stickers.names is Pixel art 1
shot 05-sheet-sideways
pentap panel stickers.pixel
wait 300
expect pixel.open is 1
expect pixel.count is 2
expect pixel.grid is 64x64
rotate 0
wait 500
shot 06-upright
action back
wait 300
expect pixel.open is 0
quit

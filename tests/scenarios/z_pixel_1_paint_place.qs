# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# copy: tests/fixtures/stickers-given .
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# Pixel art (issue #406): the pixel editor from the Stickers sheet's New pixel art, a sheet over the whole screen. The
# pen paints cells, the white swatch paints white, a gray swatch its gray; fill floods the empty cells and Undo takes
# it back; the picker takes a cell's gray. The fast refreshes are cleaned once the pen has gone. Save sticker opens
# its naming keyboard (2.4) on "Pixel art 1", whose Done saves it so; Place puts the piece on the page, selected with
# its white base (under its painted cells), one undo step that Undo takes away.
# The `pixel` action opens it again on the piece as it was (2.4: its draft, which Place keeps), and Back closes it.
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
pentap panel tool-picker
wait 200
pentap panel picker.stickers
wait 200
expect stickers.sheet is 1
pentap panel stickers.pixel
wait 300
expect stickers.sheet is 0
expect pixel.open is 1
expect editor.modal is pixel
expect pixel.grid is 32x32
expect pixel.tool is pencil
expect pixel.swatch is 15
pentap panel pixel.cell.3.3
wait 100
expect pixel.cell.3.3 is 15
pentap panel pixel.swatch.0
pentap panel pixel.cell.4.3
wait 100
expect pixel.cell.4.3 is 16
pentap panel pixel.swatch.8
pentap panel pixel.cell.5.3
wait 100
expect pixel.cell.5.3 is 8
expect pixel.undo is 3
shot 00-painted
# fill: the empty cells, then undone
pentap panel pixel.tool.fill
pentap panel pixel.cell.20.20
wait 100
expect pixel.cell.0.0 is 8
expect pixel.count is 1024
pentap panel pixel.undo
wait 100
expect pixel.cell.0.0 is 0
expect pixel.count is 3
expect pixel.redo is 1
# the picker: the black cell's gray, back to the pencil
pentap panel pixel.tool.picker
pentap panel pixel.cell.3.3
wait 100
expect pixel.swatch is 15
expect pixel.tool is pencil
pen leave
wait 500
expect pixel.worn is 0
shot 01-cleaned
pentap panel pixel.save
wait 300
expect editor.modal is sticker-name
expect editor.text is Pixel art 1
expect stickers.count is 0
pentap panel stickername.key.done
wait 300
expect editor.modal is pixel
expect stickers.count is 1
expect toast has Pixel art 1
pentap panel pixel.place
wait 400
expect pixel.open is 0
expect editor.modal is none
expect editor.select is selected
expect editor.selected is 3
expect editor.strokes is 3
shot 02-placed
action undo
wait 300
expect editor.strokes is 0
action pixel
wait 300
expect pixel.open is 1
expect pixel.count is 3
expect pixel.cell.3.3 is 15
expect pixel.draft is 32x32 3
action back
wait 300
expect pixel.open is 0
quit

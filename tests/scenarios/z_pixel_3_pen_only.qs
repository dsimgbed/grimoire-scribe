# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# The pixel editor paints with the pen alone (2.4, the owner on 2.4.0-beta.1: "make sure that the pixel art editor
# has palm rejection or just off for hand inputs"). Upright, Gothic, 1860x2480, a 32x32 grid. A finger's drag across
# the grid paints nothing, with the pencil or the eraser or fill, and makes no undo step; a finger's tap on a cell
# paints nothing either. A finger's tap on a tool still picks it. The pen's drag along the same line paints its row,
# one undo step.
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
expect pixel.grid is 32x32
expect pixel.tool is pencil
# a finger's drag across the grid's middle row, and a finger's tap on a cell: no cell, no undo step
drag touch 200 1150 1600 1150 8
wait 200
expect pixel.count is 0
expect pixel.undo is 0
tap panel pixel.cell.3.3
wait 100
expect pixel.cell.3.3 is 0
# a finger's tap on a tool picks it; with fill, a finger's tap on the grid floods nothing
tap panel pixel.tool.fill
wait 100
expect pixel.tool is fill
tap panel pixel.cell.10.10
wait 100
expect pixel.count is 0
tap panel pixel.tool.pencil
wait 100
expect pixel.tool is pencil
shot 01-finger-left-no-cell
# the pen's drag along the same line: that row of cells painted, one undo step
drag pen 200 1150 1600 1150 8
wait 200
expect pixel.count not 0
expect pixel.cell.15.15 is 15
expect pixel.undo is 1
pen leave
wait 500
shot 02-pen-painted
action back
wait 300
expect pixel.open is 0
quit

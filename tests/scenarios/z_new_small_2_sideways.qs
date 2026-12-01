# settings: status_mode=1
# env: GRIMOIRE_SIM_SIZE=1404x1872
# New notebook on a 1404 x 1872 screen, sideways (#361): under the name rows and the buttons the paper tiles had
# 65 px, every label cut short. There the name rows go beside the tiles, which take the height from under the title to
# the buttons (no Paper heading), at the card's left: 148 px, 58 apart so that the labels' longest words keep
# whole. The buttons stay along the bottom, and Create makes the notebook.
# rust-only
wait 300
rotate 1
wait 300
expect size is 1872x1404
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
# the first tile, from its left edge to its right, and the gap after it
expect library.ui_at.112.300 is paper.5
expect library.ui_at.256.300 is paper.5
expect library.ui_at.287.300 is
# the sixth, the last of the first row, then nothing up to the name rows' column; Rename in it
expect library.ui_at.1180.300 is paper.2
expect library.ui_at.1320.468 is
expect library.ui_at.1498.468 is new.rename
# Custom music..., the last tile, and its label's room, end above the buttons
expect library.ui_at.1008.1140 is paper.custom
expect library.ui_at.1008.1170 is
# the buttons along the bottom, 380 px each
expect library.ui_at.300.1254 is done
expect library.ui_at.710.1254 is paper.more
expect library.ui_at.1120.1254 is new.file
expect library.ui_at.1572.1254 is create
tap library create
wait 400
expect screen is editor

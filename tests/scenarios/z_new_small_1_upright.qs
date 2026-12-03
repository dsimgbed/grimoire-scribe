# settings: status_mode=1
# env: GRIMOIRE_SIM_SIZE=1404x1872
# New notebook on a 1404 x 1872 screen, upright (#361): its four buttons, 380 px each and 30 apart, need 1610 px of
# the card's 1184, so they share the row there, each 273 px, their labels at the size the longest needs. Create
# was drawn under From a file..., which took its taps, and a notebook could only be made sideways. Each button
# answers on its own, nothing between them, and Create makes the notebook.
# rust-only
wait 300
expect size is 1404x1872
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
expect library.ui_has.create is 1
expect library.ui_at.246.1722 is done
expect library.ui_at.549.1722 is paper.more
expect library.ui_at.852.1722 is new.file
expect library.ui_at.1157.1722 is create
# (the gaps between them)
expect library.ui_at.398.1722 is
expect library.ui_at.701.1722 is
expect library.ui_at.1005.1722 is
# the paper tiles where they were, six to a row, the name rows under them
expect library.ui_at.196.460 is paper.5
expect library.ui_at.1206.1120 is
expect library.ui_at.1143.1418 is new.rename
tap library create
wait 400
expect screen is editor

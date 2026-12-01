# Custom music on a 1404 x 1872 screen upright (#363, problem 11 of #360): the card is narrower than its 1740 px,
# and the left column had no room for Systems per page (its name cut, 349 of 399 px, its count jammed between its
# - and +), nor the preview's column for three layouts to a row (144 px each: "4-strin / g bass"). Systems per page
# is now over Start from in the preview's column, its count between its buttons, and the layouts go two to a row
# (musicbuild.rs geom). Each control is where its name taps and a raw tap there works: from New notebook's Custom
# music tile, then from the editor's Paper for this page. Gothic, at the medium status bar (the default).
# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
wait 300
expect size is 1404x1872
tap library add
wait 200
tap library add.new-notebook
wait 200
expect library.sheet is new
tap library paper.custom
wait 300
expect library.sheet is music
expect library.music is 3: treble bass tab6
shot 01-library
# one fewer system (Systems per page's - under its name), 4-string bass (the second layout of the first row of
# two), Use layout
tap 899 1049
wait 100
expect library.music is 2: treble bass tab6
tap 1193 1254
wait 100
expect library.music is 10: tab4
tap 1114 1662
wait 200
expect library.sheet is new
expect library.paper is custom
expect library.music is 10: tab4
# A notebook on it (made sideways, then turned upright)
rotate 1
wait 300
tap library create
wait 500
expect screen is editor
rotate 0
wait 400
expect size is 1404x1872
expect editor.paper is custom
pentap panel paper
wait 200
pentap panel paper.custom
wait 300
expect editor.modal is music
expect editor.music is 10: tab4
expect editor.music_max is 10
shot 02-editor
expect editor.at.music.cancel is 290 1662
expect editor.at.music.done is 1114 1662
expect editor.at.music.less is 899 1049
expect editor.at.music.more is
expect editor.at.music.add.treble is 212 1157
expect editor.at.music.add.tab8 is 684 1502
expect editor.at.music.preset.0 is 959 1254
expect editor.at.music.preset.1 is 1193 1254
expect editor.at.music.preset.4 is 959 1484
# Treble staff, moved up over the tab (its row's up, left of its down and X), one fewer system, one more (the + at
# the column's right)
pentap 212 1157
wait 100
expect editor.music is 5: tab4 treble
expect editor.at.music.up.2 is 564 492
pentap 564 492
wait 100
expect editor.music is 5: treble tab4
pentap 899 1049
wait 100
expect editor.music is 4: treble tab4
expect editor.at.music.more is 1252 1049
pentap 1252 1049
wait 100
expect editor.music is 5: treble tab4
shot 03-edited
# Cancel: the page keeps its paper
pentap 290 1662
wait 200
expect editor.modal is none
expect editor.paper is custom
expect editor.music is 10: tab4
# again: 7-string bass (alone on the last row), Use layout
pentap panel paper
wait 200
pentap panel paper.custom
wait 300
expect editor.modal is music
pentap 959 1484
wait 100
expect editor.music is 7: tab7
pentap 1114 1662
wait 300
expect editor.modal is none
expect editor.paper is custom
expect editor.music is 7: tab7
quit

# Custom music on a 1404 x 1872 screen turned sideways (#363, problem 3 of #360): the sheet is whole on the screen.
# Its eleven rows did not fit under the title (68 px, under the sheet's 80 px floor), so the sheet ran past the
# bottom edge and took Cancel and Use layout with it. Now the Add grid has four columns, and Systems per page, Cancel
# and Use layout are in the preview's column (musicbuild.rs geom). Each control is where its name taps, on the
# screen, and a raw tap there works: from New notebook's Custom music tile, then from the editor's Paper for this
# page. Gothic, at the medium status bar (the default).
# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
wait 300
rotate 1
wait 300
expect size is 1872x1404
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
# Lyric line, the Add grid's seventh name (four columns: the third of its second row), then Use layout at the foot
# of the preview's column
tap 707 1190
wait 100
expect library.music is 2: treble bass tab6 lyrics
tap 1611 1282
wait 200
expect library.sheet is new
expect library.paper is custom
expect library.music is 2: treble bass tab6 lyrics
tap library create
wait 500
expect screen is editor
expect editor.page_size is 1404x1872
expect editor.paper is custom
# The editor's Paper for this page > Custom music: the same places
pentap panel paper
wait 200
pentap panel paper.custom
wait 300
expect editor.modal is music
expect editor.music is 2: treble bass tab6 lyrics
expect editor.music_max is 2
shot 02-editor
expect editor.at.music.cancel is 1272 1282
expect editor.at.music.done is 1611 1282
expect editor.at.music.less is 1163 824
expect editor.at.music.add.treble is 221 1082
expect editor.at.music.add.lyrics is 707 1190
expect editor.at.music.add.tab8 is 950 1298
expect editor.at.music.preset.0 is 1222 1020
expect editor.at.music.preset.4 is 1442 1128
expect editor.at.music.remove.3 is 1022 577
expect editor.at.music.up.3 is 864 577
expect editor.at.music.remove.4 is 1022 680
expect editor.at.music.more is
# the fourth part's X (as many systems as fit, three), one fewer system, one more (its + right of the count), a
# ready-made layout
pentap 1022 680
wait 100
expect editor.music is 3: treble bass tab6
pentap 1163 824
wait 100
expect editor.music is 2: treble bass tab6
expect editor.at.music.more is 1720 824
pentap 1720 824
wait 100
expect editor.music is 3: treble bass tab6
pentap 1222 1020
wait 100
expect editor.music is 5: treble bass
shot 03-grand-staff
# Cancel, at the foot of the preview's column: the page keeps its paper
pentap 1272 1282
wait 200
expect editor.modal is none
expect editor.paper is custom
expect editor.music is 2: treble bass tab6 lyrics
# again, and Use layout
pentap panel paper
wait 200
pentap panel paper.custom
wait 300
expect editor.modal is music
pentap 1222 1020
wait 100
pentap 1611 1282
wait 300
expect editor.modal is none
expect editor.paper is custom
expect editor.music is 5: treble bass
quit

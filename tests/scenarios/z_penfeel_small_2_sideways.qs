# settings: status_mode=1
# Pen feel on a 1404 x 1872 screen, sideways (#362): its thirteen sliders had 7 px each, piled in
# one band. Now the curve, the readout beside it and the test pad stand in a column at the left and
# the sliders in a column at the right, 116 px each on two pages, the arrows under them; the
# eraser's row and its note, which fell over Reset tool and off the screen, are in that column too.
# (The Scribe's sizes sideways, whose rows were 40 to 52 px, take the same columns, one page.)
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_CHECK_FIT=1
# rust-only (it opens Pen feel by its Settings row's name)
wait 200
rotate 1
wait 200
tap library settings
wait 100
tap library settings.cat.3
wait 100
tap library pen-feel
wait 200
expect screen is penset
tap 138 297
wait 100
expect penset.tab is pencil
expect penset.fit is columns
expect penset.rows is 7
expect penset.row_h is 116
expect penset.page is 1/2
expect penset.clash is
expect penset.ui_at.1600.460 is slider.size_min_mm
expect penset.ui_at.1600.1156 is slider.pressure_gamma
expect penset.ui_at.400.1100 is pad
expect penset.ui_at.657.942 is clear
expect penset.ui_at.1757.1314 is next
expect penset.ui_at.1497.1314 is
shot 01-sideways
tap 1805 1156
wait 100
expect penset.param.pressure_gamma is 4.0000
tap 1300 1156
wait 100
expect penset.param.pressure_gamma is 0.2500
# The pad takes the pen, and the readout beside the curve reads it
pen line 150 1060 700 1160 40 0.2 1.0
wait 200
pen leave
wait 100
shot 02-drawn
tap 1757 1314
wait 100
expect penset.page is 2/2
expect penset.rows is 6
expect penset.clash is
expect penset.ui_at.1600.460 is slider.tilt_min_deg
expect penset.ui_at.1600.1040 is slider.smoothing
expect penset.ui_at.1497.1314 is prev
tap 1805 1040
wait 100
expect penset.param.smoothing is 1.0000
shot 03-page-2
tap 1377 297
wait 100
expect penset.tab is calligraphy
expect penset.page is 2/2
expect penset.title_cut is 0
expect penset.clash is
# The eraser's tab: its handwriting on the pad, its row and note beside it
tap 1732 297
wait 100
expect penset.tab is eraser
expect penset.rows is 2
expect penset.page is 1/1
expect penset.clash is
expect penset.pad_strokes is 32
expect penset.pad_sample_rect is 90 1021 654 150
pentap 417 1103
wait 100
expect penset.pad_strokes not 32
tap 657 942
wait 100
expect penset.pad_strokes is 32
expect penset.ui_at.1529.718 is eraser.1
tap 1529 718
wait 100
expect settings.eraser_mode is 1
expect penset.clash is
shot 04-eraser-precise
expect penset.ui_at.1724.718 is eraser.2
tap 1724 718
wait 100
expect settings.eraser_mode is 2
expect penset.clash is
tap 1383 718
wait 100
expect settings.eraser_mode is 0
tap 125 95
wait 200
expect screen is library
quit

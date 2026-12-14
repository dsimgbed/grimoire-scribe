# settings: status_mode=1
# Pen feel on a 1404 x 1872 screen, upright (#362): its thirteen sliders had 43 px each, their knobs
# over each other. Now they keep the smallest control's height (90 px) on two pages, under a curve
# and a pad 434 px high in place of 500, the page arrows at the foot's right; no slider's name is cut
# (the calligraphy pen's longer ones either: GRIMOIRE_CHECK_FIT), and the long titles are whole. The
# Scribe's sizes keep the layout they had (the rows are 88 to 105 px there).
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_CHECK_FIT=1
# rust-only (it opens Pen feel by its Settings row's name)
wait 200
tap library settings
wait 100
tap library settings.cat.3
wait 100
tap library pen-feel
wait 200
expect screen is penset
# The pencil's tab: seven sliders, 90 px each, nothing over anything or off the screen
tap 115 297
wait 100
expect penset.tab is pencil
expect penset.fit is stacked
expect penset.rows is 7
expect penset.row_h is 90
expect penset.page is 1/2
expect penset.clash is
expect penset.title_cut is 0
expect penset.ui_at.900.1097 is slider.size_min_mm
expect penset.ui_at.900.1637 is slider.pressure_gamma
expect penset.ui_at.900.600 is pad
expect penset.ui_at.1029.1782 is
expect penset.ui_at.1289.1782 is next
expect penset.ui_at.150.1782 is reset
shot 01-upright
# A finger sets a slider: Pressure curve to the end of its track (4.00), then its start (0.25)
tap 1340 1637
wait 100
expect penset.param.pressure_gamma is 4.0000
tap 400 1637
wait 100
expect penset.param.pressure_gamma is 0.2500
# The second page: the other six
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.rows is 6
expect penset.clash is
expect penset.ui_at.900.1097 is slider.tilt_min_deg
expect penset.ui_at.900.1547 is slider.smoothing
expect penset.ui_at.1029.1782 is prev
expect penset.ui_at.1289.1782 is
tap 1340 1547
wait 100
expect penset.param.smoothing is 1.0000
shot 02-page-2
# The calligraphy pen's tab keeps the page: its tilt sliders' longer names are whole
tap 1025 297
wait 100
expect penset.tab is calligraphy
expect penset.page is 2/2
expect penset.title_cut is 0
expect penset.clash is
shot 03-calligraphy
# The mechanical pencil's: its long title is whole
tap 245 297
wait 100
expect penset.tab is mech
expect penset.title_cut is 0
tap 1029 1782
wait 100
expect penset.page is 1/2
expect penset.ui_at.900.1097 is slider.size_min_mm
# The eraser's tab: two sliders and its Eraser row on one page, no arrows
tap 1287 297
wait 100
expect penset.tab is eraser
expect penset.rows is 2
expect penset.page is 1/1
expect penset.clash is
expect penset.ui_at.1289.1782 is
expect penset.ui_at.975.1316 is eraser.1
tap 975 1316
wait 100
expect settings.eraser_mode is 1
expect penset.clash is
shot 04-eraser-precise
expect penset.ui_at.1227.1316 is eraser.2
tap 1227 1316
wait 100
expect settings.eraser_mode is 2
expect penset.clash is
expect penset.ui_at.786.1316 is eraser.0
tap 786 1316
wait 100
expect settings.eraser_mode is 0
# Reset tool puts the pencil's back as it came
tap 115 297
wait 100
expect penset.param.pressure_gamma is 0.2500
tap 150 1782
wait 100
expect penset.param.pressure_gamma is 1.0000
tap 125 95
wait 200
expect screen is library
quit

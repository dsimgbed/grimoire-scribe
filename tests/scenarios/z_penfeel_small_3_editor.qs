# settings: status_mode=1
# Pen feel opened from a notebook's toolbar on a 1404 x 1872 screen (#362): the same layouts as from
# Settings, upright (two pages of sliders at 90 px under a smaller curve and pad) and turned
# sideways while it is open (two columns), and Back returns to the page.
# env: GRIMOIRE_SIM_SIZE=1404x1872
# rust-only (New notebook by its controls' names)
wait 200
# (New notebook's Create is reached sideways at this size: #361)
rotate 1
wait 200
tap library add
wait 100
tap library add.new-notebook
wait 300
tap library create
wait 500
expect screen is editor
rotate 0
wait 300
pentap panel pen-feel
wait 400
pen leave
wait 100
expect screen is penset
expect penset.fit is stacked
expect penset.rows is 7
expect penset.row_h is 90
expect penset.page is 1/2
expect penset.clash is
expect penset.title_cut is 0
expect penset.ui_at.900.1637 is slider.pressure_gamma
shot 01-from-editor
tap 1289 1782
wait 100
expect penset.page is 2/2
expect penset.rows is 6
expect penset.clash is
rotate 1
wait 300
expect penset.fit is columns
expect penset.page is 2/2
expect penset.rows is 6
expect penset.row_h is 116
expect penset.clash is
expect penset.ui_at.1600.1040 is slider.smoothing
shot 02-turned-sideways
tap 1497 1314
wait 100
expect penset.page is 1/2
expect penset.rows is 7
tap 1757 1314
wait 100
expect penset.page is 2/2
# Opened again, it starts at the first page
tap 125 95
wait 300
expect screen is editor
rotate 0
wait 300
pentap panel pen-feel
wait 400
pen leave
wait 100
expect screen is penset
expect penset.page is 1/2
tap 125 95
wait 300
expect screen is editor
quit

# rust-only
# generate: tests/map_fixture.py --groups mixed
# settings: theme=classic
# env: GRIMOIRE_SIM_SIZE=1920x2560
# env: GRIMOIRE_CHECK_FIT=1
# The notebooks' names in Classic (2.4.0, issue #381): the same rules as in Gothic, on a 1920x2560 screen upright
# and sideways, the library shaped like a real one (each tag in Classic's rounded button frame, with no inner line:
# the unit test a_names_tag_is_the_themes_button_frame reads its pixels; the shots here are not compared).
clock 1700000000
wait 300
tap library notebook.20261102-083015-3f2a
expect screen is editor
# (every notebook in the library index before the Graph opens, as on a device whose index is kept)
waitfor libindex.complete is 1
tap panel library
expect screen is library
swipe 2 960 900 0 400
expect library.map is graph
waitfor library.map.layout is done
expect library.map.touched is 0
expect library.map.zoom is 1.00
expect library.map.islands is 6
expect library.map.captions is 6
expect library.map.captions.missing is
expect library.map.labels.faults is 0 0 0
expect library.map.labels.cut is 0
expect library.map.labels.far is 0
expect library.map.labels.forced is 0
expect library.map.caption.6 has Sketchbook
shot classic-upright
rotate 1
wait 600
expect library.map is graph
expect library.map.touched is 0
expect library.map.islands is 6
expect library.map.captions is 6
expect library.map.captions.missing is
expect library.map.labels.faults is 0 0 0
expect library.map.labels.cut is 0
expect library.map.labels.far is 0
expect library.map.labels.forced is 0
expect library.map.caption.6 has Sketchbook
shot classic-sideways
rotate 0
wait 600

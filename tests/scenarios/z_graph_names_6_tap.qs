# rust-only
# generate: tests/map_fixture.py --groups mixed
# env: GRIMOIRE_SIM_SIZE=1920x2560
# env: GRIMOIRE_CHECK_FIT=1
# A notebook's name in the Graph of all notebooks is a control (2.4.0, issue #381): a tap fits the view to that
# notebook's pages, its name over them (one view change: no page selected, no undo step, the view counted as
# moved); a second tap fits the whole map again. Travel 2026 has a linked pair; Sketchbook has no group of its own
# and is named by its two pages in another notebook's chain.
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
expect library.map.zoom is 1.00
expect library.map.fitted is
tap library map.name.20260903-191200-8b21
expect library.map is graph
expect library.map.fitted is 20260903-191200-8b21
expect library.map.touched is 1
expect library.map.zoom is 3.00
expect library.map.selected is
expect library.map.name.20260903-191200-8b21 not
expect library.map.labels.faults is 0 0 0
expect library.map.labels.cut is 0
shot fitted-8b21
tap library map.name.20260903-191200-8b21
expect library.map.fitted is
expect library.map.touched is 0
expect library.map.zoom is 1.00
tap library map.name.20260614-101500-5a7e
expect library.map is graph
expect library.map.fitted is 20260614-101500-5a7e
expect library.map.touched is 1
expect library.map.zoom is 3.00
expect library.map.selected is
expect library.map.name.20260614-101500-5a7e not
expect library.map.labels.faults is 0 0 0
expect library.map.labels.cut is 0
shot fitted-5a7e
tap library map.name.20260614-101500-5a7e
expect library.map.fitted is
expect library.map.touched is 0
expect library.map.zoom is 1.00
tap library map.back
expect library.map is 0

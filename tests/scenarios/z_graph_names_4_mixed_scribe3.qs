# rust-only
# generate: tests/map_fixture.py --groups mixed
# env: GRIMOIRE_SIM_SIZE=1986x2648
# env: GRIMOIRE_CHECK_FIT=1
# The Graph of all notebooks names every notebook at first sight (2.4.0, issue #381), on the Kindle Scribe 3
# (1986x2648), upright and sideways: a library shaped like a real one: 6 notebooks, 22 linked pages in 6 groups,
# one of them a chain across two notebooks joined by one link (Sketchbook, with no group of its own, is named by
# its pages in that chain). Every name shows, no page label covers a link line or sits nearer another dot than its
# own.
clock 1700000000
wait 300
tap library notebook.20261102-083015-3f2a
expect screen is editor
# (every notebook in the library index before the Graph opens, as on a device whose index is kept)
waitfor libindex.complete is 1
tap panel library
expect screen is library
swipe 2 993 900 0 400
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
shot library-upright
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
shot library-sideways
rotate 0
wait 600
tap library map.back
expect library.map is 0

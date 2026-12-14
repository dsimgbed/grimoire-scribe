# rust-only
# root: z_graph_names_5_hist_0
# generate: tests/map_fixture.py --groups addG2
# env: GRIMOIRE_SIM_SIZE=1986x2648
# env: GRIMOIRE_CHECK_FIT=1
# A kept layout (2.4.0, issue #381), a later visit: the notebook of z_graph_names_5_hist_0 has a second group now,
# placed beside its kept first; on the Kindle Scribe 3 (1986x2648), upright and sideways, its name shows over them (the two groups side by side
# under it: the unit test every_notebook_is_named_at_first_sight_on_every_screen, its kept histories).
clock 1700000000
wait 300
tap library notebook.20261108-130944-5e1b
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
expect library.map.islands is 1
expect library.map.captions is 1
expect library.map.captions.missing is
expect library.map.labels.faults is 0 0 0
expect library.map.labels.cut is 0
expect library.map.labels.far is 0
shot library-upright
rotate 1
wait 600
expect library.map is graph
expect library.map.touched is 0
expect library.map.zoom is 1.00
expect library.map.islands is 1
expect library.map.captions is 1
expect library.map.captions.missing is
expect library.map.labels.faults is 0 0 0
expect library.map.labels.cut is 0
expect library.map.labels.far is 0
shot library-sideways
rotate 0
wait 600

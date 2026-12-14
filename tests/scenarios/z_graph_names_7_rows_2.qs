# rust-only
# root: z_graph_names_7_rows_0
# generate: tests/map_fixture.py --groups addnb
# env: GRIMOIRE_SIM_SIZE=1920x2560
# env: GRIMOIRE_CHECK_FIT=1
# The arrangement (2.4.0, issue #381), a later visit: a notebook made after the others, with a linked pair, comes
# after them, at the end of the last row; the rows before stay as they were.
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
expect library.map.rows is 20260903-191200-8b21,20261102-083015-3f2a | 20261108-130944-5e1b,20261112-071230-c0d4 | 20261115-174402-9c41,20261201-090000-4d2e
expect library.map.islands is 7
expect library.map.captions.missing is
expect library.map.labels.faults is 0 0 0
shot added

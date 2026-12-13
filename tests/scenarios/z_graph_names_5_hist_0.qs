# rust-only
# generate: tests/map_fixture.py --groups histG1
# env: GRIMOIRE_CHECK_FIT=1
# A kept layout (2.4.0, issue #381), first visit: one notebook with one group of linked pages; the Graph opened
# from the Library keeps its layout in graph-all.ini for z_graph_names_5_hist_1_*.
clock 1700000000
wait 300
tap library notebook.20261108-130944-5e1b
expect screen is editor
# (every notebook in the library index before the Graph opens, as on a device whose index is kept)
waitfor libindex.complete is 1
tap panel library
expect screen is library
swipe 2 930 900 0 400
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
tap library map.back
expect library.map is 0

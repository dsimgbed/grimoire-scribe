# rust-only
# generate: tests/map_fixture.py --groups split
# env: GRIMOIRE_SIM_SIZE=1986x2648
# env: GRIMOIRE_CHECK_FIT=1
# The Graph of all notebooks names every notebook at first sight (2.4.0, issue #381), on the Kindle Scribe 3
# (1986x2648), upright and sideways: one notebook with two separate groups of linked pages (5 and 4) and one with
# no links. It is named once, in its tag, with no label or name over a line or nearer another dot (its two groups side by side
# under the one name: the unit test a_notebooks_groups_sit_side_by_side_under_its_one_name). Then the
# same from the notebook (the index-map key): the open page ringed, the checks the same.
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
tap library map.back
expect library.map is 0
tap library notebook.20261108-130944-5e1b
expect screen is editor
# (the index-map key: key.m in its shortcuts.ini)
key 50 0
wait 100
expect editor.map is graph
waitfor editor.map.layout is done
expect editor.map.touched is 0
expect editor.map.zoom is 1.00
expect editor.map.islands is 1
expect editor.map.captions is 1
expect editor.map.captions.missing is
expect editor.map.labels.faults is 0 0 0
expect editor.map.labels.cut is 0
expect editor.map.labels.far is 0
shot editor-upright
rotate 1
wait 600
expect editor.map is graph
expect editor.map.touched is 0
expect editor.map.zoom is 1.00
expect editor.map.islands is 1
expect editor.map.captions is 1
expect editor.map.captions.missing is
expect editor.map.labels.faults is 0 0 0
expect editor.map.labels.cut is 0
expect editor.map.labels.far is 0
shot editor-sideways
rotate 0
wait 600

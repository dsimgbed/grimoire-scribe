# rust-only
# root: z_symmetry_1_draw
# settings: status_mode=1
# Symmetry after a restart (#401): settings.ini kept the mode (symmetry=1, left-right), the notebook its strokes and
# their copies as ordinary strokes, drawn as before; the guide is back on the page and a new stroke has its copy.
wait 300
expect settings.symmetry is 1
expect settings.kept.symmetry is
tap library card.1
wait 400
expect screen is editor
expect editor.symmetry is left-right
expect editor.guide is 928 0 4 2480
expect editor.strokes is 9
expect editor.stroke.1 is 1560 600 1160 800 inkpen tip 1
expect editor.stroke.7 is 1410 1730 1051 1731 inkpen tip 1
expect editor.seeds_distinct is 1
expect editor.live_matches_render is 1
pen line 300 1300 600 1400 20 0.7 0.7
wait 700
expect editor.strokes is 11
expect editor.stroke.10 is 1560 1300 1262 1399 inkpen tip 1
expect editor.live_matches_render is 1

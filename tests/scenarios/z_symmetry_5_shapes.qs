# settings: status_mode=1
# settings: shortcuts_enabled=1
# settings: shapes=1
# copy: tests/fixtures/symmetry-key .
# rust-only
# Symmetry and smart shapes (#401): a stroke held still snaps, and its copy is the snapped shape mirrored, drawn at the
# lift; one undo takes both. Shape the last stroke over a stroke kept with its copies snaps the stroke and makes each
# copy that snap mirrored as it was, one Replace step that undo and redo swap whole.
wait 300
tap library add
tap library add.new-notebook
wait 100
tap library paper.0
wait 100
tap 1564 2254
wait 300
expect screen is editor
key 21 0
wait 100
expect editor.symmetry is left-right
pen leave
wait 1100
pen down 700.000 900.000 0.6 0 0
pen move 699.239 917.431 0.6 0 0
pen move 696.962 934.730 0.6 0 0
pen move 693.185 951.764 0.6 0 0
pen move 687.939 968.404 0.6 0 0
pen move 681.262 984.524 0.6 0 0
pen move 673.205 1000.000 0.6 0 0
pen move 663.830 1014.715 0.6 0 0
pen move 653.209 1028.558 0.6 0 0
pen move 641.421 1041.421 0.6 0 0
pen move 628.558 1053.209 0.6 0 0
pen move 614.715 1063.830 0.6 0 0
pen move 600.000 1073.205 0.6 0 0
pen move 584.524 1081.262 0.6 0 0
pen move 568.404 1087.939 0.6 0 0
pen move 551.764 1093.185 0.6 0 0
pen move 534.730 1096.962 0.6 0 0
pen move 517.431 1099.239 0.6 0 0
pen move 500.000 1100.000 0.6 0 0
pen move 482.569 1099.239 0.6 0 0
pen move 465.270 1096.962 0.6 0 0
pen move 448.236 1093.185 0.6 0 0
pen move 431.596 1087.939 0.6 0 0
pen move 415.476 1081.262 0.6 0 0
pen move 400.000 1073.205 0.6 0 0
pen move 385.285 1063.830 0.6 0 0
pen move 371.442 1053.209 0.6 0 0
pen move 358.579 1041.421 0.6 0 0
pen move 346.791 1028.558 0.6 0 0
pen move 336.170 1014.715 0.6 0 0
pen move 326.795 1000.000 0.6 0 0
pen move 318.738 984.524 0.6 0 0
pen move 312.061 968.404 0.6 0 0
pen move 306.815 951.764 0.6 0 0
pen move 303.038 934.730 0.6 0 0
pen move 300.761 917.431 0.6 0 0
pen move 300.000 900.000 0.6 0 0
pen move 300.761 882.569 0.6 0 0
pen move 303.038 865.270 0.6 0 0
pen move 306.815 848.236 0.6 0 0
pen move 312.061 831.596 0.6 0 0
pen move 318.738 815.476 0.6 0 0
pen move 326.795 800.000 0.6 0 0
pen move 336.170 785.285 0.6 0 0
pen move 346.791 771.442 0.6 0 0
pen move 358.579 758.579 0.6 0 0
pen move 371.442 746.791 0.6 0 0
pen move 385.285 736.170 0.6 0 0
pen move 400.000 726.795 0.6 0 0
pen move 415.476 718.738 0.6 0 0
pen move 431.596 712.061 0.6 0 0
pen move 448.236 706.815 0.6 0 0
pen move 465.270 703.038 0.6 0 0
pen move 482.569 700.761 0.6 0 0
pen move 500.000 700.000 0.6 0 0
pen move 517.431 700.761 0.6 0 0
pen move 534.730 703.038 0.6 0 0
pen move 551.764 706.815 0.6 0 0
pen move 568.404 712.061 0.6 0 0
pen move 584.524 718.738 0.6 0 0
pen move 600.000 726.795 0.6 0 0
pen move 614.715 736.170 0.6 0 0
pen move 628.558 746.791 0.6 0 0
pen move 641.421 758.579 0.6 0 0
pen move 653.209 771.442 0.6 0 0
pen move 663.830 785.285 0.6 0 0
pen move 673.205 800.000 0.6 0 0
pen move 681.262 815.476 0.6 0 0
pen move 687.939 831.596 0.6 0 0
pen move 693.185 848.236 0.6 0 0
pen move 696.962 865.270 0.6 0 0
pen move 699.239 882.569 0.6 0 0
pen move 700.000 900.000 0.6 0 0
pen move 699.239 917.431 0.6 0 0
wait 700
expect editor.shape_preview is circle
pen up
pen leave
wait 1100
expect editor.strokes is 2
expect editor.stroke_shape is circle
expect editor.stroke.0 is 700 900 700 900 inkpen tip 1
expect editor.stroke.1 is 1160 900 1160 900 inkpen tip 1
expect editor.undo_kind is add
expect editor.live_matches_render is 1
tap panel undo
wait 300
expect editor.strokes is 0
tap panel redo
wait 300
expect editor.strokes is 2
expect editor.live_matches_render is 1
# four ways, smart shapes off: a rough box, then Shape the last stroke
key 21 0
key 21 0
key 31 0
wait 100
expect editor.symmetry is four-ways
expect settings.shapes is 0
pen down 300 1300 0.6
wait 100
pen move 700 1300 0.6
wait 100
pen move 700 1600 0.6
wait 100
pen move 300 1600 0.6
wait 100
pen move 300 1300 0.6
pen up 300 1300
pen leave
wait 1000
expect editor.strokes is 6
expect editor.stroke_points is 5
key 47 0
wait 300
expect editor.undo_kind is replace
expect editor.strokes is 6
expect editor.stroke_points not 5
expect editor.stroke.2 is 300 1300 300 1300 inkpen tip 1
expect editor.stroke.3 is 1560 1300 1560 1300 inkpen tip 1
expect editor.stroke.4 is 300 1180 300 1180 inkpen tip 1
expect editor.stroke.5 is 1560 1180 1560 1180 inkpen tip 1
expect editor.stroke_turn_deg is 90
expect editor.live_matches_render is 1
tap panel undo
wait 300
expect editor.undo_kind is add
expect editor.stroke_points is 5
expect editor.live_matches_render is 1
tap panel redo
wait 300
expect editor.undo_kind is replace
expect editor.live_matches_render is 1

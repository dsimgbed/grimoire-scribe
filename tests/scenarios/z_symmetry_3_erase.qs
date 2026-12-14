# settings: status_mode=1
# settings: shortcuts_enabled=1
# settings: eraser_mode=0
# settings: side_button=3
# copy: tests/fixtures/symmetry-key .
# rust-only
# Symmetry and erasing (#401): only ink is mirrored. The stroke eraser takes what it crosses and nothing at the
# mirrored place; the precise eraser's stroke has no copy; white ink (the pen's button here) is ink and has its copy,
# each kept only where it whitened something: a white stroke over blank paper whose mirror crosses ink is kept as
# that copy alone, one undo step of its own.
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
pen line 300 700 700 720 30 0.7 0.7
wait 700
expect editor.strokes is 2
expect editor.symmetry_copies is 1
# the stroke eraser on the left: the stroke there goes, its mirror stays
eraser line 500 640 500 780 10
wait 700
expect editor.strokes is 1
expect editor.undo_kind is erase
expect editor.stroke.0 is 1560 700 1163 720 inkpen tip 1
expect editor.symmetry_copies is 1
expect editor.live_matches_render is 1
tap panel undo
wait 300
expect editor.strokes is 2
# the precise eraser: one erase stroke, no copy
key 18 0
wait 100
expect settings.eraser_mode is 1
eraser line 500 640 500 780 10
wait 700
expect editor.strokes is 3
expect editor.stroke.2 has round-tip
expect editor.symmetry_copies is 1
expect editor.live_matches_render is 1
# white ink across the stroke: it and its mirror whiten both
side on
pen line 620 640 620 780 10 0.8 0.8
side off
wait 700
expect editor.strokes is 5
expect editor.stroke.3 is 620 640 620 778 white-fineliner tip 0
expect editor.stroke.4 is 1240 640 1240 778 white-fineliner tip 0
expect editor.symmetry_copies is 2
expect editor.undo_kind is add
expect editor.live_matches_render is 1
# white ink over blank paper on both sides: nothing kept
side on
pen line 300 1400 600 1400 10 0.8 0.8
side off
wait 700
expect editor.strokes is 5
# ink on the right alone, then white ink on the blank left whose mirror crosses it: its copy alone is kept
key 21 0
key 21 0
key 21 0
wait 100
expect editor.symmetry is off
pen line 1300 1100 1500 1100 20 0.7 0.7
wait 700
expect editor.strokes is 6
key 21 0
wait 100
expect editor.symmetry is left-right
side on
pen line 460 1040 460 1160 10 0.8 0.8
side off
wait 700
expect editor.strokes is 7
expect editor.stroke.6 is 1400 1040 1400 1157 white-fineliner tip 0
expect editor.symmetry_last is 1
expect editor.live_matches_render is 1
tap panel undo
wait 300
expect editor.strokes is 6
expect editor.live_matches_render is 1

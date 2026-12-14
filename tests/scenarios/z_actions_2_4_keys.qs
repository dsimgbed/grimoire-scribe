# settings: status_mode=1
# settings: mirror_pdf=0
# settings: shortcuts_enabled=1
# copy: tests/fixtures/actions-2-4 .
# rust-only
# copy: tests/fixtures/stickers-given .
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# The 2.4 features from keys and a controller's button (the owner on 2.4.0-beta.1: "make sure that the controls are
# wireable for any newer features"). None has a default key: this shortcuts.ini binds R to rotate-right, F to
# flip-horizontal, K to save-sticker, T to stickers, Y to spray-pattern and G to gray-ink, and controller.ini the
# controller's North to rotate-left. With nothing selected R does nothing. With a word selected R turns it a quarter
# turn as the bar's Rotate right does (one undo step, the page drawn live equal to a fresh drawing), North turns it
# back, F flips it and flips it back. K opens Save sticker's naming keyboard on "Sticker 1", where R types an r (a key
# types while the keyboard is up, and acts on nothing) and Enter saves the sticker as "r"; Esc on it saves nothing,
# the selection staying. T opens the Stickers sheet on the sticker saved, and T again closes it. Y steps the Spray's
# pattern (Mist to Splatter) and G Gray ink (Dots to Smooth and back), each saying so in a toast.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
action tool:ballpoint
pen curve 450 700 40 60 0.6 3
pen line 350 820 750 820 40 0.6
pen leave
wait 100
expect editor.strokes is 2
# nothing selected: R does nothing
key 19 0
wait 100
expect editor.select is off
expect editor.strokes is 2
action select
wait 100
expect editor.select is armed
pen down 280 580
pen move 500 570
pen move 820 580
pen move 830 750
pen move 820 900
pen move 500 910
pen move 280 900
pen move 270 750
pen up 275 600
wait 100
expect editor.select is selected
expect editor.selected is 2
expect editor.sel_turn is none
# R: a quarter turn clockwise, as the bar's Rotate right
key 19 0
wait 100
expect editor.select is selected
expect editor.sel_turn is right
expect editor.undo_kind is lasso
expect editor.live_matches_render is 1
shot 01-rotate-right-from-a-key
# the controller's North: rotate-left, back as it was
key 307 0 1
wait 100
expect editor.sel_turn is none
# F: flipped left to right, and back
key 33 0
wait 100
expect editor.sel_turn is flip-h
key 33 0
wait 100
expect editor.sel_turn is none
expect editor.live_matches_render is 1
# K: Save sticker's naming keyboard; R types on it, Enter saves
expect stickers.count is 0
key 37 0
wait 100
expect editor.modal is sticker-name
expect editor.text is Sticker 1
shot 02-naming-from-a-key
key 19 0
wait 100
expect editor.text is r
expect editor.sel_turn is none
key 28 0
wait 100
expect editor.modal is none
expect stickers.count is 1
expect toast is Saved to Stickers as "r".
expect editor.select is selected
# Esc on it: no sticker
key 37 0
wait 100
expect editor.modal is sticker-name
key 1 0
wait 100
expect editor.modal is none
expect stickers.count is 1
expect editor.select is selected
expect editor.selected is 2
tap panel select.done
wait 100
expect editor.select is off
# T: the Stickers sheet, and closed again
key 20 0
wait 200
expect editor.modal is stickers
expect stickers.names is r
key 20 0
wait 200
expect editor.modal is none
# Y: the Spray's next pattern
key 21 0
wait 100
expect toast is Spray: Splatter
# G: Gray ink, Smooth and back to Dots
expect settings.gray_ink is dots
key 34 0
wait 200
expect toast is Gray ink: Smooth
expect settings.gray_ink is smooth
expect gray_ink is smooth
key 34 0
wait 200
expect toast is Gray ink: Dots
expect settings.gray_ink is dots
quit

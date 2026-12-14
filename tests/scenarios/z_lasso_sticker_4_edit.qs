# settings: status_mode=1
# settings: mirror_pdf=0
# settings: theme=classic
# storage: 1
# rust-only
# copy: tests/fixtures/stickers-given grimoire
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# env: GRIMOIRE_CHECK_FIT=1
# The Stickers sheet keeps the library (issue #403; the owner, 2026-12-07: Files lists no sticker files unless asked
# to, a collection is not a folder of files). Classic, 1860x2480, every text checked for fit. Three stickers saved from one selection: the header
# says "Stickers (3)" and has Edit. In Edit a tap on a tile chooses it (a tile placed is no longer what a tap does),
# and the row at the bottom has Rename (for one sticker chosen) and Delete. Rename opens the keyboard on the name: a
# name another sticker has, in another case, is refused with a toast and the keyboard kept up with it; another name
# renames it in grimoire/stickers. Delete with two chosen asks first ("Delete 2 stickers?"): Keep them keeps both,
# Delete moves both to grimoire/trash with one toast. Delete with one chosen moves it at once. The header counts
# what is left; the library emptied, Edit is left and the sheet invites a first sticker. Back leaves one layer at a
# time.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
expect stickers.count is 0
action tool:ballpoint
pen line 350 820 750 820 40 0.6
pen line 350 920 750 980 40 0.6
pen leave
wait 100
action select
wait 100
pen down 280 700
pen move 820 700
pen move 820 1050
pen move 280 1050
pen up 280 710
wait 100
expect editor.selected is 2
tap panel select.save-sticker
wait 100
tap panel stickername.key.done
wait 100
tap panel select.save-sticker
wait 100
tap panel stickername.key.done
wait 100
tap panel select.save-sticker
wait 100
tap panel stickername.key.done
wait 100
expect stickers.count is 3
tap panel select.done
wait 100
pentap panel tool-picker
wait 200
tap panel picker.stickers
wait 200
expect stickers.sheet is 1
expect stickers.title is Stickers (3)
expect stickers.names is Sticker 3|Sticker 2|Sticker 1
expect stickers.edit is 0
waitfor stickers.ready is 3
shot 01-sheet
# Edit: tiles are chosen, not placed
tap panel stickers.edit
wait 200
expect stickers.edit is 1
expect stickers.chosen is
tap panel stickers.tile.0
wait 100
expect stickers.sheet is 1
expect editor.select is off
expect stickers.chosen is Sticker 3
shot 02-chosen
# Rename: a name taken, in another case, is refused and the keyboard stays with it
tap panel stickers.rename
wait 200
expect stickers.keyboard is 1
expect stickers.text is Sticker 3
tap panel stickers.kb.del
tap panel stickers.kb.1
expect stickers.text is Sticker 1
tap panel stickers.kb.done
wait 200
expect toast is That name is taken.
expect stickers.keyboard is 1
expect stickers.text is Sticker 1
shot 03-taken
tap panel stickers.kb.del
tap panel stickers.kb.9
tap panel stickers.kb.done
wait 300
expect stickers.keyboard is 0
expect stickers.names is Sticker 9|Sticker 2|Sticker 1
expect stickers.chosen is Sticker 9
expect storage.names.grimoire/stickers is Sticker 1.qpg|Sticker 2.qpg|Sticker 9.qpg
expect editor.live_matches_render is 1
shot 04-renamed
# Back: Edit left, the sheet staying
action back
wait 200
expect stickers.sheet is 1
expect stickers.edit is 0
# Delete two: asked first; Keep them keeps both
tap panel stickers.edit
wait 200
tap panel stickers.tile.0
wait 100
tap panel stickers.tile.1
wait 100
expect stickers.chosen is Sticker 9|Sticker 2
tap panel stickers.delete
wait 600
expect stickers.asking is 1
shot 05-ask
tap panel stickers.ask.keep
wait 200
expect stickers.asking is 0
expect stickers.count is 3
expect stickers.chosen is Sticker 9|Sticker 2
tap panel stickers.delete
wait 600
tap panel stickers.ask.delete
wait 300
expect toast is Moved 2 stickers to grimoire/trash
expect stickers.count is 1
expect stickers.title is Stickers (1)
expect stickers.names is Sticker 1
expect storage.names.grimoire/stickers is Sticker 1.qpg
shot 06-deleted
# Delete one: at once; the library empty, Edit left
tap panel stickers.tile.0
wait 100
tap panel stickers.delete
wait 300
expect stickers.asking is 0
expect toast is Moved to grimoire/trash
expect stickers.count is 0
expect stickers.title is Stickers
expect stickers.edit is 0
expect stickers.names is
expect editor.live_matches_render is 1
shot 07-empty
tap panel stickers.cancel
wait 200
expect stickers.sheet is 0
quit

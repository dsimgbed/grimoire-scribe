# settings: status_mode=1
# settings: files_card=1
# settings: files_show=all
# settings: mirror_pdf=0
# storage: 1
# generate: tests/files_place_tree.py
# rust-only
# copy: tests/fixtures/stickers-given grimoire
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# The sticker library in Files (issue #403): grimoire/stickers is one of Grimoire's folders for the user's files, so a
# sticker's card there offers Rename and Delete, as a template's does (a sticker is listed with All files, the Show
# chip's other choice, as any file Grimoire does not open from Files). A word saved as "Sticker 1", then in Files
# (All storage > grimoire > stickers): renamed in place, the library's count unchanged; deleted, moved to
# grimoire/trash and gone from the library; restored from Trash to grimoire/stickers, in the library again.
# Keys (portrait, the Library's keyboard, as files_8_rename's): the digit 2 at 310 1725, Done 1685 2365.
wait 300
tap library add
tap library add.new-notebook
wait 200
tap library create
wait 500
expect screen is editor
expect stickers.count is 0
action tool:ballpoint
pen line 200 600 600 600 40 0.6
pen line 200 700 600 760 40 0.6
pen leave
wait 100
action select
wait 100
pen down 150 520
pen move 680 520
pen move 680 830
pen move 150 830
pen up 150 530
wait 100
expect editor.selected is 2
tap panel select.save-sticker
wait 100
tap panel stickername.key.done
wait 100
expect stickers.count is 1
expect storage.names.grimoire/stickers is Sticker 1.qpg
tap panel select.done
wait 100
pentap panel library
wait 500
expect screen is library
tap library files-card
wait 300
tap library files.item.All_storage
wait 300
tap library files.item.grimoire
wait 300
expect files.place is grimoire
tap library files.item.stickers
wait 300
expect files.place is grimoire/stickers
expect files.order is Sticker 1.qpg
tap library files.item.Sticker_1.qpg
wait 300
expect files.card.rows is Rename|Delete|Select|Cancel
shot 01-card
# Rename: the caret before the extension
tap library files.card.rename
wait 300
expect files.keyboard is 1
expect files.text is Sticker 1.qpg
tap 310 1725
expect files.text is Sticker 12.qpg
tap 1685 2365
wait 300
expect files.keyboard is 0
expect storage.names.grimoire/stickers is Sticker 12.qpg
expect stickers.count is 1
# Delete: to grimoire/trash, out of the library
tap library files.item.Sticker_12.qpg
wait 300
tap library files.card.trash
wait 600
expect files.card is delete
tap library files.card.delete
wait 300
expect toast is Moved to grimoire/trash
expect stickers.count is 0
expect storage.names.grimoire/stickers is
shot 02-deleted
# Restore: back to grimoire/stickers
tap library files.crumb.1
wait 300
tap library files.item.Trash
wait 300
waitfor files.row.1 is Sticker 12.qpg
tap library files.row.1
wait 300
expect files.card.rows is Restore|Select|Cancel
tap library files.card.restore
wait 300
expect toast is Restored to grimoire/stickers.
expect stickers.count is 1
expect storage.names.grimoire/stickers is Sticker 12.qpg
quit

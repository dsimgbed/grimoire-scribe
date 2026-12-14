# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_select_tree.py
# Select all and Delete (2.4, issue #481). In grimoire/photos Select all takes every row that can be selected, on all
# three screens (Trip and the 30 pictures; not the link, which Show usable does not list), and then reads Select none,
# which lets them all go. Delete asks once, with how many ("Delete 31 items?", "Delete (moves them to
# grimoire/trash)", "Keep them"): Keep them moves nothing and keeps the selection; the question's Delete moves them
# all to the trash, one after another, a few at each tick: one toast ("Moved 31 items to grimoire/trash"), the
# selection ended, the folder empty but for the link and Grimoire's README.txt (neither listed: Show usable), and
# 31 more entries in the trash.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Photos
wait 300
expect files.rows is 31
tap library files.select
wait 300
tap library files.sel.all
wait 300
expect files.selected is 31
expect files.bar is 31 selected|Select none|Delete|Done
expect files.marks is xxxxxxxxxxxx
shot 01-all
tap library files.sel.all
wait 300
expect files.selected is 0
expect files.bar is 0 selected|Select all|[Delete]|Done
tap library files.sel.all
wait 300
expect files.selected is 31
# the question: nothing moved before its Delete
tap library files.sel.delete
wait 500
expect files.card is delete
expect files.card.details is Delete 31 items?
expect files.card.rows is Delete (moves them to grimoire/trash)|Keep them
expect storage.exists.grimoire/photos/p30.png is 1
shot 02-asked
tap library files.card.cancel
wait 300
expect files.card is
expect files.selected is 31
expect storage.exists.grimoire/photos/p30.png is 1
tap library files.sel.delete
wait 500
tap library files.card.delete
waitfor files.batch is 0
wait 300
expect toast is Moved 31 items to grimoire/trash
expect files.selecting is 0
expect files.rows is 0
expect files.none is Nothing here to use.
expect storage.names.grimoire/photos is README.txt|link.png
shot 03-moved
tap library files.crumb.1
wait 300
tap library files.item.Trash
wait 300
waitfor files.rows is 33
quit

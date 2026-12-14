# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_select_tree.py
# Selecting sideways (2.4, issue #481): grimoire/photos in four screens of eight rows. The bar fits beside the count,
# rows are selected on the first and the last screen, swipes keep the selection, and Delete asks and moves the three
# ("Moved 3 items to grimoire/trash"). One item selected asks that item's own question (Delete "p05.png"?) and its
# toast is a card's ("Moved to grimoire/trash"). In the Trash place, its bar (four chips) fits too.
# rust-only
rotate 1
wait 400
tap library files-card
wait 300
tap library files.item.Photos
wait 300
expect files.pages is 4
tap library files.select
wait 300
expect files.marks is oooooooo
expect files.bar is 0 selected|Select all|[Delete]|Done
tap library files.row.2
wait 300
fpath 2000 1000 1000 1020 200
wait 300
fpath 2000 1000 1000 1000 200
wait 300
fpath 2000 1000 1000 1000 200
wait 300
expect files.page is 4
tap library files.item.p30.png
wait 300
tap library files.item.p29.png
wait 300
expect files.selected.names is p01.png|p29.png|p30.png
expect files.bar is 3 selected|Select all|Delete|Done
shot 01-last-screen
fpath 1000 1000 2000 1000 200
wait 300
fpath 1000 1000 2000 1000 200
wait 300
fpath 1000 1000 2000 1000 200
wait 300
expect files.page is 1
expect files.marks is oxoooooo
tap library files.sel.delete
wait 500
expect files.card is delete
expect files.card.details is Delete 3 items?
expect files.card.rows is Delete (moves them to grimoire/trash)|Keep them
shot 02-asked
tap library files.card.delete
waitfor files.batch is 0
wait 300
expect toast is Moved 3 items to grimoire/trash
expect files.rows is 28
expect storage.exists.grimoire/photos/p30.png is 0
# one item: its own question and toast
waitfor toast is
tap library files.select
wait 300
tap library files.item.p05.png
wait 300
tap library files.sel.delete
wait 500
expect files.card.details is Delete "p05.png"?
expect files.card.rows is Delete (moves it to grimoire/trash)|Keep it
tap library files.card.delete
waitfor files.batch is 0
wait 300
expect toast is Moved to grimoire/trash
expect files.rows is 27
# the Trash place's bar
tap library files.crumb.1
wait 300
tap library files.item.Trash
wait 300
expect files.rows is 6
waitfor files.sub.6 has 2 KB,
tap library files.select
wait 300
tap library files.sel.all
wait 300
expect files.bar is 6 selected|Select none|[Restore]|Delete for good|Done
shot 03-trash-bar
quit

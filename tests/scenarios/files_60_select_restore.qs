# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_trash_tree.py
# The Trash place with several entries selected (2.4, issue #481). The three items of grimoire/photos go to the trash
# together ("Moved 3 items to grimoire/trash"); in the Trash place every entry can be selected, and the bar has
# Restore and Delete for good. With the page of Alpha among them Restore is gray (a page is never restored); once it
# is let go, Restore puts the other four back at once, without a question, as a card's Restore does: one toast
# ("Restored 4 items."), the photos where they were, the notebook Beta in the Library again, the page left. Delete
# for good asks first, as Empty trash does ("Delete for good?", "1 entry (2 KB) will be deleted for good.", Delete for
# good, Cancel): Cancel deletes nothing and keeps the selection; its Delete for good asks Empty trash's job for that
# entry alone, whose end says what went ("Deleted 1 entry, freed 2 KB."), and the trash is empty.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Photos
wait 300
expect files.order is Other|Trip|beach.jpg
tap library files.select
wait 300
tap library files.sel.all
wait 300
tap library files.sel.delete
wait 500
expect files.card.details is Delete 3 items?
tap library files.card.delete
waitfor files.batch is 0
wait 300
expect toast is Moved 3 items to grimoire/trash
expect storage.names.grimoire/photos is README.txt
tap library files.crumb.1
wait 300
waitfor files.sub.Trash is grimoire/trash, 11 KB
tap library files.item.Trash
wait 300
expect files.rows is 5
waitfor files.row.5 is Alpha
waitfor files.sub.5 has 2 KB,
tap library files.select
wait 300
expect files.bar is 0 selected|Select all|[Restore]|[Delete for good]|Done
tap library files.sel.all
wait 300
expect files.selected is 5
expect files.marks is xxxxx
expect files.bar is 5 selected|Select none|[Restore]|Delete for good|Done
shot 01-all-with-the-page
tap library files.row.5
wait 300
expect files.selected is 4
expect files.marks is xxxxo
expect files.bar is 4 selected|Select all|Restore|Delete for good|Done
shot 02-restorable
tap library files.sel.restore
waitfor files.batch is 0
wait 300
expect toast is Restored 4 items.
expect files.selecting is 0
expect files.rows is 1
expect files.row.1 is Alpha
expect storage.names.grimoire/photos is Other|README.txt|Trip|beach.jpg
expect storage.size.grimoire/photos/beach.jpg is 3072
expect storage.exists.grimoire/notebooks/20261101-000000-0004 is 1
shot 03-restored
# Delete for good: asked first; Cancel deletes nothing
waitfor files.sub.1 has 2 KB,
tap library files.select
wait 300
tap library files.row.1
wait 300
expect files.bar is 1 selected|Select none|[Restore]|Delete for good|Done
tap library files.sel.purge
wait 500
expect files.card is purge
expect files.card.details is Delete for good?
expect files.card.text is 1 entry (2 KB) will be deleted for good.
expect files.card.rows is Delete for good|Cancel
shot 04-purge-asked
tap library files.card.cancel
wait 300
expect files.card is
expect files.selected is 1
expect storage.names.grimoire/trash is 20261101-000000-0001-p3-1789995000
tap library files.sel.purge
wait 500
tap library files.card.purge
wait 300
expect files.selecting is 0
waitfor toast has Deleted 1 entry, freed 2 KB.
waitfor files.ready is 1
waitfor files.none is The trash is empty.
expect storage.names.grimoire/trash is
shot 05-purged
tap library files.crumb.1
wait 300
waitfor files.sub.Trash is grimoire/trash
quit

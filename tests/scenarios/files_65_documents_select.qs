# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_documents_tree.py
# env: GRIMOIRE_FILES_ITEM_MS=300
# Selecting in the Kindle's documents folder (2.4, issue #484). There the Kindle's dictionaries and Downloads cannot be
# selected (a tap on one says what its card says: "Files does not delete a folder the Kindle uses."), and Select all
# takes the other four rows. In Shelf three books selected go to the trash together, each with its sidecar, counted
# as three ("Moved 3 items to grimoire/trash"); in the Trash place they are three entries, and Restore puts the three
# books and their sidecars back ("Restored 3 items."). Then all 32 books, each item made to take 300 ms as on a slow
# storage: the staying notice, the chips gray but Stop in Done's place, and Stop ends the batch at once, its toast
# saying how many of the 32 went.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.documents
wait 300
expect files.order is Books|dictionaries|Downloads|Shelf|Spare|Planner.pdf
tap library files.select
wait 300
tap library files.item.dictionaries
wait 300
expect toast is Files does not delete a folder the Kindle uses.
expect files.selected is 0
waitfor toast is
tap library files.item.Downloads
wait 300
expect toast is Files does not delete a folder the Kindle uses.
waitfor toast is
tap library files.sel.all
wait 300
expect files.selected is 4
expect files.bar is 4 selected|Select none|Delete|Done
shot 01-all-in-documents
tap library files.sel.done
wait 300
tap library files.item.Shelf
wait 300
expect files.rows is 32
tap library files.select
wait 300
tap library files.item.b01.pdf
wait 300
tap library files.item.b02.pdf
wait 300
tap library files.item.b03.pdf
wait 300
expect files.bar is 3 selected|Select all|Delete|Done
tap library files.sel.delete
wait 500
expect files.card.details is Delete 3 items?
tap library files.card.delete
waitfor files.batch is 0
wait 300
expect toast is Moved 3 items to grimoire/trash
expect files.rows is 29
expect storage.exists.documents/Shelf/b01.sdr is 0
expect storage.exists.documents/Shelf/b03.sdr is 0
expect storage.exists.documents/Shelf/b04.sdr is 1
shot 02-three-moved
tap library files.crumb.1
wait 300
tap library files.item.Trash
wait 300
waitfor files.rows is 3
tap library files.select
wait 300
tap library files.sel.all
wait 300
expect files.bar is 3 selected|Select none|Restore|Delete for good|Done
tap library files.sel.restore
waitfor files.batch is 0
wait 300
expect toast is Restored 3 items.
expect files.rows is 0
expect storage.names.documents/Shelf/b01.sdr is metadata.pdf.lua
expect storage.names.documents/Shelf/b03.sdr is metadata.pdf.lua
expect storage.names.grimoire/trash is
waitfor toast is
# all 32, and Stop
tap library files.crumb.1
wait 300
tap library files.item.documents
wait 300
tap library files.item.Shelf
wait 300
expect files.rows is 32
tap library files.select
wait 300
tap library files.sel.all
wait 300
expect files.bar is 32 selected|Select none|Delete|Done
tap library files.sel.delete
wait 500
expect files.card.details is Delete 32 items?
tap library files.card.delete
waitfor notice has Moving to the trash:
expect notice has of 32...
expect files.bar is 32 selected|[Select none]|[Delete]|Stop
shot 03-stop
tap library files.sel.stop
waitfor files.batch is 0
expect files.selecting is 0
expect toast has Moved
expect toast has of 32 items to grimoire/trash.
quit

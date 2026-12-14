# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_trash_tree.py
# A folder whose contents change after Files listed it is still the folder its card was opened for (issue #476): the
# card checks a folder by its identity (files_12_swap: another folder at its name is refused), and the move to the
# trash now does the same. With Trip's card open in grimoire/photos, a writer over USB (the runner's storage move) puts
# beach.jpg into Trip, which changes Trip's size and time; Trip's Delete asks, then moves it to the trash with what it
# holds now, where it said "File changed. Try again.". Its card offers Rename and Delete, and so says nothing of why
# it would not.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Photos
wait 300
expect files.order is Other|Trip|beach.jpg
tap library files.more.2
wait 300
expect files.card is folder
expect files.card.rows is Open|Import 1 picture as notebook|Set as home|Rename|Delete|Select|Cancel
expect files.card.why is
storage move grimoire/photos/beach.jpg grimoire/photos/Trip/beach.jpg
tap library files.card.trash
wait 500
expect files.card is delete
expect files.card.details is Delete "Trip"?
tap library files.card.delete
wait 300
expect toast is Moved to grimoire/trash
expect files.card is
expect storage.exists.grimoire/photos/Trip is 0
expect storage.names.grimoire/trash has files-
shot 01-moved
quit

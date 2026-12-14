# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_select_tree.py
# Files selects several items (2.4, issue #481). In grimoire/photos (the folder Trip and 30 pictures: three screens of
# twelve rows) the header's Select begins a selection with nothing selected: the bar in the path bar's place says
# "0 selected" with Select all, Delete (gray: nothing to delete) and Done, every row has a box where its "..." was,
# and the header has Back and no Select. A tap on a row selects it, again lets it go. A swipe turns the screens as
# before and the selection is kept: two rows on the first screen, one on the second, and the first screen as it was
# when swiped back. A hold is a tap while selecting (no card). Done ends it. A card's Select begins with its row, and
# Back ends the selection before it leaves the folder.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Photos
wait 300
expect files.place is grimoire/photos
expect files.rows is 31
expect files.pages is 3
expect files.selecting is 0
tap library files.select
wait 300
expect files.selecting is 1
expect files.selected is 0
expect files.bar is 0 selected|Select all|[Delete]|Done
expect files.marks is oooooooooooo
shot 01-selecting
tap library files.row.2
wait 300
tap library files.item.p03.png
wait 300
expect files.selected is 2
expect files.selected.names is p01.png|p03.png
expect files.marks is oxoxoooooooo
expect files.bar is 2 selected|Select all|Delete|Done
shot 02-two
# the next screen: the selection kept, one more
fpath 1500 1200 600 1220 200
wait 300
expect files.page is 2
expect files.selected is 2
expect files.marks is oooooooooooo
tap library files.item.p15.png
wait 300
expect files.selected is 3
expect files.selected.names is p01.png|p03.png|p15.png
shot 03-second-screen
fpath 600 1200 1500 1200 200
wait 300
expect files.page is 1
expect files.marks is oxoxoooooooo
# a tap again lets a row go
tap library files.item.p03.png
wait 300
expect files.selected.names is p01.png|p15.png
# a hold selects (no card), and the folder is selected, not entered
touch down library files.item.Trip
wait 900
expect files.card is
touch up library files.item.Trip
wait 300
expect files.card is
expect files.place is grimoire/photos
expect files.selected.names is Trip|p01.png|p15.png
# Done: the selection ends, the rows have their "..." again
tap library files.sel.done
wait 300
expect files.selecting is 0
expect files.marks is
expect files.bar is
# a card's Select begins with its row
tap library files.more.5
wait 300
expect files.card is picture
expect files.card.rows is Use as template|Rename|Delete|Select|Cancel
tap library files.card.select
wait 300
expect files.card is
expect files.selecting is 1
expect files.selected.names is p04.png
expect files.bar is 1 selected|Select all|Delete|Done
shot 04-card-select
# Back ends the selection, then (again) leaves the folder
tap library files.back
wait 300
expect files.selecting is 0
expect files.place is grimoire/photos
tap library files.back
wait 300
expect files.place is root
quit

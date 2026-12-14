# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/swipe_pages_tree.py --files
# rust-only
# One finger swiped sideways across Files' rows turns their page (2.4, issue #440), as its arrows do: left the next
# screen, right the previous one, nothing past either end (and nothing refreshed). A short or diagonal stroke turns
# nothing; a swipe along one row does not tap it, and a tap still opens a row. A row shows no pressed look at the
# touch (issue #469): nothing is refreshed until a tap opens it or a hold opens its card. documents/Many holds the
# folder Inner and 30 PDFs: three screens of twelve rows upright, four of eight sideways.
wait 300
tap library files-card
wait 300
tap library files.item.documents
wait 300
tap library files.item.Many
wait 300
expect files.place is documents/Many
expect files.rows is 31
expect files.pages is 3
expect files.page is 1
fpath 1500 1200 600 1220 200
wait 300
expect files.page is 2
expect files.card is
fpath 1500 1200 600 1200 200
wait 300
expect files.page is 3
shot 01-last-screen
# past the last screen, from under its last row: nothing turns, and nothing is refreshed
wait 3600
expect display.presents not -1
fpath 1500 2000 600 2000 200
wait 300
expect files.page is 3
expect display.presents is
# and from a row: it shows no pressed look at the touch (issue #469), so again nothing is refreshed
expect display.presents not -1
fpath 1500 1200 600 1200 200
wait 300
expect files.page is 3
expect display.presents is
fpath 600 1200 1500 1200 200
wait 300
expect files.page is 2
fpath 600 1200 1500 1200 200
wait 300
expect files.page is 1
fpath 600 1200 1500 1200 200
wait 300
expect files.page is 1
expect files.card is
# too short, diagonal: nothing turns
fpath 1000 1200 700 1200 150
wait 200
fpath 1380 900 900 1380 200
wait 300
expect files.page is 1
expect files.place is documents/Many
# a finger held still on the folder's row: nothing refreshed while it is down (issue #469), then its card, as before;
# the lift after the hold does nothing
expect display.presents not -1
touch down library files.item.Inner
wait 300
expect display.presents is
expect files.card is
wait 400
expect files.card is folder
touch up library files.item.Inner
wait 300
expect files.card is folder
tap library files.card.cancel
wait 300
expect files.card is
# a tap still opens a row, nothing refreshed at its touch: a PDF's card, and the folder
expect display.presents not -1
touch down library files.item.p03.pdf
wait 300
expect display.presents is
expect files.card is
touch up library files.item.p03.pdf
wait 300
expect files.card is pdf
tap library files.card.cancel
wait 300
expect files.card is
# sideways: four screens of eight
rotate 1
wait 400
expect files.pages is 4
expect files.page is 1
fpath 2000 1000 1000 1020 200
wait 300
expect files.page is 2
fpath 2000 1000 1000 1000 200
wait 300
fpath 2000 1000 1000 1000 200
wait 300
expect files.page is 4
shot 02-sideways-last
fpath 2000 1000 1000 1000 200
wait 300
expect files.page is 4
fpath 1000 1000 2000 1000 200
wait 300
expect files.page is 3
fpath 1000 1000 2000 1000 200
wait 300
fpath 1000 1000 2000 1000 200
wait 300
expect files.page is 1
expect files.card is
tap library files.item.Inner
wait 300
expect files.place is documents/Many/Inner

# settings: status_mode=1
# settings: mirror_pdf=0
# generate: tests/swipe_pages_tree.py --books 20
# rust-only
# One finger swiped sideways across the Library's cards turns their page (2.4, issue #440): left the next page, right
# the previous one, as the arrows turn it. Past the last page, and before the first, nothing happens and nothing is
# refreshed. A short, slow or diagonal stroke, the pen and two fingers turn nothing; a swipe that begins and ends on
# one card does not open it, and a tap still does. A cover shows no pressed look at the touch (issue #469): nothing is
# refreshed until a tap opens it or a hold opens its menu. Upright, two rows of four (three pages of the 20 cards);
# sideways, one row of five (four pages).
wait 300
expect library.items is 20
expect library.pages is 3
expect library.page is 1
expect library.ui_at.1500.1000 is card.4
fpath 1500 1000 600 1020 200
wait 300
expect library.page is 2
expect library.ui_at.1500.1000 is card.12
fpath 1500 1000 600 1000 200
wait 300
expect library.page is 3
shot 01-last-page
# past the last page, from its second row, where it has no card: nothing turns, and nothing is refreshed
wait 3600
expect library.ui_at.1500.1800 is
expect display.presents not -1
fpath 1500 1800 600 1800 200
wait 300
expect library.page is 3
expect display.presents is
# and from a card: its cover shows no pressed look at the touch (issue #469), so again nothing is refreshed
expect library.ui_at.1500.1000 is card.20
expect display.presents not -1
fpath 1500 1000 600 1000 200
wait 300
expect library.page is 3
expect display.presents is
# right, beginning and ending on one card: the previous page, the card not opened
expect library.ui_at.70.1000 is card.17
fpath 70 1000 440 1000 150
wait 300
expect library.page is 2
expect screen is library
fpath 600 1000 1500 1000 200
wait 300
expect library.page is 1
# before the first page, from between two cards: nothing turns, and nothing is refreshed
expect library.ui_at.477.1000 is
expect display.presents not -1
fpath 477 1000 1400 1000 200
wait 300
expect library.page is 1
expect display.presents is
# too short, too slow, diagonal, the pen, two fingers: nothing turns
fpath 1000 1000 700 1000 150
wait 200
fpath 1500 1000 600 1000 1200
wait 200
fpath 1380 900 900 1380 200
wait 200
pen line 1500 1000 600 1000 15 0.5 0.5
pen leave
wait 200
swipe 2 1000 1100 -700 0
wait 300
expect library.page is 1
expect screen is library
expect library.sheet is none
# a finger down on a cover: no pressed look and nothing refreshed while it is down (issue #469); held still, the
# card's menu, as before
expect library.ui_at.1500.1000 is card.4
expect display.presents not -1
touch down 1500 1000
wait 300
expect display.presents is
expect library.sheet is none
wait 400
expect library.sheet is more
touch up 1500 1000
wait 300
expect library.sheet is more
tap library done
wait 300
expect library.sheet is none
# a tap still opens a card: nothing is refreshed at its touch, the notebook at its lift
expect display.presents not -1
touch down library card.1
wait 300
expect display.presents is
expect screen is library
touch up library card.1
wait 300
expect screen is editor
pentap panel library
wait 400
expect screen is library
# sideways: one row of five, four pages
rotate 1
wait 400
expect library.pages is 4
expect library.page is 1
expect library.ui_at.2000.1000 is card.5
fpath 2000 1000 1000 1020 200
wait 300
expect library.page is 2
fpath 2000 1000 1000 1000 200
wait 300
fpath 2000 1000 1000 1000 200
wait 300
expect library.page is 4
shot 02-sideways-last
fpath 2000 1000 1000 1000 200
wait 300
expect library.page is 4
expect screen is library
fpath 1000 1000 2000 1000 200
wait 300
expect library.page is 3
fpath 1000 1000 2000 1000 200
wait 300
fpath 1000 1000 2000 1000 200
wait 300
expect library.page is 1
fpath 1000 1000 2000 1000 200
wait 300
expect library.page is 1
tap library card.2
wait 300
expect screen is editor

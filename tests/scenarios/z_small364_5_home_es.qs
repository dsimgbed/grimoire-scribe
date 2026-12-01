# rust-only
# generate: tests/home_fixture.py
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: GRIMOIRE_LANG=es
# env: GRIMOIRE_CHECK_FIT=1
# env: TZ=UTC
# The home on a 1404x1872 screen in Spanish (#364, #360's problem 12): upright the cards are two rows of four, as on the
# Scribe (the covers cut down to fit two; it showed one row and an empty band), so the ten cards take two pages;
# the cards end a gap above the foot rule, upright and sideways. A notebook card's line under its name, too long
# for the card with its page count, shows the date alone (it was cut; the run fails on a text cut short to fit).
clock 1795772460
wait 400
expect screen is library
expect library.items is 10
expect library.pages is 2
expect library.ui_at.194.1300 is card.5
expect library.ui_at.1210.1300 is card.8
expect library.ui_at.1296.1540 is card-menu.8
expect library.home.marks_in_hits is 0
expect display.dark.50.1604.1304.22 is 0
shot 01-home
tap library next
wait 300
expect library.page is 2
expect library.ui_at.194.900 is card.9
shot 02-home-page2
tap library prev
wait 300
rotate 1
wait 400
expect library.pages is 2
expect library.home.marks_in_hits is 0
shot 03-home-sideways
quit

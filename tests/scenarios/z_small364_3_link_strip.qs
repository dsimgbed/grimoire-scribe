# rust-only
# generate: tests/home_fixture.py
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: TZ=UTC
# The link-making strip on a 1404x1872 screen (#364, #360's problem 9): the toolbar comes down to the strip,
# upright and sideways, so the strip ends beside it rather than over its Library and Settings buttons: the
# strip's Cancel is at its new right end, and the toolbar's Library button, under the strip's old end, takes a
# finger while the strip is up. Moved to the left, the toolbar has the strip beside it on its right; the strip
# follows a toolbar folded while it is up.
clock 1795772460
wait 400
tap library notebook.book-notes
wait 600
expect screen is editor
action add-link
wait 300
expect editor.strip is new
expect editor.ui_at.1085.1787 is strip.cancel
expect editor.ui_at.1315.1787 is
shot 01-strip
tap panel library
wait 600
expect screen is library
tap library notebook.book-notes
wait 600
rotate 1
wait 500
action add-link
wait 300
expect editor.strip is new
shot 02-strip-sideways
expect editor.ui_at.1300.1319 is strip.cancel
tap panel library
wait 600
expect screen is library
quit

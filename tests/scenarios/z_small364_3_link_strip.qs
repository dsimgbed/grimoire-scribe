# rust-only
# generate: tests/home_fixture.py
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: TZ=UTC
# The link-making strip on a 1404x1872 screen (#364, #360's problem 9): the toolbar comes down to the strip,
# upright and sideways, so the strip ends beside it rather than over its Library and Settings buttons: the
# strip's Cancel is at its new right end, and the toolbar's Library button, under the strip's old end, takes a
# finger while the strip is up. Folded while the strip is up, the toolbar leaves the strip its whole width, and
# opened again takes it back; dragged to the left, it has the strip beside it on its right.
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
# (where the strip's Cancel lands sideways depends on the toolbar's shape: the check is that it stays off it)
expect editor.strip_clear is 1
shot 02-strip-sideways
tap panel library
wait 600
expect screen is library
rotate 0
wait 500
tap library notebook.book-notes
wait 600
action add-link
wait 300
expect editor.ui_at.1085.1787 is strip.cancel
tap panel collapse
wait 300
expect editor.strip is new
expect editor.ui_at.1239.1787 is strip.cancel
shot 03-strip-toolbar-folded
tap panel expand
wait 300
expect editor.ui_at.1085.1787 is strip.cancel
expect editor.ui_at.1239.1787 is
drag touch 1281 178 120 178 8
wait 400
expect editor.strip is new
expect editor.at.grip is 120 178
expect editor.ui_at.1239.1787 is strip.cancel
shot 04-strip-toolbar-left
tap panel library
wait 600
expect screen is library
quit

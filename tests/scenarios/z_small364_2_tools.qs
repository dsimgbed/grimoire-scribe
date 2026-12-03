# rust-only
# env: GRIMOIRE_SIM_SIZE=1404x1872
# env: TZ=UTC
# Gestures and Buttons > Tools on a 1404x1872 screen (#364, #360's problem 5): upright its 12 rows fit one page,
# as before; sideways they do not at 90 px (the 12th was cut at the screen's edge), so the group is paged as
# Settings' submenus are: ten rows and the arrows, then the last two. A row on the second page is tapped and
# learned there, and the page stays under the record card and after it; the page arrows stop a Buttons row
# learning. A group opened again starts at its first page.
clock 1795772460
wait 300
tap library settings
wait 200
tap library settings.cat.4
wait 150
tap library gestures
wait 300
tap library gestures.group.tools
wait 200
expect library.gestures_group is tools
expect library.ui_at.702.1786 is gestures.row.12
expect library.ui_at.1281.1786 is gestures.row.12
shot 01-gestures-tools
rotate 1
wait 300
expect library.ui_at.936.270 is gestures.row.1
expect library.ui_at.936.1170 is gestures.row.10
expect library.ui_at.1757.1323 is gestures.page.next
expect library.ui_at.115.1323 is
shot 02-gestures-tools-sideways
tap library gestures.page.next
wait 200
expect library.ui_at.936.270 is gestures.row.11
expect library.ui_at.936.370 is gestures.row.12
expect library.ui_at.936.470 is
expect library.ui_at.115.1323 is gestures.page.prev
expect library.ui_at.1757.1323 is
shot 03-gestures-tools-page2
tap library gestures.row.12
wait 300
expect library.gestures.learning is size-smaller
tap library record.cancel
wait 200
expect library.gestures.learning is 0
expect library.ui_at.936.370 is gestures.row.12
tap library gestures.page.prev
wait 200
expect library.ui_at.936.270 is gestures.row.1
tap library gestures.page.next
wait 200
tap library done
wait 200
tap library gestures.group.tools
wait 200
expect library.ui_at.936.270 is gestures.row.1
tap library done
wait 200
tap library settings.back
wait 200
tap library shortcuts
wait 200
tap library shortcuts.enable
wait 200
tap library buttons
wait 300
tap library buttons.group.tools
wait 200
expect library.buttons_group is tools
expect library.ui_at.936.1170 is buttons.row.10
expect library.ui_at.1757.1323 is buttons.page.next
tap library buttons.page.next
wait 200
expect library.ui_at.936.370 is buttons.row.12
tap library buttons.row.12
wait 200
expect library.learning is size-smaller
shot 04-buttons-tools-learning
tap library buttons.page.prev
wait 200
expect library.learning is
expect library.ui_at.936.270 is buttons.row.1
rotate 0
wait 300
expect library.ui_at.702.1786 is buttons.row.12
quit

# The Corner & edge gestures settings screen (fork: Edge gestures), an overlay of the app's: opened from the
# Library by its action and from the Gestures sheet, a slot picked through the groups to an action (live,
# no restart), Esc stepping back out, Reset asking first, and a failed save keeping the old map.
# rust-only
# settings: status_mode=1
# settings: mirror_pdf=0
# settings: gesture_new_page=0
clock 1700000000
wait 300
expect edgesheet.open is 0
action edge-gestures
wait 1100
expect edgesheet.open is 1
expect edgesheet.level is list
expect edgesheet.row.0 has Top-left tap
expect edgesheet.row.3 has Bottom-right tap
expect edgesheet.row.3 has Nothing
expect edgesheet.row.15 has Right edge, down
shot zz_edge_4_list
# a slot, then a group, then the action
tap library edgesheet.row.3
wait 1100
expect edgesheet.level is groups
shot zz_edge_4_groups
tap library edgesheet.group.2
wait 1100
expect edgesheet.level is rows
shot zz_edge_4_rows
tap library edgesheet.pick.next-page
wait 500
expect edgesheet.level is list
expect edgesheet.row.3 has Next page
shot zz_edge_4_set
tap library edgesheet.done
wait 500
expect edgesheet.open is 0
# the Library again: the screen under it was put back (no stale pixels), and the Gestures sheet opens it too
tap library settings
wait 100
tap library settings.cat.4
wait 100
tap library gestures
wait 300
expect library.sheet is gestures
shot zz_edge_4_gestures_sheet
tap library gestures.edge
wait 500
expect edgesheet.open is 1
expect edgesheet.row.3 has Next page
tap library edgesheet.done
wait 500
expect edgesheet.open is 0
expect library.sheet is gestures
tap library settings.close
wait 300
# a notebook of three pages: the binding works with no restart
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
pentap panel next
wait 100
pentap panel next
wait 100
pentap panel previous
wait 100
pentap panel previous
wait 100
expect editor.pages is 3
expect editor.page is 1
pen leave
wait 1100
expect edge.fired is 0
touch down 1830 2450
wait 60
touch up 1830 2450
wait 200
expect editor.page is 2
expect edge.fired is 1
# from a page it opens too, over the page; Esc closes it (picker, list, close)
action edge-gestures
wait 1100
expect edgesheet.open is 1
expect edgesheet.level is list
# quick settings pulled down over the card come up over it (the card is drawn under them, as their contacts come
# first), and closing them leaves the card as it was
touch down 930 40
touch move 930 140
wait 150
expect quick is 1
expect edgesheet.open is 1
touch up 930 140
wait 700
shot zz_edge_4_quick_over
tap panel quick.close
wait 700
expect quick is 0
expect edgesheet.open is 1
expect edgesheet.level is list
tap library edgesheet.row.0
wait 1100
expect edgesheet.level is groups
key 1 0
# (the next key waits until the card's new frame has been on the panel a while: longer, for a loaded machine)
wait 1800
expect edgesheet.level is list
key 1 0
wait 1100
expect edgesheet.open is 0
expect editor.page is 2
# a slot to Nothing, then back to a binding (the last pick is the slot's)
action edge-gestures
wait 1100
tap library edgesheet.row.3
wait 1100
tap library edgesheet.group.2
wait 1100
tap library edgesheet.pick.nothing
wait 500
expect edgesheet.row.3 has Nothing
tap library edgesheet.row.3
wait 1100
tap library edgesheet.group.2
wait 1100
tap library edgesheet.pick.last-page
wait 500
expect edgesheet.row.3 has Last page
# the save fails (a full storage): the old map is kept and the screen says so
storage full
tap library edgesheet.row.3
wait 1100
tap library edgesheet.group.2
wait 1100
tap library edgesheet.pick.first-page
wait 500
expect toast is Could not save corner and edge gestures.
expect edgesheet.level is list
expect edgesheet.row.3 has Last page
storage ok
wait 3300
# the toast has gone: only its place was repainted, and the card is whole under it (Done and the last row, no page lines)
expect toast is
expect edgesheet.level is list
shot zz_edge_4_after_toast
# Reset asks first, and No leaves the map alone
tap library edgesheet.reset
wait 1100
expect edgesheet.level is reset
shot zz_edge_4_reset
tap library edgesheet.reset.no
wait 500
expect edgesheet.level is list
expect edgesheet.row.3 has Last page
tap library edgesheet.reset
wait 1100
tap library edgesheet.reset.yes
wait 500
expect edgesheet.level is list
expect edgesheet.row.3 has Nothing
shot zz_edge_4_after_reset
tap library edgesheet.done
wait 500
expect edgesheet.open is 0
# nothing is bound now: a corner tap is the page's again
touch down 1830 2450
wait 60
touch up 1830 2450
wait 300
expect edge.fired is 1
expect editor.page is 2
# turned sideways the rows go two to a line and still fit
rotate 1
wait 800
action edge-gestures
wait 1100
expect edgesheet.open is 1
expect edgesheet.row.15 has Right edge, down
shot zz_edge_4_landscape
key 1 0
wait 1100
expect edgesheet.open is 0

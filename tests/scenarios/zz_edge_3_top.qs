# Top-edge swipes on the status bar (fork: Edge gestures), with the map in tests/fixtures/edge-gestures-top:
# a sideways swipe along the bar turns the page and opens no quick settings; a tap on the bar still hides
# and shows it and fires nothing; with the bar hidden the swipe still fires and a top-right corner tap just
# below the strip fires its own slot; a pull down still opens quick settings.
# copy: tests/fixtures/edge-gestures-top .
# settings: status_mode=1
# rust-only
# settings: mirror_pdf=0
# settings: gesture_new_page=0
clock 1700000000
wait 300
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
pentap panel next
wait 100
pen leave
wait 1100
expect editor.page is 2
expect status.visible is 1
expect quick is 0
expect edge.fired is 0
# a swipe along the bar, left to right: next page; no quick settings
drag touch 300 40 1000 45 8
wait 300
expect editor.page is 3
expect edge.last is top-right
expect edge.fired is 1
expect edge.following is 0
expect quick is 0
expect status.visible is 1
# and right to left: previous page
drag touch 1000 40 300 45 8
wait 300
expect editor.page is 2
expect edge.last is top-left
expect edge.fired is 2
expect quick is 0
expect status.visible is 1
# a tap on the bar hides it (as before), and fires no slot
touch down 930 40
wait 60
touch up 930 40
wait 300
expect status.visible is 0
expect edge.fired is 2
expect editor.page is 2
expect quick is 0
# with the bar hidden the swipe still fires
drag touch 300 40 1000 45 8
wait 300
expect editor.page is 3
expect edge.last is top-right
expect edge.fired is 3
expect quick is 0
drag touch 1000 40 300 45 8
wait 300
expect editor.page is 2
expect edge.last is top-left
expect edge.fired is 4
# a corner tap just below the strip is the corner's own slot (tap-top-right: last page)
touch down 1830 108
wait 60
touch up 1830 108
wait 300
expect editor.page is 3
expect edge.last is tap-top-right
expect edge.fired is 5
# a tap on the hidden strip brings the bar back, firing nothing
touch down 930 40
wait 60
touch up 930 40
wait 300
expect status.visible is 1
expect edge.fired is 5
# a pull down from the bar still opens quick settings, and nothing fires
touch down 930 40
touch move 930 140
wait 150
expect quick is 1
touch up 930 140
wait 100
expect edge.fired is 5
expect editor.page is 3
tap panel quick.close
wait 200
expect quick is 0
shot zz_edge_3_after

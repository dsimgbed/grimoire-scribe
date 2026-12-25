# Corner and edge gestures (fork: Edge gestures): a corner gives way to a link under the finger. A corner's tap on
# the link follows it (not the corner's last-page), a corner's hold on it opens its card (not the corner's Pages),
# and a hold elsewhere in the corner is still the corner's. The map in tests/fixtures/edge-gestures-link binds
# tap-top-left to last-page and hold-top-left to pages (the bottom corners are under the
# Link-to bar while a link is made).
# settings: status_mode=1
# rust-only
# settings: shortcuts_enabled=1
# settings: mirror_pdf=0
# settings: gesture_new_page=0
# copy: tests/fixtures/link-keys .
# copy: tests/fixtures/edge-gestures-link .
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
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
# a link on page 1, its lasso over most of the top-left corner
key 38 0
pen line 60 130 350 320 30 0.6 0.6
expect editor.ui_at.930.2370 is linkto.pages
tap 930 2370
expect editor.picking is new
tap 703 340
expect editor.links is 1 1
pen leave
wait 1100
shot link
# the corner's tap on the link follows it
touch down 110 170
wait 60
touch up 110 170
wait 200
expect editor.page is 2
expect edge.fired is 0
pentap panel previous
wait 100
expect editor.page is 1
pen leave
wait 1100
# a hold elsewhere in the corner is the corner's: the Pages view
touch down 20 92
wait 600
expect edge.last is hold-top-left
expect edge.fired is 1
expect editor.modal is pages
touch up 20 92
wait 150
action pages
wait 300
expect editor.modal is none
# the corner's hold on the link opens its card, and the corner's Pages does not
touch down 110 170
wait 800
expect editor.modal is card
expect edge.fired is 1
touch up 110 170
wait 150

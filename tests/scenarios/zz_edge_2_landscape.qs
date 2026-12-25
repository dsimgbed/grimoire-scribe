# The same corner tap in landscape: the corner is the screen's, as held (fork: Edge gestures).
# copy: tests/fixtures/edge-gestures .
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
pen leave
# the pen window: contact-level touch after the pen waits it out
wait 1100
rotate 1
wait 600
touch down 2450 1830
wait 60
touch up 2450 1830
wait 200
expect editor.page is 2
expect edge.last is tap-bottom-right
expect edge.fired is 1
shot zz_edge_2_landscape

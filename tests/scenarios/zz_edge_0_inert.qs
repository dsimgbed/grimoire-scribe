# No edge-gestures.ini: the same taps, strip swipes and holds do what they did before (fork: Edge gestures).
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
expect edge.fired is 0
touch down 1830 2450
wait 60
touch up 1830 2450
wait 200
expect editor.page is 1
drag touch 40 900 40 1500 8
wait 300
expect editor.page is 1
fpath 1400 1200 500 1220 250
wait 400
expect editor.page is 2
fpath 1770 1200 900 1200 250
wait 400
expect editor.page is 2
touch down 1830 130
wait 700
touch up 1830 130
wait 150
expect editor.modal is none
expect edge.fired is 0
expect edge.following is 0
expect edge.last is

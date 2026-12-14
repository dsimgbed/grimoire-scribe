# Landscape notebooks (#357). New notebook's Landscape makes a notebook whose pages are the screen turned, 2480x1860:
# held sideways its page rests at 100% filling the screen (a board for Live view), upright its width across the screen
# (0.75). The button is selected while on, a second tap turns it off, and the sheet opens with it off each time, so the
# next notebook is upright, 1860x2480, as before. Sideways the button is there too and does the same.
# rust-only
wait 300
expect size is 1860x2480
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
expect library.ui_has.new.landscape is 1
expect library.landscape is 0
shot 01-new-upright
# on, off, on again
tap library new.landscape
wait 100
expect library.landscape is 1
tap library new.landscape
wait 100
expect library.landscape is 0
tap library new.landscape
wait 100
expect library.landscape is 1
shot 02-new-landscape-on
tap library create
wait 400
expect screen is editor
expect editor.page_size is 2480x1860
expect editor.scale is 0.75
rotate 1
wait 400
expect size is 2480x1860
expect editor.page_size is 2480x1860
expect editor.zoom is 1.00
expect editor.zoomed is 0
shot 03-landscape-sideways
rotate 0
wait 400
# back to the Library: the next notebook is upright unless Landscape is tapped again
tap panel library
wait 400
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
expect library.landscape is 0
tap library create
wait 400
expect screen is editor
expect editor.page_size is 1860x2480
expect editor.scale is 1.00
# sideways the sheet has Landscape too
tap panel library
wait 400
rotate 1
wait 400
tap library add
tap library add.new-notebook
wait 200
expect library.sheet is new
expect library.ui_has.new.landscape is 1
expect library.landscape is 0
tap library new.landscape
wait 100
expect library.landscape is 1
shot 04-new-sideways-landscape-on
tap library create
wait 400
expect screen is editor
expect editor.page_size is 2480x1860
expect editor.zoom is 1.00

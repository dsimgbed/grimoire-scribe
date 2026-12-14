# settings: status_mode=1
# settings: mirror_pdf=0
# settings: current_tool=0
# settings: draw_tool=0
# settings: pencil.size_max_mm=0.3500
# settings: pencil.grain=0.9000
# rust-only
# Saved pens (2.4, #397). The tool picker's Saved pens row: Save pen names the pen in use on a keyboard (its tool's
# next free name offered, selected) and keeps it, with its pen feel and ink, as a cell of the row; a tap on a cell
# picks it (its pen feel written into its tool's own) and closes the picker; in Pin mode a tap pins it to the
# toolbar, under the pinned tools and sharing their three places. A pinned saved pen's button picks it, and shows it
# in use while its tool's settings still match. A hold on a cell shows its Rename, Delete and Done. z_saved_pens_2
# reads it all back.
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 510 460
tap 1564 2254
wait 400
expect screen is editor
expect editor.saved_pens is
expect editor.tool is pencil
# The picker with no saved pen: the row's header alone
pentap panel tool-picker
wait 200
expect editor.modal is tools
shot 01-picker-no-saved
# Save pen: the keyboard offers "Pencil 1", selected; typing replaces it
pentap editor picker.save
wait 200
expect editor.modal is saved-name
expect editor.keyboard is Name the saved pen
expect editor.text is Pencil 1
shot 02-naming
pentap editor savedpen.key.2
pentap editor savedpen.key.shift
pentap editor savedpen.key.h
expect editor.text is 2H
pentap editor savedpen.key.done
wait 200
expect editor.modal is tools
expect editor.saved_pens is 1:2H
expect editor.saved_in_use is 1:2H
expect toast is Hold a saved pen to rename or delete it.
expect settings.saved_pen.1.tool is pencil
expect settings.saved_pen.1.size_max_mm is 0.3500
expect settings.saved_pen.1.grain is 0.9000
expect settings.saved_pen.1.white is 0
shot 03-one-saved
# The marker in white ink, saved under the name offered
pentap editor picker.tool:marker
wait 200
expect editor.modal is none
expect editor.saved_in_use is
pentap panel tool-picker
wait 200
pentap editor picker.ink.1
wait 200
expect settings.white is 1
pentap editor picker.save
wait 200
expect editor.text is Marker 1
pentap editor savedpen.key.done
wait 200
expect editor.saved_pens is 1:2H|2:Marker 1
expect editor.saved_in_use is 2:Marker 1
expect settings.saved_pen.2.white is 1
expect settings.saved_pen.2.tool is marker
# Cancel keeps nothing
pentap editor picker.save
wait 200
pentap editor savedpen.key.cancel
wait 200
expect editor.modal is tools
expect editor.saved_pens is 1:2H|2:Marker 1
shot 04-two-saved
# A tap on 2H picks it: the pencil's own pen feel is 2H's, black ink
pentap editor picker.saved:1
wait 200
expect editor.modal is none
expect editor.tool is pencil
expect settings.white is 0
expect settings.pencil.size_max_mm is 0.3500
expect editor.saved_in_use is 1:2H
# Pin mode: 2H pinned under the tool button
pentap panel tool-picker
wait 200
pentap editor picker.pin-mode
wait 200
pentap editor picker.saved:1
wait 200
expect editor.saved_pins is 1:2H
expect settings.panel_saved_pens is 1
expect editor.pins is
expect editor.panel_rect is 1704 220 128 1842
shot 05-pin-mode
pentap editor picker.pin-mode
wait 200
pentap 300 1800
wait 200
expect editor.modal is none
expect editor.panel_at.1768.466 is saved:1
shot 06-pinned
# The marker from the tool button (the 2H's pin shows the pencil in use until then), then 2H's pin: the pencil
pentap panel tool-picker
wait 200
pentap editor picker.tool:marker
wait 200
expect editor.tool is marker
pentap panel saved:1
wait 100
expect editor.tool is pencil
expect editor.saved_in_use is 1:2H
expect editor.draw_tool is marker
pen line 300 700 1300 700 60 0.7 0.7
wait 300
expect editor.strokes is 1
# A larger size (the next grade, 2B, since #393): 2H is no longer the pen in use (its pin is not lit); its pin brings
# it back
action size-larger
wait 200
expect settings.pencil.size_max_mm is 0.4500
expect editor.saved_in_use is
shot 07-pencil-tuned-away
pentap panel saved:1
wait 100
expect settings.pencil.size_max_mm is 0.3500
expect editor.saved_in_use is 1:2H
# The eraser and back: to the pencil, 2H's tool, which 2H's pin shows
pentap panel eraser
wait 100
pentap panel eraser
wait 100
expect editor.tool is pencil
expect editor.saved_in_use is 1:2H
# With 2H's pin in use, the tool button's first tap picks its marker (as with a pinned tool in use); the next
# opens the picker
pentap panel tool-picker
wait 200
expect editor.modal is none
expect editor.tool is marker
expect editor.saved_in_use is
pentap panel tool-picker
wait 200
expect editor.modal is tools
# A hold on the marker's cell: its Rename, Delete and Done; the lift picks nothing
expect editor.at.picker.saved:2 is 992 1239
touch down 992 1239
wait 700
expect editor.saved_focus is 2:Marker 1
touch up 992 1239
wait 200
expect editor.modal is tools
expect editor.saved_focus is 2:Marker 1
expect editor.tool is marker
expect settings.white is 0
shot 08-held
# Another cell's tap lets the hold go and picks nothing
pentap editor picker.saved:1
wait 200
expect editor.modal is tools
expect editor.saved_focus is
expect editor.tool is marker
# Rename: the name there to edit; Gray
touch down 992 1239
wait 700
touch up 992 1239
wait 200
pentap editor picker.saved.rename
wait 200
expect editor.modal is saved-name
expect editor.keyboard is Rename the saved pen
expect editor.text is Marker 1
pentap editor savedpen.key.del
pentap editor savedpen.key.del
pentap editor savedpen.key.del
pentap editor savedpen.key.del
pentap editor savedpen.key.del
pentap editor savedpen.key.del
pentap editor savedpen.key.del
pentap editor savedpen.key.del
pentap editor savedpen.key.shift
pentap editor savedpen.key.g
pentap editor savedpen.key.r
pentap editor savedpen.key.a
pentap editor savedpen.key.y
expect editor.text is Gray
pentap editor savedpen.key.done
wait 200
expect editor.modal is tools
expect editor.saved_pens is 1:2H|2:Gray
expect editor.saved_focus is
expect settings.saved_pen.2.name is Gray
# A third (the black marker in use, its name free again), no tip this time; then held and deleted
pentap editor picker.save
wait 200
expect editor.text is Marker 1
pentap editor savedpen.key.done
wait 200
expect toast is
expect editor.saved_pens is 1:2H|2:Gray|3:Marker 1
expect editor.saved_in_use is 3:Marker 1
expect editor.at.picker.saved:3 is 1260 1239
touch down 1260 1239
wait 700
touch up 1260 1239
wait 200
expect editor.saved_focus is 3:Marker 1
pentap editor picker.saved.delete
wait 200
expect editor.modal is tools
expect editor.saved_pens is 1:2H|2:Gray
expect editor.saved_focus is
expect settings.saved_pen.3.tool is
shot 09-deleted
# Held, then Done: nothing changes
touch down 992 1239
wait 700
touch up 992 1239
wait 200
pentap editor picker.saved.done
wait 200
expect editor.saved_focus is
expect editor.saved_pens is 1:2H|2:Gray
# Gray picked: the marker in white, as saved
pentap editor picker.saved:2
wait 200
expect editor.modal is none
expect editor.tool is marker
expect settings.white is 1
expect editor.saved_in_use is 2:Gray
expect editor.white_mark is 1

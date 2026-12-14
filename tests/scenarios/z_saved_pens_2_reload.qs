# settings: status_mode=1
# rust-only
# root: z_saved_pens_1_save
# Saved pens (2.4, #397) read back from settings.ini: the two z_saved_pens_1_save kept, with their numbers, names,
# tools, ink and pen feel, and 2H's pin on the toolbar. Gray (the marker in use, white) is the pen in use again;
# 2H's pin picks the pencil as saved; the toolbar's place it takes is one of the three a tool would.
wait 300
expect settings.saved_pen.1.name is 2H
expect settings.saved_pen.1.tool is pencil
expect settings.saved_pen.1.size_max_mm is 0.3500
expect settings.saved_pen.1.grain is 0.9000
expect settings.saved_pen.2.name is Gray
expect settings.saved_pen.2.tool is marker
expect settings.saved_pen.2.white is 1
expect settings.saved_pen.3.name is
expect settings.panel_saved_pens is 1
tap library card.1
wait 400
expect screen is editor
expect editor.saved_pens is 1:2H|2:Gray
expect editor.saved_pins is 1:2H
expect editor.saved_in_use is 2:Gray
expect editor.tool is marker
expect editor.panel_at.1768.466 is saved:1
shot 01-reopened
pentap panel saved:1
wait 100
expect editor.tool is pencil
expect settings.white is 0
expect settings.pencil.size_max_mm is 0.3500
expect editor.saved_in_use is 1:2H
# Two tools pinned beside it fill the toolbar: a third is refused with the toast
pentap panel tool-picker
wait 200
pentap panel tool-picker
wait 200
expect editor.modal is tools
pentap editor picker.pin-mode
wait 200
pentap editor picker.tool:highlighter
wait 100
pentap editor picker.tool:ballpoint
wait 100
expect editor.pins is highlighter,ballpoint
pentap editor picker.saved:2
wait 100
expect toast is Toolbar full (3 pens). Unpin one first.
expect editor.saved_pins is 1:2H
shot 02-toolbar-full
# 2H unpinned: Gray takes its place
pentap editor picker.saved:1
wait 100
pentap editor picker.saved:2
wait 100
expect editor.saved_pins is 2:Gray
expect settings.panel_saved_pens is 2
expect settings.panel_tools is highlighter,ballpoint
# Gray unpinned while it is the pen in use: its marker goes to the tool button, so a button still shows it
pentap editor picker.pin-mode
wait 200
pentap editor picker.tool:calligraphy
wait 200
expect editor.draw_tool is calligraphy
pentap panel saved:2
wait 100
expect editor.tool is marker
expect editor.draw_tool is calligraphy
expect editor.saved_in_use is 2:Gray
action tool-picker
wait 200
expect editor.modal is tools
pentap editor picker.pin-mode
wait 200
pentap editor picker.saved:2
wait 100
expect editor.saved_pins is
expect settings.panel_saved_pens is
expect editor.draw_tool is marker
expect editor.tool is marker

# rust-only
# root: z_bar_0_make
# settings: status_mode=1
# The toolbar goes wherever it is dragged, up to the screen's very edges: its top at y 0 (no 12 px
# band above it) and its foot on the bottom edge, upright and sideways, where its buttons still take
# their taps (at the top with the status bar hidden: while it is shown its band covers the toolbar's
# top, #337). A drag the pen's coming near cancels leaves it where it was last drawn.
wait 300
tap library card.1
wait 300
expect editor.panel_rect is 1704 220 128 1734
drag touch 1737 260 1737 0 5
wait 300
expect editor.panel_rect is 1704 0 128 1734
expect editor.layers is ok
expect editor.panel_at.1737.30 is grip
expect editor.panel_at.1768.138 is tool-picker
action display
wait 300
expect editor.modal is display
tap panel display.done
wait 300
expect editor.modal is none
# The status bar is drawn over the page (#337), so it covers the toolbar's top at y 0, and a contact there is the
# bar's: a tap hides the bar, and the grip under it takes the drag.
tap 1737 40
wait 300
expect status.visible is 0
expect editor.panel_rect is 1704 0 128 1734
# The foot on the bottom edge (2480 less the panel's 1734).
drag touch 1737 40 1737 2470 5
wait 300
expect editor.panel_rect is 1704 746 128 1734
expect editor.layers is ok
# Sideways it keeps to the edges too: dragged up, its top at y 0.
rotate 1
wait 300
expect editor.panel_rect is 1962 126 128 1734
drag touch 1995 140 1995 0 5
wait 300
expect editor.panel_rect is 1962 0 128 1734
expect editor.layers is ok
rotate 0
wait 300
expect editor.panel_rect is 1732 0 128 1734
# A drag the pen's coming near cancels (the off-screen cancel) stays where it was last drawn, never
# thrown into the corner.
pen leave
wait 1100
finger 1 down 1765 40
frame 100
finger 1 move 1765 240
frame 100
finger 1 move 1765 440
frame 100
pen hover 300 300
wait 300
expect editor.panel_rect is 1732 400 128 1734
finger 1 up 1765 440
frame
pen leave

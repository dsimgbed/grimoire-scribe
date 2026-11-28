# rust-only
# root: z_bar_0_make
# settings: status_mode=1
# The toolbar goes wherever it is dragged, up to the screen's very edges: its top at y 0 (no 12 px
# band above it) and its foot on the bottom edge, upright and sideways, where its buttons still take
# their taps (at the top too: the toolbar stands above the status bar's band, #337). A drag the pen's
# coming near cancels leaves it where it was last drawn.
wait 300
tap library card.1
wait 300
expect editor.panel_rect is 1704 220 128 1734
drag touch 1737 260 1737 0 5
wait 300
expect editor.panel_rect is 1704 0 128 1734
expect editor.layers is ok
expect editor.panel_at.1737.30 is grip
# (its head in the bar's rows is the toolbar's, its grip and collapse button dark on the panel, not the band's gray)
waitfor display.stale.0.0.1860.2480 is 0
expect display.dark.1704.0.128.72 not 0
expect editor.panel_at.1768.138 is tool-picker
action display
wait 300
expect editor.modal is display
tap panel display.done
wait 300
expect editor.modal is none
# The status bar is drawn over the page (#337), and the toolbar stands above it (the owner: "the toolbar must be
# above the sideways statusbar"): at y 0 it is drawn whole over the bar's rows, and its buttons there take a finger
# and the pen, the bar left shown; its grip there takes the drag.
expect status.visible is 1
tap panel collapse
wait 300
expect editor.panel is collapsed
expect status.visible is 1
tap panel expand
wait 300
expect editor.panel is expanded
pentap panel collapse
wait 300
expect editor.panel is collapsed
expect editor.strokes is 0
tap panel expand
wait 300
expect editor.panel is expanded
expect status.visible is 1
expect editor.panel_rect is 1704 0 128 1734
# Dragged along the top, the toolbar's head shows on the panel at every step: what the band's cut leaves out of each
# drag frame's fast refresh, the toolbar's head, goes out on its own (#337).
pen leave
wait 1100
waitfor display.stale.0.0.1860.2480 is 0
finger 1 down 1737 30
frame 100
finger 1 move 1637 30
frame 100
expect editor.panel_rect is 1604 0 128 1734
expect display.stale.1604.0.128.72 is 0
finger 1 move 1537 30
frame 100
expect editor.panel_rect is 1504 0 128 1734
expect display.stale.1504.0.128.72 is 0
finger 1 up 1537 30
frame
wait 300
expect editor.panel_rect is 1504 0 128 1734
waitfor display.stale.0.0.1860.2480 is 0
drag touch 1537 30 1737 30 5
wait 300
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

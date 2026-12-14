# settings: status_mode=1
# Gray ink at Dots (2.4, #418), the default on a data root whose settings.ini has no gray_ink line: a pencil word on
# blank paper. Its live frames put only black dots on the panel, the page's own (each pixel black once its gray would
# reach the dither's threshold there, the rest paper), so right after them the panel already shows the page as it
# will settle (display.stale 0 over the word, read while the pen is still down), and the pause after writing sends
# nothing (no refresh at all: editor.settles_quiet counts it). A charcoal line, a highlight, a Shader wash and a marker
# line with a pause in it the same (every stroke Ink edges does not draw Solid is in dots but ink feel's, the wet Ink
# pen's and the Spray's: the owner's ruling of 2026-12-07; the marker's real ink, its pool too). The page is the
# strokes drawn afresh.
# (A first stroke before them makes Undo available, which the panel shows with a refresh of its own.)
# rust-only
wait 3600
clock 1700000000
expect settings.gray_ink is dots
expect gray_ink is dots
tap library add
tap library add.new-notebook
wait 100
tap library paper.4
wait 100
tap 1564 2254
wait 400
expect screen is editor
expect editor.paper is 4
pentap panel tool-picker
pentap 872 395
expect editor.tool is pencil
pen line 300 400 700 420 20 0.6 0.6 40 30
pen leave
wait 2000
expect editor.strokes is 1
expect editor.settles_quiet is 1
expect editor.settles_sent is 0
expect display.stale.200.300.1200.300 is 0
# The word: its samples in batches, each a live frame
pen down 300 900 0.3 40 30
pen move 340 860 0.4 40 30
pen move 380 840 0.5 40 30
pen move 420 860 0.6 40 30
wait 30
pen move 440 920 0.7 40 30
pen move 470 980 0.8 40 30
pen move 520 960 0.8 40 30
wait 30
pen move 560 900 0.7 40 30
pen move 600 860 0.6 40 30
pen move 660 880 0.6 40 30
wait 30
pen move 700 940 0.7 40 30
pen move 760 960 0.9 40 30
pen move 820 900 0.9 40 30
expect display.last_fast is ink
expect display.stale.200.700.1200.500 is 0
shot 01-live-dots
pen up 830 890
pen leave
wait 2000
expect editor.strokes is 2
expect editor.settles_quiet is 2
expect editor.settles_sent is 0
expect display.stale.200.300.1200.1200 is 0
expect editor.live_matches_render is 1
shot 02-settled-dots
# A charcoal line under the word
pentap panel tool-picker
pentap 1504 395
expect editor.tool is charcoal
pen line 300 1300 1200 1320 30 0.7 0.7 40 30
pen leave
wait 2000
expect editor.strokes is 3
expect editor.settles_quiet is 3
expect editor.settles_sent is 0
expect display.stale.200.300.1200.1200 is 0
expect editor.live_matches_render is 1
# A highlight across the word and a Shader wash below it: in dots too (every stroke but ink feel's), nothing sent
pentap panel tool-picker
pentap 1504 727
expect editor.tool is highlighter
pen line 280 900 900 900 30 0.8 0.8
pen leave
wait 2000
expect editor.strokes is 4
expect editor.settles_quiet is 4
expect editor.settles_sent is 0
# (the Shader is the Highlighter's tip, 2.4, #400: picked on the Highlighter's card, its button held; its chip 2, its
# default size, closes the card)
expect editor.at.tool-picker is 1768 358
touch down 1768 358
wait 700
touch up 1768 358
wait 200
expect editor.quicksize is highlighter
tap panel quicksize.shader
wait 200
expect editor.quicksize is shader
expect editor.quicksize.current is 2
tap panel quicksize.2
wait 200
expect editor.quicksize is 0
expect editor.tool is shader
pen line 300 1600 1300 1600 40 0.6 0.6
pen leave
wait 2000
expect editor.strokes is 5
expect editor.settles_quiet is 5
expect editor.settles_sent is 0
expect display.inked.400.1590.800.20 not 0
expect display.stale.200.300.1300.1400 is 0
expect editor.live_matches_render is 1
shot 03-highlight-and-shade
# A marker line (its real ink, the marker's current tip) that stops a moment and pools: dots too, nothing sent
pentap panel tool-picker
pentap 1504 561
expect editor.tool is marker
pen down 300 1900 0.6 40 30
pen move 500 1900 0.6 40 30
pen move 700 1900 0.6 40 30
wait 300
pen move 700 1900 0.6 40 30
wait 300
pen move 701 1900 0.6 40 30
pen move 900 1900 0.6 40 30
pen move 1200 1900 0.6 40 30
pen up 1200 1900
pen leave
wait 2000
expect editor.strokes is 6
expect editor.settles_quiet is 6
expect editor.settles_sent is 0
expect display.inked.300.1880.900.40 not 0
expect display.stale.200.300.1300.1700 is 0
expect editor.live_matches_render is 1
shot 04-marker
quit

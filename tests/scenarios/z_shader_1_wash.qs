# settings: status_mode=1
# settings: ink_edges=solid
# settings: highlighter_tip=shader
# settings: gray_ink=smooth
# (Gray ink at Smooth, 2.4, #418: the wash in grays; at Dots it is dots, tests/scenarios/z_gray_ink_1_dots_settle.qs)
# The Shader (2.4, #400), the Highlighter's tip (set here in settings.ini, so the picker's Highlighter picks it; the
# Highlighter's card picks it in z_shader_2_tip): a pass lays a light gray wash on blank
# paper, every pixel of its middle showing ink (display.inked) and none darker than mid-gray (display.dark), with Ink
# edges at Solid (it is never Solid), and its pause settles it in grays. A pass across it builds the tone up where the
# two cross, darker there than either alone. A pass over a solid ballpoint line leaves every black pixel of it black and
# adds none (display.dark over the line, the same before and after). The page is the strokes drawn afresh. Saved and
# opened again, the newest stroke is still the Shader's (tip 0 in memory, the highlighter's variant 3 in the page file,
# docs/FORMAT.md) and the page shows as it was left. White ink with the Shader is the highlighter's white.
# rust-only
wait 3600
clock 1700000000
tap library add
tap library add.new-notebook
wait 100
tap library paper.4
wait 100
tap 1564 2254
wait 400
expect screen is editor
pentap panel tool-picker
wait 100
expect editor.modal is tools
pentap panel picker.tool:highlighter
expect editor.tool is shader
expect editor.modal is none
# One pass: light gray, never Solid
pen line 300 700 1300 700 40 0.6 0.6
pen leave
wait 2000
expect editor.strokes is 1
expect editor.stroke_look is shader
expect editor.stroke_tip is 0
expect display.stale.200.600.1300.200 is 0
expect display.inked.400.690.800.20 is 16000
expect display.dark.200.600.1300.200 is 0
shot 01-one-pass
# A pass across it: darker where they cross, each alone as light as before
pen line 800 450 800 950 40 0.6 0.6
pen leave
wait 2000
expect editor.strokes is 2
expect display.dark.780.690.40.20 not 0
expect display.dark.400.690.300.20 is 0
expect display.dark.790.480.20.150 is 0
expect display.inked.790.480.20.150 is 3000
shot 02-two-passes
# A pass over a solid ballpoint line: the line as black as it was, and no more
pentap panel tool-picker
pentap 872 561
expect editor.tool is ballpoint
pen line 300 1200 1300 1220 40 0.6 0.6
pen leave
wait 2000
expect display.dark.250.1160.1100.100 is 5224
pentap panel tool-picker
wait 100
pentap panel picker.tool:highlighter
expect editor.tool is shader
pen line 280 1210 1320 1210 40 0.8 0.8
pen leave
wait 2000
expect editor.strokes is 4
expect display.dark.250.1160.1100.100 is 5224
expect display.inked.400.1196.800.28 is 22400
expect editor.live_matches_render is 1
shot 03-over-a-line
# Saved and opened again: still the Shader's, the page as it was left
pentap panel library
wait 600
expect screen is library
tap library card.1
wait 700
expect screen is editor
expect editor.strokes is 4
expect editor.stroke_look is shader
expect editor.stroke_tip is 0
expect editor.live_matches_render is 1
expect display.dark.250.1160.1100.100 is 5224
expect display.dark.400.690.300.20 is 0
expect display.inked.400.690.800.20 is 16000
expect display.dark.780.690.40.20 not 0
shot 04-reopened
# White ink with the Shader, across the first pass: the highlighter's white
action white
wait 100
expect editor.tool is shader
pen line 300 700 1300 700 40 0.6 0.6
pen leave
wait 400
expect editor.strokes is 5
expect editor.stroke_look is white highlighter
quit

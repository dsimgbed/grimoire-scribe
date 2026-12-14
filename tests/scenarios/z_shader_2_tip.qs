# settings: status_mode=1
# settings: shortcuts_enabled=1
# settings: current_tool=0
# settings: draw_tool=0
# rust-only
# The Shader is the Highlighter's tip (2.4, #400). The tool picker is three rows of three, nine pens, the Highlighter
# the last. Its card (its button held) has a second row of its two tips, its own edge and the Shader, each a stroke of
# its own tool over its name. The Shader picked there is the pen in use and the Highlighter's tip (settings.ini
# highlighter_tip=shader), the card then the Shader's own (its five sizes, 2.8 to 11 mm) and the tool button the
# Shader's; a size picked is the Shader's alone, the highlighter's stays. Its stroke is the Shader's. After another
# pen, the picker's Highlighter picks the Shader again (drawn selected while it is in use), and so does key 9; next
# and previous tool step through it in the Highlighter's place; Pen feel from the toolbar shows the Shader's values on
# the Highlighter's tab, as key 9 there does. The edge picked on the card again: the Highlighter's own, its stroke the
# highlighter's vertical edge.
wait 3600
tap library add
tap library add.new-notebook
wait 200
tap library paper.1
tap 1564 2254
wait 400
expect screen is editor
expect editor.tool is pencil
expect settings.highlighter_tip is edge
# The picker: nine pens, three rows (768 px to the inks, as before the Shader; 998 with the Symmetry row and the Saved
# pens header)
pentap panel tool-picker
wait 200
expect editor.modal is tools
expect editor.tools_rect is 568 220 1116 998
shot 01-picker
pentap panel picker.tool:highlighter
wait 200
expect editor.tool is highlighter
expect editor.tool_button is highlighter
expect editor.modal is none
# Its button held: the card, its sizes and its two tips, the edge in use
expect editor.at.tool-picker is 1768 358
touch down 1768 358
wait 700
touch up 1768 358
wait 200
expect editor.quicksize is highlighter
expect editor.quicksize.tip is edge
expect editor.quicksize.chip.4 is 8 mm
expect editor.quicksize.rect is 782 308 912 476
shot 02-highlighter-card
# The Shader: the Highlighter's tip, the pen in use; the card the Shader's own, still up
tap panel quicksize.shader
wait 200
expect settings.highlighter_tip is shader
expect editor.quicksize is shader
expect editor.quicksize.tip is shader
expect editor.quicksize.chip.0 is 2.8 mm
expect editor.quicksize.chip.4 is 11 mm
expect editor.quicksize.current is 2
expect editor.quicksize.rect is 782 308 912 476
expect editor.tool is shader
expect editor.tool_button is shader
shot 03-shader-tip
# A size: the Shader's own, the highlighter's as it was
tap panel quicksize.3
wait 200
expect editor.quicksize is 0
expect settings.shader.size_max_mm is 8.0000
expect settings.highlighter.size_max_mm is 5.6000
pen line 300 700 1300 760 60 0.6 0.6
pen leave
wait 2000
expect editor.strokes is 1
expect editor.stroke_look is shader
expect editor.stroke_tip is 0
# Another pen, then the picker's Highlighter: the Shader again, selected as the Highlighter while in use
pentap panel tool-picker
wait 200
pentap panel picker.tool:pencil
wait 200
expect editor.tool is pencil
pentap panel tool-picker
wait 200
pentap panel picker.tool:highlighter
wait 200
expect editor.tool is shader
expect editor.tool_button is shader
pentap panel tool-picker
wait 200
shot 04-picker-shader-in-use
pentap 300 1800
wait 200
expect editor.modal is none
# Key 1 the pencil, key 9 the Highlighter: the Shader
key 2 0
wait 100
expect editor.tool is pencil
key 10 0
wait 100
expect editor.tool is shader
# Next and previous tool (one pen on the panel: the picker's nine): on to the pencil, back past it to the calligraphy
# pen, and on to the Shader again
action next-tool
wait 100
expect editor.tool is pencil
action previous-tool
wait 100
expect editor.tool is shader
action previous-tool
wait 100
expect editor.tool is calligraphy
action next-tool
wait 100
expect editor.tool is shader
# Pen feel from the toolbar: the Highlighter's tab with the Shader's values; key 1 the pencil's, key 9 the Shader's
pentap panel pen-feel
wait 300
expect screen is penset
expect penset.tab is shader
expect penset.param.size_max_mm is 8.0000
shot 05-penfeel-shader
key 2 0
wait 200
expect penset.tab is pencil
key 10 0
wait 200
expect penset.tab is shader
expect penset.param.size_max_mm is 8.0000
key 1 0
wait 300
expect screen is editor
# The edge again on the card: the Highlighter's own, its sizes, its stroke the vertical edge
touch down 1768 358
wait 700
touch up 1768 358
wait 200
expect editor.quicksize is shader
tap panel quicksize.edge
wait 200
expect settings.highlighter_tip is edge
expect editor.quicksize is highlighter
expect editor.quicksize.tip is edge
expect editor.quicksize.current is 3
expect editor.tool is highlighter
expect editor.tool_button is highlighter
tap panel quicksize.3
wait 200
expect editor.quicksize is 0
pen line 300 1200 1300 1260 60 0.6 0.6
pen leave
wait 2000
expect editor.strokes is 2
expect editor.stroke_look is highlighter
expect editor.stroke_tip is 1
quit

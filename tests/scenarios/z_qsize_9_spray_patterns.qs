# settings: status_mode=1
# settings: panel_tools=spray
# settings: current_tool=11
# settings: draw_tool=11
# rust-only
# The Spray's card (#389): its second row has the five patterns, Mist (the default) in use; Blots picked sets the
# pattern for new Spray strokes (settings.ini spray_pattern=blots) and the card stays up; a size chip then closes it,
# and the next stroke is a Blots stroke.
wait 3600
tap library add
tap library add.new-notebook
wait 200
tap library paper.1
tap 1564 2254
wait 400
expect screen is editor
touch down 1768 466
wait 700
touch up 1768 466
wait 200
expect editor.quicksize is spray
expect editor.quicksize.pattern is mist
shot 01-spray-card
tap panel quicksize.blots
wait 200
expect settings.spray_pattern is blots
expect editor.quicksize is spray
expect editor.quicksize.pattern is blots
shot 02-blots-picked
tap panel quicksize.2
wait 200
expect editor.quicksize is 0
pen line 300 700 1300 760 60 0.6 0.6
wait 400
pen leave
expect editor.stroke_tip is 0
wait 2500
shot 03-blots-stroke

# settings: status_mode=1
# settings: files_card=1
# storage: 1
# Text notes (#405): Files' New text note makes an empty .md in grimoire/notes and opens it; a paired keyboard
# types into it (Settings > Shortcuts off: the note reads the keyboard while it is open, and gives the setting back
# as it leaves); Back saves it and comes to Files in Notes, where it is listed; a tap opens it again, as saved.
# rust-only
wait 300
tap library files-card
wait 300
expect files.mode is place
expect files.item.Notes is
tap library files.newtext
wait 300
expect screen is text
expect textnote.open is 1
expect textnote.readonly is 0
expect textnote.keys is 1
expect textnote.text is
expect storage.exists.grimoire/notes is 1
key 35 2
keyup 35 2
key 18 0
keyup 18 0
key 38 0
keyup 38 0
key 38 0
keyup 38 0
key 24 0
keyup 24 0
wait 100
expect textnote.text is Hello
expect textnote.caret is 5
expect textnote.dirty is 1
key 28 0
keyup 28 0
key 17 0
keyup 17 0
wait 100
expect textnote.text is Hello\nw
expect textnote.line is 1
expect textnote.lines is 2
shot 01-typed
tap text back
wait 300
expect screen is library
expect files.open is 1
expect files.crumbs is Files > Notes
expect files.rows is 1
expect files.kind.1 is text
expect textnote.keys is 0
expect textnote.file is Hello\nw
tap library files.row.1
wait 300
expect screen is text
expect textnote.text is Hello\nw
expect textnote.caret is 0
expect textnote.dirty is 0
tap text back
wait 300
expect files.crumbs is Files > Notes
quit

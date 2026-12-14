# settings: status_mode=1
# settings: files_card=1
# storage: 1
# copy: tests/fixtures/textnotes/notes grimoire/notes
# copy: tests/fixtures/textnotes/docs documents
# Text notes (#405): basic markdown as typed. Headings in the bold face, larger; list items with a hanging indent;
# task boxes that a tap checks and unchecks (saved); **bold** in the bold face, the markers kept. Enter on an item
# carries its marker on (a box unchecked), and on an empty item ends the list. A text file outside Grimoire's
# folders opens read only: keys move the caret and type nothing, and its CR LF file is left as it was.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Notes
wait 300
expect files.crumbs is Files > Notes
expect files.kind.2 is text
tap library files.item.Shopping.md
wait 300
expect screen is text
expect textnote.name is Shopping.md
expect textnote.line.0.style is h1
expect textnote.line.1.style is plain
expect textnote.line.1.bold is today|soon
expect textnote.line.2.style is task
expect textnote.line.3.style is done
expect textnote.line.4.style is item
expect textnote.line.5.style is h2
expect textnote.line.6.style is item
expect textnote.line.7.style is item
expect textnote.lines is 9
shot 01-markdown
tap text box.1
wait 100
expect textnote.line.2.style is done
expect textnote.line.2.text is - [x] milk
expect textnote.caret is 0
tap text box.2
wait 100
expect textnote.line.3.style is task
expect textnote.dirty is 1
wait 2100
expect textnote.dirty is 0
expect textnote.file has - [x] milk\n- [ ] bread\n
tap text line.2.end
wait 100
expect textnote.line is 2
key 28 0
keyup 28 0
key 18 0
keyup 18 0
key 34 0
keyup 34 0
key 34 0
keyup 34 0
wait 100
expect textnote.line.3.text is - [ ] egg
expect textnote.line.3.style is task
key 28 0
keyup 28 0
wait 100
expect textnote.line.4.text is - [ ] 
key 28 0
keyup 28 0
wait 100
expect textnote.line.4.text is 
expect textnote.line.4.style is plain
expect textnote.text has - [ ] egg\n\n- [ ] bread
tap text line.6.end
key 28 0
keyup 28 0
wait 100
expect textnote.line.6.text is 1. first stop
expect textnote.line.7.text is 2. 
shot 02-edited
tap text back
wait 300
expect textnote.file has - [ ] egg\n\n- [ ] bread\n1. first stop\n2. \n## Later
tap library files.back
wait 300
tap library files.item.documents
wait 300
tap library files.item.Readme.txt
wait 300
expect screen is text
expect textnote.readonly is 1
expect textnote.text is Read me\nsecond line\n
key 30 0
keyup 30 0
key 108 0
keyup 108 0
wait 100
expect textnote.text is Read me\nsecond line\n
expect textnote.line is 1
expect textnote.dirty is 0
shot 03-read-only
key 1 0
keyup 1 0
wait 300
expect screen is library
expect files.crumbs is Files > Documents
expect storage.size.documents/Readme.txt is 22
quit

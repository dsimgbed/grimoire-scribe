# settings: status_mode=1
# settings: files_card=1
# storage: 1
# copy: tests/fixtures/textnotes/notes grimoire/notes
# copy: tests/fixtures/textnotes/docs documents
# Text notes: undo and redo from a paired keyboard. Ctrl+Z undoes, Ctrl+Shift+Z and Ctrl+Y redo, and Cmd (Meta) as
# Ctrl, its key held as a modifier. Typing is undone a word at a time: a pause of a second, a caret move or a word
# begun after a space starts the next step. A selection typed over, a word deleted, a paste, a cut, Enter on a list
# and a box checked by a tap are a step each. Undo puts back the text, the caret and the selection; a new edit drops
# what redo could make again; undo back to the text written reads as saved, and a text that is not is written again.
# The history goes as the note closes, and a read-only note has none.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Notes
wait 300
tap library files.item.Keys.md
wait 300
expect textnote.undo is 0
expect textnote.redo is 0
key 107 1
keyup 107 1
expect textnote.caret is 32
# "hello world": two steps, a word each
key 35 0
keyup 35 0
key 18 0
keyup 18 0
key 38 0
keyup 38 0
key 38 0
keyup 38 0
key 24 0
keyup 24 0
key 57 0
keyup 57 0
key 17 0
keyup 17 0
key 24 0
keyup 24 0
key 19 0
keyup 19 0
key 38 0
keyup 38 0
key 32 0
keyup 32 0
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello world
expect textnote.undo is 2
expect textnote.dirty is 1
key 44 1
keyup 44 1
expect textnote.caret is 38
expect textnote.text has here\nhello
expect textnote.text not abc def ghi\nxy\nlonger line here\nhello world
expect textnote.redo is 1
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\n
expect textnote.caret is 32
expect textnote.undo is 0
expect textnote.redo is 2
expect textnote.dirty is 0
key 44 3
keyup 44 3
expect textnote.caret is 38
expect textnote.dirty is 1
key 21 1
keyup 21 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello world
expect textnote.caret is 43
# Cmd (the Meta key held) with Z
key 125 0
key 44 0
keyup 44 0
keyup 125 0
expect textnote.caret is 38
expect textnote.redo is 1
# a new edit drops the redo
key 45 0
keyup 45 0
expect textnote.redo is 0
key 21 1
keyup 21 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello x
expect textnote.undo is 2
# a pause of a second ends a step
wait 1200
key 21 0
keyup 21 0
expect textnote.undo is 3
# so does a caret moved away and back
key 105 0
keyup 105 0
key 106 0
keyup 106 0
key 44 0
keyup 44 0
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello xyz
expect textnote.undo is 4
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello xy
expect textnote.caret is 40
# a selection typed over: undone to the selection as it was
key 102 2
keyup 102 2
expect textnote.selection is hello xy
key 16 0
keyup 16 0
key 19 0
keyup 19 0
expect textnote.text is abc def ghi\nxy\nlonger line here\nqr
expect textnote.undo is 4
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello xy
expect textnote.selection is hello xy
expect textnote.caret is 32
expect textnote.anchor is 40
# a word deleted
key 107 0
keyup 107 0
key 14 1
keyup 14 1
expect textnote.caret is 38
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello xy
expect textnote.caret is 40
# a paste
key 30 1
keyup 30 1
key 46 1
keyup 46 1
key 107 1
keyup 107 1
key 47 1
keyup 47 1
expect textnote.caret is 80
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello xy
expect textnote.caret is 40
# a cut
key 102 2
keyup 102 2
key 45 1
keyup 45 1
expect textnote.text is abc def ghi\nxy\nlonger line here\n
expect keyboard.clipboard is hello xy
key 44 1
keyup 44 1
expect textnote.selection is hello xy
expect textnote.undo is 3
expect textnote.redo is 1
# written; undo leaves the written text, redo comes back to it, and a text undone to is written in turn
wait 2100
expect textnote.dirty is 0
expect textnote.saves is 1
expect textnote.file is abc def ghi\nxy\nlonger line here\nhello xy
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello x
expect textnote.dirty is 1
key 44 3
keyup 44 3
expect textnote.dirty is 0
key 44 1
keyup 44 1
wait 2100
expect textnote.dirty is 0
expect textnote.saves is 2
expect textnote.file is abc def ghi\nxy\nlonger line here\nhello x
# the history goes as the note closes
tap text back
wait 300
tap library files.item.Keys.md
wait 300
expect textnote.undo is 0
expect textnote.redo is 0
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nhello x
tap text back
wait 300
# a box checked by a tap, and Enter on a list: a step each; undone back to the file, nothing is written
tap library files.item.Shopping.md
wait 300
tap text box.1
wait 100
expect textnote.line.2.text is - [x] milk
expect textnote.dirty is 1
key 44 1
keyup 44 1
expect textnote.line.2.text is - [ ] milk
expect textnote.caret is 0
expect textnote.dirty is 0
tap text line.2.end
wait 100
expect textnote.caret is 59
key 28 0
keyup 28 0
expect textnote.text has milk\n- [ ] \n- [x] bread
key 28 0
keyup 28 0
expect textnote.text has milk\n\n- [x] bread
key 44 1
keyup 44 1
expect textnote.text has milk\n- [ ] \n- [x] bread
key 44 1
keyup 44 1
expect textnote.text has milk\n- [x] bread
expect textnote.caret is 59
expect textnote.dirty is 0
expect textnote.undo is 0
expect textnote.redo is 2
tap text back
wait 300
expect textnote.saves is 0
expect textnote.file has milk\n- [x] bread
# a read-only note: no history, undo and redo do nothing
tap library files.back
wait 300
tap library files.item.documents
wait 300
tap library files.item.Readme.txt
wait 300
expect textnote.readonly is 1
key 30 0
keyup 30 0
key 44 1
keyup 44 1
key 21 1
keyup 21 1
expect textnote.text is Read me\nsecond line\n
expect textnote.undo is 0
expect textnote.dirty is 0
key 1 0
keyup 1 0
wait 300
expect screen is library
quit

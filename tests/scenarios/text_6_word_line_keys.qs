# settings: status_mode=1
# settings: files_card=1
# storage: 1
# copy: tests/fixtures/textnotes/notes grimoire/notes
# Text notes: a paired keyboard's word and line keys. Alt (Option) with Left and Right moves by word as Ctrl does,
# with Shift selecting; Meta (Cmd, a PC's Windows key) with Left and Right goes to the line's start and end as Home
# and End do (the line as shown), with Up and Down to the note's start and end, with Shift selecting; the Alt and
# Meta keys held as modifiers do the same. Shift with Home and End selects. Alt with Backspace and Delete deletes a
# word as Ctrl does, each one undo step. Ctrl with A, C, X and V.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Notes
wait 300
tap library files.item.Keys.md
wait 300
expect textnote.caret is 0
# Alt by word, Shift selecting
key 106 4
keyup 106 4
expect textnote.caret is 3
key 106 4
keyup 106 4
expect textnote.caret is 7
key 106 6
keyup 106 6
expect textnote.selection is  ghi
expect textnote.anchor is 7
key 105 4
keyup 105 4
expect textnote.selection is
expect textnote.caret is 8
key 105 6
keyup 105 6
expect textnote.caret is 4
expect textnote.anchor is 8
# the Alt key held
key 56 0
key 106 0
keyup 106 0
keyup 56 0
expect textnote.caret is 7
expect textnote.selection is
# Meta to the line's ends and the note's, Shift selecting
key 106 8
keyup 106 8
expect textnote.caret is 11
key 105 8
keyup 105 8
expect textnote.caret is 0
key 106 10
keyup 106 10
expect textnote.selection is abc def ghi
expect textnote.anchor is 0
key 108 8
keyup 108 8
expect textnote.caret is 32
expect textnote.selection is
key 103 8
keyup 103 8
expect textnote.caret is 0
key 108 10
keyup 108 10
expect textnote.selection is abc def ghi\nxy\nlonger line here\n
expect textnote.anchor is 0
# the Meta key held (the right one)
key 126 0
key 103 0
keyup 103 0
keyup 126 0
expect textnote.caret is 0
expect textnote.selection is
key 125 0
key 106 0
keyup 106 0
key 108 0
keyup 108 0
keyup 125 0
expect textnote.caret is 32
# Shift with Home and End, from inside a line
key 102 1
keyup 102 1
key 106 1
keyup 106 1
expect textnote.caret is 3
key 107 2
keyup 107 2
expect textnote.selection is  def ghi
expect textnote.anchor is 3
key 102 2
keyup 102 2
expect textnote.selection is abc
expect textnote.caret is 0
# Ctrl with A, C, X and V
key 30 1
keyup 30 1
expect textnote.selection is abc def ghi\nxy\nlonger line here\n
key 46 1
keyup 46 1
expect keyboard.clipboard has longer line here
key 45 1
keyup 45 1
expect textnote.text is
key 47 1
keyup 47 1
expect textnote.text is abc def ghi\nxy\nlonger line here\n
expect textnote.caret is 32
# Alt with Backspace and Delete a word, Ctrl with Backspace too, each one undo step
key 103 8
keyup 103 8
key 106 8
keyup 106 8
expect textnote.caret is 11
key 14 4
keyup 14 4
expect textnote.text is abc def \nxy\nlonger line here\n
expect textnote.caret is 8
key 111 4
keyup 111 4
expect textnote.text is abc def \nlonger line here\n
expect textnote.caret is 8
key 44 1
keyup 44 1
expect textnote.text is abc def \nxy\nlonger line here\n
key 44 1
keyup 44 1
expect textnote.text is abc def ghi\nxy\nlonger line here\n
expect textnote.caret is 11
key 14 1
keyup 14 1
expect textnote.text is abc def \nxy\nlonger line here\n
key 44 1
keyup 44 1
expect textnote.caret is 11
key 56 0
key 14 0
keyup 14 0
keyup 56 0
expect textnote.text is abc def \nxy\nlonger line here\n
key 100 0
key 105 0
keyup 105 0
keyup 100 0
expect textnote.caret is 4
quit

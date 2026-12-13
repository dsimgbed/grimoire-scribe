# settings: status_mode=1
# settings: files_card=1
# storage: 1
# copy: tests/fixtures/textnotes/notes grimoire/notes
# Text notes (#405): a paired keyboard's keys on a note. End, Up and Down keep the column the caret had (a short line
# between takes its end); Home; Ctrl with Left and Right by word, with Home and End to the note's ends; Shift
# selects, the pen dragged selects; Ctrl with A, C and V; Ctrl+Backspace a word; Delete; Tab four spaces. A held key
# repeats until its release (hidkeys drops the kernel's own repeat).
# rust-only
wait 3600
tap library files-card
wait 300
tap library files.item.Notes
wait 300
tap library files.item.Keys.md
wait 300
expect textnote.body is 50 242 1760 2188
expect textnote.caret is 0
expect textnote.lines is 4
key 107 0
keyup 107 0
expect textnote.caret is 11
key 108 0
keyup 108 0
expect textnote.caret is 14
key 108 0
keyup 108 0
expect textnote.caret is 27
key 103 0
keyup 103 0
expect textnote.caret is 14
key 103 0
keyup 103 0
expect textnote.caret is 11
key 103 0
keyup 103 0
expect textnote.caret is 0
key 106 1
keyup 106 1
expect textnote.caret is 3
key 107 2
keyup 107 2
expect textnote.selection is  def ghi
expect textnote.anchor is 3
key 105 0
keyup 105 0
expect textnote.selection is
expect textnote.caret is 3
pen down 60 274
pen move 400 274
pen move 900 274
pen up 900 274
wait 100
expect textnote.anchor is 0
expect textnote.selection is abc def ghi
key 46 1
keyup 46 1
expect keyboard.clipboard is abc def ghi
key 107 1
keyup 107 1
expect textnote.caret is 32
key 47 1
keyup 47 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nabc def ghi
key 14 1
keyup 14 1
expect textnote.text is abc def ghi\nxy\nlonger line here\nabc def 
key 15 0
keyup 15 0
expect textnote.caret is 44
expect textnote.text has abc def     
key 102 1
keyup 102 1
key 111 0
keyup 111 0
expect textnote.text has bc def ghi\nxy
expect textnote.caret is 0
# refreshes: a key that changes one line is one fast refresh of that line, and once typing pauses one grayscale
# refresh of it; a line break redraws the lines from the caret's down, one fast refresh for the run
wait 1000
expect display.presents not -1
key 48 0
keyup 48 0
wait 100
expect display.presents is fast 50 242 1760 64
wait 1000
expect display.presents is ui 50 242 1760 64
key 28 0
keyup 28 0
wait 100
expect display.presents is fast 50 242 1760 320
wait 1000
expect display.presents is ui 50 242 1760 320
key 14 0
keyup 14 0
wait 1000
expect display.presents not -1
key 30 0
wait 100
expect display.presents is fast 50 242 1760 64
expect textnote.hold is 30
waitfor textnote.text has aaaa
keyup 30 0
expect textnote.hold is 0
wait 1000
expect display.presents has ui 50 242 1760 64
key 30 1
keyup 30 1
key 44 0
keyup 44 0
expect textnote.text is z
quit

# settings: status_mode=1
# settings: files_card=1
# storage: 1
# copy: tests/fixtures/textnotes/md grimoire/notes
# Text notes (#453): the markdown basics. `code` and code fences in the fixed face, nothing inside a fence read as
# markdown (its # line no heading, Enter on its - line no list marker); `* * *` a rule, not a list item, and `---`
# typed one. Tab on a list item indents it, Shift+Tab outdents it, and with lines selected both act on each line,
# the selection kept on its text. Ctrl (or Cmd) with B and I put the selection's ** or * on and take it off, and
# with nothing selected put in a pair, the caret between. Each is one undo step. Ctrl+F opens the find line: what is
# typed there is found as it is typed, the match selected; Enter, F3, Ctrl+G and the keyboard's Done go to the next
# match, with Shift to the one before, round past either end; "No matches" when there are none; Esc closes it, the
# match left selected, and nothing typed for the line edits the note.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Notes
wait 300
tap library files.item.Markdown.md
wait 300
expect screen is text
expect textnote.line.0.style is h1
expect textnote.line.1.style is plain
expect textnote.line.1.code is ls -la
expect textnote.line.2.style is fence
expect textnote.line.3.style is code
expect textnote.line.3.text is # not a heading
expect textnote.line.4.style is code
expect textnote.line.5.style is fence
expect textnote.line.6.style is rule
expect textnote.line.7.style is item
expect textnote.line.9.style is plain
shot 01-code-and-rule
# Enter inside the fence: a plain line break, no marker
tap text line.4.end
wait 100
expect textnote.caret is 60
key 28 0
keyup 28 0
expect textnote.line.5.text is
expect textnote.line.5.style is code
expect textnote.line.6.style is fence
expect textnote.undo is 1
key 44 1
keyup 44 1
expect textnote.line.5.style is fence
expect textnote.caret is 60
# Tab and Shift+Tab on a list item, the caret along with its text
tap text line.8.end
wait 100
expect textnote.caret is 82
key 15 0
keyup 15 0
expect textnote.line.8.text is     - two
expect textnote.line.8.style is item
expect textnote.caret is 86
expect textnote.undo is 1
key 15 2
keyup 15 2
expect textnote.line.8.text is - two
expect textnote.caret is 82
expect textnote.undo is 2
# lines selected: each indented, then each outdented, one undo step each, the selection given back
tap text line.7
wait 100
expect textnote.caret is 71
key 108 2
keyup 108 2
key 107 2
keyup 107 2
expect textnote.selection is - one\n- two
key 15 0
keyup 15 0
expect textnote.line.7.text is     - one
expect textnote.line.8.text is     - two
expect textnote.selection is - one\n    - two
expect textnote.undo is 3
key 15 2
keyup 15 2
expect textnote.line.7.text is - one
expect textnote.line.8.text is - two
expect textnote.selection is - one\n- two
key 44 1
keyup 44 1
expect textnote.line.7.text is     - one
expect textnote.line.8.text is     - two
expect textnote.selection is - one\n    - two
key 44 1
keyup 44 1
expect textnote.line.8.text is - two
expect textnote.selection is - one\n- two
expect textnote.undo is 2
# Ctrl+B on a word selected, again to take it off; Cmd+I; undo
tap text line.9
wait 100
expect textnote.caret is 83
key 106 3
keyup 106 3
expect textnote.selection is plain
key 48 1
keyup 48 1
expect textnote.line.9.text is **plain** words here
expect textnote.line.9.bold is plain
expect textnote.selection is plain
expect textnote.undo is 3
key 48 1
keyup 48 1
expect textnote.line.9.text is plain words here
expect textnote.selection is plain
key 23 8
keyup 23 8
expect textnote.line.9.text is *plain* words here
expect textnote.selection is plain
expect textnote.undo is 5
key 44 1
keyup 44 1
expect textnote.line.9.text is plain words here
expect textnote.selection is plain
# nothing selected: a pair, the caret between; again: the empty pair goes
key 106 0
keyup 106 0
expect textnote.caret is 88
key 48 1
keyup 48 1
expect textnote.line.9.text is plain**** words here
expect textnote.caret is 90
key 48 1
keyup 48 1
expect textnote.line.9.text is plain words here
expect textnote.caret is 88
expect textnote.undo is 6
# find: typed, found as it is typed (round to the first), the match selected
key 33 1
keyup 33 1
wait 300
expect textnote.find is 1
expect textnote.keyboard is 1
expect textnote.keyboard.text is
key 49 0
keyup 49 0
key 24 0
keyup 24 0
key 20 0
keyup 20 0
wait 100
expect textnote.keyboard.text is not
expect textnote.find.count is 1/2
expect textnote.selection is not
expect textnote.caret is 36
shot 02-find
key 28 0
keyup 28 0
expect textnote.find.count is 2/2
expect textnote.caret is 52
key 28 0
keyup 28 0
expect textnote.find.count is 1/2
key 28 2
keyup 28 2
expect textnote.find.count is 2/2
key 61 0
keyup 61 0
expect textnote.find.count is 1/2
key 34 1
keyup 34 1
expect textnote.find.count is 2/2
key 34 3
keyup 34 3
expect textnote.find.count is 1/2
# the keyboard's Done: the next, the keyboard kept up
tap 1685 2365
wait 300
expect textnote.find.count is 2/2
expect textnote.keyboard is 1
# a letter that matches nothing: the selection stays, and "No matches"
key 45 0
keyup 45 0
wait 100
expect textnote.keyboard.text is notx
expect textnote.find.count is 0/0
expect toast is No matches
expect textnote.selection is not
expect textnote.caret is 52
key 14 0
keyup 14 0
wait 100
expect textnote.find.count is 2/2
# nothing typed for the find line went into the note
expect textnote.undo is 6
expect textnote.text is # Code\nUse `ls -la` here\n```sh\n# not a heading\n- not an item\n```\n* * *\n- one\n- two\nplain words here\n
# Esc closes it, the match left selected; Ctrl+F again holds the selection
key 1 0
keyup 1 0
wait 300
expect screen is text
expect textnote.find is 0
expect textnote.keyboard is 0
expect textnote.selection is not
key 33 1
keyup 33 1
wait 300
expect textnote.keyboard.text is not
# the keyboard's Cancel closes it too
tap 175 2365
wait 300
expect textnote.find is 0
expect textnote.keyboard is 0
expect screen is text
# a rule typed
key 107 1
keyup 107 1
expect textnote.caret is 100
key 12 0
keyup 12 0
key 12 0
keyup 12 0
expect textnote.line.10.style is plain
key 12 0
keyup 12 0
expect textnote.line.10.style is rule
wait 2100
expect textnote.file has plain words here\n---

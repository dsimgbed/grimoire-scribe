# settings: status_mode=1
# settings: files_card=1
# storage: 1
# copy: tests/fixtures/textnotes/notes grimoire/notes
# Text notes (#405): the on-screen keyboard as a line to compose. The header's keyboard button opens it, empty; its
# Done puts the line in at the caret with a line break and stays up, empty, for the next line; its Cancel (and Esc,
# and the button again) closes it, putting in first what is still on its line, so nothing typed is lost. A paired
# keyboard types into the note with it up. The note is written at sleep, and at the power key's press.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Notes
wait 300
tap library files.item.Keys.md
wait 300
key 107 1
keyup 107 1
expect textnote.caret is 32
tap text keyboard
wait 300
expect textnote.keyboard is 1
expect textnote.keyboard.text is
tap 1106 2045
tap 1372 1885
wait 100
expect textnote.keyboard.text is hi
expect textnote.text is abc def ghi\nxy\nlonger line here\n
tap 1685 2365
wait 300
expect textnote.keyboard is 1
expect textnote.keyboard.text is
expect textnote.text is abc def ghi\nxy\nlonger line here\nhi\n
expect textnote.caret is 35
shot 01-composer
tap 1549 1885
tap 1460 2045
wait 100
expect textnote.keyboard.text is ok
key 33 0
keyup 33 0
wait 100
expect textnote.text is abc def ghi\nxy\nlonger line here\nhi\nf
tap 175 2365
wait 300
expect textnote.keyboard is 0
expect textnote.text is abc def ghi\nxy\nlonger line here\nhi\nfok
tap text keyboard
wait 300
tap 221 2045
wait 100
key 1 0
keyup 1 0
wait 300
expect screen is text
expect textnote.keyboard is 0
expect textnote.text is abc def ghi\nxy\nlonger line here\nhi\nfoka
sleep
wait 300
expect textnote.dirty is 0
expect textnote.file is abc def ghi\nxy\nlonger line here\nhi\nfoka
wake
wait 300
key 30 0
keyup 30 0
expect textnote.dirty is 1
power
wait 100
expect textnote.dirty is 0
expect textnote.file is abc def ghi\nxy\nlonger line here\nhi\nfokaa
quit

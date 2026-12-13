# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_documents_tree.py
# A book in the Kindle's documents folder and its sidecar (2.4, issue #484). A book's card there offers Rename and
# Delete. Delete moves the book to the trash and its sidecar (Dune.sdr beside Dune.pdf, which Files does not list)
# with it; the Trash place lists the book alone, and Restore puts both back ("Restored to documents/Books."). Where
# the sidecar's name is taken when the book goes back (a folder moved there meanwhile, which Files does not list),
# the pair goes back together, with the same toast, at the first name free for both (Emma 2.pdf, Emma 2.sdr), and
# the folder there stays as it was. Rename renames both (Dune2.pdf, Dune2.sdr). A sidecar that another book of the
# stem shares (Shared.sdr, of Shared.pdf and Shared.txt) stays with the book left.
# Keys (portrait, the Library's keyboard): the digit 2 at 310 1725, Done 1685 2365.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.documents
wait 300
tap library files.item.Books
wait 300
expect files.place is documents/Books
expect files.order is Dune.pdf|Emma.pdf|Notes.txt|Shared.pdf|Shared.txt
tap library files.item.Dune.pdf
wait 300
expect files.card is pdf
expect files.card.rows is Import as notebook|Use as template|Rename|Delete|Select|Cancel
expect files.card.why is
tap library files.card.trash
wait 500
expect files.card is delete
expect files.card.details is Delete "Dune.pdf"?
tap library files.card.delete
wait 300
expect toast is Moved to grimoire/trash
expect files.order is Emma.pdf|Notes.txt|Shared.pdf|Shared.txt
expect storage.names.documents/Books is Emma.pdf|Emma.sdr|Notes.txt|Shared.pdf|Shared.sdr|Shared.txt
shot 01-deleted
tap library files.crumb.1
wait 300
tap library files.item.Trash
wait 300
expect files.rows is 1
waitfor files.row.1 is Dune.pdf
tap library files.row.1
wait 300
expect files.card is trashed
expect files.card.rows is Restore|Select|Cancel
tap library files.card.restore
wait 300
expect toast is Restored to documents/Books.
expect files.rows is 0
expect storage.names.documents/Books is Dune.pdf|Dune.sdr|Emma.pdf|Emma.sdr|Notes.txt|Shared.pdf|Shared.sdr|Shared.txt
expect storage.names.documents/Books/Dune.sdr is metadata.pdf.lua
expect storage.names.grimoire/trash is
shot 02-restored
# the sidecar's name taken when the book goes back: the pair back together, numbered
tap library files.crumb.1
wait 300
tap library files.item.documents
wait 300
tap library files.item.Books
wait 300
tap library files.item.Emma.pdf
wait 300
tap library files.card.trash
wait 500
tap library files.card.delete
wait 300
expect storage.exists.documents/Books/Emma.sdr is 0
storage move documents/Spare documents/Books/Emma.sdr
tap library files.crumb.1
wait 300
tap library files.item.Trash
wait 300
waitfor files.row.1 is Emma.pdf
tap library files.row.1
wait 300
tap library files.card.restore
wait 300
expect toast is Restored to documents/Books.
expect files.rows is 0
expect storage.names.documents/Books is Dune.pdf|Dune.sdr|Emma 2.pdf|Emma 2.sdr|Emma.sdr|Notes.txt|Shared.pdf|Shared.sdr|Shared.txt
expect storage.exists.documents/Books/Emma.pdf is 0
expect storage.names.documents/Books/Emma.sdr is
expect storage.names.grimoire/trash is
shot 03-pair-back-numbered
storage move documents/Books/Emma.sdr documents/Spare
# Rename renames both
tap library files.crumb.1
wait 300
tap library files.item.documents
wait 300
tap library files.item.Books
wait 300
tap library files.item.Dune.pdf
wait 300
tap library files.card.rename
wait 300
expect files.keyboard is 1
expect files.text is Dune.pdf
tap 310 1725
expect files.text is Dune2.pdf
tap 1685 2365
wait 300
expect files.keyboard is 0
expect storage.names.documents/Books is Dune2.pdf|Dune2.sdr|Emma 2.pdf|Emma 2.sdr|Notes.txt|Shared.pdf|Shared.sdr|Shared.txt
expect storage.names.documents/Books/Dune2.sdr is metadata.pdf.lua
shot 04-renamed
# a sidecar two books share stays with the one left
tap library files.item.Shared.pdf
wait 300
tap library files.card.trash
wait 500
tap library files.card.delete
wait 300
expect toast is Moved to grimoire/trash
expect storage.names.documents/Books is Dune2.pdf|Dune2.sdr|Emma 2.pdf|Emma 2.sdr|Notes.txt|Shared.sdr|Shared.txt
quit

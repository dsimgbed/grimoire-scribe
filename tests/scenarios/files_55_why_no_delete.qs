# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_documents_tree.py
# Where a Files card has no Rename and Delete, it says why in one line above Cancel (issue #476; 2.4, issue #484): the
# Kindle's documents folder and its dictionaries and Downloads say "Files does not delete a folder the Kindle uses.";
# a folder or a file outside documents and Grimoire's folders for your files (the storage's own Downloads, and
# Grimoire's PDF copies) says "Files deletes only in Documents and in Grimoire's folders for your files."; and a
# folder Grimoire uses (its own folder, and its folders such as import and PDFs) "Files does not delete a folder
# Grimoire uses.". A folder inside documents has Rename and Delete, and no such line.
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.All_storage
wait 300
expect files.order is documents|Downloads|grimoire
tap library files.more.1
wait 300
expect files.card is folder
expect files.card.details is documents
expect files.card.rows is Open|Set as home|Cancel
expect files.card.why is Files does not delete a folder the Kindle uses.
shot 01-documents
tap library files.card.cancel
wait 200
tap library files.item.documents
wait 300
expect files.order is Books|dictionaries|Downloads|Shelf|Spare|Planner.pdf
tap library files.more.2
wait 300
expect files.card.details is dictionaries
expect files.card.rows is Open|Set as home|Cancel
expect files.card.why is Files does not delete a folder the Kindle uses.
shot 02-dictionaries
tap library files.card.cancel
wait 200
tap library files.more.3
wait 300
expect files.card.details is Downloads
expect files.card.why is Files does not delete a folder the Kindle uses.
tap library files.card.cancel
wait 200
tap library files.more.1
wait 300
expect files.card.details is Books
expect files.card.rows is Open|Set as home|Rename|Delete|Select|Cancel
expect files.card.why is
shot 03-a-folder-in-documents
tap library files.card.cancel
wait 200
tap library files.crumb.1
wait 300
tap library files.item.All_storage
wait 300
tap library files.more.2
wait 300
expect files.card is folder
expect files.card.details is Downloads
expect files.card.why is Files deletes only in Documents and in Grimoire's folders for your files.
shot 04-downloads-folder
tap library files.card.cancel
wait 200
tap library files.item.Downloads
wait 300
tap library files.item.Daily.pdf
wait 300
expect files.card is pdf
expect files.card.rows is Import as notebook|Use as template|Cancel
expect files.card.why is Files deletes only in Documents and in Grimoire's folders for your files.
shot 05-downloads-file
tap library files.card.cancel
wait 200
tap library files.crumb.1
wait 300
tap library files.item.All_storage
wait 300
tap library files.more.3
wait 300
expect files.card is folder
expect files.card.details is grimoire
expect files.card.why is Files does not delete a folder Grimoire uses.
shot 06-grimoire
tap library files.card.cancel
wait 200
tap library files.item.grimoire
wait 300
expect files.row.2 is import
tap library files.more.2
wait 300
expect files.card.details is import
expect files.card.rows is Open|Set as home|Cancel
expect files.card.why is Files does not delete a folder Grimoire uses.
shot 07-import
tap library files.card.cancel
wait 200
tap library files.crumb.1
wait 300
tap library files.item.PDF_copies
wait 300
expect files.row.1 is School
tap library files.more.1
wait 300
expect files.card is folder
expect files.card.why is Files deletes only in Documents and in Grimoire's folders for your files.
shot 08-pdf-copies-folder
quit

# settings: status_mode=1
# settings: files_card=1
# storage: 1
# generate: tests/files_select_tree.py
# Only the rows Files may act on can be selected (2.4, issue #481). With Show all, grimoire/photos lists the link
# link.png: while selecting it has no box, and a tap on it selects nothing and says why ("Files does not delete a
# link."). In grimoire/import the folder done (Grimoire's own) has none either, and its tap says what its card says
# ("Files does not delete a folder Grimoire uses.", issue #476), nor does the Look again row; Select all leaves them
# out (and takes Grimoire's README.txt, a text file Show all lists).
# rust-only
wait 300
tap library files-card
wait 300
tap library files.item.Photos
wait 300
tap library files.show
waitfor files.sorting is 0
expect files.show is all
expect files.rows is 33
tap library files.select
wait 300
expect files.marks is o-oooooooooo
tap library files.item.link.png
wait 300
expect toast is Files does not delete a link.
expect files.selected is 0
expect files.selecting is 1
shot 01-link
tap library files.sel.all
wait 300
expect files.selected is 32
expect files.marks is x-xxxxxxxxxx
tap library files.sel.done
wait 300
# a folder Grimoire uses: grimoire/import/done (a writer over USB puts Trip there under that name)
storage move grimoire/photos/Trip grimoire/import/done
tap library files.crumb.1
wait 300
tap library files.item.Import
wait 500
expect files.order is done|a.png|b.png|c.png|README.txt|Look again
tap library files.select
wait 300
expect files.marks is -oooo-
tap library files.item.done
wait 300
expect toast is Files does not delete a folder Grimoire uses.
expect files.selected is 0
expect files.place is grimoire/import
shot 02-done
tap library files.sel.all
wait 300
expect files.selected.names is a.png|b.png|c.png|README.txt
quit

# settings: status_mode=1
# settings: files_card=1
# storage: 1
# env: GRIMOIRE_IMPORT_STABLE=fast GRIMOIRE_PDF_SLICE_PAGES=1 GRIMOIRE_BG_DELAY_MS=1500
# copy: tests/fixtures/pdf/planner grimoire/import
# generate: tests/files_select_tree.py
# Delete on several, where some cannot go (2.4, issue #481): grimoire/import holds the planner an import is making a
# notebook of (seven pages, a slice of one page every 1.5 s) and the pictures a.png, b.png and c.png. All four are
# selected; then a writer over USB (the runner's storage move) puts another picture in c.png's place. The question's
# Delete moves a.png and b.png; the planner stays (an import holds it) and so does the new c.png (it is not the item
# selected). One toast says it by count: "Moved 2 of 4 items to grimoire/trash. 1 is in use by an import. 1 changed
# since it was listed." The folder is read again, and the selection ends.
# rust-only
waitfor notice has Importing: page
tap library files-card
wait 300
tap library files.item.Import
wait 500
expect files.order is 2027 Planner.pdf|a.png|b.png|c.png|Look again
tap library files.select
wait 300
tap library files.sel.all
wait 300
expect files.selected is 4
expect files.bar is 4 selected|Select none|Delete|Done
storage move grimoire/import/c.png grimoire/photos/was-c.png
storage move grimoire/templates/Grid.png grimoire/import/c.png
tap library files.sel.delete
wait 500
expect files.card is delete
expect files.card.details is Delete 4 items?
tap library files.card.delete
waitfor files.batch is 0
wait 300
expect toast is Moved 2 of 4 items to grimoire/trash. 1 is in use by an import. 1 changed since it was listed.
expect files.selecting is 0
shot 01-two-of-four
waitfor files.order is 2027 Planner.pdf|c.png|Look again
expect storage.names.grimoire/import has 2027 Planner.pdf
expect storage.size.grimoire/import/c.png is 2048
expect storage.exists.grimoire/import/a.png is 0
expect storage.exists.grimoire/import/b.png is 0
expect storage.names.grimoire/trash has files-
waitbg
quit

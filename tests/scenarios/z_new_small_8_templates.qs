# settings: status_mode=1
# env: GRIMOIRE_SIM_SIZE=1404x1872
# copy: tests/fixtures/tpl-many templates
# The Templates sheet with pages of templates on a 1404 x 1872 screen, upright (#361): Back (380 px), the page
# buttons (220) and the page line (440) need 1290 px of the card's 1184, and the previous page's button stood over
# Back's right end, taking its taps. The page line takes what is left between them. Over New notebook, then over
# the editor's page.
# rust-only
wait 300
tap library add
tap library add.new-notebook
wait 200
tap library paper.more
wait 200
expect library.sheet is templates
waitbg
expect templates.pages is 3
tap 1184 1722
wait 200
expect templates.page is 2
# Back's right end, where the previous page's button stood
tap 450 1722
wait 200
expect library.sheet is new
tap library create
wait 400
expect screen is editor
pentap panel paper
wait 200
pentap panel paper.more
wait 200
expect editor.modal is templates
waitbg
tap 1184 1428
wait 200
expect templates.page is 2
pentap 450 1428
wait 200
expect editor.modal is paper

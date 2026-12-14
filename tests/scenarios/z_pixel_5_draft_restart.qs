# settings: status_mode=1
# settings: mirror_pdf=0
# root: z_pixel_4_palm_draft
# rust-only
# The pixel editor's draft across a restart (2.4): Grimoire started again on z_pixel_4_palm_draft's store opens the
# editor on the piece left there, its size and cells, with no undo steps (they are not kept). Clear empties it, and the
# editor closing writes the empty grid as the draft.
wait 300
expect screen is library
expect library.items is 1
tap library card.1
wait 500
expect screen is editor
expect pixel.draft is 32x32 54
action pixel
wait 300
expect pixel.open is 1
expect pixel.grid is 32x32
expect pixel.count is 54
expect pixel.cell.15.15 is 15
expect pixel.cell.15.18 is 15
expect pixel.undo is 0
shot 01-after-restart
tap panel pixel.clear
wait 200
expect pixel.count is 0
action back
wait 300
expect pixel.open is 0
expect pixel.draft is 32x32 0
quit

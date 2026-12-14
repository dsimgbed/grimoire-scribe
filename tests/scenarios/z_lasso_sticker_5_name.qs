# settings: status_mode=1
# settings: mirror_pdf=0
# rust-only
# copy: tests/fixtures/stickers-given .
# (the stickers that come with Grimoire given already, issue #470: the sticker library starts empty)
# Save sticker names the sticker as it is made (2.4, the owner on 2.4.0-beta.1: "putting the name in right when you
# make the actual sticker itself just makes more sense. Make sure it's the case in the Pixel art editor as well").
# Upright, Gothic, 1860x2480. From a selection's bar: the keyboard docked along the bottom, titled "Name the sticker",
# on "Sticker 1" selected; a name typed on its keys replaces it and is the sticker's; Cancel (its key) saves nothing,
# and neither does a tap off the keyboard, the selection staying through all of it; Done on the offered name keeps it.
# From the pixel editor: "Pixel art 1" offered, a typed name used, Cancel saving nothing, the editor staying.
# (the clock corner held still: its minute's refresh would land among the counted ones)
clock 1700000000
wait 300
tap library add
tap library add.new-notebook
wait 100
tap 1564 2254
wait 200
expect screen is editor
action tool:ballpoint
pen curve 450 700 40 60 0.6 3
pen line 350 820 750 820 40 0.6
pen leave
wait 100
action select
wait 100
pen down 280 580
pen move 500 570
pen move 820 580
pen move 830 750
pen move 820 900
pen move 500 910
pen move 280 900
pen move 270 750
pen up 275 600
wait 100
expect editor.select is selected
expect stickers.count is 0
# a name typed on its keys
tap panel select.save-sticker
wait 100
expect editor.modal is sticker-name
expect editor.keyboard is Name the sticker
expect editor.text is Sticker 1
expect editor.caret is [|Sticker 1]
shot 01-offered
tap panel stickername.key.shift
tap panel stickername.key.s
tap panel stickername.key.t
tap panel stickername.key.a
tap panel stickername.key.r
wait 100
expect editor.text is Star
shot 02-typed
tap panel stickername.key.done
wait 100
expect editor.modal is none
expect stickers.count is 1
expect toast is Saved to Stickers as "Star".
expect editor.select is selected
expect editor.selected is 2
# Cancel: its key; then a tap off the keyboard
tap panel select.save-sticker
wait 100
expect editor.modal is sticker-name
tap panel stickername.key.cancel
wait 100
expect editor.modal is none
expect stickers.count is 1
expect editor.select is selected
tap panel select.save-sticker
wait 100
expect editor.modal is sticker-name
tap 930 300
wait 100
expect editor.modal is none
expect stickers.count is 1
expect editor.select is selected
expect editor.selected is 2
# Done on the name offered: "Sticker 1"
tap panel select.save-sticker
wait 100
tap panel stickername.key.done
wait 100
expect stickers.count is 2
expect toast is Saved to Stickers as "Sticker 1".
tap panel select.done
wait 100
expect editor.select is off
# the pixel editor: "Pixel art 1" offered, a typed name used, Cancel saving nothing, the editor staying
action pixel
wait 300
expect editor.modal is pixel
pentap panel pixel.cell.3.3
wait 100
pen leave
wait 300
pentap panel pixel.save
wait 300
expect editor.modal is sticker-name
expect editor.text is Pixel art 1
pentap panel stickername.key.m
pentap panel stickername.key.o
pentap panel stickername.key.o
pentap panel stickername.key.n
wait 100
expect editor.text is moon
pentap panel stickername.key.done
wait 300
expect editor.modal is pixel
expect stickers.count is 3
expect toast is Saved to Stickers as "moon".
pentap panel pixel.save
wait 300
expect editor.modal is sticker-name
expect editor.text is Pixel art 1
shot 03-pixel-offered
pentap panel stickername.key.cancel
wait 300
expect editor.modal is pixel
expect stickers.count is 3
pentap panel pixel.save
wait 300
pentap panel stickername.key.done
wait 300
expect editor.modal is pixel
expect stickers.count is 4
expect toast has Pixel art 1
action back
wait 300
expect editor.modal is none
quit

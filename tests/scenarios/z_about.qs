# settings: status_mode=1
# settings: shortcuts_enabled=1
# env: TZ=UTC
# What's new is a full-screen browser in the Settings frame: the title and X at the top, every
# version down the left, and the selected version's notes in the reader at the right. Opening it
# selects this version. The Apps page has What's new and About as its two buttons at the foot:
# About opens Settings > System > About, and its Back (the button, or Esc as the Back action) returns
# to the Apps page it came from (2.4, the owner on 2.4.0-beta.1: Back from Apps > About had gone to
# Settings); its X closes it. Settings > System > About's Back is still Settings. What's new's Back is
# the Apps page too (Esc), its X closes it. (library.sheet 301 is the Apps page.) The notes are set to fit
# the reader (body_px, lead), upright and sideways. The numbers are this release's notes' again
# (docs/RELEASING.md, The bump commit).
# (the status bar's clock held still, in UTC: 01-browser.png is docs/screens/whatsnew.png's source
# and is the same on every run)
# rust-only
clock 1700000000
wait 200
expect screen is library
expect library.sheet is none
expect library.ui_has.apps is 1
tap library apps
wait 50
shot 00-apps
# The two foot buttons, left to right.
expect library.ui_at.240.2375 is app.whats-new
expect library.ui_at.644.2375 is app.about
# About links straight to Settings > System > About; its Back is the Apps page it came from.
tap library app.about
wait 100
expect library.sheet is about-device
expect library.device.name is This computer
shot 00-about
tap library about-device.back
wait 100
expect library.sheet is 301
shot 00-about-back-apps
# Esc (the Back action, as the device's Back) from it: the Apps page too
tap library app.about
wait 100
expect library.sheet is about-device
key 1 0
wait 100
expect library.sheet is 301
# its X closes it
tap library app.about
wait 100
tap library settings.close
wait 100
expect library.sheet is none
# Settings > System > About: its Back is Settings, as before
tap library settings
wait 300
expect library.sheet is settings
tap library settings.cat.5
wait 300
tap library about-device
wait 300
expect library.sheet is about-device
tap library about-device.back
wait 100
expect library.sheet is settings
tap library done
wait 100
expect library.sheet is none
# This version's notes in the reader, every version in the sidebar.
tap library apps
tap library app.whats-new
wait 100
expect library.sheet is about
expect library.about.view is browser
expect library.about.full is 1
expect library.about.entries is 12
expect library.about.rows is 12
expect library.about.note is 2.4.0
expect library.about.marked is 1
expect library.about.pages is 1
expect library.about.page is 1
expect library.about.body_px is 43
expect library.about.lead is 1.17
expect library.about.signature is 1
expect library.ui_has.about.close is 1
expect library.ui_has.about.back is 0
shot 01-browser
rotate 1
wait 200
expect library.sheet is about
expect library.about.rows is 12
expect library.about.note is 2.4.0
expect library.about.pages is 1
expect library.about.signature is 1
shot 02-browser-sideways
rotate 0
wait 200
# Another version: the sidebar marks it and the reader shows its notes.
tap library about.row.2.0.0
wait 100
expect library.about.note is 2.0.0
expect library.about.marked is 11
expect library.about.pages is 1
expect library.about.page is 1
expect library.about.body_px is 43
expect library.about.lead is 1.3
expect library.about.signature is 1
expect library.ui_has.about.next is 0
expect library.ui_has.about.prev is 0
shot 03-version
rotate 1
wait 200
expect library.about.note is 2.0.0
expect library.about.pages is 1
expect library.about.signature is 1
shot 04-version-sideways
rotate 0
wait 200
tap library about.close
wait 100
expect library.sheet is none
# Esc (the device's Back) from the browser: the Apps page it came from; its X closed it above.
tap library apps
tap library app.whats-new
wait 100
expect library.sheet is about
key 1 0
wait 100
expect library.sheet is 301
tap library apps.close
wait 100
expect library.sheet is none
quit

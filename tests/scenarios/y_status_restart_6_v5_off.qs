# rust-only
# generate: tests/home_fixture.py
# env: TZ=UTC
# settings: settings_version=5
# settings: status_on=0
# A settings.ini a 2.3 build wrote (#337: settings_version=5) with the notebook's bar hidden (status_on=0): no
# upgrade runs, and the bar stays hidden in a notebook. The file names no notes seen, so What's new opens first (as after
# any update) and is closed, whatever this build's version.
clock 1795772460
wait 3600
expect library.sheet is about
tap library about.close
wait 100
expect library.sheet is none
expect settings.status_on is 0
expect status.visible is 1
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 0
expect status.zone is 0 0 0 0
quit

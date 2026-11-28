# rust-only
# generate: tests/home_fixture.py
# env: TZ=UTC
# settings: settings_version=5
# settings: status_on=0
# settings: whatsnew_seen=2.3.0-beta.1
# A settings.ini a 2.3 build wrote (#337: settings_version=5) with the notebook's bar hidden (status_on=0): no
# upgrade runs, and the bar stays hidden in a notebook.
clock 1795772460
wait 3600
expect library.sheet is none
expect settings.status_on is 0
expect status.visible is 1
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 0
expect status.zone is 0 0 0 0
quit

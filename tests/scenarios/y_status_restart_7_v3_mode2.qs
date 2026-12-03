# rust-only
# generate: tests/home_fixture.py
# env: TZ=UTC
# settings: settings_version=3
# settings: status_mode=2
# settings: status_on=0
# A settings.ini of an earlier build (#337: settings_version=3) whose retired status_mode is 2 (hidden) and status_on
# 0: the update shows the bar in a notebook once (status_mode is read before the version 5 upgrade sets status_on).
clock 1795772460
wait 3600
expect library.sheet is about
tap library about.close
wait 100
expect settings.status_on is 1
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 1
quit

# rust-only
# root: y_status_restart_4_upgrade_on
# env: TZ=UTC
# A restart after y_status_restart_4_upgrade_on hid the notebook's bar (#337): it is still hidden.
clock 1795772460
wait 3600
expect library.sheet is none
expect settings.status_on is 0
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 0
quit

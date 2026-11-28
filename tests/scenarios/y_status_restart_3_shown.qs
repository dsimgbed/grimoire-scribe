# rust-only
# root: y_status_restart_2_hidden
# env: TZ=UTC
# A restart after y_status_restart_2_hidden brought the notebook's bar back (#337): it is shown.
clock 1795772460
wait 3600
expect settings.status_on is 1
tap library notebook.ideas
wait 800
expect screen is editor
expect status.visible is 1
expect status.zone is 0 0 1860 72
quit

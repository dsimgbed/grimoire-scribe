# rust-only
# generate: tests/home_fixture.py
# settings: status_size=0
# settings: panel_tools=highlighter
# env: TZ=UTC
# env: GRIMOIRE_SIM_SYSTEM_STATUS=battery,wifi=1,bluetooth=0
# A platform whose own system tells the battery and the radios (Platform::sys_status; GRIMOIRE_SIM_SYSTEM_STATUS,
# docs/SIM.md), with no helper of Grimoire's, in a notebook: the bar's right group holds the system's battery,
# Bluetooth (off) and Wi-Fi (on), its box as wide as that group is at its widest (status_presence counts the system's
# radios as it counts the helpers), and it steps aside from the toolbar dragged to the top whole, as y_status_bar_toolbar's
# Wi-Fi alone does.
clock 1795772460
wait 3600
expect status.items is 100 0 1 0
tap library notebook.ideas
wait 800
expect screen is editor
expect status.items is 100 0 1 0
expect status.groups is 50 0 189 72 1548 0 262 72
waitfor display.stale.0.0.1860.2480 is 0
drag touch 1737 260 1737 0 5
wait 400
expect editor.panel_rect is 1704 0 128 1842
expect status.groups is 50 0 189 72 1418 0 262 72
waitfor display.stale.0.0.1860.2480 is 0
shot 01-toolbar-at-the-top-items-beside-it
quit

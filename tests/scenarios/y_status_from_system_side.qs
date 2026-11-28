# rust-only
# generate: tests/home_fixture.py
# settings: status_size=0
# env: TZ=UTC
# env: GRIMOIRE_SIM_CLOCK=script
# env: GRIMOIRE_SIM_SYSTEM_STATUS=battery,wifi=1,bluetooth=0
# Side mode (#337) on a platform whose own system tells the battery and the radios (Platform::sys_status;
# GRIMOIRE_SIM_SYSTEM_STATUS, docs/SIM.md), with no helper of Grimoire's: the right margin's box holds the battery,
# Bluetooth (off) and Wi-Fi (on), as wide as that group is at its widest, as y_status_side_desk's holds Wi-Fi alone.
clock 1795772460
wait 1300
wait 2300
expect status.items is 100 0 1 0
tap library notebook.ideas
wait 800
expect screen is editor
rotate 1
wait 800
expect status.widths is 189 262
expect status.look is side 50 0 189 72 2168 0 262 72
expect status.items is 100 0 1 0
shot 01-side-mode-items-from-system

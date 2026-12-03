# settings: status_mode=1
# settings: status_on=1
# env: TZ=UTC GRIMOIRE_SIM_SYSTEM_STATUS=bluetooth=1 GRIMOIRE_BT_API=127.0.0.1:9
# rust-only
# Grimoire's own Bluetooth helper keeps priority over what the platform's system says (Platform::sys_status;
# GRIMOIRE_SIM_SYSTEM_STATUS, docs/SIM.md), as y_status_from_system_helper shows for Wi-Fi: here the helper (its
# stand-in's address, GRIMOIRE_BT_API) is there and not running, so the bar's Bluetooth is off, though the system says
# on. The system names no battery and no Wi-Fi, and there is no Wi-Fi helper, so neither is shown.
wait 3800
clock 1700000000
wait 100
expect screen is library
expect status.visible is 1
expect status.items is -1 0 -1 0

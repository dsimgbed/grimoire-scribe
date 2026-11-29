# settings: status_mode=1
# settings: status_on=1
# env: TZ=UTC GRIMOIRE_SIM_SYSTEM_STATUS=wifi=1,bluetooth=1 GRIMOIRE_WIFI_SCRIPT=tests/fixtures/wifi/helper.sh
# rust-only
# Grimoire's own Wi-Fi helper keeps priority over what the platform's system says (Platform::sys_status;
# GRIMOIRE_SIM_SYSTEM_STATUS, docs/SIM.md): the bar's Wi-Fi is the helper's. Bluetooth, with no helper
# here, is the system's. The system names no battery, so none is shown.
wait 3800
clock 1700000000
wait 100
expect screen is library
expect status.visible is 1
expect status.items is -1 0 0 1

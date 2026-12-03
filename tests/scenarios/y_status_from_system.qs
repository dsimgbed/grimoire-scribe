# settings: status_mode=1
# settings: status_on=1
# env: TZ=UTC GRIMOIRE_SIM_SYSTEM_STATUS=battery,wifi=1,bluetooth=0
# rust-only
# A platform whose own system owns the battery reading and the radios (Platform::sys_status;
# GRIMOIRE_SIM_SYSTEM_STATUS, docs/SIM.md), with no Wi-Fi or Bluetooth helper of Grimoire's: the
# status bar's right end shows what that system said. The battery is the system's because the power
# supply class gives none here (the simulator's starts full); Wi-Fi is on, Bluetooth off.
wait 3800
clock 1700000000
wait 100
expect screen is library
expect status.visible is 1
expect status.items is 100 0 1 0
shot 00-home-items-from-system

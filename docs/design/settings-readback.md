# Reading settings back from the controller

For #120 step 5: a controller Session is ready only once it has read back that lizard mode is
off. Until now yakin only wrote feature commands. This note lists what the sources confirm
about reading, and what is still a guess. `yakin probe settings` (crates/yakin-cli/src/probe.rs)
tries every read on real hardware.

## Which controller "ibex" is

The 2026 Steam Controller: `28de:1303` (Bluetooth LE), `1304` (puck), `1305` (cable). The Linux
driver calls it Ibex (`STEAM_QUIRK_IBEX`, drivers/hid/hid-steam.c:62); SDL calls the same
family Triton (src/joystick/hidapi/SDL_hidapi_steam_triton.c).

## Transport (confirmed)

- Commands go out as feature report 1 (`REPORT_ID_FEATURES_CONTROLLER`, hid-steam.c:319):
  `[0x01, cmd, len, payload..]`, padded to 64 bytes. The puck's own commands use report 2
  (`REPORT_ID_FEATURES_DONGLE`, :320). The 2015 controller and the Deck use report 0.
- A reply is read with GET_REPORT on the same report id (`steam_recv_report_id`, :433-503):
  over hidraw `HIDIOCGFEATURE` with `buf[0] = 0x01` returns `[0x01, cmd, len, payload..]`.
  The kernel accepts it once `ret >= len + 2` and `reply[0] == cmd` (:498, :638); it retries
  a mismatched or short answer 5 times (`steam_exchange_report_id`, :616-650), SDL 10 times
  (`ReadResponse`, SDL_hidapi_steam.c:415-436).

## Read commands

| Id | Name | Request | Reply | Status |
|----|------|---------|-------|--------|
| 0x82 | GET_DIGITAL_MAPPINGS | `[0x82, 1, 0]` (from index 0) | `[0x82, 1, 0xff]` when cleared | SDL_hidapi_steam.c:566-586 (2015 controller, mouse-mode path) |
| 0x83 | GET_ATTRIBUTES_VALUES | `[0x83, 0]` | `[0x83, len, (tag u8, value le32)..]` | hid-steam.c:689-717, sent to Ibex at probe |
| 0x89 | GET_SETTINGS_VALUES | `[0x89, len, (setting, 0, 0)..]` | `[0x89, len, (setting u8, value le16)..]` | id: hid-steam.c:101, controller_constants.h:66; layout: SDL controller_structs.h:36-53 (`MsgGetSettingsValues` shares `MsgSetSettingsValues`'s struct). Request shape is a guess: no source sends it |
| 0xae | GET_STRING_ATTRIBUTE | `[0xae, 0x15, 0x01]` (unit serial) | `[0xae, len, 0x01, text..]` | hid-steam.c:667-687, sent to Ibex at probe |

Also listed but not tried: 0x84 GET_ATTRIBUTE_LABEL, 0x8a GET_SETTING_LABEL, 0x8b
GET_SETTINGS_MAXS, 0x8c GET_SETTINGS_DEFAULTS, 0xa1 GET_DEVICE_INFO, 0xb4
DONGLE_GET_WIRELESS_STATE (report 2 on Ibex, :719-741).

## Settings that matter (confirmed)

Positions in the settings enum, counted in hid-steam.c:147-247 and SDL controller_constants.h
:420-525, both agree: 7 `LEFT_TRACKPAD_MODE`, 8 `RIGHT_TRACKPAD_MODE`, 9 `LIZARD_MODE`
(`LIZARD_MODE_OFF` = 0, `ON` = 1, controller_constants.h:414-418), 48 `IMU_MODE`, 71
`STEAM_WATCHDOG_ENABLE`. `TRACKPAD_NONE` = 7 (hid-steam.c:305-312).

## What "lizard is off" means on Ibex

hid-steam's `steam_set_lizard_mode` (:880-908) turns it off on Ibex and the Deck with
CLEAR_DIGITAL_MAPPINGS plus `LIZARD_MODE = 0, STEAM_WATCHDOG_ENABLE = 0`; the trackpad
modes are only set on the 2015 controller. So the readback to try: settings 9 and 71 read 0,
and GET_DIGITAL_MAPPINGS answers "none". SDL's Triton driver writes but never reads
(SDL_hidapi_steam_triton.c:130-150, :704 "lizard mode is automatically re-enabled by
watchdog"), so whether Ibex answers 0x82 and 0x89 at all is unverified until the probe runs.

Sources: torvalds/linux master drivers/hid/hid-steam.c and libsdl-org/SDL main
src/joystick/hidapi/, fetched 2026-11-19.

# Uncertain

Behaviour that ships unproven, optional, until verified on hardware.

- Light brightness (`[led]`, off by default): whether the 2026 controller's light obeys
  `SETTING_LED_USER_BRIGHTNESS` (45, percent on the 2015 controller) at all, over each link,
  and whether a later `LOAD_DEFAULT_SETTINGS` (lizard on) resets it. DESIGN.md section 2.
- Motion socket (`daemon.motion_socket`, off by default): axis signs other than accel y, and
  the timestamp being receipt time in the engine, not the IMU's own clock. DESIGN.md section 5.
- 3D view follows the controller (on by default, "Follow the controller" switch on the 3D tab):
  the gyro and accel signs other than accel y (shared with the motion socket's mapping), the
  gravity pull and still threshold's feel. DESIGN.md, the 3D page.
- Gyro grip ratchet (`gyro.hold = "grip"`, on by default; `"none"` turns it off): the feel of
  gyro stopping when both grips are released, on the cursor, a gyro stick, the motion socket
  and the 3D tab's "As gyro aim" switch. DESIGN.md sections 4 and 5.
- Pad grip gates (`pad.lpad_button = "grip_l_touch"`, `pad.rpad_button = "grip_r_touch"`, on by
  default; `"none"` turns one off): whether each grip's touch sensor reads a resting hand
  reliably while scrolling or moving the cursor.
  DESIGN.md, Scroll.

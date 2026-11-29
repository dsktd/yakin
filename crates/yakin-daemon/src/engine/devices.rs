//! Engine methods: devices.

use super::*;

impl Engine {
    pub(super) fn device(
        &mut self,
        event: DeviceEvent,
    ) {
        match event {
            DeviceEvent::Opened(id, path) => {
                debug!("{id} opened {}", path.display());
                // A pad left from an earlier node of the same name starts over
                self.disconnect(id);
                let phys = hidraw::phys(&path);
                let link = match hidraw::product(&path) {
                    Some(ibex::PRODUCT_WIRED) => IpcLink::Wired,
                    Some(ibex::PRODUCT_BLE) => IpcLink::Bluetooth,
                    _ => IpcLink::Puck,
                };
                self.devices.insert(
                    id,
                    Device {
                        path,
                        phys,
                        battery: None,
                        wireless: false,
                        link,
                        connected: link != IpcLink::Puck,
                        lizard: None,
                        handed: false,
                        leaks: 0,
                    },
                );
                self.publish(IpcEvent::Controllers(self.status()));
                self.check();
                self.hold();
            }
            DeviceEvent::State(id, state) => {
                // Reports already on their way when the readers paused
                if self.yielded.holder().is_some() {
                    return;
                }
                // Reports from a node already closed; the status lists only open ones
                if !self.devices.contains_key(&id) {
                    debug!("{id} report from a closed node");
                    return;
                }
                if let Some(device) = self.devices.get_mut(&id)
                    && !device.connected
                {
                    device.connected = true;
                    self.publish(IpcEvent::Controllers(self.status()));
                }
                if !self.controllers.contains_key(&id) {
                    let path = self.devices.get(&id).map(|device| device.path.clone());
                    let haptics = || {
                        let path = path.as_ref()?;
                        Haptics::open(path)
                            .inspect_err(|err| warn!("{id} haptics: {err}"))
                            .ok()
                    };
                    let phys = path.as_ref().map(|path| path.display().to_string());
                    let rumble = self.config.daemon.rumble.then(haptics).flatten();
                    let pad = match Pad::new(&phys.unwrap_or(id.to_string()), rumble) {
                        Ok(pad) => pad,
                        Err(err) => {
                            warn!("{id} pad: {err}");
                            return;
                        }
                    };
                    let haptics = haptics();
                    match path.as_deref().and_then(hidraw::name) {
                        Some(name) => info!("{id} connected: {name}"),
                        None => info!("{id} connected"),
                    }
                    // A connect is no press: it never wakes the TV, as a Bluetooth controller
                    // reconnects by itself after tv:off
                    let commands = self.tv.controller_connected();
                    self.run(Some(id), commands);
                    // Left on by a binding when the link last went away: the reader only
                    // turns it off again on the link's own connect report, which not every
                    // return brings
                    if self.lizard_off && self.devices[&id].lizard == Some(true) {
                        self.set_lizard(id, false);
                    }
                    let controller = Controller {
                        pad,
                        mapper: Mapper::new(self.profile.clone()),
                        prev: ControllerState::default(),
                        nav: MenuNav::default(),
                        haptics,
                        limiter: Limiter::default(),
                        lizard: Lizard::default(),
                        lit: None,
                    };
                    self.controllers.insert(id, controller);
                    self.light();
                }
                self.subscribers
                    .retain(|subscriber| !subscriber.is_closed());
                for subscriber in &self.subscribers {
                    subscriber.state(u8::from(id), state);
                }
                if led::touched(&self.controllers[&id].prev, &state) {
                    let idle = self.config.led.idle_after();
                    let was_idle = idle.is_some_and(|after| self.touched.elapsed() >= after);
                    self.touched = Instant::now();
                    if was_idle {
                        self.light();
                    }
                }
                let close = self.menu_buttons();
                let close_keyboard = self.keyboard_buttons();
                let first = self.controllers.keys().next() == Some(&id);
                let controller = self.controllers.get_mut(&id).unwrap();
                // The menu and keyboard read the sticks as the profile does (stick.touch)
                let seen = controller.mapper.touched(&state, Instant::now());
                if self.tv.gating() {
                    let (_, commands) = self.tv.filter(
                        &controller.prev,
                        &state,
                        Vec::new(),
                        Instant::now(),
                        self.config.daemon.tv_wake(),
                    );
                    controller.prev = state;
                    self.run(Some(id), commands);
                    return;
                }
                if let Some(keyboard) = &mut self.keyboard {
                    let before = keyboard.clone();
                    let outputs = keyboard.read(
                        &controller.prev,
                        &seen,
                        &close_keyboard,
                        self.profile.haptics_menu,
                    );
                    controller.prev = state;
                    if before != *keyboard {
                        self.publish_keyboard();
                    }
                    self.perform(id, &outputs);
                    return;
                }
                if self.menu.is_some() {
                    let inputs =
                        controller
                            .nav
                            .read(&controller.prev, &seen, &close, Instant::now());
                    controller.prev = state;
                    self.navigate(id, inputs);
                    return;
                }
                // Only where the profile maps, as the gyro binding would
                if let Some(motion) = &mut self.motion
                    && first
                    && !controller.lizard.is_on()
                {
                    let held = self.profile.gyro_engaged(state.buttons);
                    motion.send(Sample::new(monotonic_micros(), state.imu).held(held));
                }
                controller
                    .mapper
                    .steam_lizard(self.config.daemon.steam_hold_lizard);
                let outputs = controller.mapper.map(&controller.prev, &state);
                let (outputs, commands) = self.tv.filter(
                    &controller.prev,
                    &state,
                    outputs,
                    Instant::now(),
                    self.config.daemon.tv_wake(),
                );
                controller.prev = state;
                if !commands.is_empty() {
                    // A standby's report may carry releases, which must go out before it
                    self.perform(id, &outputs);
                    self.run(Some(id), commands);
                    return;
                }
                let (outputs, change) = controller.lizard.filter(outputs);
                match change {
                    Some(true) => self.lizard(id, true),
                    Some(false) => self.lizard(id, false),
                    None => self.perform(id, &outputs),
                }
            }
            DeviceEvent::Battery(id, battery) => {
                debug!("{id} battery {battery:?}");
                if let Some(device) = self.devices.get_mut(&id) {
                    device.battery = Some(battery.level);
                }
                self.publish(IpcEvent::Controllers(self.status()));
            }
            DeviceEvent::Wireless(id, wireless) => {
                debug!("{id} {wireless:?}");
                if let Some(device) = self.devices.get_mut(&id) {
                    device.wireless = true;
                    match wireless {
                        Wireless::Connect => device.connected = true,
                        Wireless::Disconnect => device.connected = false,
                        Wireless::Pair | Wireless::Unknown(_) => {}
                    }
                }
                if wireless == Wireless::Disconnect {
                    // The level of a controller that left the slot would be shown for the
                    // next one
                    if let Some(device) = self.devices.get_mut(&id) {
                        device.battery = None;
                    }
                    self.disconnect(id);
                }
                self.publish(IpcEvent::Controllers(self.status()));
            }
            DeviceEvent::Lizard(id, on) => {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.lizard = Some(on);
                }
                self.publish(IpcEvent::Controllers(self.status()));
                self.hold();
            }
            DeviceEvent::Closed(id) => {
                debug!("{id} closed");
                self.devices.remove(&id);
                self.disconnect(id);
                self.publish(IpcEvent::Controllers(self.status()));
                self.hold();
            }
        }
    }

    /// Hand the controller to its own keyboard and mouse, or take it back, for a `lizard:`
    /// binding. On the way in everything yakin holds is released first; on the way out the
    /// mapper forgets what was pressed meanwhile, as none of it went out.
    pub(super) fn lizard(
        &mut self,
        id: ControllerId,
        on: bool,
    ) {
        let Some(controller) = self.controllers.get_mut(&id) else {
            return;
        };
        if on {
            let outputs = controller.mapper.release_all();
            send(
                id,
                controller,
                self.keys.as_mut(),
                self.mouse.as_mut(),
                &outputs,
            );
        } else {
            let _ = controller.mapper.release_all();
        }
        if let Some(device) = self.devices.get_mut(&id) {
            device.handed = on;
            if self.config.daemon.lizard_cue
                && let Err(err) = haptics::cue(&device.path, on)
            {
                warn!("{id} cue: {err}");
            }
        }
        self.set_lizard(id, on);
        self.publish(IpcEvent::Controllers(self.status()));
        self.hold();
    }

    /// Switch the firmware's keyboard and mouse on its node; the state is remembered only when
    /// the controller took it.
    pub(super) fn set_lizard(
        &mut self,
        id: ControllerId,
        on: bool,
    ) {
        let Some(device) = self.devices.get_mut(&id) else {
            return;
        };
        let result = Hidraw::open(&device.path).and_then(|hidraw| {
            if on {
                return hidraw.lizard_on();
            }
            if self.lizard_off {
                hidraw.lizard_off()?;
            }
            // Default settings put the IMU back to the firmware's choice
            if self.config.daemon.imu {
                hidraw.imu_on()?;
            }
            Ok(())
        });
        match result {
            Ok(()) => {
                device.lizard = Some(on);
                info!("{id} lizard {}", if on { "on" } else { "off" });
            }
            Err(err) => warn!("{id} lizard: {err}"),
        }
    }

    /// Grab the controller's own keyboard and mouse on every link yakin holds a node of, and
    /// let go of those handed over by a `lizard:` binding or yielded with the controller.
    pub(super) fn hold(&mut self) {
        let yielded = self.yielded.holder().is_some();
        let devices = &self.devices;
        self.grabs.sync(|phys| {
            let on_link = devices
                .values()
                .filter(|device| device.phys.as_deref() == Some(phys));
            let mut held = false;
            for device in on_link {
                if device.handed {
                    return false;
                }
                held = true;
            }
            held && !yielded
        });
    }

    /// Read the grabbed keyboards and mice; on a link where lizard mode should be off, input
    /// there means the firmware turned it back on: warn, count it and turn it off again.
    /// Set every controller's light as `[led]` asks for the scene, where it changed. Not while
    /// yielded: the holder owns the controller's settings then.
    pub(super) fn light(&mut self) {
        if self.yielded.holder().is_some() {
            return;
        }
        let Some(brightness) = self
            .config
            .led
            .brightness(&self.scene, self.touched.elapsed())
        else {
            return;
        };
        for (id, controller) in &mut self.controllers {
            if controller.lit == Some(brightness) {
                continue;
            }
            let Some(device) = self.devices.get(id) else {
                continue;
            };
            // Set once either way: a refused write is not retried on every tick
            controller.lit = Some(brightness);
            match Hidraw::open(&device.path).and_then(|hidraw| hidraw.led(brightness)) {
                Ok(()) => debug!("{id} light {brightness}%"),
                Err(err) => warn!("{id} light: {err}"),
            }
        }
    }

    pub(super) fn watch(&mut self) {
        let lizard_off = self.lizard_off;
        let devices = &self.devices;
        let leaks = self.grabs.read(|phys| {
            let on_link: Vec<&Device> = devices
                .values()
                .filter(|device| device.phys.as_deref() == Some(phys))
                .collect();
            lizard_off
                && !on_link.is_empty()
                && on_link
                    .iter()
                    .all(|device| !device.handed && device.lizard == Some(false))
        });
        if leaks.is_empty() {
            return;
        }
        for leak in leaks {
            warn!(
                "lizard leak on {}: {} events while lizard off; sending lizard off",
                leak.phys, leak.events
            );
            let ids: Vec<ControllerId> = self
                .devices
                .iter()
                .filter(|(_, device)| device.phys.as_deref() == Some(leak.phys.as_str()))
                .map(|(id, _)| *id)
                .collect();
            for id in ids {
                if let Some(device) = self.devices.get_mut(&id) {
                    device.leaks += 1;
                }
                self.set_lizard(id, false);
            }
        }
        self.publish(IpcEvent::Controllers(self.status()));
    }

    /// Drop the virtual pad, releasing any key it still holds.
    pub(super) fn disconnect(
        &mut self,
        id: ControllerId,
    ) {
        let Some(mut controller) = self.controllers.remove(&id) else {
            return;
        };
        let outputs = controller.mapper.release_all();
        send(
            id,
            &mut controller,
            self.keys.as_mut(),
            self.mouse.as_mut(),
            &outputs,
        );
        info!("{id} disconnected");
        // A binding's release that never came: take the keyboard and mouse back, and if the
        // link is gone already, on its next report
        let handed = self.devices.get(&id).is_some_and(|device| device.handed);
        if handed {
            if let Some(device) = self.devices.get_mut(&id) {
                device.handed = false;
                device.lizard = Some(true);
            }
            if self.lizard_off {
                self.set_lizard(id, false);
            }
            self.hold();
        }
    }
}

//! Engine methods: menu.

use super::*;

impl Engine {
    /// Run a `menu:` command, from a binding or a request.
    pub(super) fn command_menu(
        &mut self,
        command: MenuCommand,
    ) {
        match command.change(self.menu.is_some()) {
            Some(true) => self.open_menu(self.config.menu.clone()),
            Some(false) => self.close_menu(),
            None => {}
        }
    }

    /// Run a `keyboard:` command, from a binding or a request.
    pub(super) fn command_keyboard(
        &mut self,
        command: MenuCommand,
    ) {
        match command.change(self.keyboard.is_some()) {
            Some(true) => self.open_keyboard(),
            Some(false) => self.close_keyboard(),
            None => {}
        }
    }

    /// Buttons of the active profile bound to close the menu, besides B.
    pub(super) fn menu_buttons(&self) -> Vec<Button> {
        self.closing(|target| {
            matches!(
                target,
                Target::Menu(MenuCommand::Toggle | MenuCommand::Close)
            )
        })
    }

    /// Buttons of the active profile bound to close the keyboard, besides Steam.
    pub(super) fn keyboard_buttons(&self) -> Vec<Button> {
        self.closing(|target| {
            matches!(
                target,
                Target::Keyboard(MenuCommand::Toggle | MenuCommand::Close)
            )
        })
    }

    /// Buttons of the active profile whose press `closes`.
    pub(super) fn closing(
        &self,
        closes: impl Fn(&Target) -> bool,
    ) -> Vec<Button> {
        self.profile
            .buttons
            .iter()
            .filter(|(_, binding)| closes(&binding.press))
            .map(|(button, _)| *button)
            .collect()
    }

    /// Release everything the profile holds, so the menu or keyboard starts from nothing held.
    /// Toggled layers stay on; only a profile switch resets them.
    pub(super) fn release_profile(&mut self) {
        for (id, controller) in self.controllers.iter_mut() {
            let outputs = controller.mapper.hand_off();
            send(
                *id,
                controller,
                self.keys.as_mut(),
                self.mouse.as_mut(),
                &outputs,
            );
            controller.nav = MenuNav::default();
        }
    }

    /// Hand the controllers to `menu`, focused on its first item.
    pub(super) fn open_menu(
        &mut self,
        menu: Menu,
    ) {
        self.close_keyboard();
        self.release_profile();
        info!("Menu open");
        self.menu = Some(Menu { focus: 0, ..menu });
        self.publish_menu();
    }

    pub(super) fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            info!("Menu closed");
            self.publish_menu();
        }
    }

    pub(super) fn publish_menu(&mut self) {
        self.publish(IpcEvent::Menu(self.menu.as_ref().map(IpcMenu::from)));
    }

    /// Hand the controllers to the on-screen keyboard.
    pub(super) fn open_keyboard(&mut self) {
        self.close_menu();
        self.release_profile();
        info!("Keyboard open");
        self.keyboard = Some(Keyboard::default());
        self.publish_keyboard();
    }

    pub(super) fn close_keyboard(&mut self) {
        if self.keyboard.take().is_some() {
            info!("Keyboard closed");
            self.publish_keyboard();
        }
    }

    pub(super) fn publish_keyboard(&mut self) {
        self.publish(IpcEvent::Keyboard(
            self.keyboard.as_ref().map(IpcKeyboard::from),
        ));
    }

    /// Move the menu's focus, or fire its item as controller `id` and close it; both tick at
    /// `haptics.menu`, a move on the left (D-pad, stick), firing on the right (A, pad, trigger).
    pub(super) fn navigate(
        &mut self,
        id: ControllerId,
        inputs: Vec<MenuInput>,
    ) {
        let haptics = self.profile.haptics_menu;
        for input in inputs {
            let Some(menu) = &mut self.menu else {
                return;
            };
            match input {
                MenuInput::Move(direction) => {
                    if menu.move_focus(direction) {
                        self.publish_menu();
                        let tick = Output::haptic(Side::Left, haptics, TICK_MS);
                        self.perform(id, &Vec::from_iter(tick));
                    }
                }
                MenuInput::Activate => {
                    let target = menu.activate().cloned();
                    let tick = Output::haptic(Side::Right, haptics, TICK_MS);
                    self.perform(id, &Vec::from_iter(tick));
                    self.close_menu();
                    if let Some(target) = target {
                        info!("Menu {target}");
                        self.perform(id, &tap_outputs(&target));
                    }
                }
                MenuInput::Close => self.close_menu(),
            }
        }
    }
}

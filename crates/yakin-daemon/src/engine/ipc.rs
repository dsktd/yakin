//! Engine methods: ipc.

use super::*;

impl Engine {
    pub(super) fn request(
        &mut self,
        request: IpcRequest,
    ) -> Result<IpcResponse> {
        match request {
            IpcRequest::Status => {
                let profiles = self.profiles();
                let tunings = profiles
                    .iter()
                    .map(|name| Ok(tuning(name, &self.config.get(name)?)))
                    .collect::<Result<_>>()?;
                Ok(IpcResponse::Status(IpcStatus {
                    profile: self.active.clone(),
                    controllers: self.status(),
                    profiles,
                    tunings,
                    yielded: self.holder(),
                    auto: self.auto(),
                    desktop: self.desktop.name(),
                }))
            }
            IpcRequest::Activate(name) => {
                let profile = self.config.get(&name)?;
                self.hold_pick(&name);
                self.activate(name, profile);
                Ok(IpcResponse::Ok)
            }
            IpcRequest::Reload => {
                let (_, config, skipped) = self.layers.load_lenient()?;
                for warning in skipped {
                    warn!("{warning}");
                }
                self.apply(config)?;
                Ok(IpcResponse::Ok)
            }
            IpcRequest::Tune(tuning) => {
                self.tune(&tuning)?;
                self.unsaved.insert(tuning.profile.clone(), Instant::now());
                self.publish(IpcEvent::Tuning(tuning));
                Ok(IpcResponse::Ok)
            }
            IpcRequest::GetConfig => Ok(IpcResponse::Config(Box::new(self.config_file()?))),
            IpcRequest::SetConfig(toml) => {
                let config = self.layers.save(&toml)?;
                self.apply(config)?;
                self.publish(IpcEvent::Config(Box::new(self.config_file()?)));
                Ok(IpcResponse::Ok)
            }
            IpcRequest::Vocabulary => Ok(IpcResponse::Vocabulary(Vocabulary::new())),
            IpcRequest::Reclaim => {
                if self.yielded.holder().is_some() {
                    self.reclaim()?;
                    info!("Reclaimed the controller: asked to");
                }
                Ok(IpcResponse::Ok)
            }
            IpcRequest::ControllerOff => {
                self.run(None, vec![Command::ControllersOff]);
                let fact = Fact::TvPower(TvPower::Standby, Source::Hook);
                let commands = self.tv.fact(&fact, Instant::now());
                self.run(None, commands);
                Ok(IpcResponse::Ok)
            }
            IpcRequest::Menu(command) => {
                // Yielded there is no controller to drive it, and reclaiming would land in it
                if command.change(self.menu.is_some()) == Some(true) {
                    self.ensure_held()?;
                }
                self.command_menu(command);
                Ok(IpcResponse::Ok)
            }
            IpcRequest::ShowMenu(toml) => {
                let menu = Menu::try_from(&toml)?;
                self.ensure_held()?;
                self.open_menu(menu);
                Ok(IpcResponse::Ok)
            }
            IpcRequest::Keyboard(command) => {
                if command.change(self.keyboard.is_some()) == Some(true) {
                    self.ensure_held()?;
                }
                self.command_keyboard(command);
                Ok(IpcResponse::Ok)
            }
            // The event loop answers it once the commands are done
            IpcRequest::Sleep(_) => Err(anyhow!("Sleep is not a plain request")),
            // The server answers it itself and sends a Subscriber instead
            IpcRequest::Subscribe => Err(anyhow!("Subscribe is not a request")),
        }
    }

    pub(super) fn config_file(&self) -> Result<IpcConfig> {
        self.layers.ipc_config()
    }

    pub(super) fn status(&self) -> Vec<IpcController> {
        self.devices
            .iter()
            .map(|(id, device)| IpcController {
                id: u8::from(*id),
                path: device.path.display().to_string(),
                battery: device.battery,
                wireless: device.wireless,
                link: device.link,
                connected: device.connected,
                lizard: device.lizard,
                leaks: device.leaks,
                mouse: device.handed,
            })
            .collect()
    }
}

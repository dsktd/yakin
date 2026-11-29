//! `[led]`: the controller's light follows the screen, by rules on the focused app and
//! workspace, dimmed while the pad lies idle.
//!
//! Brightness only: `SETTING_LED_USER_BRIGHTNESS` is the one light setting hid-steam and SDL
//! know. No colour report of the 2026 controller is known.

use std::time::Duration;

use anyhow::anyhow;
use bincode::Decode;
use bincode::Encode;
use regex::Regex;
use serde::Deserialize;
use serde::Serialize;

use crate::Result;
use crate::desktop::Scene;
use crate::state::ControllerState;
use crate::state::Stick;
use crate::state::Trackpad;

/// Brightness is a percentage.
pub const MAX: u8 = 100;

/// `[led]` as written.
#[derive(Encode, Decode, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct LedToml {
    pub enabled: bool,
    /// Brightness when no rule matches; none leaves the light as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<u8>,
    /// Brightness while a window or workspace asks for attention.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub urgent: Option<u8>,
    /// Brightness once no button, stick, trigger or pad moved for `idle_s`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_s: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rule: Vec<LedRuleToml>,
}

/// One `[[led.rule]]`: regexes on the focused app id and the focused workspace (its name, else
/// its number), both that are given must match.
#[derive(Encode, Decode, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct LedRuleToml {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    pub brightness: u8,
}

#[derive(Clone, Debug)]
struct Rule {
    app_id: Option<Regex>,
    workspace: Option<Regex>,
    brightness: u8,
}
impl Rule {
    fn matches(
        &self,
        scene: &Scene,
    ) -> bool {
        let app_id = scene.focus.as_ref().map_or("", |window| &window.app_id);
        let is =
            |regex: &Option<Regex>, text: &str| regex.as_ref().is_none_or(|r| r.is_match(text));
        is(&self.app_id, app_id) && is(&self.workspace, &scene.workspace)
    }
}

/// `[led]` with its regexes compiled.
#[derive(Clone, Debug, Default)]
pub struct Led {
    pub enabled: bool,
    default: Option<u8>,
    urgent: Option<u8>,
    /// The idle brightness and after how long, when both are set.
    idle: Option<(u8, Duration)>,
    rules: Vec<Rule>,
}
impl Led {
    /// The brightness the scene asks for: idle, then urgent, then the first matching rule,
    /// then the default. None leaves the light alone.
    pub fn brightness(
        &self,
        scene: &Scene,
        idle_for: Duration,
    ) -> Option<u8> {
        if !self.enabled {
            return None;
        }
        if let Some((brightness, after)) = self.idle
            && idle_for >= after
        {
            return Some(brightness);
        }
        if scene.urgent
            && let Some(brightness) = self.urgent
        {
            return Some(brightness);
        }
        self.rules
            .iter()
            .find(|rule| rule.matches(scene))
            .map(|rule| rule.brightness)
            .or(self.default)
    }

    /// How long without input dims the light, if it does.
    pub fn idle_after(&self) -> Option<Duration> {
        self.idle.filter(|_| self.enabled).map(|(_, after)| after)
    }
}
impl PartialEq for Led {
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        let rules = |led: &Self| {
            led.rules
                .iter()
                .map(|rule| {
                    (
                        rule.app_id.as_ref().map(|r| r.as_str().to_string()),
                        rule.workspace.as_ref().map(|r| r.as_str().to_string()),
                        rule.brightness,
                    )
                })
                .collect::<Vec<_>>()
        };
        self.enabled == other.enabled
            && self.default == other.default
            && self.urgent == other.urgent
            && self.idle == other.idle
            && rules(self) == rules(other)
    }
}
impl TryFrom<&LedToml> for Led {
    type Error = anyhow::Error;

    fn try_from(toml: &LedToml) -> Result<Self> {
        let level = |field: &str, brightness: u8| {
            if brightness > MAX {
                return Err(anyhow!("{field}: brightness {brightness} is over {MAX}"));
            }
            Ok(brightness)
        };
        let compile = |field: String, source: &Option<String>| {
            source
                .as_deref()
                .map(|source| Regex::new(source).map_err(|err| anyhow!("{field}: {err}")))
                .transpose()
        };
        let mut rules = Vec::new();
        for (index, rule) in toml.rule.iter().enumerate() {
            rules.push(Rule {
                app_id: compile(format!("led.rule.{index}.app_id"), &rule.app_id)?,
                workspace: compile(format!("led.rule.{index}.workspace"), &rule.workspace)?,
                brightness: level(&format!("led.rule.{index}"), rule.brightness)?,
            });
        }
        let idle = match (toml.idle, toml.idle_s) {
            (Some(brightness), Some(secs)) => Some((
                level("led.idle", brightness)?,
                Duration::from_secs(secs.into()),
            )),
            (None, None) => None,
            _ => return Err(anyhow!("led.idle and led.idle_s go together")),
        };
        Ok(Self {
            enabled: toml.enabled,
            default: toml.default.map(|b| level("led.default", b)).transpose()?,
            urgent: toml.urgent.map(|b| level("led.urgent", b)).transpose()?,
            idle,
            rules,
        })
    }
}

/// Stick and trigger moves smaller than this are noise, not a touch.
const NOISE: i32 = 2048;

/// Whether `next` is a touch of the pad since `prev`: a button, a pad touched or pressed, a
/// stick or trigger moved past [`NOISE`]. Not the IMU, which moves as the pad lies on a table.
pub fn touched(
    prev: &ControllerState,
    next: &ControllerState,
) -> bool {
    let moved = |a: i32, b: i32| (a - b).abs() > NOISE;
    let stick = |a: Stick, b: Stick| moved(a.x.into(), b.x.into()) || moved(a.y.into(), b.y.into());
    let pad = |a: Trackpad, b: Trackpad| a.touched != b.touched || a.pressed != b.pressed;
    prev.buttons != next.buttons
        || moved(prev.lt.into(), next.lt.into())
        || moved(prev.rt.into(), next.rt.into())
        || stick(prev.lstick, next.lstick)
        || stick(prev.rstick, next.rstick)
        || pad(prev.lpad, next.lpad)
        || pad(prev.rpad, next.rpad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Window;

    fn led(text: &str) -> Result<Led> {
        let toml: LedToml = toml::from_str(text)?;
        Led::try_from(&toml)
    }

    fn scene(
        app_id: Option<&str>,
        workspace: &str,
        urgent: bool,
    ) -> Scene {
        Scene {
            focus: app_id.map(|app_id| Window {
                id: 1,
                app_id: app_id.to_string(),
                title: String::new(),
            }),
            workspace: workspace.to_string(),
            urgent,
        }
    }

    const RULES: &str = r#"
        enabled = true
        default = 60
        urgent = 100
        idle = 5
        idle_s = 300
        [[rule]]
        app_id = "^steam_app_"
        brightness = 20
        [[rule]]
        workspace = "^media$"
        brightness = 0
        [[rule]]
        app_id = "^firefox$"
        workspace = "^2$"
        brightness = 80
    "#;

    const NOW: Duration = Duration::ZERO;

    #[test]
    fn first_matching_rule_wins() {
        let led = led(RULES).unwrap();
        assert_eq!(
            led.brightness(&scene(Some("steam_app_1"), "media", false), NOW),
            Some(20)
        );
        assert_eq!(
            led.brightness(&scene(Some("mpv"), "media", false), NOW),
            Some(0)
        );
        assert_eq!(led.brightness(&scene(None, "media", false), NOW), Some(0));
        assert_eq!(
            led.brightness(&scene(Some("firefox"), "2", false), NOW),
            Some(80)
        );
        assert_eq!(
            led.brightness(&scene(Some("firefox"), "3", false), NOW),
            Some(60)
        );
        assert_eq!(led.brightness(&scene(None, "", false), NOW), Some(60));
    }

    #[test]
    fn idle_then_urgent_win_over_rules() {
        let led = led(RULES).unwrap();
        let game = scene(Some("steam_app_1"), "1", true);
        assert_eq!(led.brightness(&game, NOW), Some(100));
        assert_eq!(led.brightness(&game, Duration::from_secs(299)), Some(100));
        assert_eq!(led.brightness(&game, Duration::from_secs(300)), Some(5));
        assert_eq!(led.idle_after(), Some(Duration::from_secs(300)));
    }

    #[test]
    fn off_or_unset_leaves_the_light_alone() {
        let all = scene(Some("foot"), "1", true);
        assert_eq!(led("").unwrap().brightness(&all, NOW), None);
        let off = led(&RULES.replace("enabled = true", "enabled = false")).unwrap();
        assert_eq!(off.brightness(&all, Duration::MAX), None);
        assert_eq!(off.idle_after(), None);
        let bare = led("enabled = true").unwrap();
        assert_eq!(bare.brightness(&all, Duration::MAX), None);
    }

    #[test]
    fn bad_config_fails() {
        assert!(led("default = 101").is_err());
        assert!(led("idle = 5").is_err());
        assert!(led("idle_s = 5").is_err());
        assert!(led("[[rule]]\napp_id = \"(\"\nbrightness = 1").is_err());
        assert!(led("[[rule]]\nbrightness = 200").is_err());
        assert!(led("colour = \"red\"").is_err());
    }

    #[test]
    fn imu_alone_is_no_touch() {
        let prev = ControllerState::default();
        let mut next = prev;
        next.seq = 9;
        next.imu.gyro[0] = 40;
        next.lstick.x = 300;
        next.lt = 100;
        assert!(!touched(&prev, &next));
        next.lt = 9000;
        assert!(touched(&prev, &next));
        let mut pad = prev;
        pad.rpad.touched = true;
        assert!(touched(&prev, &pad));
    }
}

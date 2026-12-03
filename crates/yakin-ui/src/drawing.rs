//! The controller drawing with the live input on it. The views are baked in and shown with their
//! look written onto their elements, what is pressed by element id (Blitz hands an SVG to usvg,
//! which sees none of the page's stylesheet), and the stick, pad and trigger positions are
//! drawn on an overlay in the same coordinate space. No `<style>`: see tests/blitz.rs.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use dioxus::prelude::*;
use yakin_core::state::ControllerState;

/// Traced from Valve's reference drawing by `just assets` (cad/views.py, see NOTICE), linked
/// into ui/assets: the top edge above the face, and the back seen from behind.
const FRONT: &str = include_str!("../../../ui/assets/map-front.svg");
const BACK: &str = include_str!("../../../ui/assets/map-back.svg");
const AXIS: f32 = 32767.0;
const TRIGGER: f32 = 32767.0;

/// Element id to bit of the button field (yakin_core::state::Button).
const BUTTONS: [(&str, u32); 22] = [
    ("btn-a", 0),
    ("btn-b", 1),
    ("btn-x", 2),
    ("btn-y", 3),
    ("btn-qam", 4),
    ("rstick", 5),
    ("btn-menu", 6),
    ("grip-r1", 7),
    ("grip-r2", 8),
    ("rb", 9),
    ("dpad-down", 10),
    ("dpad-right", 11),
    ("dpad-left", 12),
    ("dpad-up", 13),
    ("btn-view", 14),
    ("lstick", 15),
    ("btn-steam", 16),
    ("grip-l1", 17),
    ("grip-l2", 18),
    ("lb", 19),
    ("rpad", 22),
    ("lpad", 26),
];
/// Element id to bit of a touch sensor: a lighter highlight than a press.
const TOUCH: [(&str, u32); 4] = [
    ("rstick", 20),
    ("lstick", 24),
    ("grip-r-touch", 28),
    ("grip-l-touch", 29),
];
/// Every element that stands for an input; the triggers have no button bit.
pub const INPUTS: [&str; 26] = [
    "btn-a",
    "btn-b",
    "btn-x",
    "btn-y",
    "btn-qam",
    "btn-menu",
    "btn-view",
    "btn-steam",
    "dpad-up",
    "dpad-down",
    "dpad-left",
    "dpad-right",
    "lstick",
    "rstick",
    "lpad",
    "rpad",
    "lb",
    "rb",
    "lt",
    "rt",
    "grip-l1",
    "grip-l2",
    "grip-r1",
    "grip-r2",
    "grip-l-touch",
    "grip-r-touch",
];

/// The colours drawn into the SVG, where the page's variables do not reach: lines, pressed
/// and touched controls, the stick and pad dots.
const LINE: &str = "#8a8a8a";
pub const ON: &str = "#4fa3ff";
pub const DOT: &str = "#ffb347";

/// Which side of the controller the drawing shows.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub enum Side {
    /// The face, with the top edge (bumpers and triggers) above it.
    #[default]
    Front,
    /// The back from behind: the back buttons and grips, the right handle on the left.
    Back,
}
impl Side {
    pub fn source(self) -> &'static str {
        match self {
            Side::Front => FRONT,
            Side::Back => BACK,
        }
    }

    pub fn view(self) -> &'static View {
        static VIEWS: LazyLock<[View; 2]> = LazyLock::new(|| [View::new(FRONT), View::new(BACK)]);
        &VIEWS[self as usize]
    }
}

/// The drawing with its look on its elements: outlines, and the lit elements filled.
pub fn svg(
    side: Side,
    on: &[&str],
    touch: &[&str],
) -> String {
    let mut svg = side.source().replacen(
        "<svg ",
        &format!(r#"<svg fill="none" stroke="{LINE}" stroke-width="2" "#),
        1,
    );
    for (class, look) in [
        ("detail", r#"stroke-width="1""#.to_owned()),
        ("glyph", format!(r#"fill="{LINE}" stroke="none""#)),
        ("touch", r#"stroke-dasharray="6 4""#.to_owned()),
    ] {
        let at = format!(r#"class="{class}""#);
        svg = svg.replace(&at, &format!("{at} {look}"));
    }
    let mut light = |id: &str, style: &str| {
        let at = format!(r#"id="{id}""#);
        svg = svg.replacen(&at, &format!(r#"{at} style="{style}""#), 1);
    };
    for id in on {
        light(id, &format!("fill: {ON}; fill-opacity: 0.6; stroke: {ON}"));
    }
    for id in touch {
        light(id, &format!("fill: {ON}; fill-opacity: 0.2"));
    }
    svg
}

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Bbox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One side's drawing as the overlay needs it: its size, and the box and outline of every
/// input on it. Only finite, non-empty shapes are kept, so nothing drawn from it is NaN.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub width: f32,
    pub height: f32,
    pub boxes: BTreeMap<&'static str, Bbox>,
    /// The `d` of the inputs drawn as paths, for the trigger fill.
    pub paths: BTreeMap<&'static str, String>,
}
impl View {
    fn new(source: &str) -> Self {
        let Ok(tree) = usvg::Tree::from_str(source, &usvg::Options::default()) else {
            return View::default();
        };
        let mut view = View {
            width: tree.size().width(),
            height: tree.size().height(),
            ..View::default()
        };
        for id in INPUTS {
            let Some(rect) = tree.node_by_id(id).map(|node| node.abs_bounding_box()) else {
                continue;
            };
            let bbox = Bbox {
                x: rect.x(),
                y: rect.y(),
                width: rect.width(),
                height: rect.height(),
            };
            let values = [bbox.x, bbox.y, bbox.width, bbox.height];
            if values.iter().all(|v| v.is_finite()) && bbox.width > 0.0 && bbox.height > 0.0 {
                view.boxes.insert(id, bbox);
                if let Some(d) = path_data(source, id) {
                    view.paths.insert(id, d);
                }
            }
        }
        view
    }
}

/// The `d` of the element with this id, if it is a path whose numbers are all finite.
fn path_data(
    source: &str,
    id: &str,
) -> Option<String> {
    let start = source.find(&format!("<path id=\"{id}\""))?;
    let tag = &source[start..start + source[start..].find("/>")?];
    let from = tag.find(" d=\"")? + 4;
    let d = &tag[from..from + tag[from..].find('"')?];
    let lower = d.to_ascii_lowercase();
    let finite = !lower.contains("nan")
        && !lower.contains("inf")
        && d.split(|c: char| c.is_ascii_alphabetic() || c == ',' || c == ' ')
            .filter(|n| !n.is_empty())
            .all(|n| n.parse::<f32>().is_ok_and(f32::is_finite));
    finite.then(|| d.to_string())
}

/// The element ids `state` presses and touches.
pub fn lit(state: &ControllerState) -> (Vec<&'static str>, Vec<&'static str>) {
    let bits = state.buttons.bits();
    let lit = |table: &[(&'static str, u32)]| -> Vec<&'static str> {
        table
            .iter()
            .filter(|(_, bit)| (bits >> bit) & 1 == 1)
            .map(|(id, _)| *id)
            .collect()
    };
    (lit(&BUTTONS), lit(&TOUCH))
}

/// A dot in the element's box at a stick or pad position (y up), as the overlay draws it.
fn dot(
    bbox: &Bbox,
    x: i16,
    y: i16,
) -> (f32, f32, f32) {
    let cx = bbox.x + (x as f32 + AXIS) / (2.0 * AXIS) * bbox.width;
    let cy = bbox.y + (1.0 - (y as f32 + AXIS) / (2.0 * AXIS)) * bbox.height;
    (cx, cy, (bbox.width.min(bbox.height) / 10.0).max(4.0))
}

#[component]
pub fn Drawing(
    state: ReadSignal<ControllerState>,
    yielded: bool,
    #[props(default)] side: Side,
) -> Element {
    let view = side.view();
    // The SVG is parsed again only when what is lit changes
    let lit = use_memo(move || lit(&state.read()));
    let drawing = use_memo(use_reactive!(|side| {
        let (on, touch) = lit();
        svg(side, &on, &touch)
    }));
    let state = state.read();
    let dots = [
        ("lpad", state.lpad.x, state.lpad.y, state.lpad.touched),
        ("rpad", state.rpad.x, state.rpad.y, state.rpad.touched),
        ("lstick", state.lstick.x, state.lstick.y, true),
        ("rstick", state.rstick.x, state.rstick.y, true),
    ];
    let fills = [("lt", state.lt), ("rt", state.rt)];
    let view_box = format!("0 0 {} {}", view.width, view.height);
    let ratio = format!("aspect-ratio: {} / {}", view.width, view.height);
    rsx! {
        div {
            id: "drawing",
            class: if yielded { "yielded" },
            style: ratio,
            div { class: "layer", dangerous_inner_html: drawing() }
            svg { class: "layer overlay", view_box,
                for (id, x, y, shown) in dots {
                    if shown {
                        if let Some(bbox) = view.boxes.get(id) {
                            {
                                let (cx, cy, r) = dot(bbox, x, y);
                                rsx! { circle { cx, cy, r, fill: DOT } }
                            }
                        }
                    }
                }
                for (id, value) in fills {
                    if let Some(d) = view.paths.get(id) {
                        if value > 0 {
                            path { d: d.clone(), fill: ON, fill_opacity: 0.15 + 0.6 * (value as f32 / TRIGGER).min(1.0) }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use yakin_core::state::Button;

    use super::*;

    /// The element a button's name is drawn as: `lstick_click` is the stick.
    fn element(source: &str) -> String {
        match source {
            "a" | "b" | "x" | "y" | "menu" | "view" | "steam" => format!("btn-{source}"),
            "quick" => "btn-qam".to_string(),
            _ if source.starts_with("grip_") || source.starts_with("dpad_") => {
                source.replace('_', "-")
            }
            _ => source.split('_').next().unwrap_or(source).to_string(),
        }
    }

    fn finite(bbox: &Bbox) -> bool {
        [bbox.x, bbox.y, bbox.width, bbox.height]
            .iter()
            .all(|v| v.is_finite())
            && bbox.width > 0.0
            && bbox.height > 0.0
    }

    #[test]
    fn test_svg_lights_by_attribute_without_style_element() {
        let svg = svg(Side::Front, &["btn-a"], &["rstick"]);
        assert!(!svg.contains("<style"), "Blitz panics on a dropped <style>");
        assert!(svg.starts_with(&format!(r#"<svg fill="none" stroke="{LINE}""#)));
        assert!(svg.contains(&format!(
            r#"id="btn-a" style="fill: {ON}; fill-opacity: 0.6; stroke: {ON}""#
        )));
        assert!(svg.contains(&format!(
            r#"id="rstick" style="fill: {ON}; fill-opacity: 0.2""#
        )));
        assert_eq!(
            svg.matches("stroke-dasharray").count(),
            FRONT.matches(r#"class="touch""#).count()
        );
    }

    #[test]
    fn test_every_input_has_a_finite_shape() {
        for side in [Side::Front, Side::Back] {
            let view = side.view();
            assert!(
                view.width > 0.0 && view.height > 0.0,
                "{side:?} has no size"
            );
            assert!(view.boxes.values().all(finite));
        }
        let back = ["grip-l1", "grip-l2", "grip-r1", "grip-r2"];
        for id in INPUTS {
            let side = if back.contains(&id) {
                Side::Back
            } else {
                Side::Front
            };
            let bbox = side.view().boxes.get(id);
            assert!(
                bbox.is_some_and(finite),
                "{id} has no shape on the {side:?}"
            );
        }
        for side in [Side::Front, Side::Back] {
            let view = side.view();
            for (id, bbox) in &view.boxes {
                let inside = bbox.x >= 0.0
                    && bbox.y >= 0.0
                    && bbox.x + bbox.width <= view.width
                    && bbox.y + bbox.height <= view.height;
                assert!(inside, "{id} is outside the {side:?} drawing");
            }
        }
    }

    #[test]
    fn test_curved_inputs_keep_their_outline() {
        let front = Side::Front.view();
        for id in ["lt", "rt", "lb", "rb", "lpad", "rpad", "grip-l-touch"] {
            let d = front.paths.get(id).unwrap();
            assert!(d.contains('C') || d.contains('A'), "{id} is not curved");
        }
        assert_eq!(path_data("<path id=\"x\" d=\"M0,0 LNaN,1 Z\"/>", "x"), None);
        assert!(path_data("<path id=\"x\" d=\"M0,0 C1,1 2,2 3,3 Z\"/>", "x").is_some());
    }

    #[test]
    fn test_dots_are_finite_at_the_extremes() {
        let view = Side::Front.view();
        for id in ["lpad", "rpad", "lstick", "rstick"] {
            for (x, y) in [(i16::MIN, i16::MIN), (i16::MAX, i16::MAX), (0, 0)] {
                let (cx, cy, r) = dot(&view.boxes[id], x, y);
                assert!(
                    cx.is_finite() && cy.is_finite() && r > 0.0,
                    "{id} at {x},{y}"
                );
            }
        }
    }

    #[test]
    fn test_every_button_is_drawn() {
        for button in Button::ALL {
            let id = element(button.name());
            assert!(INPUTS.contains(&id.as_str()), "{} -> {id}", button.name());
        }
    }
}

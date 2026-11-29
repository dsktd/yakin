//! `probe settings`: read settings back from each controller, sending only `GET_*` commands.

use std::path::PathBuf;

use anyhow::anyhow;
use yakin_core::Result;
use yakin_core::device::hidraw;
use yakin_core::device::hidraw::Hidraw;
use yakin_core::device::holders;
use yakin_core::device::ibex;
use yakin_core::device::ibex::Reply;

/// The settings read back, by name.
const SETTINGS: [(u8, &str); 5] = [
    (ibex::SETTING_LIZARD_MODE, "lizard_mode"),
    (ibex::SETTING_LEFT_TRACKPAD_MODE, "left_trackpad_mode"),
    (ibex::SETTING_RIGHT_TRACKPAD_MODE, "right_trackpad_mode"),
    (ibex::SETTING_IMU_MODE, "imu_mode"),
    (ibex::SETTING_STEAM_WATCHDOG_ENABLE, "steam_watchdog_enable"),
];

pub fn settings(path: Option<PathBuf>) -> Result<()> {
    let paths = match path {
        Some(path) => vec![path],
        None => hidraw::scan(),
    };
    if paths.is_empty() {
        return Err(anyhow!("No Steam Controller hidraw node found"));
    }
    let held = holders::holders(holders::PROC.as_ref(), &paths);
    if let Some(holder) = held.first() {
        return Err(anyhow!(
            "{} (pid {}) has the controller open; stop it first \
             (sudo systemctl stop yakin), then run this again",
            holder.comm,
            holder.pid
        ));
    }
    for path in paths {
        println!("{}", path.display());
        let hidraw = Hidraw::open(&path)?;
        probe(&hidraw);
    }
    Ok(())
}

/// Every query on one node; a failed one is printed and the next tried.
fn probe(hidraw: &Hidraw) {
    let settings: Vec<u8> = SETTINGS.iter().flat_map(|&(id, _)| [id, 0, 0]).collect();
    let queries: [(&str, u8, &[u8]); 4] = [
        ("settings", ibex::ID_GET_SETTINGS_VALUES, &settings),
        ("mappings", ibex::ID_GET_DIGITAL_MAPPINGS, &[0]),
        ("attributes", ibex::ID_GET_ATTRIBUTES_VALUES, &[]),
        (
            "serial",
            ibex::ID_GET_STRING_ATTRIBUTE,
            &[ibex::ATTRIB_STR_UNIT_SERIAL],
        ),
    ];
    for (name, cmd, payload) in queries {
        let report = match hidraw.get(cmd, payload) {
            Ok(report) => report,
            Err(err) => {
                println!("  {name} {cmd:#04x}: {err}");
                continue;
            }
        };
        println!("  {name} raw {}", hex(&report));
        match Reply::parse(&report, cmd) {
            Ok(reply) => println!("  {name} {}", decoded(&reply)),
            Err(err) => println!("  {name} undecoded: {err}"),
        }
    }
}

fn decoded(reply: &Reply) -> String {
    match reply.cmd {
        ibex::ID_GET_SETTINGS_VALUES => reply
            .settings()
            .iter()
            .map(|&(id, value)| {
                let name = SETTINGS
                    .iter()
                    .find(|&&(known, _)| known == id)
                    .map_or("?", |&(_, name)| name);
                format!("{name}({id})={value:#06x}")
            })
            .collect::<Vec<_>>()
            .join(" "),
        ibex::ID_GET_DIGITAL_MAPPINGS => match reply.no_mappings() {
            true => "none (cleared)".to_string(),
            false => format!("present: {}", hex(reply.payload)),
        },
        ibex::ID_GET_ATTRIBUTES_VALUES => reply
            .attributes()
            .iter()
            .map(|(tag, value)| format!("{tag}={value:#010x}"))
            .collect::<Vec<_>>()
            .join(" "),
        _ => format!("{:?}", reply.string()),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

//! Config files laid over each other: a baseline, then drop-ins in file name order.

use anyhow::anyhow;
use serde::Deserialize;
use toml::Table;
use toml::Value;

use crate::Result;
use crate::profile::ConfigToml;

/// Lay `over` onto `base`: tables merge key by key, chord arrays by their `hold` (see
/// [`merge_chords`]), any other value (arrays too) replaces.
pub fn merge(
    base: &mut Table,
    over: Table,
) {
    let inherits = base.contains_key("base") || over.contains_key("base");
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(over)) => merge(base, over),
            (Some(Value::Array(base)), Value::Array(over)) if key == "chord" => {
                merge_chords(base, over, inherits);
            }
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Lay one layer's chords onto the layers below, matching by `hold`: a chord on a hold below
/// merges into it button by button, later wins; one on a new hold is added. `remove = true`
/// drops the chord below and `remove = ["a"]` those members of it, which is how a layer
/// deletes what a lower one set. A profile with a `base` keeps the marker too (`inherits`),
/// so the base's chord goes with it, see [`crate::inherit`].
fn merge_chords(
    chords: &mut Vec<Value>,
    over: Vec<Value>,
    inherits: bool,
) {
    let below = chords.len();
    for chord in over {
        let Value::Table(mut chord) = chord else {
            chords.push(chord);
            continue;
        };
        let remove = chord.remove("remove");
        let at = chords[..below]
            .iter()
            .position(|lower| lower.get("hold") == chord.get("hold"));
        let marker = |hold: Option<&Value>, remove: Value| {
            let mut table = Table::new();
            table.insert(
                "hold".into(),
                hold.cloned().unwrap_or(Value::Boolean(false)),
            );
            table.insert("remove".into(), remove);
            Value::Table(table)
        };
        match (remove, at) {
            (Some(Value::Boolean(true)), Some(at)) => {
                chords[at] = if inherits {
                    marker(chord.get("hold"), Value::Boolean(true))
                } else {
                    Value::Boolean(false)
                };
            }
            (Some(Value::Boolean(true)), None) => {
                if inherits {
                    chords.push(marker(chord.get("hold"), Value::Boolean(true)));
                }
            }
            (remove, Some(at)) => {
                let Value::Table(lower) = &mut chords[at] else {
                    continue;
                };
                // A chord that was removed comes back on its own members
                if lower.get("remove") == Some(&Value::Boolean(true)) {
                    lower.remove("remove");
                }
                if let Some(Value::Array(members)) = remove {
                    for member in members.iter().filter_map(Value::as_str) {
                        lower.remove(member);
                    }
                    if inherits {
                        let mut all = match lower.remove("remove") {
                            Some(Value::Array(all)) => all,
                            _ => Vec::new(),
                        };
                        all.extend(members);
                        lower.insert("remove".into(), Value::Array(all));
                    }
                }
                merge(lower, chord);
            }
            (remove, None) => {
                if let Some(remove) = remove
                    && (inherits || !matches!(remove, Value::Array(_)))
                {
                    chord.insert("remove".into(), remove);
                }
                chords.push(Value::Table(chord));
            }
        }
    }
    chords.retain(Value::is_table);
}

/// The smallest table that [`merge`]s `base` into `over`, for the keys `over` has: equal values
/// are left out, tables are compared key by key and dropped when nothing in them differs.
pub fn diff(
    base: &Table,
    over: &Table,
) -> Table {
    let mut out = Table::new();
    for (key, value) in over {
        match (base.get(key), value) {
            (Some(Value::Table(base)), Value::Table(over)) => {
                let inner = diff(base, over);
                if !inner.is_empty() {
                    out.insert(key.clone(), Value::Table(inner));
                }
            }
            (Some(Value::Array(base)), Value::Array(over)) if key == "chord" => {
                let inner = diff_chords(base, over);
                if !inner.is_empty() {
                    out.insert(key.clone(), Value::Array(inner));
                }
            }
            (Some(base), value) if base == value => {}
            (_, value) => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    out
}

/// The chords that [`merge_chords`] lays onto `base` to get `over`: changed or added members,
/// `remove` for what `over` dropped, `remove = true` for a hold it dropped whole. Chords on one
/// hold in `base` stay together, so a hold repeated in `over` is replaced as a whole.
fn diff_chords(
    base: &[Value],
    over: &[Value],
) -> Vec<Value> {
    let hold = |chord: &Value| chord.get("hold").cloned();
    let mut out = Vec::new();
    for lower in base {
        if !over.iter().any(|chord| hold(chord) == hold(lower)) {
            let mut table = Table::new();
            table.insert("hold".into(), hold(lower).unwrap_or(Value::Boolean(false)));
            table.insert("remove".into(), Value::Boolean(true));
            out.push(Value::Table(table));
        }
    }
    for chord in over {
        let (Value::Table(chord_table), Some(lower)) =
            (chord, base.iter().find(|lower| hold(lower) == hold(chord)))
        else {
            out.push(chord.clone());
            continue;
        };
        let Value::Table(lower) = lower else {
            out.push(chord.clone());
            continue;
        };
        let mut changes = diff(lower, chord_table);
        let gone: Vec<Value> = lower
            .keys()
            .filter(|key| *key != "hold" && *key != "remove" && !chord_table.contains_key(*key))
            .map(|key| Value::String(key.clone()))
            .collect();
        if !gone.is_empty() {
            changes.insert("remove".into(), Value::Array(gone));
        }
        if !changes.is_empty() {
            changes.insert("hold".into(), hold(chord).unwrap_or(Value::Boolean(false)));
            out.push(Value::Table(changes));
        }
    }
    out
}

pub fn parse(text: &str) -> Result<Table> {
    Ok(text.parse::<Table>()?)
}

/// `toml` as a table. Its floats are `f32`; each is written the shortest way that reads back
/// the same, so `0.3` stays `0.3` and compares equal to the file it came from.
pub fn to_table(toml: &ConfigToml) -> Result<Table> {
    match Value::try_from(toml)? {
        Value::Table(mut table) => {
            table.iter_mut().for_each(|(_, value)| shorten(value));
            Ok(table)
        }
        _ => Err(anyhow!("Config is not a table")),
    }
}

fn shorten(value: &mut Value) {
    match value {
        Value::Float(float) => {
            *float = (*float as f32).to_string().parse().unwrap_or(*float);
        }
        Value::Table(table) => table.iter_mut().for_each(|(_, value)| shorten(value)),
        Value::Array(array) => array.iter_mut().for_each(shorten),
        _ => {}
    }
}

pub fn from_table(table: Table) -> Result<ConfigToml> {
    Ok(ConfigToml::deserialize(table)?)
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::profile::BindingToml;

    fn merged(texts: &[&str]) -> Table {
        let mut base = Table::new();
        for text in texts {
            merge(&mut base, parse(text).unwrap());
        }
        base
    }

    #[test]
    fn test_merge_nested() {
        let table = merged(&[
            "[profile.desktop.buttons]\na = \"mouse:left\"\nb = \"key:KEY_ESC\"",
            "[profile.desktop.buttons]\na = \"mouse:right\"",
        ]);
        assert_eq!(
            table,
            parse("[profile.desktop.buttons]\na = \"mouse:right\"\nb = \"key:KEY_ESC\"").unwrap()
        );
    }

    #[test]
    fn test_merge_chords_by_hold() {
        let table = merged(&[
            "[[profile.x.chord]]\nhold = \"view\"\na = \"key:KEY_A\"\nb = \"key:KEY_B\"\n\
             [[profile.x.chord]]\nhold = \"menu\"\nb = \"key:KEY_B\"",
            "[[profile.x.chord]]\nhold = \"view\"\nb = \"key:KEY_C\"\n\
             [[profile.x.chord]]\nhold = \"lb\"\nx = \"key:KEY_X\"",
        ]);
        assert_eq!(
            table,
            parse(
                "[[profile.x.chord]]\nhold = \"view\"\na = \"key:KEY_A\"\nb = \"key:KEY_C\"\n\
                 [[profile.x.chord]]\nhold = \"menu\"\nb = \"key:KEY_B\"\n\
                 [[profile.x.chord]]\nhold = \"lb\"\nx = \"key:KEY_X\""
            )
            .unwrap()
        );
    }

    #[test]
    fn test_merge_chord_remove() {
        let table = merged(&[
            "[[profile.x.chord]]\nhold = \"view\"\na = \"key:KEY_A\"\nb = \"key:KEY_B\"\n\
             [[profile.x.chord]]\nhold = \"menu\"\nb = \"key:KEY_B\"",
            "[[profile.x.chord]]\nhold = \"view\"\nremove = [\"a\"]\n\
             [[profile.x.chord]]\nhold = \"menu\"\nremove = true",
        ]);
        assert_eq!(
            table,
            parse("[[profile.x.chord]]\nhold = \"view\"\nb = \"key:KEY_B\"").unwrap()
        );
    }

    /// A profile with a base keeps the marker: it drops the base's chord too.
    #[test]
    fn test_merge_chord_remove_kept_with_a_base() {
        let table = merged(&[
            "[profile.x]\nbase = \"y\"\n[[profile.x.chord]]\nhold = \"menu\"\nb = \"key:KEY_B\"",
            "[[profile.x.chord]]\nhold = \"menu\"\nremove = true\n\
             [[profile.x.chord]]\nhold = \"view\"\nremove = true",
        ]);
        assert_eq!(
            table,
            parse(
                "[profile.x]\nbase = \"y\"\n[[profile.x.chord]]\nhold = \"menu\"\nremove = true\n\
                 [[profile.x.chord]]\nhold = \"view\"\nremove = true"
            )
            .unwrap()
        );
    }

    /// What `diff` writes for a deletion merges back into the same table.
    #[test]
    fn test_chord_delete_survives_merge() {
        let base = parse(
            "[[profile.x.chord]]\nhold = \"view\"\na = \"key:KEY_A\"\nb = \"key:KEY_B\"\n\
             [[profile.x.chord]]\nhold = \"menu\"\nb = \"key:KEY_B\"\n\
             [[profile.x.chord]]\nhold = \"lb\"\nx = \"key:KEY_X\"",
        )
        .unwrap();
        // view loses a, menu goes, lb is rebound, rb is new
        let over = parse(
            "[[profile.x.chord]]\nhold = \"view\"\nb = \"key:KEY_B\"\n\
             [[profile.x.chord]]\nhold = \"lb\"\nx = \"key:KEY_Y\"\n\
             [[profile.x.chord]]\nhold = \"rb\"\ny = \"key:KEY_Z\"",
        )
        .unwrap();
        let changes = diff(&base, &over);
        let mut all = base.clone();
        merge(&mut all, changes.clone());
        let holds = |table: &Table| -> Vec<(String, Table)> {
            let mut all: Vec<_> = table["profile"]["x"]["chord"]
                .as_array()
                .unwrap()
                .iter()
                .map(|chord| {
                    let chord = chord.as_table().unwrap().clone();
                    (chord["hold"].as_str().unwrap().to_string(), chord)
                })
                .collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all
        };
        assert_eq!(holds(&all), holds(&over));
        assert!(diff(&over, &over).is_empty());
    }

    /// The settop: an immutable baseline with the volume chord, a drop-in (the editor's) that
    /// changes one member and removes another chord; the rest of the baseline stays.
    #[test]
    fn test_settop_baseline_and_dropin() {
        let table = merged(&[
            "[profile.settop.buttons]\nquick = \"menu:toggle\"\n\
             [[profile.settop.chord]]\nhold = \"view\"\ndpad_up = \"key:KEY_VOLUMEUP\"\n\
             dpad_down = \"key:KEY_VOLUMEDOWN\"\n\
             [[profile.settop.chord]]\nhold = \"steam\"\nb = \"key:KEY_ESC\"",
            "[[profile.settop.chord]]\nhold = \"view\"\ndpad_down = \"key:KEY_MUTE\"\n\
             [[profile.settop.chord]]\nhold = \"steam\"\nremove = true",
        ]);
        assert_eq!(
            table,
            parse(
                "[profile.settop.buttons]\nquick = \"menu:toggle\"\n\
                 [[profile.settop.chord]]\nhold = \"view\"\ndpad_up = \"key:KEY_VOLUMEUP\"\n\
                 dpad_down = \"key:KEY_MUTE\""
            )
            .unwrap()
        );
        // An older drop-in that lists whole chords still loads, now as a merge
        let table = merged(&[
            "[[profile.settop.chord]]\nhold = \"view\"\ndpad_up = \"key:KEY_VOLUMEUP\"",
            "[[profile.settop.chord]]\nhold = \"steam\"\nb = \"key:KEY_ESC\"",
        ]);
        assert_eq!(
            table["profile"]["settop"]["chord"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn test_merge_adds_profile() {
        let table = merged(&[
            "[daemon]\nactive = \"a\"\n[profile.a.buttons]\na = \"pad:south\"",
            "[daemon]\nactive = \"b\"\n[profile.b.buttons]\nb = \"pad:east\"",
        ]);
        let toml = from_table(table).unwrap();
        assert_eq!(toml.daemon.active.as_deref(), Some("b"));
        assert_eq!(toml.profile.len(), 2);
    }

    #[test]
    fn test_merge_in_order() {
        let base = "[profile.p.buttons]\na = \"pad:south\"";
        let ten = "[profile.p.buttons]\na = \"pad:east\"";
        let twenty = "[profile.p.buttons]\na = \"pad:west\"";
        let table = merged(&[base, ten, twenty]);
        assert_eq!(
            table["profile"]["p"]["buttons"]["a"].as_str(),
            Some("pad:west")
        );
    }

    #[test]
    fn test_diff() {
        let base = parse(
            "[profile.p.buttons]\na = \"mouse:left\"\nx = \"pad:west\"\n\
             [profile.same.buttons]\na = \"pad:south\"",
        )
        .unwrap();
        let over = parse(
            "[profile.p.buttons]\na = \"mouse:left\"\nx = \"key:KEY_X\"\n\
             [profile.same.buttons]\na = \"pad:south\"\n\
             [profile.new.buttons]\na = \"pad:south\"",
        )
        .unwrap();
        let out = diff(&base, &over);
        assert_eq!(
            out,
            parse(
                "[profile.p.buttons]\nx = \"key:KEY_X\"\n\
                 [profile.new.buttons]\na = \"pad:south\""
            )
            .unwrap()
        );
        let mut back = base.clone();
        merge(&mut back, out);
        assert_eq!(back, over);
    }

    #[test]
    fn test_diff_activators() {
        let base = parse(
            "[profile.p.buttons]\na = \"pad:south\"\nb = { press = \"pad:east\", long = \"key:KEY_ESC\" }\n\
             [[profile.p.chord]]\nhold = \"view\"\nx = { press = \"key:KEY_X\", turbo_ms = 100 }",
        )
        .unwrap();
        let mut edited = from_table(base.clone()).unwrap();
        let buttons = &mut edited.profile.get_mut("p").unwrap().buttons;
        let toml = "a = { press = \"pad:south\", double = \"mouse:middle\", double_ms = 200 }";
        let table: Table = toml.parse().unwrap();
        let a = BindingToml::deserialize(table["a"].clone()).unwrap();
        buttons.insert("a".to_string(), a);
        let over = to_table(&edited).unwrap();
        let out = diff(&base, &over);
        assert_eq!(
            out,
            parse(
                "[profile.p.buttons]\n\
                 a = { press = \"pad:south\", double = \"mouse:middle\", double_ms = 200 }"
            )
            .unwrap()
        );
        let mut back = base.clone();
        merge(&mut back, out);
        assert_eq!(from_table(back).unwrap(), edited);
    }

    #[test]
    fn test_to_table_short_floats() {
        let toml = ConfigToml::parse("[profile.p.mouse]\nspeed = 0.3\n").unwrap();
        let table = to_table(&toml).unwrap();
        assert_eq!(table, parse("[profile.p.mouse]\nspeed = 0.3\n").unwrap());
    }
}

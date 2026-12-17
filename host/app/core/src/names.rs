//! Display identity (EDID key) and default friendly names (requirements §1.1.1).

use crate::model::Monitor;
use std::collections::HashMap;

fn key_part(s: &str) -> String {
    s.trim().replace(':', "_")
}

/// The stable display id: `edid:<make>:<model>:<serial>`.
///
/// When a monitor has no serial, or another connected monitor has the same
/// make + model + serial, the connector replaces the serial: `edid:<make>:<model>:@DP-1`.
pub fn edid_key(m: &Monitor, all: &[Monitor]) -> String {
    let serial = m.serial.trim();
    let clash = all.iter().any(|o| {
        o.connector != m.connector
            && o.make.trim() == m.make.trim()
            && o.model.trim() == m.model.trim()
            && o.serial.trim() == serial
    });
    let tail = if serial.is_empty() || clash {
        format!("@{}", key_part(&m.connector))
    } else {
        key_part(serial)
    };
    format!("edid:{}:{}:{}", key_part(&m.make), key_part(&m.model), tail)
}

/// Short brand for an EDID manufacturer (full name on Linux, PNP id on Windows).
pub fn brand(make: &str) -> String {
    let m = make.trim();
    let upper = m.to_uppercase();
    const KNOWN: &[(&str, &str)] = &[
        ("GSM", "LG"),
        ("LG ", "LG"),
        ("GOLDSTAR", "LG"),
        ("GBT", "Gigabyte"),
        ("GIGA-BYTE", "Gigabyte"),
        ("GIGABYTE", "Gigabyte"),
        ("SAM", "Samsung"),
        ("SAMSUNG", "Samsung"),
        ("DEL", "Dell"),
        ("DELL", "Dell"),
        ("AUS", "ASUS"),
        ("ASUS", "ASUS"),
        ("ACR", "Acer"),
        ("ACER", "Acer"),
        ("BNQ", "BenQ"),
        ("BENQ", "BenQ"),
        ("AOC", "AOC"),
        ("HWP", "HP"),
        ("HEWLETT", "HP"),
        ("HP ", "HP"),
        ("LEN", "Lenovo"),
        ("LENOVO", "Lenovo"),
        ("MSI", "MSI"),
        ("MICRO-STAR", "MSI"),
        ("VSC", "ViewSonic"),
        ("VIEWSONIC", "ViewSonic"),
        ("PHL", "Philips"),
        ("PHILIPS", "Philips"),
        ("SNY", "Sony"),
        ("SONY", "Sony"),
        ("IVM", "iiyama"),
        ("IIYAMA", "iiyama"),
        ("ENC", "EIZO"),
        ("EIZO", "EIZO"),
        ("APP", "Apple"),
        ("APPLE", "Apple"),
        ("HSN", "Hisense"),
        ("HISENSE", "Hisense"),
        ("XMI", "Xiaomi"),
        ("XIAOMI", "Xiaomi"),
        ("AUO", "AU Optronics"),
        ("BOE", "BOE"),
        ("SHP", "Sharp"),
        ("SHARP", "Sharp"),
    ];
    let padded = format!("{upper} ");
    for (prefix, name) in KNOWN {
        let is_pnp = prefix.len() == 3 && !prefix.ends_with(' ');
        if (is_pnp && upper == *prefix) || (!is_pnp && padded.starts_with(prefix)) {
            return (*name).to_string();
        }
    }
    // Unknown maker: drop corporate suffixes and tidy the case.
    const SUFFIXES: &[&str] = &[
        "CO.",
        "CO",
        "LTD.",
        "LTD",
        "INC.",
        "INC",
        "CORP.",
        "CORP",
        "CORPORATION",
        "ELECTRONICS",
        "TECHNOLOGY",
        "TECHNOLOGIES",
        "INTERNATIONAL",
        "COMPANY",
        "GMBH",
        "LIMITED",
    ];
    let words: Vec<String> = m
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .filter(|w| !SUFFIXES.contains(&w.to_uppercase().as_str()))
        .map(tidy_word)
        .collect();
    words.join(" ")
}

/// Words whose usual spelling is mixed case.
const MIXED_CASE: &[&str] = &[
    "UltraGear",
    "UltraSharp",
    "UltraFine",
    "UltraWide",
    "ProArt",
    "Odyssey",
    "Predator",
    "Nitro",
    "ThinkVision",
    "ViewFinity",
    "ZOWIE",
    "Optix",
    "OLED",
    "QD-OLED",
];

fn tidy_word(w: &str) -> String {
    let has_lower = w.chars().any(|c| c.is_lowercase());
    let has_digit = w.chars().any(|c| c.is_ascii_digit());
    if has_lower || has_digit || w.chars().count() <= 3 {
        return w.to_string();
    }
    if let Some(known) = MIXED_CASE.iter().find(|k| k.eq_ignore_ascii_case(w)) {
        return (*known).to_string();
    }
    let mut out = String::new();
    for (i, c) in w.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// The hardware name from make and model, shown under the display name: "LG UltraGear",
/// "Gigabyte G32QC". (The default display name is "Monitor N"; see `Host::monitor_numbers`.)
pub fn default_name(m: &Monitor) -> String {
    let brand = brand(&m.make);
    let mut model_words: Vec<&str> = m.model.split_whitespace().collect();
    // Drop a make prefix the model repeats ("LG ULTRAGEAR", "DELL U2720Q").
    if let Some(first) = model_words.first() {
        let f = first.to_uppercase();
        if !brand.is_empty() && (f == brand.to_uppercase() || crate::names::brand(first) == brand) {
            model_words.remove(0);
        }
    }
    let model: Vec<String> = model_words.iter().map(|w| tidy_word(w)).collect();
    let model = model.join(" ");
    let name = match (brand.is_empty(), model.is_empty()) {
        (true, true) => String::new(),
        (true, false) => model,
        (false, true) => brand,
        (false, false) => format!("{brand} {model}"),
    };
    if name.is_empty() {
        format!("Display {}", m.connector)
    } else {
        name
    }
}

/// Default names for all monitors, keyed by display id. Duplicates get " 2", " 3"
/// in the order of their ids, so the numbering is stable.
pub fn default_names(monitors: &[Monitor]) -> HashMap<String, String> {
    let mut items: Vec<(String, String)> = monitors
        .iter()
        .map(|m| (edid_key(m, monitors), default_name(m)))
        .collect();
    items.sort();
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut out = HashMap::new();
    for (id, name) in items {
        let n = seen.entry(name.clone()).or_insert(0);
        *n += 1;
        let final_name = if *n == 1 { name } else { format!("{name} {n}") };
        out.insert(id, final_name);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(connector: &str, make: &str, model: &str, serial: &str) -> Monitor {
        Monitor {
            connector: connector.into(),
            make: make.into(),
            model: model.into(),
            serial: serial.into(),
            ..Default::default()
        }
    }

    #[test]
    fn tidies_real_monitors() {
        let lg = mon("DP-1", "LG Electronics", "LG ULTRAGEAR", "521MXQPR8846");
        let giga = mon(
            "DP-2",
            "GIGA-BYTE TECHNOLOGY CO., LTD.",
            "G32QC",
            "20380B006315",
        );
        assert_eq!(default_name(&lg), "LG UltraGear");
        assert_eq!(default_name(&giga), "Gigabyte G32QC");
    }

    #[test]
    fn tidies_pnp_ids_and_unknown_makers() {
        assert_eq!(
            default_name(&mon("1", "GSM", "LG ULTRAGEAR", "x")),
            "LG UltraGear"
        );
        assert_eq!(
            default_name(&mon("1", "DEL", "DELL U2720Q", "x")),
            "Dell U2720Q"
        );
        assert_eq!(
            default_name(&mon("1", "SAM", "ODYSSEY G7", "x")),
            "Samsung Odyssey G7"
        );
        assert_eq!(
            default_name(&mon("1", "FOOBAR DISPLAYS INC.", "MEGASCREEN 27", "x")),
            "Foobar Displays Megascreen 27"
        );
        assert_eq!(
            default_name(&mon("HDMI-A-1", "", "", "")),
            "Display HDMI-A-1"
        );
        assert_eq!(
            default_name(&mon("1", "", "Studio Display", "")),
            "Studio Display"
        );
    }

    #[test]
    fn edid_key_uses_serial_then_connector() {
        let lg = mon("DP-1", "LG Electronics", "LG ULTRAGEAR", "521MXQPR8846");
        let all = vec![lg.clone()];
        assert_eq!(
            edid_key(&lg, &all),
            "edid:LG Electronics:LG ULTRAGEAR:521MXQPR8846"
        );

        let a = mon("DP-1", "AOC", "24G2", "");
        let b = mon("DP-2", "AOC", "24G2", "");
        let all = vec![a.clone(), b.clone()];
        assert_eq!(edid_key(&a, &all), "edid:AOC:24G2:@DP-1");
        assert_eq!(edid_key(&b, &all), "edid:AOC:24G2:@DP-2");

        // Same serial reported twice (cheap panels) also falls back.
        let c = mon("DP-1", "AOC", "24G2", "1");
        let d = mon("DP-3", "AOC", "24G2", "1");
        assert_eq!(edid_key(&d, &[c, d.clone()]), "edid:AOC:24G2:@DP-3");

        // Colons can't break the key format.
        let e = mon("DP-1", "A:B", "M", "S:1");
        assert_eq!(edid_key(&e, std::slice::from_ref(&e)), "edid:A_B:M:S_1");
    }

    #[test]
    fn key_follows_monitor_not_port() {
        let lg_on_dp1 = mon("DP-1", "LG Electronics", "LG ULTRAGEAR", "521MXQPR8846");
        let lg_on_dp2 = mon("DP-2", "LG Electronics", "LG ULTRAGEAR", "521MXQPR8846");
        assert_eq!(edid_key(&lg_on_dp1, &[]), edid_key(&lg_on_dp2, &[]));
    }

    #[test]
    fn duplicates_are_numbered() {
        let a = mon("DP-1", "AOC", "24G2", "A1");
        let b = mon("DP-2", "AOC", "24G2", "B2");
        let c = mon("DP-3", "AOC", "24G2", "C3");
        let names = default_names(&[c.clone(), a.clone(), b.clone()]);
        assert_eq!(names[&edid_key(&a, &[])], "AOC 24G2");
        assert_eq!(names[&edid_key(&b, &[])], "AOC 24G2 2");
        assert_eq!(names[&edid_key(&c, &[])], "AOC 24G2 3");
    }
}

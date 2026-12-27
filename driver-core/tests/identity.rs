//! The driver's names agree wherever the repository repeats them.
//!
//! Windows knows the driver by names that Cargo, the INF, the driver and the scripts each write
//! down: the binary, the service, the hardware ID, the filters. Nothing else compares them: a
//! rename that misses one place builds, then fails in the test VM, or leaves two forks of
//! hostmic claiming the same device. Each test takes a name where it is defined and looks for
//! the places that repeat it, so a complete rename passes and a partial one fails.
//!
//! These tests read text files of the repository, not the driver crate, which cannot be linked
//! into a test. They leave the Markdown files out: CI does not run them for a pull request that
//! changes only documentation (`.github/scripts/needs-build.sh`).

use std::{env, fs, path::PathBuf};

/// The files, besides the INF, that name the driver's binary, service or devices.
const SCRIPTS: [&str; 6] = [
    ".github/workflows/driver.yml",
    ".github/scripts/check-hvci.ps1",
    "tools/vm/campaign.ps1",
    "tools/vm/devfund.ps1",
    "tools/vm/stage.ps1",
    "tools/vm/verifier.ps1",
];

/// Microsoft's drivers, which the scripts also name.
const MICROSOFT_DRIVERS: [&str; 3] = ["portcls", "ks", "msdmfilt"];

fn path(name: &str) -> PathBuf {
    // Read when the test runs, not when it is built: two checkouts that share a target folder
    // would otherwise check each other's files.
    let manifest = env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo test");
    PathBuf::from(manifest)
        .join("..")
        .join(name)
}

fn read(name: &str) -> String {
    fs::read_to_string(path(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The words that directly follow `prefix` in `text`, in any case.
fn after(text: &str, prefix: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    lower
        .match_indices(&prefix.to_ascii_lowercase())
        .map(|(at, found)| {
            text[at + found.len()..]
                .chars()
                .take_while(|&c| is_word(c))
                .collect()
        })
        .filter(|word: &String| !word.is_empty())
        .collect()
}

/// The words that directly precede `suffix` in `text`; `suffix` must end there.
fn before(text: &str, suffix: &str) -> Vec<String> {
    text.match_indices(suffix)
        .filter(|(at, found)| !text[at + found.len()..].starts_with(is_word))
        .map(|(at, _)| {
            let head = &text[..at];
            let start = head.rfind(|c| !is_word(c)).map_or(0, |i| {
                i + head[i..].chars().next().map_or(1, char::len_utf8)
            });
            head[start..].to_owned()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// The value of `key = value` in an INF or TOML file, without quotes or comment.
fn value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| {
            let value = value.split(';').next().unwrap_or_default();
            value.trim().trim_matches('"').to_owned()
        })
    })
}

fn inf_name() -> String {
    format!("driver/{}.inx", binary())
}

/// The INF, without its comments.
fn inf() -> String {
    read(&inf_name())
        .lines()
        .map(|line| line.split(';').next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The driver's file name without its extension, as Cargo derives it from the package's name.
fn binary() -> String {
    let manifest = read("driver/Cargo.toml");
    let lib = manifest.split("[lib]").nth(1).unwrap_or_default();
    let lib = lib.split("\n[").next().unwrap_or_default();
    value(lib, "name")
        .or_else(|| value(&manifest, "name"))
        .expect("driver/Cargo.toml has a name")
        .replace('-', "_")
}

/// Every name in `found` is `expected`, and there is at least one: a search that finds nothing
/// no longer checks anything.
fn assert_all(place: &str, what: &str, found: &[String], expected: &str) {
    assert!(!found.is_empty(), "{place}: no {what} found");
    for name in found {
        assert_eq!(name, expected, "{place}: {what}");
    }
}

#[test]
fn the_inf_installs_the_binary_cargo_builds() {
    let binary = binary();
    assert!(
        path(&inf_name()).exists(),
        "cargo-wdk looks for {}",
        inf_name()
    );
    assert_all(&inf_name(), "driver file", &before(&inf(), ".sys"), &binary);
}

#[test]
fn the_scripts_use_the_binary_cargo_builds() {
    let binary = binary();
    let mut found = Vec::new();
    for script in SCRIPTS {
        let text = read(script);
        for suffix in [".sys", ".inf", ".cat", "_package"] {
            for name in before(&text, suffix) {
                if !MICROSOFT_DRIVERS.contains(&name.as_str()) {
                    assert_eq!(name, binary, "{script}: file name in {suffix}");
                    found.push(script);
                }
            }
        }
    }
    for script in SCRIPTS {
        assert!(found.contains(&script), "{script}: no driver file found");
    }
}

#[test]
fn the_scripts_query_the_service_the_inf_installs() {
    let service = after(&inf(), "AddService = ");
    assert_eq!(service.len(), 1, "one service");
    for script in ["tools/vm/campaign.ps1", "tools/vm/devfund.ps1"] {
        let queried = after(&read(script), "sc.exe query ");
        assert_all(script, "service", &queried, &service[0]);
    }
}

#[test]
fn the_scripts_install_the_hardware_id_of_the_inf() {
    let id = after(&inf(), r"ROOT\");
    assert_eq!(id.len(), 1, "one hardware ID");
    for script in ["tools/vm/campaign.ps1", "tools/vm/devfund.ps1"] {
        // `ROOT\MEDIA` is where Windows lists the adapter, whatever its hardware ID.
        let mut used = after(&read(script), r"'root\");
        used.retain(|name| name != "MEDIA");
        assert_all(script, "hardware ID", &used, &id[0]);
    }
}

#[test]
fn the_scripts_find_the_adapter_by_the_name_of_the_inf() {
    let name = value(&inf(), "DeviceDesc").expect("the INF names the device");
    for script in ["tools/vm/campaign.ps1", "tools/vm/devfund.ps1"] {
        let used = after(&read(script), "FriendlyName -eq '");
        assert_all(script, "device name", &used, &name);
    }
}

#[test]
fn the_scripts_find_the_host_interface_by_its_device_id() {
    let driver = read("driver/src/host_device.rs");
    let declared = driver
        .lines()
        .find(|line| line.starts_with("static DEVICE_ID"))
        .expect("host_device.rs has DEVICE_ID");
    let id = after(declared, "wide(\"");
    assert_eq!(id.len(), 1, "one device ID");
    for script in ["tools/vm/campaign.ps1", "tools/vm/devfund.ps1"] {
        let mut used = after(&read(script), "InstanceId -like '");
        used.retain(|name| name != "ROOT");
        assert_all(script, "device ID", &used, &id[0]);
    }
}

#[test]
fn the_inf_and_the_driver_name_the_filters_alike() {
    let inf = inf();
    let adapter = read("driver/src/adapter.rs");
    for (key, name) in [
        ("KSNAME_WaveMic", "static WAVE_NAME"),
        ("KSNAME_TopologyMic", "static TOPOLOGY_NAME"),
    ] {
        let declared = adapter
            .lines()
            .find(|line| line.starts_with(name))
            .unwrap_or_else(|| panic!("adapter.rs has {name}"));
        let in_inf = value(&inf, key).unwrap_or_else(|| panic!("the INF has {key}"));
        assert_all(
            "driver/src/adapter.rs",
            key,
            &after(declared, "wide(\""),
            &in_inf,
        );
    }
}

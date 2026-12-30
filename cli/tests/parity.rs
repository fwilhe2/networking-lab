// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whatever a window can do, the command line can do. Every `pub fn` on `App` and `Lab` needs a
//! row in `doc/cli-parity.md` that says how, or why not.

use std::collections::BTreeSet;
use std::path::Path;

fn read(path: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()
}

fn methods(path: &str, of: &str) -> BTreeSet<String> {
    let source = read(path);
    let body = source.split(&format!("\nimpl {of} {{\n")).nth(1).expect("the impl block");
    let body = &body[..body.find("\n}\n").unwrap()];
    let names = body.lines().filter_map(|l| l.strip_prefix("    pub fn "));
    names.map(|l| format!("{of}::{}", l.split(['(', '<']).next().unwrap())).collect()
}

#[test]
fn every_capability_is_on_the_command_line() {
    let mut code = methods("core/src/app.rs", "App");
    code.extend(methods("engine/src/lab.rs", "Lab"));
    assert!(code.len() > 25, "found only {code:?}");

    let doc = read("doc/cli-parity.md");
    let rows: Vec<(String, &str)> = doc
        .lines()
        .filter_map(|l| l.strip_prefix("- `")?.split_once("`: "))
        .map(|(name, how)| (name.to_string(), how))
        .collect();
    let documented: BTreeSet<String> = rows.iter().map(|(n, _)| n.clone()).collect();
    assert_eq!(code, documented, "code on the left, doc/cli-parity.md on the right");
    for (name, how) in rows {
        assert!(how.contains("`networking-lab") || how.starts_with("not exposed, "), "{name}: {how}");
    }
}

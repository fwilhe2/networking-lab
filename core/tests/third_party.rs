// SPDX-FileCopyrightText: 2026 Florian Wilhelm
//
// SPDX-License-Identifier: GPL-3.0-or-later

//! The third-party list's generator *and* its check (`doc/third-party.md`).
//!
//! Writes `core/src/third_party/data.rs` from what is actually there — never from a list
//! somebody keeps — and fails whenever the file it would write differs from the one checked in,
//! **rewriting it as it fails**, so a dependency added, removed or bumped is one `cargo test`
//! and one `git diff` to review. What it reads:
//!
//! 1. `cargo metadata`, walked from **every workspace member that builds a binary or a wasm
//!    module** along *normal* dependency edges, on every platform at once — so a new shell is
//!    covered without being named, and the list is the union of what all of them link. Build
//!    and dev dependencies are left out, and what `cargo tree` says no build links: they are
//!    never in an artifact.
//! 2. Each crate's own licence files, verbatim, out of the crate as Cargo unpacked it. A crate
//!    that ships none gets the standard text of a licence it states, from `LICENSES/`, and
//!    says so.
//! 3. [`EXTRAS`]: what Cargo does not know about, the Rust standard library. A *new* such thing cannot slip past: every file REUSE says is under a licence
//!    other than ours must be claimed by an extra or be on [`NOT_SHIPPED`], and REUSE's own
//!    lint (CI) already insists every file says what it is under.
//!
//! It also refuses a licence nobody has looked at: every crate's stated licence must be
//! satisfiable from [`ALLOWED`], which is a list of licences checked against GPL-3.0-or-later.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// Licences a component may be used under here, each one checked as compatible with distributing
/// the programs under GPL-3.0-or-later. Adding to it is a decision, not a chore.
const ALLOWED: &[&str] = &["Apache-2.0", "Apache-2.0 WITH LLVM-exception", "MIT", "Unicode-3.0", "Zlib"];

/// Files under a licence other than ours that are in nothing we ship.
const NOT_SHIPPED: &[&str] = &["LICENSES/"];

/// Our own files under a licence other than the programs', by how their paths begin (`doc/third-party.md`
/// says why). One of them under any other licence, the programs' included, is a mistake.
const OURS_OTHERWISE: &[(&str, &str)] = &[
    (".claude/skills/", "CC-BY-4.0"),
    ("CLAUDE.md", "CC-BY-4.0"),
    ("README.md", "CC-BY-4.0"),
    ("doc/", "CC-BY-4.0"),
    ("examples/", "MIT"),
    ("issues/", "CC-BY-4.0"),
    ("ui_gtk/data/io.github.fwilhe2.NetworkingLab.metainfo.xml", "CC0-1.0"),
];

/// A component Cargo does not know about.
struct Extra {
    name: &'static str,
    version: &'static str,
    licence: &'static str,
    source: &'static str,
    kind: &'static str,
    /// The REUSE paths it accounts for, spelled exactly as `REUSE.toml` spells them.
    paths: &'static [&'static str],
    /// Its notice: the copyright lines (read from the files where they carry them) and then
    /// the licence's text from `LICENSES/`.
    notice: fn(&Path) -> String,
}

const EXTRAS: &[Extra] = &[Extra {
    name: "Rust standard library",
    version: "",
    licence: "MIT OR Apache-2.0",
    source: "https://github.com/rust-lang/rust",
    kind: "Runtime",
    paths: &[],
    notice: |root| mit(root, "The Rust Project contributors"),
}];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_owned()
}

const OUT: &str = "core/src/third_party/data.rs";

/// The tag a file states its licence with — spelled in two halves so that REUSE, which reads
/// this file too, does not take the search for one as this file's own.
const TAG: &str = concat!("SPDX-", "License-Identifier:");

#[test]
fn the_third_party_list_is_current() {
    let root = root();
    let written = render(&collect(&root));
    let path = root.join(OUT);
    let checked_in = std::fs::read_to_string(&path).unwrap_or_default();
    if checked_in != written {
        std::fs::write(&path, &written).unwrap();
        panic!(
            "{OUT} was out of date and has been rewritten — review `git diff {OUT}` and commit it \
             (doc/third-party.md)"
        );
    }
}

#[test]
fn everything_reuse_says_is_not_ours_is_on_the_list_or_never_shipped() {
    let root = root();
    let mut claims: Vec<(String, String)> = Vec::new();
    // REUSE.toml's annotations.
    let reuse: Value =
        toml_edit::de::from_str(&std::fs::read_to_string(root.join("REUSE.toml")).unwrap()).unwrap();
    for annotation in reuse["annotations"].as_array().unwrap() {
        let licence = annotation["SPDX-License-Identifier"].as_str().unwrap();
        let paths = match &annotation["path"] {
            Value::String(path) => vec![path.clone()],
            Value::Array(paths) => paths.iter().map(|p| p.as_str().unwrap().to_owned()).collect(),
            other => panic!("{other:?}"),
        };
        for path in paths {
            claims.push((path, licence.to_owned()));
        }
    }
    // Every file's own tag, and every `.license` sidecar's.
    let mut files = Vec::new();
    walk(&root, &mut files);
    for file in files {
        let relative = file.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
        if relative == OUT {
            continue;
        }
        let Ok(text) = std::fs::read(&file) else {
            continue;
        };
        let head = String::from_utf8_lossy(&text[..text.len().min(4096)]).into_owned();
        for line in head.lines() {
            if let Some(at) = line.find(TAG) {
                let licence = line[at + TAG.len()..].trim();
                let licence = licence.trim_end_matches("-->").trim();
                let path = relative.strip_suffix(".license").unwrap_or(&relative);
                claims.push((path.to_owned(), licence.to_owned()));
            }
        }
    }
    let claimed: BTreeSet<&str> = EXTRAS.iter().flat_map(|e| e.paths.iter().copied()).collect();
    let mut unaccounted = Vec::new();
    for (path, licence) in &claims {
        if let Some((_, meant)) = OURS_OTHERWISE.iter().find(|(p, _)| path.starts_with(p)) {
            if licence != meant {
                unaccounted.push(format!("{path} ({licence}, and meant to be {meant})"));
            }
            continue;
        }
        if licence == "GPL-3.0-or-later"
            || path == OUT
            || NOT_SHIPPED.iter().any(|p| path.starts_with(p))
            || claimed.contains(path.as_str())
        {
            continue;
        }
        unaccounted.push(format!("{path} ({licence})"));
    }
    assert!(
        unaccounted.is_empty(),
        "under a licence other than ours, and neither on the third-party list (EXTRAS in \
         core/tests/third_party.rs) nor on OURS_OTHERWISE or NOT_SHIPPED:\n  {}",
        unaccounted.join("\n  ")
    );
    // And every path an extra claims is still one REUSE knows, so a claim cannot go stale.
    for path in claimed {
        assert!(
            claims.iter().any(|(p, _)| p == path),
            "EXTRAS claims {path}, which REUSE no longer annotates"
        );
    }
}

#[test]
fn a_licence_expression_is_read_as_spdx_reads_it() {
    let ok = |e: &str| satisfiable(e, &["MIT", "Apache-2.0"]);
    assert!(ok("MIT"));
    assert!(ok("MIT OR GPL-3.0"));
    assert!(ok("MIT/Apache-2.0"));
    assert!(!ok("MIT AND GPL-3.0"));
    assert!(ok("(MIT OR GPL-3.0) AND Apache-2.0"));
    assert!(!ok("GPL-3.0"));
    assert!(satisfiable("Apache-2.0 WITH LLVM-exception", &["Apache-2.0 WITH LLVM-exception"]));
}

/// One row of the list, before it is written out.
struct Row {
    name: String,
    version: String,
    licence: String,
    source: String,
    kind: &'static str,
    authors: Vec<String>,
    notices: Vec<String>,
}

/// What `cargo` prints for `args`, run on the workspace.
fn cargo(root: &Path, args: &[&str]) -> Vec<u8> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo).args(args).current_dir(root).output().expect("cargo runs");
    assert!(output.status.success(), "cargo {}: {}", args[0], String::from_utf8_lossy(&output.stderr));
    output.stdout
}

/// Every `name v1.2.3` a build links. `cargo metadata` has each crate's features as the tests ask
/// for them, and so crates that only a test's features bring in.
fn linked(root: &Path) -> BTreeSet<String> {
    let tree = "tree --workspace --target all -e normal --prefix none --format {p} --locked";
    let args: Vec<&str> = tree.split(' ').collect();
    let printed = String::from_utf8(cargo(root, &args)).unwrap();
    printed.lines().map(|line| line.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect()
}

fn collect(root: &Path) -> Vec<Row> {
    let linked = linked(root);
    let args = ["metadata", "--format-version", "1", "--locked"];
    let metadata: Value = serde_json::from_slice(&cargo(root, &args)).unwrap();
    let packages: BTreeMap<&str, &Value> =
        metadata["packages"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap(), p)).collect();
    let members: BTreeSet<&str> =
        metadata["workspace_members"].as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect();
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n))
        .collect();

    // Every member that produces something a person runs or loads.
    let shipped = |id: &&str| {
        packages[id]["targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["kind"].as_array().unwrap().iter().any(|k| k == "bin" || k == "cdylib"))
    };
    let mut stack: Vec<&str> = members.iter().copied().filter(shipped).collect();
    assert!(stack.len() >= 2, "every shell: {stack:?}");
    let mut reached = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if !reached.insert(id) {
            continue;
        }
        for dep in nodes[id]["deps"].as_array().unwrap() {
            let normal = dep["dep_kinds"].as_array().unwrap().iter().any(|k| k["kind"].is_null());
            if normal {
                stack.push(dep["pkg"].as_str().unwrap());
            }
        }
    }

    let mut rows = Vec::new();
    let mut refused = Vec::new();
    for id in reached.iter().filter(|id| !members.contains(*id)) {
        let package = packages[id];
        let name = package["name"].as_str().unwrap();
        if !linked.contains(&format!("{name} v{}", package["version"].as_str().unwrap())) {
            continue;
        }
        let licence = package["license"].as_str().unwrap_or("").to_owned();
        if !satisfiable(&licence, ALLOWED) {
            refused.push(format!("{name}: {licence:?}"));
            continue;
        }
        let dir = Path::new(package["manifest_path"].as_str().unwrap()).parent().unwrap();
        let mut paths: BTreeSet<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && is_licence_file(p))
            .collect();
        if let Some(file) = package["license_file"].as_str() {
            paths.insert(dir.join(file));
        }
        let mut notices: Vec<String> = paths
            .iter()
            .map(|p| normalise(&String::from_utf8_lossy(&std::fs::read(p).unwrap())))
            .filter(|t| !t.is_empty())
            .collect();
        if notices.is_empty() {
            notices.push(stand_in(root, package, &licence));
        }
        rows.push(Row {
            name: name.to_owned(),
            version: package["version"].as_str().unwrap().to_owned(),
            licence,
            source: package["repository"]
                .as_str()
                .or(package["homepage"].as_str())
                .map_or_else(|| format!("https://crates.io/crates/{name}"), str::to_owned),
            kind: "Crate",
            authors: package["authors"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| a.as_str().unwrap().to_owned())
                .collect(),
            notices,
        });
    }
    assert!(
        refused.is_empty(),
        "a licence not on ALLOWED in core/tests/third_party.rs — check it against \
         GPL-3.0-or-later before adding it:\n  {}",
        refused.join("\n  ")
    );
    for extra in EXTRAS {
        rows.push(Row {
            name: extra.name.to_owned(),
            version: extra.version.to_owned(),
            licence: extra.licence.to_owned(),
            source: extra.source.to_owned(),
            kind: extra.kind,
            authors: Vec::new(),
            notices: vec![normalise(&(extra.notice)(root))],
        });
    }
    rows.sort_by(|a, b| {
        (a.name.to_lowercase(), &a.name, &a.version).cmp(&(b.name.to_lowercase(), &b.name, &b.version))
    });
    rows
}

/// A crate that packages no licence file: the standard text of a licence it states, with its
/// authors as the holders, and a line saying that is what this is.
fn stand_in(root: &Path, package: &Value, licence: &str) -> String {
    let name = package["name"].as_str().unwrap();
    let authors: Vec<&str> =
        package["authors"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
    let holders = if authors.is_empty() { format!("the {name} authors") } else { authors.join(", ") };
    let said =
        format!("({name} packages no licence file; this is the standard text of the licence it states.)\n\n");
    if satisfiable(licence, &["MIT"]) || licence.split(['/', ' ', '(', ')']).any(|t| t == "MIT") {
        said + &mit(root, &holders)
    } else if licence.split(['/', ' ', '(', ')']).any(|t| t == "Apache-2.0") {
        said + &format!("Copyright {holders}\n\n") + &licence_text(root, "Apache-2.0")
    } else {
        panic!("{name} packages no licence file and states {licence:?}, which has no stand-in");
    }
}

fn mit(root: &Path, holders: &str) -> String {
    let text = licence_text(root, "MIT");
    assert!(text.contains("<year> <copyright holders>"));
    text.replace("Copyright (c) <year> <copyright holders>", &format!("Copyright (c) {holders}"))
}

fn licence_text(root: &Path, id: &str) -> String {
    std::fs::read_to_string(root.join("LICENSES").join(format!("{id}.txt")))
        .unwrap_or_else(|e| panic!("LICENSES/{id}.txt: {e}"))
}

fn is_licence_file(path: &Path) -> bool {
    let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
    ["licen", "copying", "copyright", "notice", "unlicense"].iter().any(|p| name.starts_with(p))
}

/// Line endings and trailing blanks are not the licence, and differing in them alone would
/// keep two copies of one text apart.
fn normalise(text: &str) -> String {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim_matches('\n').to_owned()
}

/// The first line of `notices` that is a copyright statement rather than the licence talking
/// about one, up to the end of its first sentence — or, where none says so, who the crate
/// says its authors are.
fn copyright(notices: &[String], authors: &[String]) -> String {
    for text in notices {
        for line in text.lines() {
            let line = line.trim();
            let lower = line.to_lowercase();
            let year_after = |mark: &str| {
                line.strip_prefix(mark)
                    .is_some_and(|rest| rest.trim_start().starts_with(|c: char| c.is_ascii_digit()))
            };
            let starts = lower.starts_with("copyright") || year_after("(c)") || year_after("©");
            let placeholder = ['<', '[', '{'].iter().any(|c| line.contains(*c));
            let prose = ["notice", "license", "licence", "owner", "holders", "copyright law"]
                .iter()
                .any(|w| lower.contains(w));
            if starts && !placeholder && !prose && line.len() > 10 {
                let mut end = line.len();
                for (at, _) in line.match_indices(". ") {
                    if line[at + 2..].starts_with(|c: char| c.is_uppercase()) {
                        end = at + 1;
                        break;
                    }
                }
                return line[..end].to_owned();
            }
        }
    }
    if authors.is_empty() { String::new() } else { format!("By {}", authors.join(", ")) }
}

/// Is `expression` satisfiable using only licences in `allowed`?
fn satisfiable(expression: &str, allowed: &[&str]) -> bool {
    let spaced = expression.replace('/', " OR ").replace('(', " ( ").replace(')', " ) ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0;
    let answer = or(&tokens, &mut at, allowed);
    answer && at == tokens.len() && !tokens.is_empty()
}

fn or(tokens: &[&str], at: &mut usize, allowed: &[&str]) -> bool {
    let mut any = and(tokens, at, allowed);
    while tokens.get(*at) == Some(&"OR") {
        *at += 1;
        any |= and(tokens, at, allowed);
    }
    any
}

fn and(tokens: &[&str], at: &mut usize, allowed: &[&str]) -> bool {
    let mut all = atom(tokens, at, allowed);
    while tokens.get(*at) == Some(&"AND") {
        *at += 1;
        all &= atom(tokens, at, allowed);
    }
    all
}

fn atom(tokens: &[&str], at: &mut usize, allowed: &[&str]) -> bool {
    match tokens.get(*at) {
        Some(&"(") => {
            *at += 1;
            let inner = or(tokens, at, allowed);
            if tokens.get(*at) == Some(&")") {
                *at += 1;
            }
            inner
        }
        Some(id) => {
            *at += 1;
            let mut id = (*id).to_owned();
            if tokens.get(*at) == Some(&"WITH") {
                id = format!("{id} WITH {}", tokens.get(*at + 1).unwrap_or(&""));
                *at += 2;
            }
            allowed.contains(&id.as_str())
        }
        None => false,
    }
}

/// Every file in the tree that is the project's own, skipping what is built or fetched.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            let skip = name.starts_with('.') && name != ".github" || name == "target";
            if !skip {
                walk(&path, out);
            }
        } else {
            out.push(path);
        }
    }
}

fn raw(text: &str) -> String {
    // As few as hold the text, which is what `clippy::needless_raw_string_hashes` asks of the
    // file this writes.
    let mut hashes = 0;
    while text.contains(&format!("\"{}", "#".repeat(hashes))) {
        hashes += 1;
    }
    let fence = "#".repeat(hashes);
    format!("r{fence}\"{text}\"{fence}")
}

fn render(rows: &[Row]) -> String {
    let mut texts: Vec<&str> = Vec::new();
    let mut index = BTreeMap::new();
    let mut out = String::from(
        "// Generated by `core/tests/third_party.rs` from `cargo metadata`, each crate's own\n\
         // licence files and that test's EXTRAS. Do not edit: run `cargo test -p networking-lab-core\n\
         // --test third_party`, which rewrites it (doc/third-party.md).\n\n\
         use super::{Component, Kind};\n\n\
         pub(super) const COMPONENTS: &[Component] = &[\n",
    );
    for row in rows {
        let ids: Vec<String> = row
            .notices
            .iter()
            .map(|text| {
                let id = *index.entry(text.as_str()).or_insert_with(|| {
                    texts.push(text);
                    texts.len() - 1
                });
                id.to_string()
            })
            .collect();
        let _ = write!(
            out,
            "    Component {{\n        name: {:?},\n        version: {:?},\n        licence: {:?},\n        copyright: {:?},\n        source: {:?},\n        kind: Kind::{},\n        notices: &[{}],\n    }},\n",
            row.name,
            row.version,
            row.licence,
            copyright(&row.notices, &row.authors),
            row.source,
            row.kind,
            ids.join(", ")
        );
    }
    out.push_str("];\n\npub(super) const NOTICES: &[&str] = &[\n");
    for text in texts {
        out.push_str("    ");
        out.push_str(&raw(text));
        out.push_str(",\n");
    }
    out.push_str("];\n");
    out
}

// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The command line, end to end, without an engine.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_networking-lab");

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples")
}

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Dir {
        Dir(tempfile::tempdir().unwrap())
    }
    fn with_demo() -> Dir {
        let d = Dir::new();
        std::fs::copy(examples().join("demo.toml"), d.0.path().join("lab.toml")).unwrap();
        d
    }
    fn raw(&self, args: &[&str]) -> Output {
        Command::new(BIN)
            .args(args)
            .current_dir(self.0.path())
            .env("XDG_STATE_HOME", self.0.path().join("state"))
            .env_remove("NETWORKING_LAB_ENGINE")
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let out = self.raw(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }
    fn fails(&self, args: &[&str]) -> String {
        let out = self.raw(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        String::from_utf8(out.stderr).unwrap()
    }
    fn file(&self) -> String {
        std::fs::read_to_string(self.0.path().join("lab.toml")).unwrap()
    }
}

#[test]
fn a_lab_is_drawn_and_planned_from_the_command_line() {
    let d = Dir::new();
    d.ok(&["new", "lab.toml", "--name", "mine"]);
    assert!(d.fails(&["new", "lab.toml"]).contains("exists"));
    d.ok(&["add", "lab.toml", "pc", "--kind", "host"]);
    d.ok(&["add", "lab.toml", "r", "--kind", "router"]);
    d.ok(&["connect", "lab.toml", "pc", "r"]);
    let plan = d.ok(&["plan", "lab.toml"]);
    assert!(plan.contains("10.0.1.2/24") && plan.contains("2001:db8:1::2/64"), "{plan}");
    assert!(plan.contains("default via 2001:db8:1::1"), "{plan}");
}

#[test]
fn set_changes_several_things_as_one_edit() {
    let d = Dir::with_demo();
    d.ok(&["--session", "s", "set", "lab.toml", "r1", "--routing", "ospf", "--image", "x:1", "--ip", "ipv6"]);
    assert!(d.file().contains("ospf") && d.file().contains("x:1"));
    d.ok(&["--session", "s", "undo", "lab.toml"]);
    assert_eq!(d.file(), std::fs::read_to_string(examples().join("demo.toml")).unwrap());
    d.ok(&["--session", "s", "redo", "lab.toml"]);
    assert!(d.file().contains("ospf"));
}

#[test]
fn a_file_in_a_node_comes_from_a_file_here() {
    let d = Dir::with_demo();
    std::fs::write(d.0.path().join("motd"), "hello\n").unwrap();
    d.ok(&["set", "lab.toml", "pc1", "--file", "/etc/motd=motd"]);
    assert!(d.ok(&["files", "lab.toml", "pc1"]).contains("/etc/motd"));
    assert_eq!(d.ok(&["files", "lab.toml", "pc1", "/etc/motd"]), "hello\n");
    d.ok(&["set", "lab.toml", "pc1", "--no-file", "/etc/motd"]);
    assert!(!d.file().contains("motd"));
}

#[test]
fn a_mistake_is_explained_and_the_file_left_alone() {
    let d = Dir::with_demo();
    let before = d.file();
    assert!(d.fails(&["remove", "lab.toml", "nope"]).contains("no node called nope"));
    assert!(d.fails(&["undo", "lab.toml"]).contains("--session"));
    assert_eq!(d.file(), before);
    std::fs::write(d.0.path().join("bad.toml"), "name='t'\n[nodes]\na={}\n[[links]]\nmembers=['a','b']\n")
        .unwrap();
    assert!(d.fails(&["plan", "bad.toml"]).contains("no node called b"));
}

#[test]
fn render_prints_a_script_for_the_engine_asked_for() {
    let d = Dir::with_demo();
    let script = d.ok(&["--engine", "podman", "render", "lab.toml"]);
    assert!(script.starts_with("#!/bin/sh") && script.contains("\npodman create"), "{script}");
    assert!(d.ok(&["--engine", "docker", "render", "lab.toml"]).contains("isolated"));
}

#[test]
fn json_is_for_programs() {
    let d = Dir::with_demo();
    let plan = d.ok(&["--format", "json", "plan", "lab.toml"]);
    let plan: serde_json::Value = serde_json::from_str(&plan).unwrap();
    assert_eq!(plan["nodes"][1]["interfaces"][0]["addresses"][1], "2001:db8:1::1/64");
}

#[test]
fn every_example_plans_and_renders() {
    for file in std::fs::read_dir(examples()).unwrap().map(|f| f.unwrap().path()) {
        if file.extension().is_some_and(|e| e == "toml") {
            let d = Dir::new();
            for engine in ["podman", "docker"] {
                let out = d.raw(&["--engine", engine, "render", file.to_str().unwrap()]);
                assert!(out.status.success(), "{file:?}: {}", String::from_utf8_lossy(&out.stderr));
            }
        }
    }
}

#[test]
fn it_says_what_it_is_built_from() {
    let d = Dir::new();
    let text = d.ok(&["licences"]);
    assert!(text.contains("clap ") && text.contains("Permission is hereby granted"), "{text}");
    let list = d.ok(&["licences", "--list"]);
    assert!(list.contains("clap") && !list.contains("Permission is hereby granted"), "{list}");
    let json: serde_json::Value = serde_json::from_str(&d.ok(&["--format", "json", "licences"])).unwrap();
    let clap = json.as_array().unwrap().iter().find(|c| c["name"] == "clap").unwrap();
    assert_eq!((&clap["licence"], &clap["kind"]), (&"MIT OR Apache-2.0".into(), &"crate".into()));
}

#[test]
fn every_verb_is_a_subcommand() {
    let d = Dir::new();
    for c in networking_lab_core::Command::ALL {
        d.ok(&[c.id(), "--help"]);
        assert!(d.ok(&["commands"]).contains(c.id()));
    }
}

/// `examples/sample.sh` draws a lab with every editing command.
#[test]
fn the_sample_script_runs_and_uses_every_file_and_edit_command() {
    let d = Dir::new();
    let script = examples().join("sample.sh");
    let out = Command::new("bash").arg(&script).arg(d.0.path()).env("NETWORKING_LAB", BIN).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = std::fs::read_to_string(script).unwrap();
    for c in networking_lab_core::Command::ALL {
        let words = [format!("lab {} ", c.id()), format!("lab {}\n", c.id())];
        assert!(words.iter().any(|w| text.contains(w)), "sample.sh does not use {}", c.id());
    }
}

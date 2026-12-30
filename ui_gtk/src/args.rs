// SPDX-FileCopyrightText: 2026 Florian Wilhelm
// SPDX-License-Identifier: GPL-3.0-or-later

//! The command line, parsed with no window in sight.

use std::path::PathBuf;

pub const USAGE: &str = "usage: networking-lab-gtk [FILE] [--render-to PNG] [--size WxH] [--dark]

  FILE             the topology; one that does not exist yet is created on the first save
  --render-to PNG  draw FILE into PNG and exit, with no display
  --size WxH       the picture's size in pixels (default 1000x640)
  --dark           draw it in dark colours
";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub file: Option<PathBuf>,
    pub render_to: Option<PathBuf>,
    pub size: (i32, i32),
    pub dark: bool,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args { file: None, render_to: None, size: (1000, 640), dark: false };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--render-to" => parsed.render_to = Some(args.next().ok_or("--render-to needs a path")?.into()),
            "--size" => {
                let size = args.next().ok_or("--size needs WxH")?;
                parsed.size = size
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .filter(|&(w, h): &(i32, i32)| w > 0 && h > 0)
                    .ok_or_else(|| format!("--size {size:?} is not WxH"))?;
            }
            "--dark" => parsed.dark = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag}")),
            file if parsed.file.is_none() => parsed.file = Some(file.into()),
            extra => return Err(format!("one file at a time ({extra:?} is a second)")),
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(line: &str) -> Result<Args, String> {
        parse(line.split_whitespace().map(String::from))
    }

    #[test]
    fn a_file_and_a_picture_of_it() {
        let a = of("lab.toml --render-to out.png --size 320x200 --dark").unwrap();
        assert_eq!((a.file, a.render_to), (Some("lab.toml".into()), Some("out.png".into())));
        assert_eq!((a.size, a.dark), ((320, 200), true));
    }

    #[test]
    fn mistakes_are_named() {
        for (line, want) in [
            ("--size 3", "WxH"),
            ("--size 0x5", "WxH"),
            ("--render-to", "path"),
            ("-x", "-x"),
            ("a b", "second"),
        ] {
            assert!(of(line).unwrap_err().contains(want), "{line}");
        }
    }
}

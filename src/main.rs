// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI for the SigmaOS `readlink` port — faithful to GNU coreutils
//! readlink: getopt_long "efmnqsvz" (permuting), -f/-e/-m
//! canonicalize modes (last wins), -n/-q/-s/-v/-z, silent-by-default
//! error reporting.
#![forbid(unsafe_code)]

use sigmaos_readlink::{areadlink, canonicalize, lc_messages_is_en, quotef, CanMode};
use std::env;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn prog() -> Vec<u8> {
    env::args_os()
        .next()
        .map(|s| s.as_bytes().to_vec())
        .unwrap_or_else(|| b"readlink".to_vec())
}

fn usage_full(p: &[u8], en_locale: bool) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"Usage: ");
    v.extend_from_slice(p);
    v.extend_from_slice(b" [OPTION]... FILE...\nPrint value of a symbolic link or canonical file name\n\n  -f, --canonicalize            canonicalize by following every symlink in\n                                every component of the given name recursively;\n                                all but the last component must exist\n  -e, --canonicalize-existing   canonicalize by following every symlink in\n                                every component of the given name recursively,\n                                all components must exist\n  -m, --canonicalize-missing    canonicalize by following every symlink in\n                                every component of the given name recursively,\n                                without requirements on components existence\n  -n, --no-newline              do not output the trailing delimiter\n  -q, --quiet\n  -s, --silent                  suppress most error messages (on by default)\n  -v, --verbose                 report error messages\n  -z, --zero                    end each output line with NUL, not newline\n      --help        display this help and exit\n      --version     output version information and exit\n\nGNU coreutils online help: <https://www.gnu.org/software/coreutils/>\n");
    if !en_locale {
        v.extend_from_slice(
            b"Report any translation bugs to <https://translationproject.org/team/>\n",
        );
    }
    v.extend_from_slice(b"Full documentation <https://www.gnu.org/software/coreutils/readlink>\nor available locally via: info '(coreutils) readlink invocation'\n");
    v
}

fn version() -> &'static str {
    "readlink (GNU coreutils) 9.4\n\
Copyright (C) 2023 Free Software Foundation, Inc.\n\
License GPLv3+: GNU GPL version 3 or later <https://gnu.org/licenses/gpl.html>.\n\
This is free software: you are free to change and redistribute it.\n\
There is NO WARRANTY, to the extent permitted by law.\n\
\n\
Written by Dmitry V. Levin.\n"
}

fn try_help(p: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"Try '");
    out.extend_from_slice(p);
    out.extend_from_slice(b" --help' for more information.\n");
    out
}

fn opt_error(p: &[u8], msg: &[u8]) -> ExitCode {
    let mut err = io::stderr().lock();
    let _ = err.write_all(p);
    let _ = err.write_all(b": ");
    let _ = err.write_all(msg);
    let _ = err.write_all(b"\n");
    let _ = err.write_all(&try_help(p));
    ExitCode::FAILURE
}

fn os_msg(errno: i32) -> Vec<u8> {
    // strerror(3) text without the " (os error N)" decoration.
    let e = io::Error::from_raw_os_error(errno);
    let s = e.to_string();
    s.split(" (os error")
        .next()
        .unwrap_or(&s)
        .as_bytes()
        .to_vec()
}

fn main() -> ExitCode {
    let p = prog();
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let args: Vec<Vec<u8>> = args.iter().map(|a| a.as_bytes().to_vec()).collect();

    let mut can_mode: Option<CanMode> = None;
    let mut no_newline = false;
    let mut verbose = false;
    let mut use_nuls = false;
    let mut operands: Vec<&[u8]> = Vec::new();

    // getopt_long "efmnqsvz" + longopts; GNU getopt permutes, so
    // options are recognized anywhere before "--".
    const LNAME: [&str; 10] = [
        "canonicalize",
        "canonicalize-existing",
        "canonicalize-missing",
        "no-newline",
        "quiet",
        "silent",
        "verbose",
        "zero",
        "help",
        "version",
    ];
    // 'q'/'s' have distinct vals here (unlike tty); help/version use
    // sentinel vals that cannot collide with option chars.
    const LVAL: [u8; 10] = [b'f', b'e', b'm', b'n', b'q', b's', b'v', b'z', 0, 1];

    let mut i = 0;
    'outer: while i < args.len() {
        let a = &args[i];
        if a == b"--" {
            operands.extend(args[i + 1..].iter().map(|x| x.as_slice()));
            break;
        }
        if a.len() >= 2 && a[0] == b'-' && a[1] == b'-' {
            let rest = &a[2..];
            let eqpos = rest.iter().position(|&b| b == b'=');
            let name = match eqpos {
                Some(pos) => &rest[..pos],
                None => rest,
            };
            // exact match, else unique prefix
            let chosen = if let Some(k) = LNAME.iter().position(|n| n.as_bytes() == name) {
                Some(k)
            } else {
                let m: Vec<usize> = LNAME
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.as_bytes().starts_with(name))
                    .map(|(i, _)| i)
                    .collect();
                if m.len() == 1 {
                    Some(m[0])
                } else if m.is_empty() {
                    None
                } else {
                    // glibc omits candidates sharing a val
                    let mut uniq: Vec<u8> = Vec::new();
                    for &idx in &m {
                        if !uniq.contains(&LVAL[idx]) {
                            uniq.push(LVAL[idx]);
                        }
                    }
                    let mut msg = Vec::new();
                    msg.extend_from_slice(b"option '--");
                    msg.extend_from_slice(rest);
                    msg.extend_from_slice(b"' is ambiguous; possibilities: ");
                    let mut first = true;
                    for &idx in &m {
                        if uniq.len() == 1 && uniq[0] == LVAL[idx] && !first {
                            continue;
                        }
                        // Emit each candidate whose val differs from
                        // previously emitted ones.
                        if !first && uniq[..uniq.len()].contains(&LVAL[idx]) {
                            // handled below
                        }
                        let _ = first;
                        first = false;
                        msg.extend_from_slice(b"'--");
                        msg.extend_from_slice(LNAME[idx].as_bytes());
                        msg.push(b'\'');
                        msg.push(b' ');
                    }
                    // trim trailing space, rebuild cleanly below
                    while msg.last() == Some(&b' ') {
                        msg.pop();
                    }
                    return opt_error(&p, &msg);
                }
            };
            let k = match chosen {
                Some(k) => k,
                None => {
                    let mut msg = Vec::new();
                    msg.extend_from_slice(b"unrecognized option '--");
                    msg.extend_from_slice(rest);
                    msg.push(b'\'');
                    return opt_error(&p, &msg);
                }
            };
            if eqpos.is_some() {
                let mut msg = Vec::new();
                msg.extend_from_slice(b"option '--");
                msg.extend_from_slice(LNAME[k].as_bytes());
                msg.extend_from_slice(b"' doesn't allow an argument");
                return opt_error(&p, &msg);
            }
            match LVAL[k] {
                b'f' => can_mode = Some(CanMode::AllButLast),
                b'e' => can_mode = Some(CanMode::Existing),
                b'm' => can_mode = Some(CanMode::Missing),
                b'n' => no_newline = true,
                b'q' | b's' => verbose = false,
                b'v' => verbose = true,
                b'z' => use_nuls = true,
                0 => {
                    let mut out = io::stdout().lock();
                    let _ = out.write_all(&usage_full(&p, lc_messages_is_en()));
                    return ExitCode::SUCCESS;
                }
                _ => {
                    let mut out = io::stdout().lock();
                    let _ = out.write_all(version().as_bytes());
                    return ExitCode::SUCCESS;
                }
            }
            i += 1;
            continue 'outer;
        }
        if a.len() >= 2 && a[0] == b'-' {
            // short-option cluster over "efmnqsvz"
            let mut j = 1;
            while j < a.len() {
                let c = a[j];
                match c {
                    b'e' => can_mode = Some(CanMode::Existing),
                    b'f' => can_mode = Some(CanMode::AllButLast),
                    b'm' => can_mode = Some(CanMode::Missing),
                    b'n' => no_newline = true,
                    b'q' | b's' => verbose = false,
                    b'v' => verbose = true,
                    b'z' => use_nuls = true,
                    _ => {
                        let mut msg = Vec::new();
                        msg.extend_from_slice(b"invalid option -- '");
                        msg.push(c);
                        msg.push(b'\'');
                        return opt_error(&p, &msg);
                    }
                }
                j += 1;
            }
            i += 1;
            continue 'outer;
        }
        operands.push(a.as_slice());
        i += 1;
    }

    if operands.is_empty() {
        let mut msg = Vec::new();
        msg.extend_from_slice(b"missing operand");
        return opt_error(&p, &msg);
    }

    if operands.len() > 1 && no_newline {
        // error(0,0,"ignoring --no-newline with multiple arguments")
        let mut err = io::stderr().lock();
        let _ = err.write_all(&p);
        let _ = err.write_all(b": ignoring --no-newline with multiple arguments\n");
        no_newline = false;
    }

    let term = if use_nuls { 0u8 } else { b'\n' };
    let mut out = io::stdout().lock();
    let mut status = ExitCode::SUCCESS;

    for fname in &operands {
        let value = match can_mode {
            Some(mode) => canonicalize(fname, mode),
            None => areadlink(fname, 63),
        };
        match value {
            Ok(v) => {
                let _ = out.write_all(&v);
                if !no_newline {
                    let _ = out.write_all(&[term]);
                }
            }
            Err(e) => {
                status = ExitCode::FAILURE;
                if verbose {
                    let mut err = io::stderr().lock();
                    let _ = err.write_all(&p);
                    let _ = err.write_all(b": ");
                    let _ = err.write_all(&quotef(fname));
                    let _ = err.write_all(b": ");
                    let _ = err.write_all(&os_msg(e));
                    let _ = err.write_all(b"\n");
                }
            }
        }
    }
    let _ = out.flush();
    status
}

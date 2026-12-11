#![forbid(unsafe_code)]
use sigmaos_readlink::{canonicalize, read_link};
use std::env;
use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "--version") {
        println!("Usage: readlink [OPTION]... FILE...\n\nPrint value of a symbolic link or canonical file name.\n\n  -f, --canonicalize   canonicalize by following every symlink\n  -e, --canonicalize-existing  canonicalize, all components must exist\n  -m, --canonicalize-missing   canonicalize, no components need exist\n  -n, --no-newline     do not output the trailing newline\n  -q, --quiet          suppress most error messages\n      --help        display this help and exit\n      --version     output version information and exit");
        return ExitCode::SUCCESS;
    }
    let mut canonical = false;
    let mut no_nl = false;
    let mut quiet = false;
    let mut files: Vec<String> = Vec::new();
    for a in &args {
        match a.as_str() {
            "-f" | "--canonicalize" => canonical = true,
            "-e" | "--canonicalize-existing" => canonical = true,
            "-m" | "--canonicalize-missing" => canonical = true,
            "-n" | "--no-newline" => no_nl = true,
            "-q" | "--quiet" => quiet = true,
            s if s.starts_with('-') && s.len() > 1 => {
                let mut ok = true;
                for c in s[1..].chars() {
                    match c {
                        'f' | 'e' | 'm' => canonical = true,
                        'n' => no_nl = true,
                        'q' => quiet = true,
                        _ => ok = false,
                    }
                }
                if !ok {
                    eprintln!("readlink: invalid option -- '{}'", &s[1..2]);
                    eprintln!("Try 'readlink --help' for more information.");
                    return ExitCode::from(1);
                }
            }
            _ => files.push(a.clone()),
        }
    }
    if files.is_empty() {
        eprintln!("readlink: missing operand");
        eprintln!("Try 'readlink --help' for more information.");
        return ExitCode::from(1);
    }
    let mut status = ExitCode::SUCCESS;
    for f in &files {
        let res = if canonical {
            canonicalize(f)
        } else {
            read_link(f)
        };
        match res {
            Ok(t) => {
                if no_nl {
                    print!("{t}");
                } else {
                    println!("{t}");
                }
            }
            Err(e) => {
                if !quiet {
                    let _ = writeln!(io::stderr(), "readlink: {f}: {e}");
                }
                status = ExitCode::from(1);
            }
        }
    }
    status
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Faithful port of the readlink(1) core: gnulib
//! `canonicalize_filename_mode` (component-wise symlink resolution
//! with CAN_EXISTING / CAN_ALL_BUT_LAST / CAN_MISSING modes and ELOOP
//! detection), `areadlink_with_size`, and the gnulib `quotearg`
//! shell-escape style used by the verbose error diagnostic.
#![warn(missing_docs)]

use std::sync::OnceLock;

// ------------------------------------------------------------------
// Locale detection (gnulib gettext_quote / MB_CUR_MAX)
// ------------------------------------------------------------------

/// Whether the locale codeset is UTF-8 (single-byte locales get ''
/// quotes and per-byte isprint checks, like MB_CUR_MAX == 1).
pub fn is_utf8_locale() -> bool {
    static UTF8: OnceLock<bool> = OnceLock::new();
    *UTF8.get_or_init(|| {
        // SAFETY: one-time locale probe at first use.
        unsafe {
            libc::setlocale(libc::LC_ALL, b"\0".as_ptr() as *const libc::c_char);
            let cs = libc::nl_langinfo(libc::CODESET);
            if cs.is_null() {
                return false;
            }
            let v = std::ffi::CStr::from_ptr(cs).to_string_lossy();
            let u = v.to_ascii_uppercase();
            u.contains("UTF-8") || u.contains("UTF8")
        }
    })
}

fn unibyte_locale() -> bool {
    !is_utf8_locale()
}

// ------------------------------------------------------------------
// quotearg: faithful port of quotearg_buffer_restyled for the styles
// pathchk needs (shell_escape+colon, shell_escape_always, locale).
// ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum QStyle {
    /// Resolved shell_always_quoting_style (all shell styles resolve
    /// to this inside quotearg_buffer_restyled).
    ShellAlways,
    /// c_quoting_style (single-quote restyle).
    CQuote,
    /// locale_quoting_style.
    Locale,
}

struct QState {
    out: Vec<u8>,
    elide: bool,
    style: QStyle,
    escaping: bool,
    pending_shell_escape_end: bool,
    encountered_single_quote: bool,
    all_compat: bool,
    unibyte: bool,
    qtt_colon: bool,
}

impl QState {
    #[inline]
    fn store(&mut self, c: u8) {
        self.out.push(c);
    }

    /// START_ESC — Err means C `goto force_outer_quoting_style`.
    fn start_esc(&mut self) -> Result<(), ()> {
        if self.elide {
            return Err(());
        }
        self.escaping = true;
        if self.style == QStyle::ShellAlways && !self.pending_shell_escape_end {
            self.store(b'\'');
            self.store(b'$');
            self.store(b'\'');
            self.pending_shell_escape_end = true;
        }
        self.store(b'\\');
        Ok(())
    }

    /// END_ESC — runs before every store_c.
    fn end_esc(&mut self) {
        if self.pending_shell_escape_end && !self.escaping {
            self.store(b'\'');
            self.store(b'\'');
            self.pending_shell_escape_end = false;
        }
    }
}

/// UTF-8 quote marks for locale_quoting_style (gettext_quote fallback).
fn locale_quotes() -> (&'static [u8], &'static [u8]) {
    if is_utf8_locale() {
        ("\u{2018}".as_bytes(), "\u{2019}".as_bytes())
    } else {
        (b"'", b"'")
    }
}

/// scan one char / multibyte sequence: (length, printable)
fn scan_mb(arg: &[u8], i: usize, unibyte: bool) -> (usize, bool) {
    if unibyte {
        let c = arg[i];
        return (1, (0x20..=0x7e).contains(&c));
    }
    let rest = &arg[i..];
    match std::str::from_utf8(rest) {
        Ok(s) => {
            let ch = s.chars().next().unwrap();
            (ch.len_utf8(), is_c32print(ch))
        }
        Err(e) => {
            let v = e.valid_up_to();
            if v > 0 {
                let ch = std::str::from_utf8(&rest[..v])
                    .unwrap()
                    .chars()
                    .next()
                    .unwrap();
                (ch.len_utf8(), is_c32print(ch))
            } else {
                (1, false)
            }
        }
    }
}

extern "C" {
    /// POSIX iswprint(3); wint_t is u32 on Linux.
    fn iswprint(wc: u32) -> i32;
}

/// gnulib c32isprint on glibc/Linux resolves to the system iswprint(3)
/// under the (already set) locale.
fn is_c32print(ch: char) -> bool {
    // SAFETY: iswprint is always safe to call; the locale was set by
    // is_utf8_locale() before any multibyte scan.
    unsafe { iswprint(ch as u32) != 0 }
}

/// Result of one quotearg_buffer_restyled pass: output bytes plus the
/// state variables that persist across C's `goto process_input`
/// re-run (pending_shell_escape_end, encountered_single_quote,
/// all_c_and_shell_quote_compat are declared before the label in
/// coreutils 9.4's quotearg.c and therefore carry over).
#[derive(Default)]
pub struct QResult {
    out: Vec<u8>,
    pending_end: bool,
    all_compat: bool,
    encountered_sq: bool,
}

/// One pass of quotearg_buffer_restyled.
/// `pending0` seeds pending_shell_escape_end (nonzero only on the
/// C-faithful re-run after the single-quote scan pass).
/// Err(()) == C `goto force_outer_quoting_style`.
fn quotearg_pass(
    arg: &[u8],
    elide: bool,
    style: QStyle,
    qtt_colon: bool,
    pending0: bool,
) -> Result<QResult, ()> {
    let n = arg.len();
    let (left_quote, right_quote) = if style == QStyle::Locale {
        locale_quotes()
    } else {
        (&b"'"[..], &b"'"[..])
    };
    // quote_string: c/shell styles use "'" (shell) or "\"" (c);
    // locale uses right_quote.
    let quote_string: &[u8] = match style {
        QStyle::CQuote => b"\"",
        QStyle::Locale => right_quote,
        _ => b"'",
    };
    // is_shell: C `quoting_style == shell_always_quoting_style` after
    // style resolution — true for both ShellAlways and CQuote? No:
    // CQuote is the literal c_quoting_style, not shell_always.
    let is_shell = style == QStyle::ShellAlways;

    let mut q = QState {
        out: Vec::new(),
        elide,
        style,
        escaping: false,
        pending_shell_escape_end: pending0,
        encountered_single_quote: false,
        all_compat: true,
        unibyte: unibyte_locale(),
        qtt_colon,
    };

    // ---- style-resolution switch ----
    match style {
        QStyle::CQuote => {
            if !elide {
                q.store(b'"');
            }
        }
        QStyle::Locale => {
            if !elide {
                for &b in left_quote {
                    q.store(b);
                }
            }
        }
        QStyle::ShellAlways => {
            if !elide {
                q.store(b'\'');
            }
        }
    }

    let mut i = 0usize;
    while i < n {
        q.escaping = false;
        let mut is_right_quote = false;
        // backslash_escapes && style != shell_always && quote_string_len
        // && memeq(arg+i, quote_string)
        if style != QStyle::ShellAlways
            && !quote_string.is_empty()
            && arg[i..].starts_with(quote_string)
        {
            if elide {
                return Err(());
            }
            is_right_quote = true;
        }

        let c = arg[i];
        let mut compat = false;
        let mut esc: Option<u8> = None;
        let mut mb: Option<(usize, bool)> = None;
        let mut pre: Option<&'static [u8]> = None;

        match c {
            0 => {
                q.start_esc()?;
                if style != QStyle::ShellAlways && i + 1 < n && arg[i + 1].is_ascii_digit() {
                    q.store(b'0');
                    q.store(b'0');
                }
                // c = '0' → store_c stores '0' after the escape prefix
                q.end_esc();
                q.store(b'0');
                if !compat {
                    q.all_compat = false;
                }
                i += 1;
                continue;
            }
            b'?' => {
                // trigraph split only for c_quoting_style with
                // QA_SPLIT_TRIGRAPHS — never set for our callers.
                if is_shell && elide {
                    return Err(());
                }
            }
            0x07 => esc = Some(b'a'),
            0x08 => esc = Some(b'b'),
            0x0c => esc = Some(b'f'),
            b'\n' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'n');
            }
            b'\r' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'r');
            }
            b'\t' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b't');
            }
            0x0b => esc = Some(b'v'),
            b'\\' => {
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    // goto store_c: raw backslash
                } else {
                    esc = Some(b'\\');
                }
            }
            b'{' | b'}' => {
                if n == 1 {
                    // isolated → falls into #/~ group → i==0 →
                    // space/special group
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b'#' | b'~' => {
                if i == 0 {
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b' ' => {
                compat = true;
                if is_shell && elide {
                    return Err(());
                }
            }
            b'!' | b'"' | b'$' | b'&' | b'(' | b')' | b'*' | b';' | b'<' | b'=' | b'>' | b'['
            | b'^' | b'`' | b'|' => {
                if is_shell && elide {
                    return Err(());
                }
            }
            b'\'' => {
                q.encountered_single_quote = true;
                compat = true;
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    pre = Some(b"'\\'");
                    q.pending_shell_escape_end = false;
                }
            }
            b'%'
            | b'+'
            | b','
            | b'-'
            | b'.'
            | b'/'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b']'
            | b'_'
            | b'a'..=b'z'
            | b':' => {
                compat = true;
            }
            _ => {
                mb = Some(scan_mb(arg, i, q.unibyte));
            }
        }

        if let Some((m, printable)) = mb {
            compat = printable;
            if 1 < m || (!printable) {
                // multibyte sequence or unprintable unibyte char
                let ilim = i + m;
                let mut j = i;
                let mut cc = arg[j];
                loop {
                    if !printable {
                        q.start_esc()?;
                        q.store(b'0' + (cc >> 6));
                        q.store(b'0' + ((cc >> 3) & 7));
                        cc = b'0' + (cc & 7);
                    } else if is_right_quote {
                        q.store(b'\\');
                        is_right_quote = false;
                    }
                    if ilim <= j + 1 {
                        break;
                    }
                    q.end_esc();
                    q.store(cc);
                    j += 1;
                    cc = arg[j];
                }
                q.end_esc();
                q.store(cc);
                if !compat {
                    q.all_compat = false;
                }
                i = j + 1;
                continue;
            }
        }

        // quote_these_too escape: consulted when
        // ((backslash_escapes && style != shell_always) || elide)
        // && quote_these_too && bit(c).  backslash_escapes and
        // quote_string_len are always true for our styles; only ':'
        // is ever flagged.
        if !is_right_quote && (!is_shell || elide) && q.qtt_colon && c == b':' {
            q.start_esc()?;
            q.end_esc();
            q.store(b':');
            if !compat {
                q.all_compat = false;
            }
            i += 1;
            continue;
        }

        if let Some(p) = pre {
            for &b in p {
                q.store(b);
            }
        }
        if esc.is_some() {
            q.start_esc()?;
        }
        q.end_esc();
        q.store(esc.unwrap_or(c));
        if !compat {
            q.all_compat = false;
        }
        i += 1;
    }

    if q.out.is_empty() && is_shell && elide {
        return Err(());
    }

    // closing quote_string
    if !elide {
        for &b in quote_string {
            q.store(b);
        }
    }
    Ok(QResult {
        out: q.out,
        pending_end: q.pending_shell_escape_end,
        all_compat: q.all_compat,
        encountered_sq: q.encountered_single_quote,
    })
}

/// Non-elide shell_always pass with the C-faithful single-quote
/// handling: a scan pass detects whether every character is compatible
/// with both C and shell quoting; if so the result is restyled to
/// c_quoting_style, otherwise the pass re-runs with
/// pending_shell_escape_end carried over from the scan.
fn quotearg_shell_full(arg: &[u8], qtt_colon: bool) -> Vec<u8> {
    let r = quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, false).unwrap_or_default();
    if !r.encountered_sq {
        return r.out;
    }
    if r.all_compat {
        return quotearg_pass(arg, false, QStyle::CQuote, qtt_colon, false)
            .map(|x| x.out)
            .unwrap_or_default();
    }
    quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, r.pending_end)
        .map(|x| x.out)
        .unwrap_or_default()
}

/// quotef(): shell-escape quoting with ':' in quote_these_too.
/// Used for file-name diagnostics (coreutils quotef).
pub fn quotef(name: &[u8]) -> Vec<u8> {
    match quotearg_pass(name, true, QStyle::ShellAlways, true, false) {
        Ok(v) => v.out,
        Err(()) => quotearg_shell_full(name, false),
    }
}

/// quoteaf(): shell_escape_always_quoting_style — always '…' quoted,
/// restyled to "…" when a single quote is the only problem.
pub fn quoteaf(name: &[u8]) -> Vec<u8> {
    quotearg_shell_full(name, false)
}

/// quote(): locale_quoting_style — always quoted, C-style escapes.
pub fn quote_locale(name: &[u8]) -> Vec<u8> {
    quotearg_pass(name, false, QStyle::Locale, false, false)
        .map(|x| x.out)
        .unwrap_or_default()
}
use std::ffi::CString;

/// canonicalize_filename_mode modes (gnulib canonicalize.h).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CanMode {
    /// CAN_EXISTING: all components must exist.
    Existing,
    /// CAN_ALL_BUT_LAST: all but the last component must exist.
    AllButLast,
    /// CAN_MISSING: no existence requirements.
    Missing,
}

fn c_path(bytes: &[u8]) -> CString {
    CString::new(bytes).unwrap_or_default()
}

fn errno() -> i32 {
    // SAFETY: __errno_location is always available on Linux glibc.
    unsafe { *libc::__errno_location() }
}

/// file_accessible(): faccessat(AT_FDCWD, file, F_OK, AT_EACCESS).
fn file_accessible(path: &[u8]) -> bool {
    let c = c_path(path);
    // SAFETY: c is a valid NUL-terminated path for the call duration.
    unsafe { libc::faccessat(libc::AT_FDCWD, c.as_ptr(), libc::F_OK, libc::AT_EACCESS) == 0 }
}

/// stat(2) following symlinks; returns (st_dev, st_ino) or errno.
fn stat_dev_ino(path: &[u8]) -> Result<(u64, u64), i32> {
    let c = c_path(path);
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: st is a valid out-pointer; c is NUL-terminated.
    let rc = unsafe { libc::stat(c.as_ptr(), &mut st) };
    if rc != 0 {
        return Err(errno());
    }
    Ok((st.st_dev as u64, st.st_ino as u64))
}

/// readlink(2) into a caller buffer; Ok(n) bytes read, Err(errno).
fn readlink_buf(path: &[u8], buf: &mut [u8]) -> Result<usize, i32> {
    let c = c_path(path);
    // SAFETY: buf is valid writable memory of buf.len() bytes.
    let n = unsafe { libc::readlink(c.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        Err(errno())
    } else {
        Ok(n as usize)
    }
}

fn getcwd() -> Result<Vec<u8>, i32> {
    let mut buf = vec![0u8; 4096];
    loop {
        // SAFETY: buf is valid writable memory of buf.len() bytes.
        let c = unsafe { libc::getcwd(buf.as_mut_ptr().cast(), buf.len()) };
        if !c.is_null() {
            let len = buf.iter().position(|&b| b == 0).unwrap();
            buf.truncate(len);
            return Ok(buf);
        }
        match errno() {
            libc::ERANGE => {
                if buf.len() >= 1 << 20 {
                    return Err(errno());
                }
                buf.resize(buf.len() * 2, 0);
            }
            e => return Err(e),
        }
    }
}

/// areadlink_with_size(): read the symlink target of `file`.
/// `size` is only an allocation hint (readlink.c passes 63).
pub fn areadlink(file: &[u8], size: usize) -> Result<Vec<u8>, i32> {
    // SYMLINK_MAX sanity bound and INITIAL_LIMIT_BOUND from gnulib.
    let symlink_max = 1024usize;
    let initial_limit_bound = 8 * 1024usize;
    let initial_limit = if symlink_max < initial_limit_bound {
        symlink_max + 1
    } else {
        initial_limit_bound
    };
    let stackbuf_size = 128usize;
    let mut buf_size = if size == 0 {
        stackbuf_size
    } else if size < initial_limit {
        size + 1
    } else {
        initial_limit
    };
    let maxsize = isize::MAX as usize; // MAXSIZE on 64-bit
    loop {
        let mut buf = vec![0u8; buf_size];
        let n = readlink_buf(file, &mut buf)?;
        if n < buf_size {
            buf.truncate(n);
            return Ok(buf);
        }
        if buf_size <= maxsize / 2 {
            buf_size *= 2;
        } else if buf_size < maxsize {
            buf_size = maxsize;
        } else {
            return Err(libc::ENOMEM);
        }
    }
}

/// suffix_requires_dir_check(): does END (the unparsed remainder,
/// which is empty or starts with '/') force a directory check on the
/// just-appended component?
fn suffix_requires_dir_check(end: &[u8]) -> bool {
    let mut i = 0;
    while i < end.len() && end[i] == b'/' {
        while i < end.len() && end[i] == b'/' {
            i += 1;
        }
        if i >= end.len() {
            return true; // trailing '/' → '\0' case
        }
        let c = end[i];
        i += 1;
        if c != b'.' {
            return false;
        }
        // "/." at end, or "/.." (even if not trailing) is trouble.
        if i >= end.len() || (end[i] == b'.' && (i + 1 >= end.len() || end[i + 1] == b'/')) {
            return true;
        }
        // Otherwise the C `while (ISSLASH(*end))` re-tests the char
        // now at i; only '/' continues the loop.
    }
    false
}

/// canonicalize_filename_mode(): faithful port of gnulib
/// canonicalize_filename_mode_stk for Linux
/// (DOUBLE_SLASH_IS_DISTINCT_ROOT = false, FILE_SYSTEM_PREFIX_LEN = 0,
/// no CAN_NOLINKS).
///
/// Returns the canonical absolute path, or Err(errno).
pub fn canonicalize(name: &[u8], mode: CanMode) -> Result<Vec<u8>, i32> {
    if name.is_empty() {
        return Err(libc::ENOENT);
    }
    let can_exist = mode;
    let logical = false; // CAN_NOLINKS is never set by readlink

    // rname = resolved output; dest = its length (always == rname.len()).
    let mut rname: Vec<u8> = Vec::with_capacity(4096);
    // name_buf = the remaining input being walked; pos = `start`.
    let mut name_buf: Vec<u8> = name.to_vec();
    let mut pos = 0usize;

    if name_buf[0] == b'/' {
        rname.push(b'/');
    } else {
        rname.extend_from_slice(&getcwd()?);
    }
    let prefix_len = 0usize; // FILE_SYSTEM_PREFIX_LEN on Linux
    let mut dest = rname.len();

    let mut num_links = 0i32;
    // ELOOP detection: set of (parent dev, parent ino, remaining input).
    let mut seen: std::collections::HashSet<(u64, u64, Vec<u8>)> = std::collections::HashSet::new();

    loop {
        // Skip sequence of file name separators.
        while pos < name_buf.len() && name_buf[pos] == b'/' {
            pos += 1;
        }
        // Find end of component.
        let mut end = pos;
        while end < name_buf.len() && name_buf[end] != b'/' {
            end += 1;
        }
        let startlen = end - pos;
        if startlen == 0 {
            break;
        }
        let comp: Vec<u8> = name_buf[pos..end].to_vec();
        if comp == b"." {
            // nothing
        } else if comp == b".." {
            // Back up to previous component, ignore if at root.
            if dest > prefix_len + 1 {
                dest -= 1;
                while dest > 0 && rname[dest - 1] != b'/' {
                    dest -= 1;
                }
                rname.truncate(dest);
            }
        } else {
            // Append component.
            if rname[dest - 1] != b'/' {
                rname.push(b'/');
                dest += 1;
            }
            rname.extend_from_slice(&comp);
            dest += startlen;
            debug_assert_eq!(dest, rname.len());

            // Try readlink on the resolved path so far.
            let cur = rname.clone();
            let mut linkbuf = vec![0u8; 256];
            let n = loop {
                match readlink_buf(&cur, &mut linkbuf) {
                    Ok(n) if n < linkbuf.len() => break Ok(n),
                    Ok(_) => linkbuf.resize(linkbuf.len() * 2, 0),
                    Err(e) => break Err(e),
                }
            };
            match n {
                Ok(nlinks) => {
                    // A physical traversal and RNAME is a symlink.
                    if num_links < 20 {
                        num_links += 1;
                    } else {
                        // *start is always non-NUL here (a component is
                        // being processed), so the C `else if (*start)`
                        // always runs: ELOOP detection.
                        // stat the parent directory: rname minus the
                        // just-appended component.
                        let parent = if dest > startlen {
                            rname[..dest - startlen].to_vec()
                        } else {
                            b".".to_vec()
                        };
                        match stat_dev_ino(&parent) {
                            Ok((dev, ino)) => {
                                let key = name_buf[pos..].to_vec();
                                if !seen.insert((dev, ino, key)) {
                                    if can_exist == CanMode::Missing {
                                        // C `continue`: skip the link
                                        // substitution entirely — the
                                        // component stays literal and
                                        // the walk moves past it.
                                        pos = end;
                                        continue;
                                    }
                                    return Err(libc::ELOOP);
                                }
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    let target = linkbuf[..nlinks].to_vec();
                    let target_absolute = target.first() == Some(&b'/');
                    // Substitute: new input = target ++ remainder.
                    let mut newbuf = target;
                    newbuf.extend_from_slice(&name_buf[end..]);
                    name_buf = newbuf;
                    pos = 0;
                    if target_absolute {
                        // Absolute symlink: rname = "/".
                        rname.truncate(1);
                        dest = 1;
                    } else {
                        // Relative: back up to previous component.
                        if dest > prefix_len + 1 {
                            dest -= 1;
                            while dest > 0 && rname[dest - 1] != b'/' {
                                dest -= 1;
                            }
                            rname.truncate(dest);
                        }
                    }
                    continue;
                }
                Err(e) => {
                    // Not a symlink (or lookup error): existence rules.
                    let endrest = &name_buf[end..];
                    let middle = if suffix_requires_dir_check(endrest) {
                        // dir_check: rname + "/./" must be accessible.
                        let mut p = rname[..dest].to_vec();
                        p.extend_from_slice(b"/./");
                        file_accessible(&p)
                    } else if !logical {
                        e == libc::EINVAL
                    } else {
                        !endrest.is_empty() || file_accessible(&rname[..dest])
                    };
                    // CAN_ALL_BUT_LAST: last component may be ENOENT when
                    // the remainder is all slashes or empty.
                    let third = can_exist == CanMode::AllButLast
                        && e == libc::ENOENT
                        && endrest.iter().all(|&b| b == b'/');
                    if !(can_exist == CanMode::Missing || middle || third) {
                        return Err(e);
                    }
                }
            }
        }
        pos = end;
    }

    // Trailing slash trim (DOUBLE_SLASH_IS_DISTINCT_ROOT = false).
    if dest > prefix_len + 1 && rname[dest - 1] == b'/' {
        dest -= 1;
    }
    if dest == 0 {
        rname.push(b'/');
        dest = 1;
    }
    rname.truncate(dest);
    Ok(rname)
}

/// Mirrors gnulib `emit_ancillary_info`: returns true when the
/// effective LC_MESSAGES locale name starts with "en_" (English
/// locales suppress the --help translation-bugs line). Applies
/// `setlocale(LC_ALL, "")` first, like `initialize_main`.
pub fn lc_messages_is_en() -> bool {
    // SAFETY: setlocale with valid category and ""/NULL pointers is
    // always safe; the returned pointer is a static C string.
    unsafe {
        libc::setlocale(libc::LC_ALL, b"\0".as_ptr().cast());
        let p = libc::setlocale(libc::LC_MESSAGES, std::ptr::null());
        if p.is_null() {
            return false;
        }
        std::ffi::CStr::from_ptr(p).to_bytes().starts_with(b"en_")
    }
}

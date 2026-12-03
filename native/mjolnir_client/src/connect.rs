//! Connection-related commands: Iroh QUIC shell, WebSocket PTY, TCP proxy, SSH tunnel.

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use iroh::endpoint::Endpoint;
use iroh::{EndpointAddr, PublicKey, RelayUrl};
use mjolnir_protocol::{
    read_frame, write_frame, Frame, PROTOCOL_VERSION, SHELL_ALPN, SHELL_ALPN_V2, TCP_FWD_ALPN,
};
#[cfg(unix)]
use nix::sys::termios;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use tokio::io::AsyncReadExt;
use tokio_tungstenite::tungstenite::Message;

// --- Terminal size ---

#[cfg(unix)]
fn get_terminal_size() -> (u16, u16) {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) == 0
            && ws.ws_row > 0
            && ws.ws_col > 0
        {
            (ws.ws_row, ws.ws_col)
        } else {
            (24, 80)
        }
    }
}

/// Write PTY output to the local terminal.
///
/// `set_raw_mode` tries to keep stdout blocking. This retry is the backstop
/// for a tty that could not be reopened: a shared `O_NONBLOCK` makes a
/// full-screen paint return EAGAIN (macOS errno 35, "Resource temporarily
/// unavailable"), and `write_all` treats that as fatal.
#[cfg(unix)]
fn write_stdout(data: &[u8]) -> std::io::Result<()> {
    use std::io::ErrorKind;
    let mut stdout = std::io::stdout().lock();
    let mut off = 0;
    while off < data.len() {
        match stdout.write(&data[off..]) {
            Ok(0) => {
                return Err(std::io::Error::new(ErrorKind::WriteZero, "stdout closed"));
            }
            Ok(n) => off += n,
            Err(e) if e.kind() == ErrorKind::Interrupted || e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(e) => return Err(e),
        }
    }
    loop {
        match stdout.flush() {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::Interrupted || e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(windows)]
fn get_terminal_size() -> (u16, u16) {
    crossterm::terminal::size()
        .map(|(cols, rows)| (rows, cols))
        .unwrap_or((24, 80))
}

// --- Terminal raw mode (Unix) ---

/// Saved tty state. `tokio::io::stdin()` parks a blocking thread on fd 0;
/// dropping it does not cancel the read, so `mj connect` would not actually
/// exit until the user pressed a key (the parent shell's prompt waited on
/// that leftover read). We put stdin in O_NONBLOCK and poll it with AsyncFd
/// instead, then restore the original fcntl flags here.
#[cfg(unix)]
#[derive(Clone)]
struct TerminalState {
    termios: termios::Termios,
    fcntl_flags: i32,
}

#[cfg(unix)]
fn fd_flags(fd: i32) -> std::io::Result<i32> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(flags)
    }
}

#[cfg(unix)]
fn fd_set_flags(fd: i32, flags: i32) -> std::io::Result<()> {
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags) };
    if rc < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(unix)]
fn stdin_fcntl_flags() -> std::io::Result<i32> {
    fd_flags(libc::STDIN_FILENO)
}

#[cfg(unix)]
fn stdin_set_fcntl_flags(flags: i32) -> std::io::Result<()> {
    fd_set_flags(libc::STDIN_FILENO, flags)
}

/// `O_NONBLOCK` lives on the open file description, not the descriptor.
/// A login tty's stdin and stdout are usually two descriptors of one
/// description, so the flag set for the stdin poll also makes stdout
/// writes return EAGAIN. Restore both descriptors before returning.
#[cfg(unix)]
fn nonblock_is_shared(reader: i32, writer: i32) -> std::io::Result<bool> {
    let reader_flags = fd_flags(reader)?;
    let writer_before = fd_flags(writer)?;
    fd_set_flags(reader, reader_flags | libc::O_NONBLOCK)?;
    let writer_after = fd_flags(writer)?;
    fd_set_flags(reader, reader_flags)?;
    Ok(writer_before & libc::O_NONBLOCK == 0 && writer_after & libc::O_NONBLOCK != 0)
}

/// Make `reader` nonblocking. When `reader` and `writer` share a file
/// description, `replacement` is installed over `writer` so the flag stays
/// off stdout. `reader` itself is left in place: the stdin poll watches
/// that descriptor, and replacing it with `/dev/tty` makes the poll fail.
/// `replacement` is closed here either way.
#[cfg(unix)]
fn set_reader_nonblocking(
    reader: i32,
    writer: i32,
    replacement: Option<i32>,
) -> std::io::Result<()> {
    let shared = nonblock_is_shared(reader, writer)?;
    if let Some(repl) = replacement {
        let installed = if shared {
            let rc = unsafe { libc::dup2(repl, writer) };
            if rc < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };
        unsafe { libc::close(repl) };
        installed?;
    }
    let flags = fd_flags(reader)?;
    fd_set_flags(reader, flags | libc::O_NONBLOCK)
}

#[cfg(unix)]
fn open_controlling_tty() -> std::io::Result<i32> {
    let fd = unsafe { libc::open(b"/dev/tty\0".as_ptr() as *const libc::c_char, libc::O_RDWR) };
    if fd < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(fd)
    }
}

#[cfg(unix)]
fn set_raw_mode() -> std::io::Result<TerminalState> {
    let stdin = std::io::stdin();
    let original = termios::tcgetattr(&stdin)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("tcgetattr: {}", e)))?;
    let mut raw = original.clone();
    termios::cfmakeraw(&mut raw);
    termios::tcsetattr(&stdin, termios::SetArg::TCSANOW, &raw)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("tcsetattr: {}", e)))?;
    let fcntl_flags = stdin_fcntl_flags()?;
    // Install a second open of the controlling tty on stdout. O_NONBLOCK
    // then applies only to the original stdin, which is what the poll
    // watches. No tty (a pipe) leaves the shared flag in place and
    // `write_stdout` absorbs EAGAIN.
    let replacement = if nonblock_is_shared(libc::STDIN_FILENO, libc::STDOUT_FILENO)? {
        open_controlling_tty().ok()
    } else {
        None
    };
    set_reader_nonblocking(libc::STDIN_FILENO, libc::STDOUT_FILENO, replacement)?;
    arm_local_keyboard();
    Ok(TerminalState {
        termios: original,
        fcntl_flags,
    })
}

#[cfg(unix)]
fn restore_terminal(original: &TerminalState) {
    disarm_local_keyboard();
    let stdin = std::io::stdin();
    let _ = stdin_set_fcntl_flags(original.fcntl_flags);
    let _ = termios::tcsetattr(&stdin, termios::SetArg::TCSADRAIN, &original.termios);
}

/// Poll stdin without parking a blocking worker thread on the fd.
#[cfg(unix)]
async fn read_tty_stdin(
    afd: &tokio::io::unix::AsyncFd<std::io::Stdin>,
    buf: &mut [u8],
) -> std::io::Result<usize> {
    loop {
        let mut guard = afd.readable().await?;
        match guard.try_io(|_| {
            let n = unsafe {
                libc::read(
                    libc::STDIN_FILENO,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        }) {
            Ok(result) => return result,
            Err(_would_block) => continue,
        }
    }
}

// --- Terminal raw mode (Windows) ---

#[cfg(windows)]
fn set_raw_mode() -> std::io::Result<u32> {
    use crossterm::terminal;
    terminal::enable_raw_mode()?;
    arm_local_keyboard();
    // Return 0 as a dummy "original mode" — crossterm tracks state internally
    Ok(0)
}

#[cfg(windows)]
fn restore_terminal(_original: &u32) {
    disarm_local_keyboard();
    let _ = crossterm::terminal::disable_raw_mode();
}

// --- Address resolution ---

/// Parse a ticket string into an EndpointAddr.
///
/// Accepts three formats:
/// - Full iroh JSON (starts with `{`)
/// - 64-char hex string (raw node ID)
/// - z32-encoded node ID (the default compact format, 52 chars)
///
/// Optional relay URL and direct IP hints are appended to the resulting address.
pub fn resolve_addr(ticket: &str, relay: Option<String>, ips: &[String]) -> Result<EndpointAddr> {
    let ticket = ticket.trim();

    // Full iroh JSON
    if ticket.starts_with('{') {
        return serde_json::from_str::<EndpointAddr>(ticket)
            .context("Failed to parse iroh JSON ticket");
    }

    // Decode node ID bytes from hex or z32
    let bytes: Vec<u8> = if ticket.len() == 64 && ticket.chars().all(|c| c.is_ascii_hexdigit()) {
        hex::decode(ticket).context("Failed to hex-decode ticket")?
    } else {
        z32::decode(ticket.as_bytes()).map_err(|e| {
            anyhow::anyhow!("Invalid ticket: not valid z32, hex, or iroh JSON ({})", e)
        })?
    };

    let key_bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|v: Vec<u8>| anyhow::anyhow!("Invalid key length: {} (expected 32)", v.len()))?;
    let pubkey = PublicKey::from_bytes(&key_bytes).context("Failed to parse public key")?;

    let mut addr = EndpointAddr::new(pubkey);

    if let Some(relay_str) = relay {
        let relay_url: RelayUrl = relay_str
            .parse()
            .map_err(|e| anyhow::anyhow!("Invalid relay URL '{}': {}", relay_str, e))?;
        addr = addr.with_relay_url(relay_url);
    }

    for ip_str in ips {
        let sock: SocketAddr = ip_str
            .parse()
            .map_err(|e| anyhow::anyhow!("Invalid IP address '{}': {}", ip_str, e))?;
        addr = addr.with_ip_addr(sock);
    }

    Ok(addr)
}

/// Format an EndpointAddr for human display.
pub fn format_addr_info(addr: &EndpointAddr) -> String {
    let mut lines = Vec::new();
    let id_bytes = addr.id.as_bytes();
    lines.push(format!("Ticket: {}", z32::encode(id_bytes)));
    lines.push(format!("   Hex: {}", hex::encode(id_bytes)));
    for relay in addr.relay_urls() {
        lines.push(format!(" Relay: {}", relay));
    }
    for ip in addr.ip_addrs() {
        lines.push(format!("    IP: {}", ip));
    }
    lines.join("\n")
}

// --- Iroh QUIC shell connection ---

/// What to tell the user when the session-aware handshake will not be used.
///
/// A timeout is the path failing to finish, not the agent refusing the
/// protocol. An ALPN refusal is the old agent.
fn session_fallback_line(err: &str) -> String {
    if err.to_ascii_lowercase().contains("timed out") {
        format!("Session handshake timed out ({err}); attaching tmux in the shell.")
    } else {
        format!(
            "Agent does not support shared sessions natively ({err}); attaching tmux in the shell."
        )
    }
}

/// Open the shell. A named session races the v2 handshake with the plain
/// shell: v2 carries the tmux name in Hello, and the plain shell gets the
/// attach command typed in. Waiting for v2 to time out before starting the
/// plain shell made a slow path fail twice.
async fn connect_shell(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    session: Option<&str>,
) -> Result<(iroh::endpoint::Connection, bool)> {
    if session.is_none() {
        let conn = endpoint
            .connect(addr, SHELL_ALPN)
            .await
            .context("Failed to connect to VM")?;
        return Ok((conn, false));
    }

    let mut v2 = std::pin::pin!(endpoint.connect(addr.clone(), SHELL_ALPN_V2));
    let mut v1 = std::pin::pin!(endpoint.connect(addr, SHELL_ALPN));
    let mut v1_conn: Option<iroh::endpoint::Connection> = None;
    let mut v1_err: Option<String> = None;
    let mut v2_err: Option<String> = None;

    loop {
        if let (Some(session_err), Some(shell_err)) = (&v2_err, &v1_err) {
            anyhow::bail!(
                "Failed to connect to VM: session handshake: {session_err}; shell: {shell_err}"
            );
        }
        if v1_conn.is_some() && v2_err.is_some() {
            eprintln!("{}", session_fallback_line(v2_err.as_deref().unwrap_or("")));
            return Ok((v1_conn.take().expect("v1 conn"), false));
        }
        if v1_conn.is_some() && v2_err.is_none() {
            // The plain shell is up. A session handshake that is merely a
            // little slower still wins; one that is going to time out does not
            // keep the terminal waiting.
            match tokio::time::timeout(std::time::Duration::from_secs(2), &mut v2).await {
                Ok(Ok(conn)) => return Ok((conn, true)),
                Ok(Err(err)) => {
                    eprintln!("{}", session_fallback_line(&err.to_string()));
                    return Ok((v1_conn.take().expect("v1 conn"), false));
                }
                Err(_elapsed) => {
                    eprintln!("Session handshake is still waiting; attaching tmux in the shell.");
                    return Ok((v1_conn.take().expect("v1 conn"), false));
                }
            }
        }

        tokio::select! {
            res = &mut v2, if v2_err.is_none() => {
                match res {
                    Ok(conn) => return Ok((conn, true)),
                    Err(err) => v2_err = Some(err.to_string()),
                }
            }
            res = &mut v1, if v1_conn.is_none() && v1_err.is_none() => {
                match res {
                    Ok(conn) => v1_conn = Some(conn),
                    Err(err) => v1_err = Some(err.to_string()),
                }
            }
        }
    }
}

/// `CSI > 0 u` pushes a kitty keyboard frame with no enhancements, so a
/// text key stays one byte. `CSI > 4 ; 0 m` leaves xterm modifyOtherKeys.
/// The pop on the way out restores the outer shell's kitty flags.
const KEYBOARD_PROTOCOL_ENTER: &[u8] = b"\x1b[>0u\x1b[>4;0m";
const KEYBOARD_PROTOCOL_LEAVE: &[u8] = b"\x1b[<u";
const KEY_HOLD_MS: u64 = 25;

static KEYBOARD_STACK_PUSHED: AtomicBool = AtomicBool::new(false);

fn write_local(data: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        write_stdout(data)
    }
    #[cfg(windows)]
    {
        let mut out = std::io::stdout().lock();
        out.write_all(data)?;
        out.flush()
    }
}

fn arm_local_keyboard() {
    if write_local(KEYBOARD_PROTOCOL_ENTER).is_ok() {
        KEYBOARD_STACK_PUSHED.store(true, Ordering::SeqCst);
    }
}

fn disarm_local_keyboard() {
    if KEYBOARD_STACK_PUSHED.swap(false, Ordering::SeqCst) {
        let _ = write_local(KEYBOARD_PROTOCOL_LEAVE);
    }
}

/// A shell that turned on kitty "report all keys", or a terminal left in
/// modifyOtherKeys mode 2, sends Shift+2 as a CSI sequence. tmux 3.4 does
/// not turn that back into `@`. Collapse the forms that are only a
/// printable ASCII key with no Ctrl or Alt. Anything else is forwarded
/// unchanged. An unfinished prefix is held briefly so a lone Escape is
/// not delayed for long.
struct KeyNormalizer {
    pending: Vec<u8>,
}

impl KeyNormalizer {
    fn new() -> Self {
        Self {
            pending: Vec::new(),
        }
    }

    fn holding(&self) -> bool {
        !self.pending.is_empty()
    }

    fn push(&mut self, input: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(input);
        self.drain(false)
    }

    fn flush(&mut self) -> Vec<u8> {
        self.drain(true)
    }

    fn drain(&mut self, force: bool) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            if self.pending.is_empty() {
                break;
            }
            match scan_legacy_key(&self.pending) {
                KeyScan::Forward(n) => {
                    let n = n.clamp(1, self.pending.len());
                    out.extend(self.pending.drain(..n));
                }
                KeyScan::Ascii { consumed, byte } => {
                    let n = consumed.min(self.pending.len());
                    self.pending.drain(..n);
                    out.push(byte);
                }
                KeyScan::NeedMore => {
                    if force {
                        out.extend(self.pending.drain(..));
                    }
                    break;
                }
            }
        }
        out
    }
}

enum KeyScan {
    Forward(usize),
    Ascii { consumed: usize, byte: u8 },
    NeedMore,
}

fn scan_legacy_key(buf: &[u8]) -> KeyScan {
    if buf.first().copied() != Some(0x1b) {
        let n = buf.iter().position(|b| *b == 0x1b).unwrap_or(buf.len());
        return KeyScan::Forward(n.max(1));
    }
    if buf.len() == 1 || (buf.len() == 2 && buf[1] == b'[') {
        return KeyScan::NeedMore;
    }
    if buf[1] != b'[' {
        return KeyScan::Forward(1);
    }
    if buf.len() > 48 {
        return KeyScan::Forward(1);
    }
    match csi_printable(&buf[2..]) {
        Csi::NeedMore => KeyScan::NeedMore,
        Csi::No => KeyScan::Forward(1),
        Csi::Ascii { len, byte } => KeyScan::Ascii {
            consumed: len + 2,
            byte,
        },
    }
}

enum Csi {
    NeedMore,
    No,
    Ascii { len: usize, byte: u8 },
}

enum Num {
    NeedMore,
    Bad,
    Ok(u32, usize),
}

fn number(s: &[u8], i: usize) -> Num {
    if i >= s.len() {
        return Num::NeedMore;
    }
    if !s[i].is_ascii_digit() {
        return Num::Bad;
    }
    let mut n: u32 = 0;
    let mut j = i;
    while j < s.len() && s[j].is_ascii_digit() {
        n = n.saturating_mul(10).saturating_add((s[j] - b'0') as u32);
        j += 1;
        if j - i > 8 {
            return Num::Bad;
        }
    }
    if j == s.len() {
        Num::NeedMore
    } else {
        Num::Ok(n, j)
    }
}

fn plain_mod(mods: u32) -> bool {
    mods == 1 || mods == 2
}

fn apply_shift(key: u8) -> u8 {
    match key {
        b'a'..=b'z' => key - b'a' + b'A',
        b'1' => b'!',
        b'2' => b'@',
        b'3' => b'#',
        b'4' => b'$',
        b'5' => b'%',
        b'6' => b'^',
        b'7' => b'&',
        b'8' => b'*',
        b'9' => b'(',
        b'0' => b')',
        b'`' => b'~',
        b'-' => b'_',
        b'=' => b'+',
        b'[' => b'{',
        b']' => b'}',
        b'\\' => b'|',
        b';' => b':',
        b'\'' => b'"',
        b',' => b'<',
        b'.' => b'>',
        b'/' => b'?',
        other => other,
    }
}

fn csi_printable(s: &[u8]) -> Csi {
    if s.starts_with(b"27;") || b"27;".starts_with(s) {
        return modify_other_keys(s);
    }
    kitty_printable(s)
}

fn modify_other_keys(s: &[u8]) -> Csi {
    const PREFIX: &[u8] = b"27;";
    if s.len() < PREFIX.len() {
        return if PREFIX.starts_with(s) {
            Csi::NeedMore
        } else {
            Csi::No
        };
    }
    if !s.starts_with(PREFIX) {
        return Csi::No;
    }
    let mut i = PREFIX.len();
    let mods = match number(s, i) {
        Num::NeedMore => return Csi::NeedMore,
        Num::Bad => return Csi::No,
        Num::Ok(n, j) => {
            i = j;
            n
        }
    };
    if i >= s.len() {
        return Csi::NeedMore;
    }
    if s[i] != b';' {
        return Csi::No;
    }
    i += 1;
    let code = match number(s, i) {
        Num::NeedMore => return Csi::NeedMore,
        Num::Bad => return Csi::No,
        Num::Ok(n, j) => {
            i = j;
            n
        }
    };
    if i >= s.len() {
        return Csi::NeedMore;
    }
    if s[i] != b'~' {
        return Csi::No;
    }
    i += 1;
    if plain_mod(mods) && (32..=126).contains(&code) {
        Csi::Ascii {
            len: i,
            byte: code as u8,
        }
    } else {
        Csi::No
    }
}

fn kitty_printable(s: &[u8]) -> Csi {
    let (key, mut i) = match number(s, 0) {
        Num::NeedMore => return Csi::NeedMore,
        Num::Bad => return Csi::No,
        Num::Ok(n, j) => (n, j),
    };
    i = match skip_colons(s, i) {
        Colon::NeedMore => return Csi::NeedMore,
        Colon::Bad => return Csi::No,
        Colon::At(j) => j,
    };
    let mut mods = 1u32;
    let mut text: Option<u32> = None;
    if i < s.len() && s[i] == b';' {
        i += 1;
        match number(s, i) {
            Num::NeedMore => return Csi::NeedMore,
            Num::Bad => return Csi::No,
            Num::Ok(n, j) => {
                mods = n;
                i = j;
            }
        }
        i = match skip_colons(s, i) {
            Colon::NeedMore => return Csi::NeedMore,
            Colon::Bad => return Csi::No,
            Colon::At(j) => j,
        };
        if i < s.len() && s[i] == b';' {
            i += 1;
            match number(s, i) {
                Num::NeedMore => return Csi::NeedMore,
                Num::Bad => return Csi::No,
                Num::Ok(n, j) => {
                    text = Some(n);
                    i = j;
                }
            }
            i = match skip_colons(s, i) {
                Colon::NeedMore => return Csi::NeedMore,
                Colon::Bad => return Csi::No,
                Colon::At(j) => j,
            };
        }
    }
    if i >= s.len() {
        return Csi::NeedMore;
    }
    if s[i] != b'u' {
        return Csi::No;
    }
    i += 1;
    let byte = if let Some(t) = text {
        if (32..=126).contains(&t) {
            Some(t as u8)
        } else {
            None
        }
    } else if (32..=126).contains(&key) {
        Some(if mods == 2 {
            apply_shift(key as u8)
        } else {
            key as u8
        })
    } else {
        None
    };
    match byte {
        Some(byte) if plain_mod(mods) => Csi::Ascii { len: i, byte },
        _ => Csi::No,
    }
}

enum Colon {
    NeedMore,
    Bad,
    At(usize),
}

fn skip_colons(s: &[u8], mut i: usize) -> Colon {
    if i < s.len() && s[i] == b':' {
        while i < s.len() && s[i] == b':' {
            i += 1;
            match number(s, i) {
                Num::NeedMore => return Colon::NeedMore,
                Num::Bad => return Colon::Bad,
                Num::Ok(_, j) => i = j,
            }
        }
    }
    Colon::At(i)
}

async fn hold_pending(holding: bool) {
    if holding {
        tokio::time::sleep(std::time::Duration::from_millis(KEY_HOLD_MS)).await;
    } else {
        std::future::pending::<()>().await;
    }
}

pub async fn connect_to_vm(addr: EndpointAddr, session: Option<String>) -> Result<()> {
    eprintln!("Connecting to VM...");

    let (endpoint, _relay_monitor) =
        mjolnir_protocol::relay::bind(Endpoint::builder(iroh::endpoint::presets::N0))
            .await
            .context("Failed to bind Iroh endpoint")?;
    endpoint.online().await;

    let (conn, negotiated_v2) = connect_shell(&endpoint, addr, session.as_deref()).await?;
    eprintln!("Connected. Opening shell...");

    let (mut send, mut recv) = conn.open_bi().await.context("Failed to open QUIC stream")?;

    let (rows, cols) = get_terminal_size();
    write_frame(
        &mut send,
        &Frame::Hello {
            rows,
            cols,
            version: PROTOCOL_VERSION,
            // Only ever send a session name over v2 — a v1 agent rejects the longer
            // Hello payload outright rather than ignoring the trailing bytes.
            session: if negotiated_v2 { session.clone() } else { None },
        },
    )
    .await
    .context("Failed to send Hello frame")?;

    // On a v1 agent the session name could not ride on Hello, so fall back to typing the
    // attach command into the shell. It races shell startup and shows up in scrollback,
    // which is exactly why v2 exists — but it beats dropping the user in the wrong shell.
    if !negotiated_v2 {
        if let Some(ref name) = session {
            let cmd = format!("tmux new-session -A -s {}\n", name);
            write_frame(&mut send, &Frame::Data(cmd.into_bytes()))
                .await
                .context("Failed to send tmux session command")?;
        }
    }

    let original_termios = set_raw_mode().context("Failed to set raw mode")?;
    let orig_for_guard = original_termios.clone();
    let _guard = scopeguard::guard((), move |_| {
        restore_terminal(&orig_for_guard);
    });

    let result = run_shell_loop(&mut send, &mut recv).await;

    restore_terminal(&original_termios);

    match result {
        Ok(exit_code) => {
            if exit_code != 0 {
                eprintln!("Shell exited with code {}", exit_code);
            }
            std::process::exit(exit_code);
        }
        Err(e) => {
            eprintln!("Connection error: {e:#}");
            std::process::exit(1);
        }
    }
}

#[cfg(unix)]
async fn run_shell_loop(
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
) -> Result<i32> {
    let stdin = tokio::io::unix::AsyncFd::new(std::io::stdin()).context("Failed to watch stdin")?;
    let mut stdin_buf = vec![0u8; 4096];
    let mut keys = KeyNormalizer::new();
    let mut sigwinch =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())
            .context("Failed to register SIGWINCH handler")?;

    loop {
        let holding = keys.holding();
        tokio::select! {
            result = read_frame(recv) => {
                match result {
                    Ok(Some(Frame::Data(data))) => {
                        write_stdout(&data)?;
                    }
                    Ok(Some(Frame::Exit { code })) => {
                        return Ok(code);
                    }
                    Ok(Some(frame)) => {
                        eprintln!("\r\nUnexpected frame: {:?}\r\n", frame);
                    }
                    Ok(None) => {
                        return Ok(0);
                    }
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::Interrupted =>
                    {
                        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                    }
                    Err(e) => {
                        return Err(e.into());
                    }
                }
            }
            result = read_tty_stdin(&stdin, &mut stdin_buf) => {
                match result {
                    Ok(0) => {
                        let _ = write_frame(send, &Frame::Exit { code: 0 }).await;
                        return Ok(0);
                    }
                    Ok(n) => {
                        let data = keys.push(&stdin_buf[..n]);
                        if !data.is_empty() {
                            write_frame(send, &Frame::Data(data)).await?;
                        }
                    }
                    Err(e) => {
                        return Err(e.into());
                    }
                }
            }
            _ = hold_pending(holding) => {
                let data = keys.flush();
                if !data.is_empty() {
                    write_frame(send, &Frame::Data(data)).await?;
                }
            }
            _ = sigwinch.recv() => {
                let (rows, cols) = get_terminal_size();
                let _ = write_frame(send, &Frame::Resize { rows, cols }).await;
            }
        }
    }
}

#[cfg(windows)]
async fn run_shell_loop(
    send: &mut iroh::endpoint::SendStream,
    recv: &mut iroh::endpoint::RecvStream,
) -> Result<i32> {
    let mut stdin = tokio::io::stdin();
    let mut stdin_buf = vec![0u8; 4096];
    let mut keys = KeyNormalizer::new();

    loop {
        let holding = keys.holding();
        tokio::select! {
            result = read_frame(recv) => {
                match result {
                    Ok(Some(Frame::Data(data))) => {
                        let mut stdout = std::io::stdout().lock();
                        stdout.write_all(&data)?;
                        stdout.flush()?;
                    }
                    Ok(Some(Frame::Exit { code })) => {
                        return Ok(code);
                    }
                    Ok(Some(frame)) => {
                        eprintln!("\r\nUnexpected frame: {:?}\r\n", frame);
                    }
                    Ok(None) => {
                        return Ok(0);
                    }
                    Err(e) => {
                        return Err(e.into());
                    }
                }
            }
            result = stdin.read(&mut stdin_buf) => {
                match result {
                    Ok(0) => {
                        let _ = write_frame(send, &Frame::Exit { code: 0 }).await;
                        return Ok(0);
                    }
                    Ok(n) => {
                        let data = keys.push(&stdin_buf[..n]);
                        if !data.is_empty() {
                            write_frame(send, &Frame::Data(data)).await?;
                        }
                    }
                    Err(e) => {
                        return Err(e.into());
                    }
                }
            }
            _ = hold_pending(holding) => {
                let data = keys.flush();
                if !data.is_empty() {
                    write_frame(send, &Frame::Data(data)).await?;
                }
            }
        }
    }
}

// --- WebSocket PTY connection ---

/// Percent-encode a query-parameter value.
///
/// The API is the authority on what a session name may contain
/// (`Mjolnir.API.Validation.validate_session_name/2`), so this deliberately does not
/// duplicate that policy — it only guarantees that whatever the user typed reaches the
/// server as one intact parameter, to be accepted or rejected there. Re-implementing the
/// charset rule in a third place would just give it somewhere new to drift.
fn percent_encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

/// How a PTY WebSocket session ended. Distinguishes "the tab closed" from
/// "the socket died while the tab is still here" so we can retry the latter.
#[derive(Debug)]
enum PtyEnd {
    /// Local stdin hit EOF — this process's tab/pipe is gone.
    LocalEof,
    /// Peer sent a Close frame. The guest shell `exit`ed (or the server
    /// shut the PTY down on purpose). This is a logout, not a drop.
    Closed,
    /// Transport died without a Close (reset, timeout, Cloudflare, deploy).
    Dropped(String),
}

const RECONNECT_BASE_SECS: f64 = 0.5;
const RECONNECT_CAP_SECS: f64 = 30.0;
const RECONNECT_MAX: u32 = 64;

/// Equal-jitter exponential backoff in seconds.
///
/// `attempt` is 0-indexed (first retry after a drop). Ceiling grows `base * 2^n`
/// until `cap`, then flattens. `jitter` in `[0, 1]` picks a delay in
/// `[ceiling/2, ceiling]` so a herd of clients does not retry on the same tick.
fn reconnect_delay_secs(attempt: u32, jitter: f64) -> f64 {
    let growth = RECONNECT_BASE_SECS * 2f64.powi(attempt.min(16) as i32);
    let ceiling = growth.min(RECONNECT_CAP_SECS);
    let j = jitter.clamp(0.0, 1.0);
    ceiling * (0.5 + 0.5 * j)
}

fn reconnect_delay(attempt: u32, jitter: f64) -> std::time::Duration {
    std::time::Duration::from_secs_f64(reconnect_delay_secs(attempt, jitter))
}

enum ReconnectWait {
    Ready,
    Abort,
}

/// Sleep `delay`, but give up if the local tab goes away (stdin EOF) or the
/// user hits Ctrl-C / Ctrl-D. Other keystrokes are discarded so they do not
/// skip the backoff.
async fn wait_reconnect(delay: std::time::Duration) -> ReconnectWait {
    let deadline = tokio::time::Instant::now() + delay;
    let mut buf = [0u8; 64];
    #[cfg(unix)]
    let stdin = tokio::io::unix::AsyncFd::new(std::io::stdin()).ok();
    #[cfg(windows)]
    let mut stdin = tokio::io::stdin();
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return ReconnectWait::Ready;
        }
        tokio::select! {
            _ = tokio::time::sleep(remaining) => return ReconnectWait::Ready,
            result = async {
                #[cfg(unix)]
                {
                    match stdin.as_ref() {
                        Some(afd) => read_tty_stdin(afd, &mut buf).await,
                        None => std::future::pending().await,
                    }
                }
                #[cfg(windows)]
                {
                    stdin.read(&mut buf).await
                }
            } => {
                match result {
                    Ok(0) => return ReconnectWait::Abort,
                    Ok(n) if buf[..n].contains(&0x03) || buf[..n].contains(&0x04) => {
                        return ReconnectWait::Abort;
                    }
                    Ok(_) => continue,
                    Err(_) => return ReconnectWait::Abort,
                }
            }
        }
    }
}

type PtyWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn error_reason(e: &anyhow::Error) -> String {
    format!("{e:#}").replace('\n', " ")
}

fn http_status(e: &anyhow::Error) -> Option<u16> {
    use tokio_tungstenite::tungstenite::Error as WsError;
    for cause in e.chain() {
        if let Some(WsError::Http(resp)) = cause.downcast_ref::<WsError>() {
            return Some(resp.status().as_u16());
        }
    }
    None
}

async fn connect_with_token(url: &str, token: &Option<String>) -> Result<PtyWs> {
    let mut request =
        tokio_tungstenite::tungstenite::client::IntoClientRequest::into_client_request(url)
            .context("Failed to build WebSocket request")?;
    if let Some(t) = token {
        request.headers_mut().insert(
            "Authorization",
            format!("Bearer {}", t)
                .parse()
                .context("Invalid auth header value")?,
        );
    }
    let (ws_stream, _response) = tokio_tungstenite::connect_async(request)
        .await
        .context("Failed to connect WebSocket")?;
    Ok(ws_stream)
}

/// Open a PTY WebSocket, refreshing the OIDC access token first.
///
/// Access tokens for this client are 5 minutes. A dropped socket after
/// laptop sleep always outlives that, so each handshake re-resolves (and
/// on 401, force-refreshes) rather than replaying the JWT from process start.
async fn open_pty_ws(url: &str, token_flag: &Option<String>) -> Result<PtyWs> {
    let token = crate::auth::resolve_token(token_flag).await;
    match connect_with_token(url, &token).await {
        Ok(ws) => Ok(ws),
        Err(e) if http_status(&e) == Some(401) && token_flag.is_none() => {
            if crate::auth::refresh_stored_token().await.is_some() {
                let token = crate::auth::resolve_token(token_flag).await;
                return connect_with_token(url, &token)
                    .await
                    .context("Failed to connect WebSocket after token refresh");
            }
            Err(e).context("auth rejected (try `mj login`)")
        }
        Err(e) => Err(e),
    }
}

fn eprint_pty(msg: &str) {
    // Raw mode: stderr still needs CR so the status line is not staggered.
    eprint!("\r\n{msg}\r\n");
    let _ = std::io::stderr().flush();
}

/// Connect to a VM PTY via WebSocket.
///
/// This is the renamed version of `cmd_pty` from main.rs, accepting the API flag
/// and token as options, and the VM ID as a string.
///
/// After a successful first session, a dropped socket retries with jittered
/// exponential backoff until the tab closes, the user hits Ctrl-C/Ctrl-D
/// during the wait, or `RECONNECT_MAX` attempts fail. A Close frame (shell
/// `exit`) is a logout and does not reconnect. The first connect still
/// fails fast (bad id, auth, VM down) so a typo does not sit in a loop.
pub async fn cmd_connect(
    profile: &crate::config::Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    vm_id: &str,
    session: Option<String>,
    no_reconnect: bool,
) -> Result<()> {
    let api = crate::config::resolve_api(api_flag, profile);
    let base = api.trim_end_matches('/');

    // Build WebSocket URL: convert http(s) to ws(s)
    let ws_url = if base.starts_with("https") {
        base.replacen("https", "wss", 1)
    } else {
        base.replacen("http", "ws", 1)
    };
    // The PTY endpoint takes the tmux session name as a query parameter and threads it
    // all the way to the guest agent's PtyOpen, which attaches the PTY to that session
    // directly. Passing it here rather than typing `tmux new-session` into the shell
    // means there is no outer shell left behind to fall back into on detach, nothing
    // lands in scrollback, and the attach cannot race shell startup.
    let url = match session.as_deref() {
        Some(name) => format!(
            "{}/api/vms/{}/pty?session={}",
            ws_url,
            vm_id,
            percent_encode_query(name)
        ),
        None => format!("{}/api/vms/{}/pty", ws_url, vm_id),
    };

    eprintln!("Connecting to VM {}...", vm_id);

    // Fail fast on the first handshake (bad id, auth, VM down) before we
    // clobber the local terminal with raw mode — a typo must not sit in a loop.
    let mut ws_stream = open_pty_ws(&url, token).await?;
    eprintln!("Connected. PTY session active.");

    let original_termios = set_raw_mode().context("Failed to set raw mode")?;
    let orig_for_guard = original_termios.clone();
    let _guard = scopeguard::guard((), move |_| {
        restore_terminal(&orig_for_guard);
    });

    let mut attempts: u32 = 0;
    let result = 'pty: loop {
        match run_pty_loop(ws_stream).await {
            Ok(PtyEnd::LocalEof) | Ok(PtyEnd::Closed) => break Ok(()),
            Ok(PtyEnd::Dropped(_)) if no_reconnect => {
                break Err(anyhow::anyhow!("connection dropped"));
            }
            Err(e) if no_reconnect => break Err(e),
            end => {
                let reason = match end {
                    Ok(PtyEnd::Dropped(r)) => r,
                    Err(e) => e.to_string(),
                    Ok(PtyEnd::LocalEof) | Ok(PtyEnd::Closed) => unreachable!(),
                };
                if let Some(err) = reconnect_or_give_up(&mut attempts, no_reconnect, &reason).await
                {
                    break err;
                }
                loop {
                    match open_pty_ws(&url, token).await {
                        Ok(ws) => {
                            eprint_pty("[mj] reconnected");
                            attempts = 0;
                            ws_stream = ws;
                            break;
                        }
                        Err(e) => {
                            if let Some(err) =
                                reconnect_or_give_up(&mut attempts, no_reconnect, &error_reason(&e))
                                    .await
                            {
                                break 'pty err;
                            }
                        }
                    }
                }
            }
        }
    };

    restore_terminal(&original_termios);

    match result {
        Ok(()) => Ok(()),
        Err(e) => {
            eprintln!("Connection error: {e:#}");
            std::process::exit(1);
        }
    }
}

/// Tick the retry counter, wait with backoff, return `Some(err)` when we
/// should stop. `None` means the caller should try `open_pty_ws` again.
async fn reconnect_or_give_up(
    attempts: &mut u32,
    no_reconnect: bool,
    reason: &str,
) -> Option<Result<()>> {
    if no_reconnect {
        return Some(Err(anyhow::anyhow!("{}", reason)));
    }
    *attempts += 1;
    if *attempts > RECONNECT_MAX {
        eprint_pty(&format!(
            "[mj] gave up after {RECONNECT_MAX} reconnect attempts ({reason})"
        ));
        return Some(Err(anyhow::anyhow!(
            "gave up after {RECONNECT_MAX} reconnect attempts"
        )));
    }
    let delay = reconnect_delay(*attempts - 1, rand::random::<f64>());
    eprint_pty(&format!(
        "[mj] disconnected ({reason}); reconnecting in {:.1}s (try {attempts}/{RECONNECT_MAX}) — Ctrl-C to stop",
        delay.as_secs_f64()
    ));
    match wait_reconnect(delay).await {
        ReconnectWait::Ready => None,
        ReconnectWait::Abort => {
            eprint_pty("[mj] reconnect cancelled");
            Some(Ok(()))
        }
    }
}

#[cfg(unix)]
async fn run_pty_loop<S>(ws_stream: S) -> Result<PtyEnd>
where
    S: futures_util::Stream<
            Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>,
        > + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (mut ws_write, mut ws_read) = ws_stream.split();
    let stdin = tokio::io::unix::AsyncFd::new(std::io::stdin()).context("Failed to watch stdin")?;
    let mut stdin_buf = vec![0u8; 4096];
    let mut keys = KeyNormalizer::new();

    // Send initial resize
    let (rows, cols) = get_terminal_size();
    let resize_msg = serde_json::json!({"type": "resize", "rows": rows, "cols": cols});
    ws_write
        .send(Message::Text(resize_msg.to_string()))
        .await
        .context("Failed to send initial resize")?;

    // Set up SIGWINCH handler
    let mut sigwinch =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())
            .context("Failed to register SIGWINCH handler")?;

    let mut ping = tokio::time::interval(std::time::Duration::from_secs(20));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        let holding = keys.holding();
        tokio::select! {
            msg = ws_read.next() => {
                match msg {
                    Some(Ok(Message::Binary(data))) => {
                        write_stdout(&data)?;
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        ws_write.send(Message::Pong(payload)).await?;
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) => return Ok(PtyEnd::Closed),
                    None => return Ok(PtyEnd::Dropped("connection dropped".into())),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Ok(PtyEnd::Dropped(e.to_string())),
                }
            }
            result = read_tty_stdin(&stdin, &mut stdin_buf) => {
                match result {
                    Ok(0) => return Ok(PtyEnd::LocalEof),
                    Ok(n) => {
                        let data = keys.push(&stdin_buf[..n]);
                        if !data.is_empty() {
                            ws_write.send(Message::Binary(data)).await?;
                        }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            _ = hold_pending(holding) => {
                let data = keys.flush();
                if !data.is_empty() {
                    ws_write.send(Message::Binary(data)).await?;
                }
            }
            _ = sigwinch.recv() => {
                let (rows, cols) = get_terminal_size();
                let resize_msg = serde_json::json!({"type": "resize", "rows": rows, "cols": cols});
                ws_write.send(Message::Text(resize_msg.to_string())).await?;
            }
            _ = ping.tick() => {
                ws_write.send(Message::Ping(Vec::new())).await?;
            }
        }
    }
}

#[cfg(windows)]
async fn run_pty_loop<S>(ws_stream: S) -> Result<PtyEnd>
where
    S: futures_util::Stream<
            Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>,
        > + futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let (mut ws_write, mut ws_read) = ws_stream.split();
    let mut stdin = tokio::io::stdin();
    let mut stdin_buf = vec![0u8; 4096];
    let mut keys = KeyNormalizer::new();

    // Send initial resize
    let (rows, cols) = get_terminal_size();
    let resize_msg = serde_json::json!({
        "type": "resize",
        "rows": rows,
        "cols": cols
    });
    ws_write
        .send(Message::Text(resize_msg.to_string()))
        .await
        .context("Failed to send initial resize")?;

    let mut ping = tokio::time::interval(std::time::Duration::from_secs(20));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        let holding = keys.holding();
        tokio::select! {
            // Data from server (PTY output)
            msg = ws_read.next() => {
                match msg {
                    Some(Ok(Message::Binary(data))) => {
                        let mut stdout = std::io::stdout().lock();
                        stdout.write_all(&data)?;
                        stdout.flush()?;
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        ws_write.send(Message::Pong(payload)).await?;
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) => return Ok(PtyEnd::Closed),
                    None => return Ok(PtyEnd::Dropped("connection dropped".into())),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Ok(PtyEnd::Dropped(e.to_string())),
                }
            }
            // Stdin (user typing)
            result = stdin.read(&mut stdin_buf) => {
                match result {
                    Ok(0) => return Ok(PtyEnd::LocalEof),
                    Ok(n) => {
                        let data = keys.push(&stdin_buf[..n]);
                        if !data.is_empty() {
                            ws_write.send(Message::Binary(data)).await?;
                        }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            _ = hold_pending(holding) => {
                let data = keys.flush();
                if !data.is_empty() {
                    ws_write.send(Message::Binary(data)).await?;
                }
            }
            _ = ping.tick() => {
                ws_write.send(Message::Ping(Vec::new())).await?;
            }
        }
    }
}

// --- Shell quote helper ---

/// Shell-escape a string for use in commands.
/// Unix: single quotes with embedded quote escaping.
/// Windows: double quotes with embedded quote escaping.
#[cfg(unix)]
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(windows)]
pub fn shell_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

// --- TCP proxy over Iroh QUIC ---

pub async fn cmd_proxy(
    ticket: &str,
    port: u16,
    relay: Option<String>,
    ips: &[String],
) -> Result<()> {
    let addr = resolve_addr(ticket, relay, ips)?;

    let (endpoint, _relay_monitor) =
        mjolnir_protocol::relay::bind(Endpoint::builder(iroh::endpoint::presets::N0))
            .await
            .context("Failed to bind Iroh endpoint")?;
    endpoint.online().await;

    let conn = endpoint
        .connect(addr, TCP_FWD_ALPN)
        .await
        .context("Failed to connect to VM")?;
    let (mut send, mut recv) = conn.open_bi().await.context("Failed to open QUIC stream")?;

    // Send target port as 2 bytes (u16 big-endian)
    send.write_all(&port.to_be_bytes())
        .await
        .context("Failed to send port")?;

    // Bidirectional copy with graceful half-close: stdin <-> QUIC
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();

    let c2s = async {
        let r = tokio::io::copy(&mut stdin, &mut send).await;
        let _ = send.finish();
        r
    };
    let s2c = async { tokio::io::copy(&mut recv, &mut stdout).await };

    let (c2s_result, s2c_result) = tokio::join!(c2s, s2c);
    report_proxy_copy(c2s_result, s2c_result)
}

/// After our side has finished the QUIC send, the peer closing the stream
/// shows up as "connection lost" or a connection reset. That is a clean
/// teardown (SSH exiting, for example). Any other read error is a failure.
pub(crate) fn proxy_peer_close_is_clean(err: &std::io::Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("connection lost")
        || matches!(
            err.kind(),
            std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
        )
}

/// `c2s` is stdin→QUIC (already finished on success). `s2c` is QUIC→stdout.
pub(crate) fn report_proxy_copy(
    c2s: std::io::Result<u64>,
    s2c: std::io::Result<u64>,
) -> Result<()> {
    if let Err(e) = &c2s {
        eprintln!("stdin->quic error: {}", e);
    }
    let clean_peer_close = c2s.is_ok()
        && matches!(&s2c, Err(e) if proxy_peer_close_is_clean(e));
    if let Err(e) = &s2c {
        if !clean_peer_close {
            eprintln!("quic->stdout error: {}", e);
        }
    }
    if c2s.is_err() || (s2c.is_err() && !clean_peer_close) {
        anyhow::bail!("proxy copy failed");
    }
    Ok(())
}

// --- SSH via Iroh tunnel ---

/// Dummy SSH hostname. Must not be `mjolnir` — that matches `Host mjolnir` in
/// a typical operator ssh_config and rewrites HostName to the hypervisor.
pub fn ssh_dummy_host(target: &str) -> String {
    if is_vm_id(target) {
        format!("mj-{target}")
    } else {
        "mj-iroh".to_string()
    }
}

pub fn cmd_ssh(
    ticket: &str,
    user: &str,
    relay: Option<String>,
    ips: &[String],
    ssh_args: &[String],
    dummy_host: &str,
    identity_file: Option<&str>,
) -> Result<()> {
    let self_exe = std::env::current_exe().context("Failed to get current executable path")?;

    // Build the ProxyCommand with shell-safe quoting.
    // Self-invokes `mj proxy <ticket>` — passing a ticket (already resolved by
    // the caller) so the proxy goes straight to the P2P path without a re-lookup.
    let mut proxy_cmd = format!(
        "{} proxy {} --port 22",
        shell_quote(&self_exe.to_string_lossy()),
        shell_quote(ticket),
    );
    if let Some(ref r) = relay {
        proxy_cmd.push_str(&format!(" --relay {}", shell_quote(r)));
    }
    for ip in ips {
        proxy_cmd.push_str(&format!(" --ip {}", shell_quote(ip)));
    }

    // Null device path differs per platform
    #[cfg(unix)]
    let null_known_hosts = "/dev/null";
    #[cfg(windows)]
    let null_known_hosts = "NUL";

    let mut args = vec![
        "-o".to_string(),
        format!("ProxyCommand={}", proxy_cmd),
        "-o".to_string(),
        "StrictHostKeyChecking=no".to_string(),
        "-o".to_string(),
        format!("UserKnownHostsFile={}", null_known_hosts),
        "-o".to_string(),
        "RequestTTY=yes".to_string(),
        "-l".to_string(),
        user.to_string(),
    ];
    if let Some(id_file) = identity_file {
        args.push("-o".to_string());
        args.push("IdentitiesOnly=yes".to_string());
        args.push("-i".to_string());
        args.push(id_file.to_string());
    }
    args.push(dummy_host.to_string());
    args.extend_from_slice(ssh_args);

    // On Unix, replace this process with ssh (exec)
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new("ssh").args(&args).exec();
        return Err(anyhow::anyhow!("Failed to exec ssh: {}", err));
    }

    // On Windows, spawn ssh.exe and wait for it
    #[cfg(windows)]
    {
        let status = std::process::Command::new("ssh.exe")
            .args(&args)
            .status()
            .map_err(|e| anyhow::anyhow!("Failed to run ssh: {}", e))?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

// --- Intent-level connection verbs (transport auto-selected) ---

/// Base58 alphabet of a VM id (Bitcoin's: no `0`, `O`, `I`, `l`). Same as
/// `Mjolnir.VmId` on the server.
const VM_ID_ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// True if `target` is a VM id rather than an Iroh ticket.
///
/// A VM id is 16 bytes: base58 text of at most 22 characters, or the legacy
/// dashed UUID spelling. A ticket is 52 z-base32 characters, 64 hex
/// characters, or iroh JSON, so nothing this short is a ticket.
pub fn is_vm_id(target: &str) -> bool {
    let legacy_uuid = target.len() == 36 && target.contains('-');
    let base58 = !target.is_empty()
        && target.len() <= 22
        && target.bytes().all(|b| VM_ID_ALPHABET.contains(&b));
    legacy_uuid || base58
}

/// Resolve a connection target (VM id OR ticket) to an Iroh ticket. If it's a
/// VM id, fetch the ticket from the API (requires auth on the owning account).
async fn target_to_ticket(
    profile: &crate::config::Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    target: &str,
) -> Result<String> {
    if is_vm_id(target) {
        let client = crate::api::api_client(token).await;
        let base = crate::config::resolve_api(api_flag, profile);
        crate::api::fetch_ticket(&client, &base, target).await
    } else {
        Ok(target.to_string())
    }
}

/// `mj connect <id|ticket>` — interactive shell. A VM id goes through the
/// gateway (WebSocket) unless `--p2p` is set; a ticket always goes peer-to-peer
/// (Iroh QUIC). The chosen transport is announced on stderr.
pub async fn cmd_shell(
    profile: &crate::config::Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    target: &str,
    p2p: bool,
    session: Option<String>,
    no_reconnect: bool,
    relay: Option<String>,
    ips: &[String],
) -> Result<()> {
    if is_vm_id(target) && !p2p {
        eprintln!("→ transport: gateway (WebSocket)");
        cmd_connect(profile, api_flag, token, target, session, no_reconnect).await
    } else {
        eprintln!("→ transport: peer-to-peer (Iroh QUIC)");
        let ticket = target_to_ticket(profile, api_flag, token, target).await?;
        let addr = resolve_addr(&ticket, relay, ips)?;
        connect_to_vm(addr, session).await
    }
}

/// Hidden alias: exec system ssh with `mj proxy` as ProxyCommand.
/// Prefer `mj connect` for a shell.
pub async fn cmd_ssh_target(
    profile: &crate::config::Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    target: &str,
    user: &str,
    relay: Option<String>,
    ips: &[String],
    ssh_args: &[String],
) -> Result<()> {
    let ticket = target_to_ticket(profile, api_flag, token, target).await?;
    let host = ssh_dummy_host(target);
    let identity = crate::config::resolve_ssh_identity_file(profile);
    cmd_ssh(
        &ticket,
        user,
        relay,
        ips,
        ssh_args,
        &host,
        identity.as_deref(),
    )
}

/// `mj proxy <id|ticket>` — raw TCP proxy over the Iroh tunnel (used as an ssh
/// ProxyCommand). Always peer-to-peer; a VM id is resolved to a ticket first.
/// No status line — this is machine-facing plumbing.
pub async fn cmd_proxy_target(
    profile: &crate::config::Profile,
    api_flag: &Option<String>,
    token: &Option<String>,
    target: &str,
    port: u16,
    relay: Option<String>,
    ips: &[String],
) -> Result<()> {
    let ticket = target_to_ticket(profile, api_flag, token, target).await?;
    cmd_proxy(&ticket, port, relay, ips).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_eof_after_send_finished_is_a_clean_teardown() {
        let lost = std::io::Error::new(std::io::ErrorKind::Other, "connection lost");
        let reset = std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "reset by peer",
        );
        assert!(proxy_peer_close_is_clean(&lost));
        assert!(proxy_peer_close_is_clean(&reset));
        assert!(report_proxy_copy(Ok(4), Err(lost)).is_ok());
        assert!(report_proxy_copy(Ok(4), Err(reset)).is_ok());
        assert!(report_proxy_copy(Ok(0), Ok(12)).is_ok());
    }

    #[test]
    fn proxy_midstream_read_error_is_a_failure() {
        let mid = std::io::Error::new(std::io::ErrorKind::TimedOut, "read timed out");
        assert!(!proxy_peer_close_is_clean(&mid));
        assert!(report_proxy_copy(Ok(4), Err(mid)).is_err());
        let lost = std::io::Error::new(std::io::ErrorKind::Other, "connection lost");
        // A send-side failure is still a failure even if the peer also closed.
        assert!(report_proxy_copy(Err(lost), Ok(0)).is_err());
    }

    #[test]
    fn is_vm_id_takes_base58_and_legacy_uuid_ids_but_not_tickets() {
        // What the server issues: 16 bytes as base58, at most 22 characters. Read as
        // a ticket, `mj connect <id>` went to Iroh and failed with "Invalid ticket".
        assert!(is_vm_id("7Zk3mQ9xVbR2nLpW5tYc8H"));
        // Legacy dashed UUID spelling of the same 16 bytes.
        assert!(is_vm_id("3f2b8c1e-9d4a-4c6b-8f0e-1a2b3c4d5e6f"));
        // Tickets: 52-char z-base32, 64-char hex, iroh JSON.
        assert!(!is_vm_id(
            "ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u"
        ));
        assert!(!is_vm_id(&"ab".repeat(32)));
        assert!(!is_vm_id(r#"{"id":"abc"}"#));
        assert!(!is_vm_id(""));
    }

    #[test]
    fn percent_encode_query_leaves_valid_session_names_untouched() {
        // Every name the API will actually accept is unreserved, so the common case must
        // not mangle anything — a name that round-trips differently would silently open a
        // *different* tmux session than the one the user asked for.
        assert_eq!(percent_encode_query("shared-term"), "shared-term");
        assert_eq!(percent_encode_query("dev_1-a"), "dev_1-a");
        assert_eq!(percent_encode_query("9"), "9");
    }

    #[test]
    fn percent_encode_query_escapes_query_structure() {
        // These are rejected by the API, but they must arrive as one parameter for it to
        // reject them — not smuggle a second query parameter into the request.
        assert_eq!(percent_encode_query("a&b=c"), "a%26b%3Dc");
        assert_eq!(percent_encode_query("a b"), "a%20b");
        assert_eq!(percent_encode_query("a#f"), "a%23f");
        assert_eq!(percent_encode_query("foo:0.0"), "foo%3A0.0");
    }

    #[test]
    fn percent_encode_query_escapes_non_ascii_bytewise() {
        assert_eq!(percent_encode_query("café"), "caf%C3%A9");
    }

    #[test]
    fn session_timeout_is_not_described_as_an_old_agent() {
        let line = session_fallback_line("timed out");
        assert!(line.contains("timed out"));
        assert!(line.contains("attaching tmux"));
        assert!(!line.contains("does not support"));
        let line = session_fallback_line("ALPN protocol not supported");
        assert!(line.contains("does not support shared sessions"));
    }

    #[test]
    fn shifted_symbols_survive_extended_key_encodings() {
        let mut keys = KeyNormalizer::new();
        assert_eq!(keys.push(b"hi"), b"hi");
        assert_eq!(keys.push(b"\x1b[27;2;64~"), b"@");
        assert_eq!(keys.push(b"\x1b[27;2;35~"), b"#");
        assert_eq!(keys.push(b"\x1b[50;2u"), b"@");
        assert_eq!(keys.push(b"\x1b[50;2;64u"), b"@");
        assert_eq!(keys.push(b"\x1b[97;2u"), b"A");
        assert_eq!(keys.push(b"a\x1b[27;2;64~b"), b"a@b");
        assert_eq!(keys.push(b"\x1b[2~"), b"\x1b[2~");
        assert_eq!(keys.push(b"\x1b[A"), b"\x1b[A");
        assert_eq!(keys.push(b"\x1b[97;5u"), b"\x1b[97;5u");
        assert_eq!(keys.push(b"\x1b[27;5;97~"), b"\x1b[27;5;97~");
    }

    #[test]
    fn a_split_at_sign_is_held_until_the_sequence_finishes() {
        let mut keys = KeyNormalizer::new();
        assert!(keys.push(b"\x1b[27;2;").is_empty());
        assert!(keys.holding());
        assert_eq!(keys.push(b"64~"), b"@");
        assert!(!keys.holding());
        assert!(keys.push(b"\x1b").is_empty());
        assert_eq!(keys.flush(), b"\x1b");
    }

    #[cfg(unix)]
    #[test]
    fn nonblock_on_a_shared_tty_stays_off_the_writer() {
        let path = std::env::temp_dir().join(format!("mj-nonblock-{}", std::process::id()));
        let c_path = std::ffi::CString::new(path.to_string_lossy().as_bytes()).unwrap();
        let reader = unsafe {
            libc::open(
                c_path.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC,
                0o600,
            )
        };
        assert!(reader >= 0, "{}", std::io::Error::last_os_error());
        let writer = unsafe { libc::dup(reader) };
        let replacement = unsafe { libc::open(c_path.as_ptr(), libc::O_RDWR) };
        assert!(writer >= 0 && replacement >= 0);

        assert!(nonblock_is_shared(reader, writer).unwrap());
        assert!(!nonblock_is_shared(reader, replacement).unwrap());

        set_reader_nonblocking(reader, writer, Some(replacement)).unwrap();

        let reader_flags = fd_flags(reader).unwrap();
        let writer_flags = fd_flags(writer).unwrap();
        assert_ne!(reader_flags & libc::O_NONBLOCK, 0);
        assert_eq!(writer_flags & libc::O_NONBLOCK, 0);

        unsafe {
            libc::close(reader);
            libc::close(writer);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ssh_dummy_host_does_not_collide_with_ssh_config_mjolnir() {
        let id = "f9eb045b-8ffa-4a53-99db-e5450660913b";
        assert_eq!(ssh_dummy_host(id), format!("mj-{id}"));
        assert_ne!(ssh_dummy_host(id), "mjolnir");
        assert_eq!(
            ssh_dummy_host("pcwdqccp6ehuf4uiqb1ksitamd5z5byo6pgrmcdxkoyrty37p1co"),
            "mj-iroh"
        );
    }

    #[test]
    fn reconnect_delay_grows_exponentially_then_caps() {
        // jitter=1.0 → the ceiling itself (equal-jitter high end)
        assert!((reconnect_delay_secs(0, 1.0) - 0.5).abs() < 1e-9);
        assert!((reconnect_delay_secs(1, 1.0) - 1.0).abs() < 1e-9);
        assert!((reconnect_delay_secs(2, 1.0) - 2.0).abs() < 1e-9);
        assert!((reconnect_delay_secs(3, 1.0) - 4.0).abs() < 1e-9);
        assert!((reconnect_delay_secs(5, 1.0) - 16.0).abs() < 1e-9);
        // 0.5 * 2^6 = 32, cap 30
        assert!((reconnect_delay_secs(6, 1.0) - 30.0).abs() < 1e-9);
        assert!((reconnect_delay_secs(20, 1.0) - 30.0).abs() < 1e-9);
    }

    #[test]
    fn reconnect_delay_equal_jitter_stays_in_half_to_full_ceiling() {
        // jitter=0.0 → ceiling/2
        assert!((reconnect_delay_secs(0, 0.0) - 0.25).abs() < 1e-9);
        assert!((reconnect_delay_secs(2, 0.0) - 1.0).abs() < 1e-9);
        assert!((reconnect_delay_secs(6, 0.0) - 15.0).abs() < 1e-9);
        // jitter=0.5 → 0.75 * ceiling
        assert!((reconnect_delay_secs(2, 0.5) - 1.5).abs() < 1e-9);
    }

    #[test]
    fn reconnect_delay_clamps_out_of_range_jitter() {
        assert!((reconnect_delay_secs(0, -1.0) - 0.25).abs() < 1e-9);
        assert!((reconnect_delay_secs(0, 2.0) - 0.5).abs() < 1e-9);
    }
}

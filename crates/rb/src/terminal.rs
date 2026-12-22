//! The terminal `rb web --terminal` opens beside a review: a shell in the
//! review's folder, on this computer, talked to over a WebSocket.
//!
//! Only the page rb web serves can open one. The WebSocket answers a
//! request from rb's own origin, at 127.0.0.1 or localhost, that carries
//! the token rb web made when it started (`--terminal` turns `--token` on),
//! so another site, a site that points its name at 127.0.0.1, or another
//! user of this computer gets nothing.
//!
//! Binary frames carry what's typed and what the shell writes; a text frame
//! `{"cols":80,"rows":24}` resizes it.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::Engine as _;

/// The value a WebSocket handshake answers with, for the key it was sent.
pub fn accept_key(key: &str) -> String {
    let mut sha = sha1_smol::Sha1::new();
    sha.update(key.trim().as_bytes());
    sha.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64::engine::general_purpose::STANDARD.encode(sha.digest().bytes())
}

/// A frame from the page.
#[derive(Debug, PartialEq)]
pub enum Frame {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    Close,
}

/// The most one frame from the page can carry: a paste, at most.
const MOST: u64 = 1 << 20;

/// Reads one frame. A page always masks what it sends.
pub fn read_frame(reader: &mut impl Read) -> std::io::Result<Frame> {
    let mut message = Vec::new();
    let mut kind = None;
    loop {
        let mut head = [0u8; 2];
        reader.read_exact(&mut head)?;
        let fin = head[0] & 0x80 != 0;
        let opcode = head[0] & 0x0f;
        let masked = head[1] & 0x80 != 0;
        let mut len = u64::from(head[1] & 0x7f);
        if len == 126 {
            let mut b = [0u8; 2];
            reader.read_exact(&mut b)?;
            len = u64::from(u16::from_be_bytes(b));
        } else if len == 127 {
            let mut b = [0u8; 8];
            reader.read_exact(&mut b)?;
            len = u64::from_be_bytes(b);
        }
        if !masked || len > MOST || message.len() as u64 + len > MOST {
            return Err(std::io::Error::other("not a frame from rb's page"));
        }
        let mut mask = [0u8; 4];
        reader.read_exact(&mut mask)?;
        let mut payload = vec![0u8; len as usize];
        reader.read_exact(&mut payload)?;
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
        match opcode {
            0x8 => return Ok(Frame::Close),
            0x9 => return Ok(Frame::Ping(payload)),
            0xA => return Ok(Frame::Pong),
            0x0 if kind.is_some() => message.extend(payload),
            0x1 | 0x2 if kind.is_none() => {
                kind = Some(opcode);
                message = payload;
            }
            _ => return Err(std::io::Error::other("a frame out of order")),
        }
        if fin {
            return Ok(match kind {
                Some(0x1) => Frame::Text(String::from_utf8_lossy(&message).into_owned()),
                _ => Frame::Binary(message),
            });
        }
    }
}

/// Writes one unmasked frame, as a server does.
pub fn write_frame(writer: &mut impl Write, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut head = vec![0x80 | opcode];
    match payload.len() {
        n if n < 126 => head.push(n as u8),
        n if n <= 0xffff => {
            head.push(126);
            head.extend((n as u16).to_be_bytes());
        }
        n => {
            head.push(127);
            head.extend((n as u64).to_be_bytes());
        }
    }
    writer.write_all(&head)?;
    writer.write_all(payload)?;
    writer.flush()
}

/// A shell's size, from a `{"cols":..,"rows":..}` frame.
pub fn size(text: &str) -> Option<(u16, u16)> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let cols = value["cols"].as_u64()?.clamp(2, 1000) as u16;
    let rows = value["rows"].as_u64()?.clamp(1, 500) as u16;
    Some((cols, rows))
}

/// Runs a shell in `dir` for the page on `stream`, which has been
/// answered with the handshake, until either end closes.
pub fn run(stream: TcpStream, dir: &Path, cols: u16, rows: u16) -> std::io::Result<()> {
    let pty = pty::Pty::spawn(dir, cols, rows)?;
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let mut output = pty.reader()?;
    let to_page = writer.clone();
    // What the shell writes, to the page, until the shell ends.
    let pump = std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        loop {
            match output.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut w = to_page.lock().unwrap_or_else(|e| e.into_inner());
                    if write_frame(&mut *w, 0x2, &buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let mut w = to_page.lock().unwrap_or_else(|e| e.into_inner());
        let _ = write_frame(&mut *w, 0x8, &1000u16.to_be_bytes());
        let _ = w.shutdown(std::net::Shutdown::Both);
    });
    // What the page sends, to the shell.
    let mut reader = std::io::BufReader::new(stream);
    let mut input = pty.writer()?;
    loop {
        match read_frame(&mut reader) {
            Ok(Frame::Binary(bytes)) => {
                if input.write_all(&bytes).is_err() {
                    break;
                }
            }
            Ok(Frame::Text(text)) => {
                if let Some((cols, rows)) = size(&text) {
                    pty.resize(cols, rows);
                }
            }
            Ok(Frame::Ping(payload)) => {
                let mut w = writer.lock().unwrap_or_else(|e| e.into_inner());
                let _ = write_frame(&mut *w, 0xA, &payload);
            }
            Ok(Frame::Pong) => {}
            Ok(Frame::Close) | Err(_) => break,
        }
    }
    drop(pty);
    let _ = pump.join();
    Ok(())
}

/// Whether this computer can run the terminal.
pub const AVAILABLE: bool = cfg!(unix);

#[cfg(unix)]
mod pty {
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    pub struct Pty {
        master: OwnedFd,
        child: Child,
    }

    fn winsize(cols: u16, rows: u16) -> libc::winsize {
        libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        }
    }

    impl Pty {
        /// The user's shell, in `dir`, on a new terminal of this size.
        pub fn spawn(dir: &Path, cols: u16, rows: u16) -> std::io::Result<Pty> {
            let mut master = -1;
            let mut slave = -1;
            let size = winsize(cols, rows);
            // SAFETY: openpty writes two descriptors; the name and termios are
            // optional and passed as null.
            let ok = unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    // *const on Linux, *mut on macOS; openpty only reads it.
                    std::ptr::from_ref(&size).cast_mut(),
                )
            };
            if ok != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: openpty just gave us these, and nothing else owns them.
            let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
            // The shell mustn't inherit the master.
            // SAFETY: setting a flag on a descriptor we own.
            unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
            let shell = std::env::var_os("SHELL")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/sh".into());
            let mut command = Command::new(&shell);
            command
                .current_dir(dir)
                .env("TERM", "xterm-256color")
                .env("COLORTERM", "truecolor")
                .env("TERM_PROGRAM", "rb")
                .stdin(Stdio::from(slave.try_clone()?))
                .stdout(Stdio::from(slave.try_clone()?))
                .stderr(Stdio::from(slave));
            // SAFETY: only async-signal-safe calls between fork and exec.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let child = command.spawn()?;
            Ok(Pty { master, child })
        }

        pub fn reader(&self) -> std::io::Result<File> {
            Ok(File::from(self.master.try_clone()?))
        }

        pub fn writer(&self) -> std::io::Result<File> {
            Ok(File::from(self.master.try_clone()?))
        }

        pub fn resize(&self, cols: u16, rows: u16) {
            let size = winsize(cols, rows);
            // SAFETY: TIOCSWINSZ reads a winsize from the pointer.
            unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) };
        }
    }

    impl Drop for Pty {
        fn drop(&mut self) {
            // The shell and whatever it started, as closing a terminal does.
            let pid = self.child.id() as libc::pid_t;
            // SAFETY: signalling the process group the shell leads.
            unsafe { libc::kill(-pid, libc::SIGHUP) };
            if !matches!(self.child.try_wait(), Ok(Some(_))) {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if !matches!(self.child.try_wait(), Ok(Some(_))) {
                    // SAFETY: as above.
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                    let _ = self.child.wait();
                }
            }
        }
    }
}

#[cfg(not(unix))]
mod pty {
    use std::fs::File;
    use std::path::Path;

    pub struct Pty;

    impl Pty {
        pub fn spawn(_: &Path, _: u16, _: u16) -> std::io::Result<Pty> {
            Err(std::io::Error::other("rb web's terminal needs macOS or Linux"))
        }
        pub fn reader(&self) -> std::io::Result<File> {
            unreachable!()
        }
        pub fn writer(&self) -> std::io::Result<File> {
            unreachable!()
        }
        pub fn resize(&self, _: u16, _: u16) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_the_handshake_as_the_spec_does() {
        // RFC 6455's own example.
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    fn masked(opcode: u8, fin: bool, payload: &[u8]) -> Vec<u8> {
        let mask = [1, 2, 3, 4];
        let mut out = vec![if fin { 0x80 } else { 0 } | opcode, 0x80 | payload.len() as u8];
        out.extend(mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        out
    }

    #[test]
    fn reads_masked_frames_and_joins_pieces() {
        let mut bytes = masked(0x2, true, b"ls\r");
        bytes.extend(masked(0x1, false, b"{\"cols\":"));
        bytes.extend(masked(0x0, true, b"100,\"rows\":30}"));
        bytes.extend(masked(0x9, true, b"hi"));
        bytes.extend(masked(0x8, true, b""));
        let mut r = &bytes[..];
        assert_eq!(read_frame(&mut r).unwrap(), Frame::Binary(b"ls\r".to_vec()));
        let Frame::Text(text) = read_frame(&mut r).unwrap() else {
            panic!("a text frame")
        };
        assert_eq!(size(&text), Some((100, 30)));
        assert_eq!(read_frame(&mut r).unwrap(), Frame::Ping(b"hi".to_vec()));
        assert_eq!(read_frame(&mut r).unwrap(), Frame::Close);
    }

    #[test]
    fn turns_away_unmasked_frames() {
        let bytes = [0x82, 0x01, b'x'];
        assert!(read_frame(&mut &bytes[..]).is_err());
    }

    #[test]
    fn writes_frames_of_each_length() {
        for n in [0usize, 125, 126, 70_000] {
            let mut out = Vec::new();
            write_frame(&mut out, 0x2, &vec![7; n]).unwrap();
            assert_eq!(out[0], 0x82);
            let head = match n {
                n if n < 126 => 2,
                n if n <= 0xffff => 4,
                _ => 10,
            };
            assert_eq!(out.len(), head + n);
        }
    }

    #[cfg(unix)]
    #[test]
    fn runs_a_shell_in_the_folder() {
        use std::io::Read;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let pty = pty::Pty::spawn(dir.path(), 80, 24).unwrap();
        let mut input = pty.writer().unwrap();
        let mut out = pty.reader().unwrap();
        // Reads on their own thread, so a shell that says nothing more can't
        // hold the test: a read blocks until there's output, and only the
        // shell going away ends it.
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut seen = Vec::new();
        let mut read_until = |done: &dyn Fn(&str) -> bool, within: Duration| {
            let deadline = Instant::now() + within;
            while !done(&String::from_utf8_lossy(&seen)) {
                let left = deadline.saturating_duration_since(Instant::now());
                match rx.recv_timeout(left) {
                    Ok(bytes) => seen.extend(bytes),
                    Err(_) => break,
                }
            }
            String::from_utf8_lossy(&seen).into_owned()
        };
        // Type once the shell is up and has shown its prompt, as a person
        // does: a shell starting up may set the terminal up afresh and drop
        // what was typed before it was ready.
        let shell = std::env::var("SHELL").unwrap_or_default();
        let shown = read_until(&|text| !text.is_empty(), Duration::from_secs(20));
        assert!(!shown.is_empty(), "{shell} showed nothing in 20 seconds");
        std::thread::sleep(Duration::from_millis(300));
        input.write_all(b"pwd; echo done-$((40+2)); exit\n").unwrap();
        let seen = read_until(&|text| text.contains("done-42"), Duration::from_secs(20));
        assert!(
            seen.contains("done-42"),
            "{shell} didn't run the command in 20 seconds. It showed:\n{seen:?}"
        );
        let name = dir.path().file_name().unwrap().to_string_lossy().into_owned();
        assert!(seen.contains(&name), "{seen}");
    }
}

//! Client for `arduino-router`: MessagePack-RPC over a Unix socket.
//!
//! The router owns the serial line to the microcontroller and forwards calls
//! by method name. Behavior relied on here, from the router's README: requests
//! are `[0, id, method, params]`, responses `[1, id, error, result]`,
//! notifications `[2, method, params]`; `$/register` makes this client the
//! receiver of a method until it disconnects.

use rmpv::Value;
use std::io::{self, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

/// A forwarded frame is far smaller; this bounds what a broken peer can cost.
const MAX_MESSAGE: u64 = 64 * 1024;

pub struct Sender(UnixStream);
pub struct Receiver {
    r: BufReader<UnixStream>,
    reply: UnixStream,
    method: String,
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

fn write(s: &mut UnixStream, v: Vec<Value>) -> io::Result<()> {
    let mut b = Vec::new();
    rmpv::encode::write_value(&mut b, &Value::Array(v)).map_err(io::Error::other)?;
    s.write_all(&b)
}

fn read(r: &mut BufReader<UnixStream>) -> io::Result<Vec<Value>> {
    match rmpv::decode::read_value(&mut r.take(MAX_MESSAGE)) {
        Ok(Value::Array(a)) => Ok(a),
        Ok(_) => Err(invalid("router sent something that is not a message")),
        Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
    }
}

/// Connect and become the receiver of `method`.
pub fn connect(path: &Path, method: &str) -> io::Result<(Sender, Receiver)> {
    let mut s = UnixStream::connect(path)?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?; // for the registration only
    let mut r = BufReader::new(s.try_clone()?);
    write(&mut s, vec![0.into(), 1.into(), "$/register".into(), Value::Array(vec![method.into()])])?;
    loop {
        let m = read(&mut r)?;
        if m.len() == 4 && m[0].as_u64() == Some(1) && m[1].as_u64() == Some(1) {
            if m[2] != Value::Nil {
                return Err(io::Error::other(format!("router refused to register {method}: {}", m[2])));
            }
            break;
        }
    }
    s.set_read_timeout(None)?;
    Ok((Sender(s.try_clone()?), Receiver { r, reply: s, method: method.to_owned() }))
}

impl Sender {
    pub fn notify(&mut self, method: &str, text: &str) -> io::Result<()> {
        write(&mut self.0, vec![2.into(), method.into(), Value::Array(vec![text.into()])])
    }
    pub fn close(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

impl Receiver {
    /// Next text sent to our method. Other traffic is answered or skipped.
    pub fn next_text(&mut self) -> io::Result<String> {
        loop {
            let m = read(&mut self.r)?;
            let (method, params, id) = match (m.first().and_then(Value::as_u64), m.len()) {
                (Some(0), 4) => (&m[2], &m[3], Some(m[1].clone())),
                (Some(2), 3) => (&m[1], &m[2], None),
                _ => continue,
            };
            let ours = method.as_str() == Some(&self.method);
            if let Some(id) = id {
                write(&mut self.reply, vec![1.into(), id, if ours { Value::Nil } else { "unknown method".into() }, Value::Nil])?;
            }
            // The firmware sends a string; accept binary too, whose support in
            // the microcontroller library is not documented.
            let text = params.as_array().and_then(|p| p.first()).and_then(|p| match p {
                Value::String(s) => s.as_str().map(str::to_owned),
                Value::Binary(b) => String::from_utf8(b.clone()).ok(),
                _ => None,
            });
            match text {
                Some(t) if ours => return Ok(t),
                _ => log::debug!("ignored a router message"),
            }
        }
    }
}

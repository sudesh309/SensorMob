//! Message fragmentation for datagram links.
//!
//! A fragment is a normal message whose payload starts with a 12-byte fragment
//! header: `message_id: u32, index: u16, count: u16, total_len: u32`. Every
//! fragment repeats the original message header, so any fragment is enough to
//! attribute a loss to a stream.

use crate::{flags, Header, Message, ProtocolError, Reader, StreamId, HEADER_LEN, MAX_MESSAGE_PAYLOAD};
use std::collections::HashMap;

pub const FRAGMENT_HEADER_LEN: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fragment {
    pub message_id: u32,
    pub index: u16,
    pub count: u16,
    pub total_len: u32,
}

/// Split `msg` so that each encoded message is at most `mtu` bytes.
/// Messages that already fit are returned unchanged.
pub fn fragment_message(msg: Message, message_id: u32, mtu: usize) -> Result<Vec<Message>, ProtocolError> {
    if msg.payload.len() > MAX_MESSAGE_PAYLOAD {
        return Err(ProtocolError::TooLarge { len: msg.payload.len(), max: MAX_MESSAGE_PAYLOAD });
    }
    if HEADER_LEN + msg.payload.len() <= mtu {
        return Ok(vec![msg]);
    }
    let chunk = mtu
        .checked_sub(HEADER_LEN + FRAGMENT_HEADER_LEN)
        .filter(|c| *c > 0)
        .ok_or(ProtocolError::Invalid("mtu too small"))?;
    let count = u16::try_from(msg.payload.len().div_ceil(chunk))
        .map_err(|_| ProtocolError::Invalid("too many fragments"))?;
    let header = Header { flags: msg.header.flags | flags::FRAGMENT, ..msg.header };
    let total_len = msg.payload.len() as u32;
    Ok(msg
        .payload
        .chunks(chunk)
        .enumerate()
        .map(|(i, part)| {
            let mut payload = Vec::with_capacity(FRAGMENT_HEADER_LEN + part.len());
            payload.extend_from_slice(&message_id.to_le_bytes());
            payload.extend_from_slice(&(i as u16).to_le_bytes());
            payload.extend_from_slice(&count.to_le_bytes());
            payload.extend_from_slice(&total_len.to_le_bytes());
            payload.extend_from_slice(part);
            Message { header, payload }
        })
        .collect())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReassemblyStats {
    pub completed: u64,
    pub timed_out: u64,
    pub evicted: u64,
    pub duplicates: u64,
    pub invalid: u64,
}

struct Partial {
    header: Header,
    count: u16,
    total_len: u32,
    received: usize,
    bytes: usize,
    parts: Vec<Option<Vec<u8>>>,
    started_ns: u64,
}

/// Reassembles fragments under strict memory, count and time limits.
pub struct Reassembler {
    partial: HashMap<(StreamId, u32), Partial>,
    timeout_ns: u64,
    max_partial: usize,
    max_bytes: usize,
    bytes: usize,
    /// Recently completed IDs, so late duplicates do not start a ghost message.
    done: std::collections::VecDeque<(StreamId, u32)>,
    stats: ReassemblyStats,
}

impl Reassembler {
    pub fn new(timeout_ns: u64, max_partial: usize, max_bytes: usize) -> Self {
        Self {
            partial: HashMap::new(),
            timeout_ns,
            max_partial: max_partial.max(1),
            max_bytes,
            bytes: 0,
            done: Default::default(),
            stats: Default::default(),
        }
    }

    pub fn stats(&self) -> ReassemblyStats {
        self.stats
    }

    pub fn buffered_bytes(&self) -> usize {
        self.bytes
    }

    /// Feed one message. Unfragmented messages pass straight through.
    pub fn push(&mut self, msg: Message, now_ns: u64) -> Result<Option<Message>, ProtocolError> {
        if msg.header.flags & flags::FRAGMENT == 0 {
            return Ok(Some(msg));
        }
        let r = self.push_fragment(msg, now_ns);
        if r.is_err() {
            self.stats.invalid += 1;
        }
        r
    }

    fn push_fragment(&mut self, msg: Message, now_ns: u64) -> Result<Option<Message>, ProtocolError> {
        let mut r = Reader::new(&msg.payload);
        let f = Fragment { message_id: r.u32()?, index: r.u16()?, count: r.u16()?, total_len: r.u32()? };
        let data = r.rest();
        let total = f.total_len as usize;
        if total > MAX_MESSAGE_PAYLOAD || total > self.max_bytes {
            return Err(ProtocolError::TooLarge { len: total, max: MAX_MESSAGE_PAYLOAD.min(self.max_bytes) });
        }
        if f.count == 0 || f.index >= f.count || data.is_empty() || total < f.count as usize {
            return Err(ProtocolError::Invalid("fragment header"));
        }
        let key = (msg.header.stream_id, f.message_id);
        if self.done.contains(&key) {
            self.stats.duplicates += 1;
            return Ok(None);
        }
        if !self.partial.contains_key(&key) {
            while self.partial.len() >= self.max_partial {
                self.evict_oldest();
            }
            self.partial.insert(key, Partial {
                header: msg.header,
                count: f.count,
                total_len: f.total_len,
                received: 0,
                bytes: 0,
                parts: vec![None; f.count as usize],
                started_ns: now_ns,
            });
        }
        while self.bytes + data.len() > self.max_bytes && self.partial.len() > 1 {
            // The message being fed is the newest, so it is never the victim
            // unless its own bytes alone exceed the budget.
            self.evict_oldest();
        }
        let Some(p) = self.partial.get_mut(&key) else {
            return Ok(None);
        };
        if p.header != msg.header || p.count != f.count || p.total_len != f.total_len {
            return Err(ProtocolError::Invalid("inconsistent fragment"));
        }
        let slot = &mut p.parts[f.index as usize];
        if slot.is_some() {
            self.stats.duplicates += 1;
            return Ok(None);
        }
        if p.bytes + data.len() > total {
            return Err(ProtocolError::Invalid("fragment overflows message"));
        }
        *slot = Some(data.to_vec());
        p.received += 1;
        p.bytes += data.len();
        self.bytes += data.len();
        if p.received < p.count as usize {
            return Ok(None);
        }
        let p = self.partial.remove(&key).expect("present");
        self.bytes -= p.bytes;
        if self.done.len() >= 64 {
            self.done.pop_front();
        }
        self.done.push_back(key);
        if p.bytes != total {
            return Err(ProtocolError::Invalid("reassembled length mismatch"));
        }
        self.stats.completed += 1;
        let mut header = p.header;
        header.flags &= !flags::FRAGMENT;
        Ok(Some(Message { header, payload: p.parts.into_iter().flatten().flatten().collect() }))
    }

    /// Drop messages older than the timeout; returns the headers that were lost.
    pub fn expire(&mut self, now_ns: u64) -> Vec<Header> {
        let dead: Vec<_> = self
            .partial
            .iter()
            .filter(|(_, p)| now_ns.saturating_sub(p.started_ns) >= self.timeout_ns)
            .map(|(k, _)| *k)
            .collect();
        dead.into_iter()
            .map(|k| {
                let p = self.partial.remove(&k).expect("present");
                self.bytes -= p.bytes;
                self.stats.timed_out += 1;
                p.header
            })
            .collect()
    }

    fn evict_oldest(&mut self) {
        if let Some(k) = self.partial.iter().min_by_key(|(k, p)| (p.started_ns, k.1)).map(|(k, _)| *k) {
            let p = self.partial.remove(&k).expect("present");
            self.bytes -= p.bytes;
            self.stats.evicted += 1;
        }
    }
}

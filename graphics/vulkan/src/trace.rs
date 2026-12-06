// SPDX-License-Identifier: BSD-2-Clause
//! Opt-in request lifecycle diagnostics. No execution or synchronization policy.
//! One connection clock and epoch survive all its requests. The scoped thread
//! identity only follows synchronous execution; future workers must enter their
//! own scope with the retained Request before doing work.
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Instant,
};

static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);

pub struct Connection {
    epoch: u64,
    start: Instant,
    lines: AtomicU64,
}
impl Connection {
    pub fn new(enabled: bool) -> Option<Arc<Self>> {
        enabled.then(|| {
            Arc::new(Self {
                epoch: NEXT_EPOCH.fetch_add(1, Ordering::Relaxed),
                start: Instant::now(),
                lines: AtomicU64::new(0),
            })
        })
    }
    pub fn request(self: &Arc<Self>, bytes: &[u8]) -> Option<Request> {
        if bytes.len() < 16 {
            return None;
        }
        let ty = u16::from_le_bytes(bytes[6..8].try_into().ok()?);
        let ctx = bytes
            .get(16..20)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(0);
        let offset = match ty {
            0x30 => 24,
            0x31 => 40,
            _ => bytes.len(),
        };
        let submit = bytes
            .get(offset..offset + 8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(0);
        Some(Request {
            connection: self.clone(),
            seq: u32::from_le_bytes(bytes[12..16].try_into().ok()?),
            ctx,
            submit,
            ty,
        })
    }
}
#[derive(Clone)]
pub struct Request {
    connection: Arc<Connection>,
    seq: u32,
    ctx: u32,
    submit: u64,
    ty: u16,
}
impl Request {
    pub fn line(&self, phase: &str, fields: &str) -> String {
        let c = &self.connection;
        let ordinal = c.lines.fetch_add(1, Ordering::Relaxed);
        format!("opgpu: lifecycle={phase} epoch={} request_seq={} ctx={} submit={} type={:#x} t_ns={} ordinal={ordinal} {fields}",
            c.epoch, self.seq, self.ctx, self.submit, self.ty, c.start.elapsed().as_nanos())
    }
    pub fn emit(&self, phase: &str, fields: &str) {
        crate::profile_println!("{}", self.line(phase, fields));
    }
}
thread_local! { static CURRENT: RefCell<Option<Request>> = const { RefCell::new(None) }; }
/// Restores the previous scope even when request processing returns an error.
pub struct Scope(Option<Request>);
impl Scope {
    pub fn enter(request: Request) -> Self {
        Self(CURRENT.with(|c| c.replace(Some(request))))
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.with(|c| c.replace(self.0.take()));
    }
}
/// Builds optional metadata only when the caller has an enabled request scope.
pub fn fields(phase: &str, fields: impl FnOnce() -> String) {
    CURRENT.with(|c| {
        if let Some(r) = c.borrow().as_ref() {
            r.emit(phase, &fields());
        }
    });
}
pub fn mark(phase: &str, fields: &str) {
    CURRENT.with(|c| {
        if let Some(r) = c.borrow().as_ref() {
            r.emit(phase, fields);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn correlation_clock_epoch_and_scope() {
        let a = Connection::new(true).unwrap();
        let mut b = vec![0; 64];
        b[6..8].copy_from_slice(&0x30u16.to_le_bytes());
        b[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        b[16..20].copy_from_slice(&7u32.to_le_bytes());
        b[24..32].copy_from_slice(&91u64.to_le_bytes());
        let r = a.request(&b).unwrap();
        let first = r.line("ingress", "");
        assert!(first.contains("request_seq=4294967295 ctx=7 submit=91 type=0x30"));
        assert!(first.contains("ordinal=0"));
        assert!(r.line("execution_start", "").contains("ordinal=1"));
        let ns = |s: &str| {
            s.split_whitespace()
                .find_map(|v| v.strip_prefix("t_ns="))
                .unwrap()
                .parse::<u128>()
                .unwrap()
        };
        assert!(ns(&r.line("execution_end", "")) >= ns(&first));
        let other = Connection::new(true).unwrap().request(&b).unwrap();
        assert_ne!(r.connection.epoch, other.connection.epoch);
        assert!(Connection::new(false).is_none());
        {
            let _scope = Scope::enter(r.clone());
            CURRENT.with(|c| assert_eq!(c.borrow().as_ref().unwrap().submit, 91));
            {
                let _nested = Scope::enter(other.clone());
            }
            CURRENT.with(|c| assert_eq!(c.borrow().as_ref().unwrap().connection.epoch, a.epoch));
        }
        CURRENT.with(|c| assert!(c.borrow().is_none()));
        b[6..8].copy_from_slice(&0x31u16.to_le_bytes());
        b[40..48].copy_from_slice(&92u64.to_le_bytes());
        assert_eq!(a.request(&b).unwrap().submit, 92);
    }
}

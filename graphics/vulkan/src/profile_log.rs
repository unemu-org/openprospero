// SPDX-License-Identifier: BSD-2-Clause
//! Bounded per-thread diagnostic buffering. The outer batch flushes on return
//! and panic unwinding; outside a batch each complete line is flushed at once.
use std::{
    cell::RefCell,
    fmt,
    io::{self, Write},
    marker::PhantomData,
    rc::Rc,
};

const CAPACITY: usize = 64 * 1024;

// Keep the destination locked through every short-write retry, including
// capacity flushes, oversized records and TLS teardown.
trait Destination {
    fn with_lock(&self, write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()>;
}
impl Destination for io::Stdout {
    fn with_lock(&self, write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
        write(&mut self.lock())
    }
}
impl Destination for io::Stderr {
    fn with_lock(&self, write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
        write(&mut self.lock())
    }
}

struct Buffered<D: Destination> {
    destination: D,
    buffer: Vec<u8>,
}
impl<D: Destination> Buffered<D> {
    fn new(destination: D) -> Self {
        Self {
            destination,
            buffer: Vec::with_capacity(CAPACITY),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut written = 0;
        let result = self.destination.with_lock(|out| {
            // Track successful writes so a later retry after an I/O error does
            // not duplicate the prefix already delivered to the destination.
            while written < self.buffer.len() {
                match out.write(&self.buffer[written..]) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => written += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            }
            out.flush()
        });
        self.buffer.drain(..written);
        result
    }
}
impl<D: Destination> Drop for Buffered<D> {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

struct Logs {
    depth: usize,
    stdout: Buffered<io::Stdout>,
    stderr: Buffered<io::Stderr>,
    line: Vec<u8>,
}
impl Logs {
    fn new() -> Self {
        Self {
            depth: 0,
            stdout: Buffered::new(io::stdout()),
            stderr: Buffered::new(io::stderr()),
            line: Vec::new(),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        // Attempt both streams even if a destination has closed. Buffered also
        // flushes at thread teardown, including a partially filled final buffer.
        let stdout = self.stdout.flush();
        let stderr = self.stderr.flush();
        stdout.and(stderr)
    }
}
thread_local! { static LOGS: RefCell<Logs> = RefCell::new(Logs::new()); }

/// A batch belongs to its creating thread. Nested batches share the buffers.
pub struct Batch {
    active: bool,
    _thread: PhantomData<Rc<()>>,
}
impl Default for Batch {
    fn default() -> Self {
        Self::new()
    }
}
impl Batch {
    pub fn new() -> Self {
        let active = LOGS
            .try_with(|logs| {
                let Ok(mut logs) = logs.try_borrow_mut() else {
                    return false;
                };
                let Some(depth) = logs.depth.checked_add(1) else {
                    return false;
                };
                logs.depth = depth;
                true
            })
            .unwrap_or(false);
        Self {
            active,
            _thread: PhantomData,
        }
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        if self.active {
            let _ = LOGS.try_with(|logs| {
                if let Ok(mut logs) = logs.try_borrow_mut() {
                    logs.depth = logs.depth.saturating_sub(1);
                    if logs.depth == 0 {
                        let _ = logs.flush();
                    }
                }
            });
        }
    }
}

// Own the scratch storage while user formatting runs. Nested calls can use
// their own scratch and either stream without borrowing the outer record.
// Restore the largest allocation even when a formatter unwinds.
struct LineBuffer(Vec<u8>);
impl LineBuffer {
    fn new() -> Self {
        Self(
            LOGS.try_with(|logs| {
                logs.try_borrow_mut()
                    .map(|mut logs| std::mem::take(&mut logs.line))
                    .unwrap_or_default()
            })
            .unwrap_or_default(),
        )
    }
}
impl Drop for LineBuffer {
    fn drop(&mut self) {
        self.0.clear();
        let _ = LOGS.try_with(|logs| {
            if let Ok(mut logs) = logs.try_borrow_mut() {
                if self.0.capacity() >= logs.line.capacity() {
                    logs.line = std::mem::take(&mut self.0);
                }
            }
        });
    }
}

#[doc(hidden)]
pub fn line(stderr: bool, args: fmt::Arguments<'_>) {
    let mut line = LineBuffer::new();
    if format_line(&mut line.0, args).is_err() {
        return;
    }
    let buffered = LOGS
        .try_with(|logs| {
            let Ok(mut logs) = logs.try_borrow_mut() else {
                return false;
            };
            let _ = if stderr {
                write_record(&mut logs.stderr, &line.0)
            } else {
                write_record(&mut logs.stdout, &line.0)
            };
            if logs.depth == 0 {
                let _ = logs.flush();
            }
            true
        })
        .unwrap_or(false);
    if !buffered {
        // Also works after LOGS has been destroyed at thread exit. Formatting
        // has already finished, so no user code runs under the stream lock.
        let write = |out: &mut dyn Write| {
            out.write_all(&line.0)?;
            out.flush()
        };
        let _ = if stderr {
            io::stderr().with_lock(write)
        } else {
            io::stdout().with_lock(write)
        };
    }
}

fn format_line(line: &mut Vec<u8>, args: fmt::Arguments<'_>) -> fmt::Result {
    struct Writer<'a>(&'a mut Vec<u8>);
    impl fmt::Write for Writer<'_> {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            self.0.extend_from_slice(text.as_bytes());
            Ok(())
        }
    }
    line.clear();
    // io::Write::write_fmt can panic if Display returns fmt::Error. Use the
    // fallible formatting API and discard incomplete records on error.
    fmt::write(&mut Writer(line), args)?;
    line.push(b'\n');
    Ok(())
}

fn write_record<D: Destination>(out: &mut Buffered<D>, line: &[u8]) -> io::Result<()> {
    // Keep only whole records in the buffer: another thread can write to the
    // destination between capacity flushes. Oversized lines bypass the empty
    // buffer, holding the stdout/stderr lock throughout write_all's retries.
    if line.len() > CAPACITY - out.buffer.len() {
        out.flush()?;
    }
    if line.len() >= CAPACITY {
        out.destination.with_lock(|writer| writer.write_all(line))
    } else {
        out.buffer.extend_from_slice(line);
        Ok(())
    }
}

#[macro_export]
macro_rules! profile_println {
    ($($arg:tt)*) => { $crate::profile_log::line(false, format_args!($($arg)*)) };
}
#[macro_export]
macro_rules! profile_eprintln {
    ($($arg:tt)*) => { $crate::profile_log::line(true, format_args!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn write_line<D: Destination>(
        out: &mut Buffered<D>,
        line: &mut Vec<u8>,
        args: fmt::Arguments<'_>,
    ) -> io::Result<()> {
        format_line(line, args).map_err(io::Error::other)?;
        let result = write_record(out, line);
        line.clear();
        result
    }

    #[derive(Default)]
    struct RecordingWriter {
        writes: Vec<Vec<u8>>,
        lock_ends: Vec<usize>,
        bytes: Vec<u8>,
        max_write: usize,
    }
    impl Write for RecordingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let n = bytes.len().min(self.max_write);
            self.writes.push(bytes[..n].to_vec());
            self.bytes.extend_from_slice(&bytes[..n]);
            std::thread::yield_now();
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    #[derive(Clone)]
    struct SharedDestination(Arc<Mutex<RecordingWriter>>);
    impl SharedDestination {
        fn new(max_write: usize) -> Self {
            Self(Arc::new(Mutex::new(RecordingWriter {
                max_write,
                ..Default::default()
            })))
        }
    }
    impl Destination for SharedDestination {
        fn with_lock(
            &self,
            write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
        ) -> io::Result<()> {
            let mut writer = self.0.lock().unwrap();
            let result = write(&mut *writer);
            let end = writer.bytes.len();
            writer.lock_ends.push(end);
            result
        }
    }

    #[test]
    fn capacity_flushes_preserve_whole_records() {
        let destination = SharedDestination::new(usize::MAX);
        let mut out = Buffered::new(destination.clone());
        let mut line = Vec::new();
        let prefix = "p".repeat(CAPACITY - 11);
        let exact = "e".repeat(CAPACITY - 1);
        let oversized = "o".repeat(CAPACITY + 1);
        write_line(&mut out, &mut line, format_args!("{prefix}")).unwrap();
        assert!(destination.0.lock().unwrap().writes.is_empty());
        // Formatting fields separately used to flush the record's prefix and
        // leave its suffix buffered, allowing another thread to interleave.
        write_line(
            &mut out,
            &mut line,
            format_args!("record={} fields={}", 42, 7),
        )
        .unwrap();
        write_line(&mut out, &mut line, format_args!("{exact}")).unwrap();
        write_line(&mut out, &mut line, format_args!("before oversized")).unwrap();
        write_line(
            &mut out,
            &mut line,
            format_args!("{oversized} fields={}", 9),
        )
        .unwrap();
        write_line(&mut out, &mut line, format_args!("last record")).unwrap();
        out.flush().unwrap();
        drop(out);

        let expected = [
            format!("{prefix}\n"),
            "record=42 fields=7\n".to_owned(),
            format!("{exact}\n"),
            "before oversized\n".to_owned(),
            format!("{oversized} fields=9\n"),
            "last record\n".to_owned(),
        ];
        let writer = destination.0.lock().unwrap();
        assert_eq!(writer.writes.len(), expected.len());
        for (n, (write, record)) in writer.writes.iter().zip(expected).enumerate() {
            // A concurrent lifecycle record could be written between any two
            // destination writes, so every write must contain complete lines.
            assert!(write == record.as_bytes(), "split or altered record {n}");
        }
    }

    #[test]
    fn line_scratch_capacity_is_reused() {
        let destination = SharedDestination::new(usize::MAX);
        let mut out = Buffered::new(destination);
        let mut line = Vec::new();
        let oversized = "o".repeat(CAPACITY + 1);
        write_line(&mut out, &mut line, format_args!("{oversized}")).unwrap();
        let capacity = line.capacity();
        let allocation = line.as_ptr();
        assert!(capacity > CAPACITY);
        for n in 0..1000 {
            write_line(&mut out, &mut line, format_args!("record={n} fields={}", 7)).unwrap();
            assert!(line.is_empty());
            assert_eq!(line.capacity(), capacity);
            assert_eq!(line.as_ptr(), allocation);
        }
        write_line(&mut out, &mut line, format_args!("{oversized}")).unwrap();
        assert!(line.is_empty());
        assert_eq!(line.capacity(), capacity);
        assert_eq!(line.as_ptr(), allocation);
    }

    #[test]
    fn taken_line_buffer_returns_its_allocation() {
        std::thread::spawn(|| {
            let mut line = LineBuffer::new();
            format_line(&mut line.0, format_args!("{}", "o".repeat(CAPACITY + 1))).unwrap();
            let (capacity, allocation) = (line.0.capacity(), line.0.as_ptr());
            // While a record is being formatted the shared scratch is out of
            // LOGS, so a nested record gets its own and leaves LOGS unborrowed.
            let nested = LineBuffer::new();
            assert_eq!(nested.0.capacity(), 0);
            assert!(LOGS.with(|logs| logs.try_borrow_mut().is_ok()));
            drop(nested);
            drop(line);
            for n in 0..1000 {
                let mut line = LineBuffer::new();
                assert_eq!(line.0.capacity(), capacity);
                assert_eq!(line.0.as_ptr(), allocation);
                format_line(&mut line.0, format_args!("record={n} fields={}", 7)).unwrap();
            }
        })
        .join()
        .unwrap();
    }

    #[test]
    fn short_writes_hold_lock_across_flush_and_teardown() {
        let destination = SharedDestination::new(113);
        let mut threads = Vec::new();
        for thread in 0..4 {
            let destination = destination.clone();
            threads.push(std::thread::spawn(move || {
                let mut out = Buffered::new(destination.clone());
                let mut line = Vec::new();
                // Force a capacity flush, exact-capacity and oversized direct
                // writes, an explicit batch flush and a final Drop flush.
                for size in [CAPACITY - 10, 20, CAPACITY - 1, CAPACITY + 1, 30, 40] {
                    let body = thread.to_string().repeat(size);
                    write_line(&mut out, &mut line, format_args!("{body}")).unwrap();
                }
                out.flush().unwrap();
                write_line(&mut out, &mut line, format_args!("thread={thread} final")).unwrap();
                // A competing ordinary writer uses the same destination lock.
                destination
                    .with_lock(|out| {
                        out.write_all(format!("thread={thread} lifecycle\n").as_bytes())
                    })
                    .unwrap();
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        let writer = destination.0.lock().unwrap();
        assert!(writer.writes.iter().all(|w| w.len() <= 113));
        assert!(writer.writes.len() > writer.lock_ends.len());
        // Every release of the destination lock must be at a record boundary,
        // even though individual successful writes split records many times.
        for &end in &writer.lock_ends {
            assert!(end == 0 || writer.bytes[end - 1] == b'\n');
        }
        let text = std::str::from_utf8(&writer.bytes).unwrap();
        let mut actual: Vec<_> = text.lines().map(str::to_owned).collect();
        let mut expected = Vec::new();
        for thread in 0..4 {
            for size in [CAPACITY - 10, 20, CAPACITY - 1, CAPACITY + 1, 30, 40] {
                expected.push(thread.to_string().repeat(size));
            }
            expected.push(format!("thread={thread} final"));
            expected.push(format!("thread={thread} lifecycle"));
        }
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
    }

    #[test]
    fn reentrant_formatting_and_logger_errors_do_not_panic() {
        const CHILD: &str = "OPGPU_TEST_REENTRANT_LOG_CHILD";
        struct Nested;
        impl fmt::Display for Nested {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                let _batch = Batch::new();
                crate::profile_println!("nested stdout");
                crate::profile_eprintln!("nested stderr");
                out.write_str("formatted")
            }
        }
        struct Panics;
        impl fmt::Display for Panics {
            fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
                panic!("formatter panic");
            }
        }
        struct Fails;
        impl fmt::Display for Fails {
            fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
                Err(fmt::Error)
            }
        }
        if let Ok(mode) = std::env::var(CHILD) {
            // Point stdout at a pipe with no reader for the logging body only,
            // so the test harness itself can still report on the real stdout.
            let saved_stdout = (mode == "io-error").then(|| {
                use std::os::fd::AsRawFd;
                let (reader, writer) = io::pipe().unwrap();
                drop(reader);
                let saved = unsafe { libc::dup(libc::STDOUT_FILENO) };
                assert!(saved >= 0);
                assert!(unsafe { libc::dup2(writer.as_raw_fd(), libc::STDOUT_FILENO) } >= 0);
                saved
            });
            if saved_stdout.is_some() {
                // Unbatched, so the empty buffer flushes and the oversized
                // record takes the direct locked write_all, which fails.
                crate::profile_println!("{}", "y".repeat(2 * 1024 * 1024));
            }
            {
                let _batch = Batch::new();
                crate::profile_println!("before {mode}");
                match mode.as_str() {
                    "nested" => {
                        crate::profile_println!("outer stdout {Nested}");
                        crate::profile_eprintln!("outer stderr {Nested}");
                    }
                    "panic" => {
                        std::panic::set_hook(Box::new(|_| {
                            let _batch = Batch::new();
                            crate::profile_println!("hook stdout {Nested}");
                            crate::profile_eprintln!("hook stderr {Nested}");
                        }));
                        assert!(std::panic::catch_unwind(|| {
                            let _batch = Batch::new();
                            crate::profile_println!("partial {Panics}");
                        })
                        .is_err());
                    }
                    "format-error" => {
                        crate::profile_println!("partial {Fails}");
                        crate::profile_eprintln!("partial {Fails}");
                    }
                    "io-error" => {
                        crate::profile_println!("{}", "x".repeat(2 * 1024 * 1024));
                        crate::profile_println!("buffered after write error");
                    }
                    "borrowed" => LOGS.with(|logs| {
                        let _borrow = logs.borrow_mut();
                        let _batch = Batch::new();
                        crate::profile_println!("fallback stdout {Nested}");
                        crate::profile_eprintln!("fallback stderr {Nested}");
                    }),
                    _ => unreachable!(),
                }
            }
            if let Some(saved) = saved_stdout {
                assert!(unsafe { libc::dup2(saved, libc::STDOUT_FILENO) } >= 0);
                unsafe { libc::close(saved) };
            }
            crate::profile_eprintln!("survived {mode}");
            return;
        }
        for mode in ["nested", "panic", "format-error", "io-error", "borrowed"] {
            // io-error forces a real broken pipe during both the oversized
            // direct write and the batch flush (see the child setup above).
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "profile_log::tests::reentrant_formatting_and_logger_errors_do_not_panic",
                    "--nocapture",
                ])
                .env(CHILD, mode)
                .output()
                .unwrap();
            assert!(output.status.success(), "{mode}: {output:?}");
            let stdout = String::from_utf8(output.stdout).unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(stderr.lines().any(|l| l == format!("survived {mode}")));
            assert!(!stdout.contains("partial"));
            assert!(!stderr.contains("partial"));
            if mode != "io-error" {
                assert!(stdout.lines().any(|l| l == format!("before {mode}")));
            }
            let prefix = match mode {
                "nested" => "outer",
                "panic" => "hook",
                "borrowed" => "fallback",
                _ => continue,
            };
            for (text, stream) in [(&stdout, "stdout"), (&stderr, "stderr")] {
                assert_eq!(
                    text.lines()
                        .filter(|l| *l == format!("{prefix} {stream} formatted"))
                        .count(),
                    1,
                    "{mode}: {text}"
                );
                assert_eq!(
                    text.lines()
                        .filter(|l| *l == format!("nested {stream}"))
                        .count(),
                    2
                );
            }
        }
    }

    #[test]
    fn batches_flush_on_return_panic_and_thread_exit() {
        const CHILD: &str = "OPGPU_TEST_BUFFERED_LOG_CHILD";
        if let Ok(mode) = std::env::var(CHILD) {
            let child_mode = mode.clone();
            let run = move || {
                let outer = Batch::new();
                for n in 0..1000 {
                    let _nested = Batch::new();
                    crate::profile_println!("stdout line {n} fields={}", 7);
                    crate::profile_eprintln!("stderr line {n} fields={}", 9);
                }
                LOGS.with(|logs| {
                    let logs = logs.borrow();
                    assert!(!logs.stdout.buffer.is_empty());
                    assert!(!logs.stderr.buffer.is_empty());
                });
                if child_mode == "panic" {
                    panic!("test unwind flush");
                }
                if child_mode == "thread" {
                    // Exercise TLS teardown as well as ordinary RAII teardown.
                    std::mem::forget(outer);
                }
            };
            if mode == "thread" {
                std::thread::spawn(run).join().unwrap();
            } else {
                let outcome = std::panic::catch_unwind(run);
                assert_eq!(outcome.is_err(), mode == "panic");
            }
            crate::profile_println!("stdout final");
            crate::profile_eprintln!("stderr final");
            return;
        }
        for mode in ["return", "panic", "thread"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "profile_log::tests::batches_flush_on_return_panic_and_thread_exit",
                    "--nocapture",
                ])
                .env(CHILD, mode)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            for (bytes, stream, value) in
                [(output.stdout, "stdout", 7), (output.stderr, "stderr", 9)]
            {
                let text = String::from_utf8(bytes).unwrap();
                let lines: Vec<_> = text.lines().filter(|l| l.starts_with(stream)).collect();
                assert_eq!(lines.len(), 1001, "{mode} {stream}");
                for (n, line) in lines[..1000].iter().enumerate() {
                    assert_eq!(*line, format!("{stream} line {n} fields={value}"));
                }
                assert_eq!(lines[1000], format!("{stream} final"));
            }
        }
    }
}

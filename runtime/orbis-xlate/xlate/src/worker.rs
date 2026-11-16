// SPDX-License-Identifier: BSD-2-Clause
//! Compiler workers are internal host threads, never guest signal targets.
use std::{io, thread::JoinHandle};
use x86jit_cranelift::WorkerTask;

pub fn spawn(task: WorkerTask) -> io::Result<JoinHandle<()>> {
    spawn_masked(task, block_signals)
}

fn spawn_masked(
    task: WorkerTask,
    mask: impl FnOnce() -> io::Result<()> + Send + 'static,
) -> io::Result<JoinHandle<()>> {
    let (ready, receiver) = std::sync::mpsc::sync_channel(0);
    let worker = std::thread::Builder::new()
        .name("x86jit-compiler".into())
        .spawn(move || match mask() {
            Ok(()) => {
                if ready.send(Ok(())).is_ok() {
                    task();
                }
            }
            Err(error) => {
                let _ = ready.send(Err(error));
            }
        })?;
    match receiver.recv() {
        Ok(Ok(())) => Ok(worker),
        Ok(Err(error)) => {
            let _ = worker.join();
            Err(error)
        }
        Err(_) => {
            let _ = worker.join();
            Err(io::Error::other(
                "compiler worker failed before signal mask setup",
            ))
        }
    }
}

#[cfg(target_os = "freebsd")]
fn block_signals() -> io::Result<()> {
    // stable/15 sys/_sigset.h: sigset_t is four u32 words. SIG_BLOCK=1.
    // The native XI adapter only permits strengthening an internal thread's
    // mask. KILL/STOP stay unmaskable; libthr owns its reserved signal policy.
    extern "C" {
        fn pthread_sigmask(how: i32, set: *const [u32; 4], old: *mut [u32; 4]) -> i32;
    }
    let mask = [u32::MAX; 4];
    let error = unsafe { pthread_sigmask(1, &mask, core::ptr::null_mut()) };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error));
    }
    let mut actual = [0; 4];
    let error = unsafe { pthread_sigmask(1, core::ptr::null(), &mut actual) };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error));
    }
    // libthr reserves SIGTHR=32. Its cancellation machinery may clear it.
    let mut expected = mask;
    expected[0] &= !((1 << (9 - 1)) | (1 << (17 - 1)) | (1 << (32 - 1)));
    if actual
        .iter()
        .zip(expected)
        .any(|(got, want)| got & want != want)
    {
        return Err(io::Error::other(
            "XI compiler worker signal mask was not applied",
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "freebsd"))]
fn block_signals() -> io::Result<()> {
    // Portable engine tests do not install the FreeBSD embedding's policy.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    #[test]
    fn compiler_starts_only_after_mask_and_failed_setup_is_joined() {
        for fail in [false, true] {
            let masked = Arc::new(AtomicBool::new(false));
            let ran = Arc::new(AtomicBool::new(false));
            let (seen_mask, seen_run, setup) = (masked.clone(), ran.clone(), masked.clone());
            let result = spawn_masked(
                Box::new(move || {
                    assert!(seen_mask.load(Ordering::SeqCst));
                    seen_run.store(true, Ordering::SeqCst);
                }),
                move || {
                    if fail {
                        return Err(io::Error::from_raw_os_error(22));
                    }
                    setup.store(true, Ordering::SeqCst);
                    Ok(())
                },
            );
            if fail {
                assert_eq!(result.unwrap_err().raw_os_error(), Some(22));
            } else {
                result.unwrap().join().unwrap();
            }
            assert_eq!(ran.load(Ordering::SeqCst), !fail);
        }
    }
}

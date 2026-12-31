use crate::report::LIMIT;
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use pulse_ui::{Palette, egui::*, small};
use std::{
    ffi::OsString,
    io::Read,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
};

pub fn bounded(reader: impl Read, max: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(max as u64 + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() <= max,
        "Input exceeds the {} KiB limit",
        max / 1024
    );
    Ok(data)
}

pub fn decode(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
        let (pairs, tail) = bytes.as_chunks::<2>();
        ensure!(tail.is_empty(), "Truncated Windows text");
        let words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        return Ok(String::from_utf16(&words)?
            .trim_start_matches('\u{feff}')
            .to_owned());
    }
    Ok(std::str::from_utf8(bytes)?
        .trim_start_matches('\u{feff}')
        .to_owned())
}

pub struct Work {
    progress: Mutex<String>,
    stop: AtomicBool,
    ctx: Context,
}

impl Work {
    pub fn check(&self) -> Result<()> {
        ensure!(!self.stop.load(Ordering::Relaxed), "Cancelled");
        Ok(())
    }

    pub fn step(&self, label: &str) -> Result<()> {
        self.check()?;
        *self.progress.lock().unwrap() = label.to_owned();
        self.ctx.request_repaint();
        Ok(())
    }

    pub fn query(&self, tool: &'static str, args: &[&'static str]) -> Result<String> {
        self.check()?;
        let mut dir = [0u16; 32768];
        let n = unsafe { GetSystemDirectoryW(dir.as_mut_ptr(), dir.len() as u32) } as usize;
        ensure!(
            (1..dir.len()).contains(&n),
            "Windows system directory unavailable"
        );
        let system = PathBuf::from(OsString::from_wide(&dir[..n]));
        let mut child = Command::new(system.join(tool))
            .args(args)
            .current_dir(&system)
            .env(
                "PSModulePath",
                system.join(r"WindowsPowerShell\v1.0\Modules"),
            )
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Cannot start {tool}"))?;
        let output = child.stdout.take().unwrap();
        let errors = child.stderr.take().unwrap();
        let stdout = thread::spawn(move || bounded(output, LIMIT));
        let stderr = thread::spawn(move || bounded(errors, 65536));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if self.check().is_ok() && start.elapsed().as_secs() < 50 => {
                    thread::sleep(Duration::from_millis(60));
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    result?;
                    self.check()?;
                    bail!("Windows did not respond within 50 seconds");
                }
            }
        };
        let stdout = stdout
            .join()
            .map_err(|_| anyhow!("Cannot read query output"))??;
        let stderr = stderr
            .join()
            .map_err(|_| anyhow!("Cannot read query errors"))??;
        if !status.success() {
            let hint = decode(&stderr).unwrap_or_default();
            bail!(
                "Windows query failed ({status}). {}",
                hint.trim().chars().take(300).collect::<String>()
            );
        }
        decode(&stdout)
    }
}

struct Running<T> {
    work: Arc<Work>,
    since: Instant,
    rx: Receiver<Result<Option<T>>>,
}

pub struct Job<T> {
    running: Option<Running<T>>,
    closing: bool,
    error: Option<String>,
}

impl<T> Default for Job<T> {
    fn default() -> Self {
        Self {
            running: None,
            closing: false,
            error: None,
        }
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.closing
    }

    pub fn start(
        &mut self,
        ctx: &Context,
        label: &str,
        f: impl FnOnce(&Work) -> Result<Option<T>> + Send + 'static,
    ) {
        if self.busy() {
            return;
        }
        let work = Arc::new(Work {
            progress: Mutex::new(label.to_owned()),
            stop: AtomicBool::new(false),
            ctx: ctx.clone(),
        });
        let worker = work.clone();
        let (tx, rx) = sync_channel(1);
        self.error = None;
        match thread::Builder::new()
            .name("Crash evidence".into())
            .spawn(move || {
                let _ = tx.send(f(&worker));
                worker.ctx.request_repaint();
            }) {
            Ok(_) => {
                self.running = Some(Running {
                    work,
                    since: Instant::now(),
                    rx,
                })
            }
            Err(e) => self.error = Some(format!("Cannot start worker: {e}")),
        }
    }

    pub fn poll(&mut self, ctx: &Context) -> Option<T> {
        let current = self.running.as_ref()?;
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            current.work.stop.store(true, Ordering::Relaxed);
            self.closing = true;
        }
        let result = match current.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(150));
                return None;
            }
            Err(_) => Err(anyhow!("The report worker stopped unexpectedly")),
        };
        let cancelled = current.work.stop.load(Ordering::Relaxed);
        self.running = None;
        if self.closing {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        match result {
            Ok(v) => v,
            Err(e) => {
                if !cancelled {
                    self.error = Some(format!("{e:#}").chars().take(600).collect());
                }
                None
            }
        }
    }

    pub fn status(&mut self, ui: &mut Ui, t: Palette) {
        if let Some(current) = &self.running {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                if current.work.stop.load(Ordering::Relaxed) {
                    ui.label("Stopping… Close any open file picker.");
                } else {
                    ui.label(small(
                        t,
                        format!(
                            "{}   ·   {} s",
                            current.work.progress.lock().unwrap(),
                            current.since.elapsed().as_secs()
                        ),
                    ));
                    if ui.button("Cancel").clicked() {
                        current.work.stop.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
        if let Some(msg) = &self.error {
            ui.colored_label(t.warning, msg);
            if ui.small_button("Dismiss").clicked() {
                self.error = None;
            }
        }
    }
}

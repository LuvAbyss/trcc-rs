//! Device manager: a discovery thread (rescans every 2 s, like USBLCDNEW's 1 s loop + TRCC's HID
//! rescans) and one worker thread per open LCD that renders, rotates, encodes and sends frames.
//!
//! `TRCC_DEMO=1` lists two simulated LCDs (no hardware) so the UI can be used without devices.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Context, SharedString};
use trcc_device::panel::{Encoding, JpegBudget};
use trcc_device::{DeviceInfo, Family, Found, LcdDevice, Panel, Payload};
use trcc_render::{Renderer, Scene};

const SCAN_EVERY: Duration = Duration::from_secs(2);
/// SCSI probing opens every volume, so it runs on every 10th pass only (~20 s).
const SCSI_EVERY: u32 = 10;

/// UI -> worker handle for one device. Frames are dropped while the worker is busy (the
/// original's pipeline also kept at most two frames in flight).
pub struct Link<T> {
    tx: SyncSender<T>,
    alive: Arc<AtomicBool>,
}

impl<T> Clone for Link<T> {
    fn clone(&self) -> Self {
        Link {
            tx: self.tx.clone(),
            alive: self.alive.clone(),
        }
    }
}

impl<T> Link<T> {
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Queue a frame. Returns false once the device is gone.
    pub fn push(&self, frame: T) -> bool {
        match self.tx.try_send(frame) {
            Ok(()) | Err(TrySendError::Full(_)) => self.alive(),
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

/// A rendered scene and its user orientation.
pub type LcdLink = Link<(Scene, u16)>;
/// Wire-ordered, scaled LED colours (`trcc_led::Engine::tick`).
pub type LedLink = Link<Vec<[u8; 3]>>;

/// Spawn a worker thread fed through a one-slot channel.
fn spawn_worker<T: Send + 'static>(
    name: String,
    f: impl FnOnce(Receiver<T>, Arc<AtomicBool>) + Send + 'static,
) -> (Link<T>, Arc<AtomicBool>) {
    let alive = Arc::new(AtomicBool::new(true));
    let (tx, rx) = sync_channel(1);
    let flag = alive.clone();
    std::thread::Builder::new()
        .name(name)
        .spawn(move || {
            // device I/O must never take CPU time from a game in the foreground
            // SAFETY: changes only the calling thread's scheduling priority.
            unsafe {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                };
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            f(rx, flag)
        })
        .ok();
    (
        Link {
            tx,
            alive: alive.clone(),
        },
        alive,
    )
}

#[derive(Clone)]
pub enum Kind {
    /// `link` is `None` for demo devices.
    Lcd {
        panel: Panel,
        link: Option<LcdLink>,
    },
    Led {
        pm: u32,
        link: Option<LedLink>,
    },
    Secondary,
}

#[derive(Clone)]
pub struct Entry {
    pub key: String,
    /// Stable across replugs; pages are cached by it.
    pub serial: String,
    pub name: SharedString,
    pub kind: Kind,
}

enum Event {
    Added(Entry),
    Removed(String),
}

pub struct Devices {
    pub list: Vec<Entry>,
    /// Set by the UI to read lost-device toasts.
    pub last_removed: Option<SharedString>,
}

impl Devices {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let events: Arc<Mutex<Vec<Event>>> = Arc::default();
        let mut list = Vec::new();
        if std::env::var_os("TRCC_DEMO").is_some() {
            list = demo();
        } else {
            let ev = events.clone();
            std::thread::Builder::new()
                .name("trcc-discovery".into())
                .spawn(move || discovery(ev))
                .ok();
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let batch: Vec<Event> = std::mem::take(&mut *events.lock().unwrap());
            if batch.is_empty() {
                continue;
            }
            let alive = this.update(cx, |d, cx| {
                for e in batch {
                    match e {
                        Event::Added(entry) => {
                            d.list.retain(|x| x.key != entry.key);
                            d.list.push(entry);
                        }
                        Event::Removed(key) => {
                            if let Some(i) = d.list.iter().position(|x| x.key == key) {
                                d.last_removed = Some(d.list.remove(i).name);
                            }
                        }
                    }
                }
                cx.notify();
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
        Self {
            list,
            last_removed: None,
        }
    }
}

fn demo() -> Vec<Entry> {
    let lcd = |serial: &str, info: DeviceInfo| {
        let panel = Panel::from_info(&info);
        let name = trcc_device::names::lcd_name(&info, &panel);
        Entry {
            key: serial.into(),
            serial: serial.into(),
            name: format!("{name} (demo)").into(),
            kind: Kind::Lcd { panel, link: None },
        }
    };
    let info = |family, fbl, mode, pm, sub| DeviceInfo {
        family,
        fbl,
        mode,
        pm,
        sub,
        serial: String::new(),
    };
    vec![
        lcd("demo-1600", info(Family::Bulk87AD, 72, 2, 63, 0)),
        lcd("demo-480", info(Family::HidLcd, 129, 3, 100, 0)),
        Entry {
            key: "demo-led".into(),
            serial: "demo-led".into(),
            name: "PA120 DIGITAL (demo)".into(),
            kind: Kind::Led { pm: 16, link: None },
        },
        Entry {
            key: "demo-led2".into(),
            serial: "demo-led2".into(),
            name: "LF8 (demo)".into(),
            kind: Kind::Led { pm: 48, link: None },
        },
    ]
}

fn discovery(events: Arc<Mutex<Vec<Event>>>) {
    let (ctx, mut api) = match (rusb::Context::new(), hidapi::HidApi::new()) {
        (Ok(c), Ok(a)) => (c, a),
        (c, a) => {
            log::warn!(
                "device discovery disabled: libusb {:?}, hidapi {:?}",
                c.err(),
                a.err()
            );
            return;
        }
    };
    let push = |e: Event| events.lock().unwrap().push(e);
    // key -> liveness flag (LCD workers clear it on a send error)
    let mut open: HashMap<String, Arc<AtomicBool>> = HashMap::new();
    let mut rejected: HashSet<String> = HashSet::new();
    // serial -> key of the open LCD, so one panel seen through two paths is driven once
    let mut serials: HashMap<String, String> = HashMap::new();
    let mut pass = 0u32;
    loop {
        let scsi = pass.is_multiple_of(SCSI_EVERY);
        pass = pass.wrapping_add(1);
        let found = trcc_device::discover(&ctx, &mut api, scsi);
        let present: HashSet<String> = found.iter().map(Found::key).collect();

        open.retain(|key, alive| {
            let scanned = scsi || !key.starts_with("scsi:");
            let keep = alive.load(Ordering::Relaxed) && (!scanned || present.contains(key));
            if !keep {
                alive.store(false, Ordering::Relaxed);
                push(Event::Removed(key.clone()));
            }
            keep
        });
        serials.retain(|_, key| open.contains_key(key));

        for f in &found {
            let key = f.key();
            if open.contains_key(&key) || rejected.contains(&key) {
                continue;
            }
            match f.family() {
                Family::HidLed | Family::HidSecondary => {
                    let Found::Hid(path, family) = f else {
                        continue;
                    };
                    match trcc_device::hid::Hid::open(&api, path, *family) {
                        Ok(h) => {
                            let serial = if h.info.serial.is_empty() {
                                key.clone()
                            } else {
                                h.info.serial.clone()
                            };
                            let (kind, name, alive) = if *family == Family::HidLed {
                                let pm = h.info.pm;
                                let name = trcc_device::names::led_name(pm).to_owned();
                                let (link, alive) =
                                    spawn_worker(format!("trcc-led-{name}"), move |rx, alive| {
                                        led_worker(h, rx, alive)
                                    });
                                (
                                    Kind::Led {
                                        pm,
                                        link: Some(link),
                                    },
                                    name,
                                    alive,
                                )
                            } else {
                                (
                                    Kind::Secondary,
                                    "LCD Screen".to_owned(),
                                    Arc::new(AtomicBool::new(true)),
                                )
                            };
                            open.insert(key.clone(), alive);
                            push(Event::Added(Entry {
                                key,
                                serial,
                                name: name.into(),
                                kind,
                            }));
                        }
                        Err(e) => log::debug!("{key}: {e}"),
                    }
                }
                _ => match LcdDevice::open(f, &api) {
                    Ok(dev)
                        if !dev.info.serial.is_empty()
                            && serials.contains_key(&dev.info.serial) =>
                    {
                        drop(dev)
                    }
                    Ok(dev) => {
                        let panel = dev.panel.clone();
                        let name = trcc_device::names::lcd_name(&dev.info, &panel);
                        let serial = if dev.info.serial.is_empty() {
                            key.clone()
                        } else {
                            dev.info.serial.clone()
                        };
                        let (link, alive) =
                            spawn_worker(format!("trcc-lcd-{name}"), move |rx, alive| {
                                worker(dev, rx, alive)
                            });
                        open.insert(key.clone(), alive);
                        serials.insert(serial.clone(), key.clone());
                        push(Event::Added(Entry {
                            key,
                            serial,
                            name: name.into(),
                            kind: Kind::Lcd {
                                panel,
                                link: Some(link),
                            },
                        }));
                    }
                    Err(e) => {
                        log::debug!("{key}: {e}");
                        if f.family() == Family::Scsi {
                            rejected.insert(key);
                        }
                    }
                },
            }
        }
        std::thread::sleep(SCAN_EVERY);
    }
}

fn led_worker(h: trcc_device::hid::Hid, rx: Receiver<Vec<[u8; 3]>>, alive: Arc<AtomicBool>) {
    while let Ok(colors) = rx.recv() {
        if !alive.load(Ordering::Relaxed) {
            break;
        }
        if let Err(e) = h.send_led(&colors) {
            log::warn!("{}: LED send failed: {e}", h.info.serial);
            alive.store(false, Ordering::Relaxed);
            break;
        }
    }
}

fn worker(mut dev: LcdDevice, rx: Receiver<(Scene, u16)>, alive: Arc<AtomicBool>) {
    let mut renderer = Renderer::new();
    let mut jpeg = JpegBudget::default();
    let mut sent = 0u64;
    let video_frame = Duration::from_millis(1000 / trcc_render::CLIP_FPS as u64);
    let mut last: Option<(Scene, u16)> = None;
    let mut due = Instant::now();
    let dump = std::env::var_os("TRCC_DUMP_FRAME").map(std::path::PathBuf::from);
    let mut dump_at: Option<Instant> = None;
    let mut grabber: Option<crate::screencast::Grabber> = None;
    let mut dirty = true; // the scene changed since the last frame was sent
    let mut sent_at = Instant::now();
    loop {
        // Static scenes are drawn when the UI sends a changed one; a video background is paced here, so
        // its frames do not depend on the UI thread (scene updates only replace `last`).
        let video = last.as_ref().is_some_and(|(s, _)| s.bg_video.is_some() || s.cast.is_some());
        let msg = if video {
            rx.recv_timeout(due.saturating_duration_since(Instant::now()))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match msg {
            Ok(s) => {
                dirty |= match &mut last {
                    Some((l, d)) => {
                        l.bg_frame = None;
                        *l != s.0 || *d != s.1
                    }
                    None => true,
                };
                last = Some(s);
                if video && Instant::now() < due {
                    continue;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !alive.load(Ordering::Relaxed) {
            break;
        }
        let Some((scene, direction)) = &mut last else { continue };
        due = Instant::now() + video_frame;
        scene.bg_frame = None;
        let mut fresh = scene.bg_video.is_some(); // a clip always has a next frame
        if let Some(region) = scene.cast {
            if grabber.as_ref().map(|g| g.size()) != Some((scene.width, scene.height)) {
                grabber = crate::screencast::Grabber::new(scene.width, scene.height);
            }
            scene.bg_frame = grabber.as_mut().and_then(|g| g.grab(region));
            fresh = grabber.as_ref().is_some_and(|g| g.fresh());
        } else {
            grabber = None;
        }
        // Nothing new (same layers and readings, still desktop): the panel already shows this
        // frame. The UI pushes every 150 ms, so this saves most redraws; 1 fps keeps it alive.
        if !dirty && !fresh && sent_at.elapsed() < Duration::from_secs(1) {
            continue;
        }
        if let Some(f) = &scene.bg_frame {
            crate::screencast::publish(f);
        }
        let frame = renderer.render(scene);
        if let Some(dump) = &dump {
            // debugging aid: the frame before rotation, at most every 2 s
            if dump_at.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(2)) {
                dump_at = Some(Instant::now());
                if let Err(e) = frame.save(dump) {
                    log::warn!("TRCC_DUMP_FRAME {}: {e}", dump.display());
                }
            }
        }
        let img = trcc_render::rotate(frame, dev.panel.rotation(*direction));
        let (w, h) = img.dimensions();
        let res = match dev.panel.encoding() {
            Encoding::Jpeg => match jpeg.encode(img.as_raw(), w, h) {
                Some(j) => dev.send(Payload::Jpeg(&j)),
                None => Ok(()), // over the size budget: dropped, quality lowered
            },
            Encoding::Rgb565 { .. } => {
                let px = dev.panel.rgb565(img.as_raw());
                dev.send(Payload::Rgb565(&px))
            }
        };
        if let Err(e) = res {
            log::warn!("{}: send failed after {sent} frames: {e}", dev.info.serial);
            alive.store(false, Ordering::Relaxed);
            break;
        }
        sent += 1;
        dirty = false;
        sent_at = Instant::now();
        if sent == 1 || sent.is_power_of_two() {
            log::info!("{}: {sent} frames sent ({w}x{h}, rotation {direction})", dev.info.serial);
        }
    }
}

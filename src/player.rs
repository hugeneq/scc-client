// Звук через Windows.Media.Playback в отдельном потоке
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use windows::core::HSTRING;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackState, MediaPlayer};
use windows::Storage::StorageFile;

pub enum Cmd {
    Load(PathBuf),
    Toggle,
    Stop,
    Seek(f32, u64), // доля трека и его длина в мс на случай, если плеер её не знает
    Volume(f32),
}

pub enum Event {
    Progress { pos: u64, len: u64, playing: bool },
    Ended,
    Failed(String),
}

// TimeSpan считает в отрезках по 100 нс
const TICKS_PER_MS: i64 = 10_000;

pub fn spawn(on_event: impl Fn(Event) + Send + 'static) -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Err(e) = run(rx, &on_event) {
            on_event(Event::Failed(format!("Плеер Windows: {e}")));
        }
    });
    tx
}

fn load(player: &MediaPlayer, path: &Path) -> windows::core::Result<()> {
    let name = HSTRING::from(path.to_string_lossy().as_ref());
    let file = StorageFile::GetFileFromPathAsync(&name)?.get()?;
    let source = MediaSource::CreateFromStorageFile(&file)?;
    player.SetSource(&source)?;
    player.Play()
}

fn playing(player: &MediaPlayer) -> windows::core::Result<bool> {
    Ok(player.PlaybackSession()?.PlaybackState()? == MediaPlaybackState::Playing)
}

fn toggle(player: &MediaPlayer) -> windows::core::Result<()> {
    if playing(player)? {
        player.Pause()
    } else {
        player.Play()
    }
}

fn seek(player: &MediaPlayer, fraction: f32, known_ms: u64) -> windows::core::Result<()> {
    let session = player.PlaybackSession()?;
    let mut len = session.NaturalDuration()?.Duration;
    if len <= 0 {
        len = known_ms as i64 * TICKS_PER_MS;
    }
    session.SetPosition(TimeSpan {
        Duration: (len as f64 * fraction as f64) as i64,
    })
}

fn progress(player: &MediaPlayer) -> windows::core::Result<Event> {
    let session = player.PlaybackSession()?;
    Ok(Event::Progress {
        pos: (session.Position()?.Duration / TICKS_PER_MS).max(0) as u64,
        len: (session.NaturalDuration()?.Duration / TICKS_PER_MS).max(0) as u64,
        playing: playing(player)?,
    })
}

fn run(rx: Receiver<Cmd>, on_event: &dyn Fn(Event)) -> windows::core::Result<()> {
    let player = MediaPlayer::new()?;
    player.SetVolume(0.7)?;

    let ended = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let flag = ended.clone();
    player.MediaEnded(&TypedEventHandler::new(move |_, _| {
        flag.store(true, Ordering::SeqCst);
        Ok(())
    }))?;
    let flag = failed.clone();
    player.MediaFailed(&TypedEventHandler::new(move |_, _| {
        flag.store(true, Ordering::SeqCst);
        Ok(())
    }))?;

    let mut loaded = false;
    loop {
        let result = match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(Cmd::Load(path)) => {
                ended.store(false, Ordering::SeqCst);
                failed.store(false, Ordering::SeqCst);
                let result = load(&player, &path);
                loaded = result.is_ok();
                result
            }
            Ok(Cmd::Stop) => {
                let was_loaded = loaded;
                loaded = false;
                if was_loaded {
                    player.Pause()
                } else {
                    Ok(())
                }
            }
            Ok(Cmd::Toggle) if loaded => toggle(&player),
            Ok(Cmd::Seek(fraction, known_ms)) if loaded => seek(&player, fraction, known_ms),
            Ok(Cmd::Volume(volume)) => player.SetVolume(volume as f64),
            Ok(_) => Ok(()),
            Err(RecvTimeoutError::Timeout) => Ok(()),
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        if let Err(e) = result {
            on_event(Event::Failed(format!("Не получилось проиграть: {e}")));
        }
        if !loaded {
            continue;
        }
        if failed.swap(false, Ordering::SeqCst) {
            loaded = false;
            on_event(Event::Failed(
                "Windows не смогла открыть этот трек".to_string(),
            ));
            continue;
        }
        if let Ok(event) = progress(&player) {
            on_event(event);
        }
        if ended.swap(false, Ordering::SeqCst) {
            on_event(Event::Ended);
        }
    }
}

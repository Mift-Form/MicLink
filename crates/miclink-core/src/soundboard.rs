//! Soundboard: short sounds played on demand into a channel of their own.
//! The `Board` is global: a key pressed in another program starts a sound at once, whatever the window is doing, and
//! a sound goes on while the audio engine is rebuilt. The engine pulls it with `render`, like any other input.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

/// Everything is kept at this rate, in stereo.
pub const RATE: u32 = 48_000;
const MAX_SECONDS: usize = 600;
/// Voices are cut and joined over this many frames (5 ms), so that they never click.
const DECLICK: usize = 240;
const MAX_VOICES: usize = 32;

/// What pressing a sound that is already playing does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Press { #[default] Stop, Restart, Overlap, /// plays round and round until pressed again
    Loop }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon { Emoji(String), /// a file in the sounds folder
    Image(String) }

/// A key combination that works in every program. `mods` are the MOD_ALT/CONTROL/SHIFT bits of Windows, `key` a virtual key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keys { pub mods: u8, pub key: u16 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub id: String,
    pub name: String,
    /// Our copy of the audio, in the sounds folder, and what the original was called.
    pub file: String,
    #[serde(default)] pub original: String,
    #[serde(default)] pub category: Option<String>,
    pub icon: Icon,
    #[serde(default = "default_volume")] pub volume: f32,
    /// The part that is played, in seconds; no `end` = up to the last moment.
    #[serde(default)] pub start: f32,
    #[serde(default)] pub end: Option<f32>,
    #[serde(default)] pub fade_in: f32,
    #[serde(default)] pub fade_out: f32,
    #[serde(default)] pub press: Press,
    #[serde(default)] pub keys: Option<Keys>,
}
fn default_volume() -> f32 { 0.8 }

impl Sound {
    pub fn new(id: String, name: String, file: String, original: String, icon: Icon) -> Self {
        Sound { id, name, file, original, category: None, icon, volume: default_volume(), start: 0.0, end: None, fade_in: 0.0, fade_out: 0.0, press: Press::Stop, keys: None }
    }
}

/// The user's sounds, saved in a folder next to the setup together with the audio files.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library { #[serde(default)] pub sounds: Vec<Sound>, #[serde(default)] pub categories: Vec<String> }

impl Library {
    pub fn folder(config: &Path) -> PathBuf { config.parent().unwrap_or(Path::new(".")).join("sounds") }
    /// An empty library if there is none yet.
    pub fn load(folder: &Path) -> anyhow::Result<Self> {
        let p = folder.join("sounds.json");
        if !p.exists() { return Ok(Library::default()); }
        Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?)
    }
    pub fn save(&self, folder: &Path) -> anyhow::Result<()> {
        use std::io::Write;
        std::fs::create_dir_all(folder)?;
        let (p, tmp) = (folder.join("sounds.json"), folder.join("sounds.json.tmp"));
        { let mut f = std::fs::File::create(&tmp)?; f.write_all(serde_json::to_string_pretty(self)?.as_bytes())?; f.sync_all()?; }
        std::fs::rename(tmp, p)?;
        Ok(())
    }
}

/// A decoded sound: 48 kHz stereo, and its outline for drawing.
pub struct Clip { pcm: Vec<i16>, pub peaks: Vec<f32> }

impl Clip {
    const PEAKS: usize = 512;
    pub fn new(pcm: Vec<i16>) -> Self {
        let frames = pcm.len() / 2;
        let peaks = (0..Self::PEAKS).map(|i| {
            let (a, b) = (i * frames / Self::PEAKS, ((i + 1) * frames / Self::PEAKS).max(i * frames / Self::PEAKS + 1).min(frames));
            pcm.get(a * 2..b * 2).unwrap_or(&[]).iter().map(|s| (*s as f32 / 32768.0).abs()).fold(0.0, f32::max)
        }).collect();
        Clip { pcm, peaks }
    }
    fn frames(&self) -> usize { self.pcm.len() / 2 }
    pub fn seconds(&self) -> f32 { self.frames() as f32 / RATE as f32 }

    /// Reads an audio file (mp3, wav, ogg, flac, m4a, aiff...).
    pub fn decode(path: &Path) -> anyhow::Result<Self> {
        use symphonia::core::{codecs::audio::AudioDecoderOptions, errors::Error, formats::{probe::Hint, TrackType}, io::MediaSourceStream};
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let file = std::fs::File::open(path).map_err(|e| anyhow::anyhow!("Cannot open \"{name}\": {e}"))?;
        let unknown = |e: String| anyhow::anyhow!("\"{name}\" is not a sound MicLink can play ({e})");
        let mut hint = Hint::new();
        if let Some(x) = path.extension().and_then(|x| x.to_str()) { hint.with_extension(x); }
        let mut format = symphonia::default::get_probe().probe(&hint, MediaSourceStream::new(Box::new(file), Default::default()), Default::default(), Default::default()).map_err(|e| unknown(e.to_string()))?;
        let track = format.default_track(TrackType::Audio).ok_or_else(|| unknown("no audio in it".into()))?;
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| unknown("no audio in it".into()))?;
        let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).map_err(|e| unknown(e.to_string()))?;
        let id = track.id;
        let (mut pcm, mut rate, mut block): (Vec<i16>, u32, Vec<f32>) = (vec![], 0, vec![]);
        // a file that ends badly or changes half way is played up to there
        while let Ok(Some(packet)) = format.next_packet() {
            if packet.track_id != id { continue; }
            let audio = match decoder.decode(&packet) { Ok(a) => a, Err(Error::DecodeError(_) | Error::IoError(_)) => continue, Err(_) => break };
            let (r, n) = (audio.spec().rate(), audio.spec().channels().count());
            if rate == 0 { rate = r; }
            if r != rate || n == 0 { break; }
            audio.copy_to_vec_interleaved(&mut block);
            pcm.extend(block.chunks_exact(n).flat_map(|f| stereo(f)).map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16));
            anyhow::ensure!(pcm.len() / 2 <= MAX_SECONDS * rate as usize, "\"{name}\" is longer than {} minutes", MAX_SECONDS / 60);
        }
        anyhow::ensure!(!pcm.is_empty(), unknown("it is empty".into()));
        Ok(Clip::new(resample(pcm, rate)))
    }
}

/// Left and right of a frame with any number of speakers.
fn stereo(f: &[f32]) -> [f32; 2] {
    match f {
        [m] => [*m, *m],
        [l, r] => [*l, *r],
        [l, r, c, _bass, sl, sr, ..] => [l + 0.7 * (c + sl), r + 0.7 * (c + sr)],
        [l, r, c, ..] => [l + 0.7 * c, r + 0.7 * c],
        [] => [0.0; 2],
    }
}

/// Brings a whole stereo recording to `RATE` (windowed sinc, 32 neighbours per sample).
fn resample(pcm: Vec<i16>, rate: u32) -> Vec<i16> {
    if rate == RATE || rate == 0 { return pcm; }
    const HALF: isize = 16;
    const STEPS: usize = 256;
    let step = rate as f64 / RATE as f64;
    // going down, what the new rate cannot carry has to be filtered out first
    let cut = (1.0 / step).min(1.0) * 0.95;
    let reach = (HALF as f64 / cut).ceil() as isize;
    let table: Vec<f32> = (0..=reach as usize * STEPS).map(|i| {
        let x = i as f64 / STEPS as f64;
        let a = std::f64::consts::PI * x * cut;
        let window = 0.5 + 0.5 * (std::f64::consts::PI * x / reach as f64).cos();
        ((if a.abs() < 1e-9 { 1.0 } else { a.sin() / a }) * cut * window) as f32
    }).collect();
    let frames = (pcm.len() / 2) as isize;
    let mut out = Vec::with_capacity((frames as f64 / step) as usize * 2 + 2);
    for i in 0..(frames as f64 / step) as usize {
        let at = i as f64 * step;
        let (mid, mut sum) = (at.floor() as isize, [0.0f32; 2]);
        for k in (mid - reach + 1).max(0)..=(mid + reach).min(frames - 1) {
            let w = table[(((k as f64 - at).abs() * STEPS as f64) as usize).min(table.len() - 1)];
            for (s, x) in sum.iter_mut().zip(&pcm[k as usize * 2..]) { *s += *x as f32 * w; }
        }
        out.extend(sum.map(|s| s.clamp(-32768.0, 32767.0) as i16));
    }
    out
}

/// How a sound is played right now, in frames.
#[derive(Clone, Copy)]
struct Shape { start: usize, end: usize, fade_in: usize, fade_out: usize, volume: f32, looping: bool }

impl Shape {
    fn of(s: &Sound, clip: &Clip) -> Self {
        let f = |secs: f32| (secs.max(0.0) * RATE as f32) as usize;
        let end = s.end.map_or(clip.frames(), f).min(clip.frames());
        let (start, looping) = (f(s.start).min(end.saturating_sub(1)), s.press == Press::Loop);
        // a cut in the middle of a sound would click
        let soft_in = if start > 0 || looping { DECLICK } else { 0 };
        let len = (end - start).max(1);
        Shape { start, end, fade_in: f(s.fade_in).max(soft_in).min(len), fade_out: f(s.fade_out).max(DECLICK).min(len), volume: s.volume.clamp(0.0, 1.0), looping }
    }
}

struct Voice { sound: String, clip: Arc<Clip>, shape: Shape, pos: usize, volume: f32, /// frames left to fall silent, once stopped
    ending: Option<usize>, born: Instant }

impl Voice {
    /// Adds this voice to `out`. False once it is over.
    fn mix(&mut self, out: &mut [f32]) -> bool {
        let s = self.shape;
        self.pos = self.pos.max(s.start);
        for fr in out.chunks_exact_mut(2) {
            if self.pos >= s.end { if !s.looping { return false; } self.pos = s.start; }
            let (into, left) = (self.pos - s.start, s.end - self.pos);
            let mut g = 1.0;
            if into < s.fade_in { g *= into as f32 / s.fade_in as f32; }
            if left < s.fade_out { g *= left as f32 / s.fade_out as f32; }
            if let Some(n) = &mut self.ending { if *n == 0 { return false; } *n -= 1; g *= *n as f32 / DECLICK as f32; }
            self.volume += (s.volume - self.volume) * 0.004;
            g *= self.volume / 32768.0;
            fr[0] += self.clip.pcm[self.pos * 2] as f32 * g;
            fr[1] += self.clip.pcm[self.pos * 2 + 1] as f32 * g;
            self.pos += 1;
        }
        true
    }
    fn end(&mut self) { self.ending.get_or_insert(DECLICK); }
}

enum Audio { /// being read; `true` = pressed meanwhile, start as soon as it is there
    Loading(bool), Ready(Arc<Clip>), Failed }

#[derive(Default)]
struct Inner { sounds: Vec<Sound>, audio: HashMap<String, Audio>, voices: Vec<Voice>, heard: Option<Instant> }

#[derive(Default)]
pub struct Board(Mutex<Inner>);

/// The one everybody shares.
pub fn board() -> &'static Board { static B: OnceLock<Board> = OnceLock::new(); B.get_or_init(Board::default) }

/// A sound being played, for the screen.
#[derive(Clone, Debug)]
pub struct Playing { pub sound: String, /// where it is in the recording, in seconds
    pub at: f32, /// how much of it is done, 0..1
    pub done: f32 }

impl Board {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }

    /// The sounds as they are now. Changes are heard at once, also in what is already playing.
    pub fn set(&self, sounds: &[Sound]) {
        let mut b = self.lock();
        let b = &mut *b;
        b.sounds = sounds.to_vec();
        for v in &mut b.voices { match sounds.iter().find(|s| s.id == v.sound) { Some(s) => v.shape = Shape::of(s, &v.clip), None => v.end() } }
        b.audio.retain(|id, _| sounds.iter().any(|s| s.id == *id));
        for s in sounds { b.audio.entry(s.id.clone()).or_insert(Audio::Loading(false)); }
    }

    /// The audio of a sound was read (or could not be).
    pub fn loaded(&self, id: &str, clip: Option<Arc<Clip>>) {
        let mut b = self.lock();
        let Some(a) = b.audio.get_mut(id) else { return };
        let pressed = matches!(a, Audio::Loading(true));
        *a = clip.map_or(Audio::Failed, Audio::Ready);
        for v in b.voices.iter_mut().filter(|v| v.sound == id) { v.end(); } // it was replaced by another file
        if pressed { start(&mut b, id); }
    }

    /// Another file is on its way for this sound.
    pub fn reload(&self, id: &str) { self.lock().audio.insert(id.to_string(), Audio::Loading(false)); }

    /// The sound was pressed: play it, or do what it is set to do when pressed again.
    pub fn trigger(&self, id: &str) {
        let mut b = self.lock();
        forget_unheard(&mut b);
        let Some(press) = b.sounds.iter().find(|s| s.id == id).map(|s| s.press) else { return };
        let mut on = false;
        if press != Press::Overlap { for v in b.voices.iter_mut().filter(|v| v.sound == id && v.ending.is_none()) { v.end(); on = true; } }
        if !on || press == Press::Restart { start(&mut b, id); }
    }

    pub fn stop_all(&self) {
        let mut b = self.lock();
        for v in &mut b.voices { v.end(); }
        for a in b.audio.values_mut() { if let Audio::Loading(pressed) = a { *pressed = false; } }
    }

    pub fn clip(&self, id: &str) -> Option<Arc<Clip>> { match self.lock().audio.get(id) { Some(Audio::Ready(c)) => Some(c.clone()), _ => None } }
    pub fn failed(&self, id: &str) -> bool { matches!(self.lock().audio.get(id), Some(Audio::Failed)) }

    /// What is playing; the last one started comes last.
    pub fn playing(&self) -> Vec<Playing> {
        let mut b = self.lock();
        forget_unheard(&mut b);
        b.voices.iter().filter(|v| v.ending.is_none()).map(|v| {
            let s = v.shape;
            Playing { sound: v.sound.clone(), at: v.pos.max(s.start) as f32 / RATE as f32, done: v.pos.saturating_sub(s.start) as f32 / (s.end - s.start).max(1) as f32 }
        }).collect()
    }

    /// Adds the next moment of everything that is playing to `out` (interleaved stereo at `RATE`).
    pub fn render(&self, out: &mut [f32]) {
        let mut b = self.lock();
        b.heard = Some(Instant::now());
        b.voices.retain_mut(|v| v.mix(out));
    }
}

fn start(b: &mut Inner, id: &str) {
    match b.audio.get_mut(id) {
        Some(Audio::Loading(pressed)) => *pressed = true,
        Some(Audio::Ready(clip)) => {
            let Some(s) = b.sounds.iter().find(|s| s.id == id) else { return };
            let shape = Shape::of(s, clip);
            b.voices.push(Voice { sound: id.to_string(), clip: clip.clone(), shape, pos: shape.start, volume: shape.volume, ending: None, born: Instant::now() });
            let extra = b.voices.len().saturating_sub(MAX_VOICES);
            for v in &mut b.voices[..extra] { v.end(); }
        }
        _ => {}
    }
}

/// Without an engine to play them, sounds would wait forever and then all start together.
fn forget_unheard(b: &mut Inner) {
    let old = |t: Instant| t.elapsed().as_secs() >= 4;
    if b.heard.is_none_or(old) { b.voices.retain(|v| !old(v.born)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_with(f: impl FnOnce(&mut Sound), frames: usize) -> Board {
        let b = Board::default();
        let mut s = Sound::new("a".into(), "A".into(), "a.wav".into(), String::new(), Icon::Emoji("x".into()));
        s.volume = 1.0;
        f(&mut s);
        b.set(&[s]);
        b.loaded("a", Some(Arc::new(Clip::new(vec![16384; frames * 2]))));
        b
    }
    fn next(b: &Board, frames: usize) -> Vec<f32> { let mut v = vec![0.0; frames * 2]; b.render(&mut v); v.chunks(2).map(|f| f[0]).collect() }

    #[test]
    fn plays_the_trimmed_part_with_its_fades() {
        let b = board_with(|s| { s.start = 0.1; s.end = Some(0.3); s.fade_in = 0.05; s.fade_out = 0.05; }, 48000);
        b.trigger("a");
        let v = next(&b, 12000);
        assert!(v[0] < 0.001 && (v[1200] - 0.25).abs() < 0.01 && (v[4800] - 0.5).abs() < 0.01 && (v[9600 - 1200] - 0.25).abs() < 0.01);
        assert!(v[9600..].iter().all(|x| *x == 0.0), "0.2 s, no more");
        assert!(b.playing().is_empty());
    }

    #[test]
    fn pressing_again_does_what_was_chosen() {
        let run = |press| { let b = board_with(|s| s.press = press, 48000); b.trigger("a"); next(&b, 4800); b.trigger("a"); (b.playing().iter().map(|p| (p.at * 10.0).round()).collect::<Vec<_>>(), next(&b, 4800)) };
        let (left, v) = run(Press::Stop);
        assert!(left.is_empty() && v[0] > 0.4 && v[DECLICK..].iter().all(|x| *x == 0.0), "falls silent without a click");
        assert_eq!(run(Press::Restart).0, [0.0]);
        let (both, v) = run(Press::Overlap);
        assert_eq!(both, [1.0, 0.0]);
        assert!((v[1000] - 1.0).abs() < 0.01, "one over the other");
        assert!(run(Press::Loop).0.is_empty());
    }

    #[test]
    fn a_loop_goes_round_until_stopped() {
        let b = board_with(|s| s.press = Press::Loop, 4800);
        b.trigger("a");
        let v = next(&b, 48000);
        assert!(v[47000..].iter().any(|x| *x > 0.4) && b.playing().len() == 1);
        b.stop_all();
        next(&b, 4800);
        assert!(b.playing().is_empty() && b.lock().voices.is_empty());
    }

    #[test]
    fn changes_are_heard_while_playing_and_a_deleted_sound_stops() {
        let b = board_with(|_| {}, 48000);
        b.trigger("a");
        next(&b, 480);
        let mut s = b.lock().sounds.clone();
        s[0].volume = 0.5;
        b.set(&s);
        assert!((next(&b, 9600)[9000] - 0.25).abs() < 0.01);
        b.set(&[]);
        next(&b, 480);
        assert!(b.playing().is_empty());
    }

    #[test]
    fn pressed_while_loading_starts_when_ready() {
        let b = board_with(|_| {}, 480);
        b.reload("a");
        b.trigger("a");
        assert!(b.playing().is_empty());
        b.loaded("a", Some(Arc::new(Clip::new(vec![1; 960]))));
        assert_eq!(b.playing().len(), 1);
    }

    #[test]
    fn other_rates_keep_pitch_and_level() {
        for rate in [22050u32, 44100, 96000] {
            let tone: Vec<i16> = (0..rate).flat_map(|i| { let s = ((i as f64 / rate as f64 * 1000.0 * std::f64::consts::TAU).sin() * 16000.0) as i16; [s, -s] }).collect();
            let out = resample(tone, rate);
            assert!((out.len() as i64 / 2 - 48000).abs() < 3, "{rate}: {}", out.len());
            let l: Vec<f64> = out.chunks(2).map(|f| f[0] as f64).collect();
            for i in 1000..47000 {
                let want = (i as f64 / 48000.0 * 1000.0 * std::f64::consts::TAU).sin() * 16000.0;
                assert!((l[i] - want).abs() < 160.0, "{rate} at {i}: {} instead of {want}", l[i]);
            }
        }
    }

    #[test]
    fn reads_a_wav_file_and_refuses_other_things() {
        let dir = tempfile::tempdir().unwrap();
        let (p, bad) = (dir.path().join("tone.wav"), dir.path().join("notes.txt"));
        let data: Vec<u8> = (0..44100).flat_map(|i: i32| (((i as f32 * 0.1).sin() * 8000.0) as i16).to_le_bytes()).collect(); // mono
        let mut w = b"RIFF".to_vec();
        w.extend((36 + data.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        for v in [16u32, 1 | 1 << 16, 44100, 88200, 2 | 16 << 16] { w.extend(v.to_le_bytes()); }
        w.extend(b"data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(&data);
        std::fs::write(&p, w).unwrap();
        std::fs::write(&bad, "hello").unwrap();
        let c = Clip::decode(&p).unwrap();
        assert!((c.seconds() - 1.0).abs() < 0.01 && c.peaks.iter().all(|x| (x - 0.244).abs() < 0.01), "{:?}", &c.peaks[..4]);
        assert!(Clip::decode(&bad).is_err());
    }

    #[test]
    fn library_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Library::load(dir.path()).unwrap(), Library::default());
        let mut s = Sound::new("a".into(), "A".into(), "a.mp3".into(), "horn.mp3".into(), Icon::Image("a.png".into()));
        s.keys = Some(Keys { mods: 3, key: 0x70 });
        let l = Library { sounds: vec![s], categories: vec!["Memes".into()] };
        l.save(dir.path()).unwrap();
        assert_eq!(Library::load(dir.path()).unwrap(), l);
    }
}

//! Plays the effects. Without an audio device the game simply stays silent.

use std::io::Cursor;

use rodio::Source;

use crate::sim::EventKind;

macro_rules! sound {
    ($name:literal) => {
        include_bytes!(concat!("../../assets/sfx/", $name, ".wav"))
    };
}

const SOUNDS: [(&[u8], f32); 9] = [
    (sound!("swing"), 0.35),
    (sound!("bow"), 0.4),
    (sound!("musket"), 0.55),
    (sound!("heal"), 0.25),
    (sound!("explosion"), 0.7),
    (sound!("crumble"), 0.45),
    (sound!("hit"), 0.35),
    (sound!("hurt"), 0.35),
    (sound!("dash"), 0.35),
];

/// The same sound is not restarted more often than this.
const GAP: f64 = 0.07;

fn index(kind: EventKind) -> usize {
    match kind {
        EventKind::Swing => 0,
        EventKind::Bow => 1,
        EventKind::Musket => 2,
        EventKind::Heal => 3,
        EventKind::Explosion => 4,
        EventKind::Break => 5,
        EventKind::Hit => 6,
        EventKind::Death => 7,
        EventKind::Dash => 8,
        EventKind::Burst => 0,
        EventKind::Special => 8,
    }
}

#[derive(Default)]
pub struct Audio {
    /// None until the first sound; Some(None) when there is no device.
    output: Option<Option<rodio::MixerDeviceSink>>,
    last: [f64; SOUNDS.len()],
}

impl Audio {
    pub fn play(&mut self, kind: EventKind, now: f64) {
        let i = index(kind);
        if now - self.last[i] < GAP && self.last[i] > 0.0 {
            return;
        }
        let output = self.output.get_or_insert_with(|| {
            let mut sink = rodio::DeviceSinkBuilder::open_default_sink().ok()?;
            sink.log_on_drop(false);
            Some(sink)
        });
        let Some(sink) = output else { return };
        let (bytes, volume) = SOUNDS[i];
        if let Ok(source) = rodio::Decoder::new(Cursor::new(bytes)) {
            sink.mixer().add(source.amplify(volume));
            self.last[i] = now.max(f64::MIN_POSITIVE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_sound_decodes() {
        for (bytes, _) in SOUNDS {
            let source = rodio::Decoder::new(Cursor::new(bytes)).expect("a readable wav");
            assert!(source.count() > 1000);
        }
    }
}

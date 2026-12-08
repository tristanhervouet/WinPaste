//! Petits bruits joués à la copie et au collage (option désactivée par défaut).
//! Les sons sont synthétisés au premier usage : aucun fichier à embarquer.

use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const RATE: u32 = 44_100;

/// Une note : fréquence (Hz), début et durée (secondes).
struct Note {
    freq: f32,
    start: f32,
    len: f32,
}

/// Construit un fichier WAV mono 16 bits à partir de notes courtes au déclin rapide.
fn render(notes: &[Note], volume: f32) -> Vec<u8> {
    let total = notes.iter().map(|n| n.start + n.len).fold(0.0, f32::max);
    let count = (total * RATE as f32) as usize + 1;
    let mut samples = vec![0f32; count];
    for n in notes {
        let first = (n.start * RATE as f32) as usize;
        let len = (n.len * RATE as f32) as usize;
        for i in 0..len {
            let t = i as f32 / RATE as f32;
            // Attaque de 3 ms pour éviter le clic, puis déclin exponentiel.
            let attack = (t / 0.003).min(1.0);
            let decay = (-t * 6.0 / n.len).exp();
            let phase = std::f32::consts::TAU * n.freq * t;
            let v = phase.sin() + 0.12 * (2.0 * phase).sin();
            if let Some(s) = samples.get_mut(first + i) {
                *s += v * attack * decay;
            }
        }
    }
    let data_len = (count * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s * volume).clamp(-1.0, 1.0);
        wav.extend_from_slice(&((v * i16::MAX as f32) as i16).to_le_bytes());
    }
    wav
}

/// Copie : une note brève.
fn copy_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| render(&[Note { freq: 659.0, start: 0.0, len: 0.09 }], 0.28))
}

/// Collage : deux notes montantes, plus graves.
fn paste_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| {
        render(
            &[
                Note { freq: 392.0, start: 0.0, len: 0.07 },
                Note { freq: 587.0, start: 0.055, len: 0.1 },
            ],
            0.28,
        )
    })
}

fn play(wav: &'static [u8]) {
    // SND_MEMORY lit le WAV directement en mémoire ; il reste valide (statique) pendant la lecture asynchrone.
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

pub fn play_copy() {
    play(copy_wav());
}

pub fn play_paste() {
    play(paste_wav());
}

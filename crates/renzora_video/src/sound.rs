//! A video's sound, played onto a mixer bus in step with its picture.
//!
//! The picture's clock is the one clock. Each frame the clock moves from one
//! time to the next (by the game's time, times the player's speed), and the
//! sound between those two times is spread over exactly the samples the
//! speaker plays in that frame. Nothing here keeps its own idea of where the
//! sound is, so it cannot drift from the picture: a hitch, a pause, a change
//! of speed or a loop all move the clock, and the sound reads from wherever
//! it went. At another speed the sound is played faster or slower, higher or
//! lower, like tape.
//!
//! A bus's feed is a queue the mixer drains, so every video on one bus is
//! mixed into one buffer here and pushed once: two videos pushed one after
//! the other would play one after the other.

// `stereo` is called by the Windows Media Foundation decoder to upmix
// multi-channel sound into stereo before it enters the queue. On the other
// platforms the stub never reaches the decoder, so it reads as unused — scope
// the allow to non-Windows, non-test so Windows and test builds still flag
// real dead code.
#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use std::collections::{HashMap, VecDeque};

use bevy::prelude::*;

/// A stretch of a video's sound: stereo, left then right, at `rate`.
pub(crate) struct Sound {
    /// Seconds from the start, counting on across loops like a frame's.
    pub time: f64,
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Sound {
    fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    fn end(&self) -> f64 {
        self.time + self.frames() as f64 / self.rate as f64
    }

    /// The sound at `t`, between the two samples either side of it.
    fn at(&self, t: f64) -> [f32; 2] {
        let last = self.frames() - 1;
        let x = ((t - self.time) * self.rate as f64).max(0.0);
        let i = (x.floor() as usize).min(last);
        let f = (x - i as f64).clamp(0.0, 1.0) as f32;
        let j = (i + 1).min(last);
        let s = &self.samples;
        [s[i * 2] + (s[j * 2] - s[i * 2]) * f, s[i * 2 + 1] + (s[j * 2 + 1] - s[i * 2 + 1]) * f]
    }
}

/// The decoded sound a player holds, from a little before its clock to a
/// little after.
#[derive(Default)]
pub(crate) struct Soundtrack {
    stretches: VecDeque<Sound>,
}

impl Soundtrack {
    pub fn add(&mut self, sound: Sound) {
        if sound.rate > 0 && sound.frames() > 0 {
            self.stretches.push_back(sound);
        }
    }

    /// Where the sound held runs out.
    pub fn end(&self) -> Option<f64> {
        self.stretches.back().map(Sound::end)
    }

    pub fn is_empty(&self) -> bool {
        self.stretches.is_empty()
    }

    /// Let go of what ends before `t`, which can no longer be heard.
    pub fn forget_before(&mut self, t: f64) {
        while self.stretches.front().is_some_and(|s| s.end() < t) {
            self.stretches.pop_front();
        }
    }

    /// Add the sound from `from` to `to` (the video's seconds) into `out`,
    /// stereo, spread evenly over its samples. The next call starts where
    /// this one ended, so the joins are seamless. A gap with no sound is
    /// silent.
    pub fn render(&self, from: f64, to: f64, out: &mut [f32], gain: f32) {
        let samples = out.as_chunks_mut::<2>().0;
        if samples.is_empty() {
            return;
        }
        let step = (to - from) / samples.len() as f64;
        let mut at = 0;
        for (i, sample) in samples.iter_mut().enumerate() {
            let t = from + step * i as f64;
            while self.stretches.get(at).is_some_and(|s| s.end() <= t) {
                at += 1;
            }
            let Some(stretch) = self.stretches.get(at) else { break };
            if t < stretch.time {
                continue;
            }
            let [l, r] = stretch.at(t);
            sample[0] += l * gain;
            sample[1] += r * gain;
        }
    }
}

/// `samples` of `channels` interleaved, as stereo. The decoder is asked for
/// two channels and almost always gives them; this is for one that cannot
/// mix down. Mono is played on both sides. Surround keeps its front pair and
/// adds the centre and the rear and side pairs at -3 dB, dropping the LFE,
/// which is the usual fold-down: dialogue lives in the centre and would
/// otherwise be lost.
pub(crate) fn stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    match channels {
        0 => Vec::new(),
        1 => samples.iter().flat_map(|&s| [s, s]).collect(),
        2 => samples.to_vec(),
        n => {
            const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
            let mut out = Vec::with_capacity(samples.len() / n * 2);
            for frame in samples.chunks_exact(n) {
                let (mut l, mut r) = (frame[0] + frame[2] * HALF, frame[1] + frame[2] * HALF);
                // FL FR FC LFE, then rear and side pairs, left first.
                for pair in frame.get(4..).unwrap_or_default().chunks(2) {
                    l += pair[0] * HALF;
                    r += pair.get(1).copied().unwrap_or(0.0) * HALF;
                }
                out.extend([l, r]);
            }
            out
        }
    }
}

/// How far ahead of the speaker each bus's feed is kept: enough that a frame
/// that comes late does not run it dry. The sound is heard this much after
/// its picture, well inside what reads as in step.
pub(crate) const LEAD: f64 = 0.05;

/// What the buses' feeds hold, estimated rather than asked: the mixer drains
/// a feed at the speaker's rate, so a feed holds what was pushed less what
/// that much time has played.
#[derive(Resource, Default)]
pub(crate) struct Feeds {
    /// Samples (stereo pairs) each bus is thought to hold.
    queued: HashMap<String, f64>,
    /// The part of a sample left over from the last frame, so the samples
    /// pushed add up to the time passed rather than drifting short.
    carry: f64,
}

impl Feeds {
    /// Move on by `seconds` at `rate`: what played is gone from every feed.
    /// Answers how many samples this frame's sound should have.
    pub fn advance(&mut self, seconds: f64, rate: f64) -> usize {
        for queued in self.queued.values_mut() {
            *queued = (*queued - seconds * rate).max(0.0);
        }
        self.queued.retain(|_, q| *q > 0.0);
        self.carry += seconds * rate;
        let samples = self.carry.floor();
        self.carry -= samples;
        samples as usize
    }

    /// The silence to push onto `bus` before `samples` of sound, so the feed
    /// is back to its lead: a bus that was idle, or that a long frame ran dry,
    /// starts with a cushion again. Records the push.
    pub fn top_up(&mut self, bus: &str, samples: usize, rate: f64) -> usize {
        let queued = self.queued.entry(bus.to_string()).or_default();
        let short = (LEAD * rate - *queued).max(0.0) as usize;
        *queued += (short + samples) as f64;
        short
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(time: f64, rate: u32, frames: usize) -> Sound {
        Sound { time, rate, samples: (0..frames).flat_map(|i| [i as f32, -(i as f32)]).collect() }
    }

    fn near(got: &[f32], want: &[f32]) {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4), "{got:?} != {want:?}");
    }

    #[test]
    fn the_sound_between_two_clock_times_fills_the_frame() {
        let mut track = Soundtrack::default();
        track.add(ramp(0.0, 100, 100));
        // A tenth of a second of the video over 5 samples: every other
        // sample of the 100 Hz ramp, from 0.
        let mut out = vec![0.0; 10];
        track.render(0.0, 0.1, &mut out, 1.0);
        near(&out, &[0.0, 0.0, 2.0, -2.0, 4.0, -4.0, 6.0, -6.0, 8.0, -8.0]);
        // The next frame carries on where it stopped, at half speed: one
        // sample in two is between two of the ramp's.
        let mut out = vec![0.0; 4];
        track.render(0.1, 0.11, &mut out, 0.5);
        near(&out, &[5.0, -5.0, 5.25, -5.25]);
    }

    #[test]
    fn a_gap_before_the_sound_is_silent_and_two_stretches_join() {
        let mut track = Soundtrack::default();
        track.add(ramp(0.02, 100, 2));
        track.add(ramp(0.04, 100, 2));
        let mut out = vec![0.0; 12];
        track.render(0.0, 0.06, &mut out, 1.0);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        near(&left, &[0.0, 0.0, 0.0, 1.0, 0.0, 1.0]);
        track.forget_before(0.045);
        assert!(track.end().is_some_and(|e| (e - 0.06).abs() < 1e-9), "only what ends after 0.045 is kept");
    }

    #[test]
    fn mono_and_surround_become_stereo() {
        assert_eq!(stereo(&[0.5, 0.25], 1), vec![0.5, 0.5, 0.25, 0.25]);
        // FL FR FC LFE BL BR: the LFE is dropped, the centre goes to both.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let out = stereo(&[1.0, 0.0, 1.0, 9.0, 0.0, 1.0], 6);
        assert!((out[0] - (1.0 + half)).abs() < 1e-6 && (out[1] - 2.0 * half).abs() < 1e-6, "{out:?}");
    }

    #[test]
    fn a_feed_is_topped_up_to_its_lead_once_and_then_kept_there() {
        let mut feeds = Feeds::default();
        let rate = 48_000.0;
        let samples = feeds.advance(1.0 / 64.0, rate);
        assert_eq!(samples, 750);
        assert_eq!(feeds.top_up("Music", samples, rate), 2400, "an idle bus starts with its lead");
        let samples = feeds.advance(1.0 / 64.0, rate);
        assert_eq!(feeds.top_up("Music", samples, rate), 0, "pushing what played keeps it full");
        // A frame long enough to drain it tops it up again.
        let samples = feeds.advance(0.25, rate);
        assert_eq!(feeds.top_up("Music", samples, rate), 2400);
    }
}

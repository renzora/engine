//! What the profiled game sent: names, threads, frames and probe reports.
//!
//! Both processes keep one. The companion's holds the whole recording (two
//! minutes) for saving and for the editor's questions; the window's holds the
//! last few seconds it draws from, fed by the companion as packets arrive (see
//! `crate::window`). They are the same type with a different [`Capture::limit`].
//!
//! A capture is the stream itself, so saving one is writing the packets back
//! out (`.rzprof`, the wire format end to end) and opening one is reading them
//! in. No second file format to keep in step with the first.
//!
//! Ported from the engine companion's `app::capture`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use renzora_companion_proto::frame::{ProfileFrame, ScheduleShape, SystemInfo};
use renzora_companion_proto::probes::ProbeReport;
use renzora_companion_proto::timeline::{self, FrameReport, SystemIndex};
use renzora_companion_proto::wire::{self, GamePacket, ProbeInfo};

/// The one list of wrapper names, shared with the frame analysis.
pub(crate) use renzora_companion_proto::timeline::is_wrapper;

use crate::log;

/// Frames the companion keeps: two minutes at 60 fps. Older ones drop off the
/// front.
pub(crate) const MAX_FRAMES: usize = 7_200;

pub(crate) struct Capture {
    /// Who it came from, for titles and file names.
    pub source: String,
    /// The engine version the game was built from, from its hello.
    pub build: String,
    pub names: HashMap<u32, String>,
    pub threads: BTreeMap<u32, String>,
    /// Sampled call stacks by id: frame name ids, innermost first.
    pub stacks: HashMap<u32, Vec<u32>>,
    pub frames: VecDeque<ProfileFrame>,
    /// Frames kept before the oldest drops off.
    pub limit: usize,
    /// Opened from a file rather than streaming.
    pub from_file: Option<PathBuf>,
    /// Frames recorded while the companion was running a job: their times
    /// include the competition for the machine, so views mark them.
    pub overlapped: HashSet<u64>,
    /// The probes the game offers (see the Debug screen).
    pub probes: Vec<ProbeInfo>,
    /// Each watched probe's latest report, with a hash of its text (so an
    /// unchanged report changes nothing) and the text itself (so it can be
    /// passed on to the window as it came).
    pub reports: HashMap<String, (ProbeReport, u64, String)>,
    /// The game's systems, as it last listed them, and the same indexed for
    /// [`timeline::analyze_frame`]. Empty from a game older than the list.
    pub systems: Vec<SystemInfo>,
    /// Each schedule's ordering and conflicts, for why each critical path
    /// step waited.
    pub shapes: Vec<ScheduleShape>,
    pub system_index: SystemIndex,
    /// Counts every change, so a view can tell whether there is anything new.
    pub revision: u64,
    /// Naming the game's raw stacks (see [`Capture::expand`]).
    naming: Naming,
}

/// What turns the game's raw stacks into named ones.
#[derive(Default)]
struct Naming {
    /// The game sent modules or raw stacks, so its frames' stacks are raw.
    /// A capture this companion saved has neither: its frames are named.
    active: bool,
    symbols: crate::symbols::Symbolizer,
    raw: HashMap<u32, Vec<u64>>,
    /// Each raw stack's frames as name ids, once named.
    raw_named: HashMap<u32, Vec<u32>>,
    /// Names made here, by text. Their ids start at [`OWN_NAMES`], clear of
    /// the game's, which count up from 0.
    names: HashMap<String, u32>,
    stacks: HashMap<Vec<u32>, u32>,
}

/// The first id of a name the companion made rather than the game.
const OWN_NAMES: u32 = 0x8000_0000;

impl Default for Capture {
    fn default() -> Self {
        Self::with_limit(MAX_FRAMES)
    }
}

impl Capture {
    pub(crate) fn with_limit(limit: usize) -> Self {
        Self {
            source: String::new(),
            build: String::new(),
            names: HashMap::new(),
            threads: BTreeMap::new(),
            stacks: HashMap::new(),
            frames: VecDeque::new(),
            limit: limit.max(1),
            from_file: None,
            overlapped: HashSet::new(),
            probes: Vec::new(),
            reports: HashMap::new(),
            systems: Vec::new(),
            shapes: Vec::new(),
            system_index: SystemIndex::default(),
            revision: 0,
            naming: Naming::default(),
        }
    }

    /// Start over, for a new game or file, keeping the limit and counting on
    /// from the old revision.
    pub(crate) fn reset(&mut self, source: &str, from_file: Option<PathBuf>) {
        let (limit, revision) = (self.limit, self.revision + 1);
        *self = Self::with_limit(limit);
        self.source = source.to_string();
        self.from_file = from_file;
        self.revision = revision;
    }

    /// Take in one packet. `overlapped` marks a frame recorded while a job
    /// ran.
    pub(crate) fn receive(&mut self, packet: GamePacket, overlapped: bool) {
        for packet in self.expand(packet) {
            self.store(packet, overlapped);
        }
    }

    /// A packet from the game as the packets to store and pass on: the same
    /// packet, except that the game's modules and raw stacks are kept here
    /// and a frame's samples and live allocations are rewritten to named
    /// stacks, preceded by the names and stacks that are new. The window and
    /// a saved file only ever see named stacks, so neither needs the PDBs.
    pub(crate) fn expand(&mut self, packet: GamePacket) -> Vec<GamePacket> {
        match packet {
            GamePacket::Modules { symbol_path, modules } => {
                self.naming.active = true;
                self.naming.symbols.set_modules(&symbol_path, modules);
                Vec::new()
            }
            GamePacket::RawStacks(stacks) => {
                self.naming.active = true;
                self.naming.raw.extend(stacks);
                Vec::new()
            }
            GamePacket::Frame(mut frame) if self.naming.active => {
                let (mut names, mut stacks) = (Vec::new(), Vec::new());
                for sample in &mut frame.samples {
                    sample.stack = self.name_stack(sample.stack, sample.pc, &mut names, &mut stacks);
                    sample.pc = 0;
                }
                for group in frame.live.iter_mut().flatten() {
                    group.stack = self.name_stack(group.stack, 0, &mut names, &mut stacks);
                }
                let mut out = Vec::with_capacity(3);
                if !names.is_empty() {
                    out.push(GamePacket::Names(names));
                }
                if !stacks.is_empty() {
                    out.push(GamePacket::Stacks(stacks));
                }
                out.push(GamePacket::Frame(frame));
                out
            }
            other => vec![other],
        }
    }

    /// The named stack for a raw stack and the address the thread was at
    /// (0 for none), made if new; what is made is added to `names` and
    /// `stacks` for sending.
    fn name_stack(&mut self, raw: u32, pc: u64, names: &mut Vec<(u32, String)>, stacks: &mut Vec<(u32, Vec<u32>)>) -> u32 {
        use renzora_companion_proto::frame::NO_STACK;
        if raw == NO_STACK && pc == 0 {
            return NO_STACK;
        }
        let mut ids = Vec::new();
        if pc != 0 {
            for text in self.naming.symbols.frames(pc).to_vec() {
                ids.push(self.own_name(text, names));
            }
        }
        if raw != NO_STACK {
            let tail = match self.naming.raw_named.get(&raw) {
                Some(tail) => tail.clone(),
                None => {
                    let mut tail = Vec::new();
                    for address in self.naming.raw.get(&raw).cloned().unwrap_or_default() {
                        // A return address: the call is the byte before it.
                        for text in self.naming.symbols.frames(address.saturating_sub(1)).to_vec() {
                            tail.push(self.own_name(text, names));
                        }
                    }
                    self.naming.raw_named.insert(raw, tail.clone());
                    tail
                }
            };
            ids.extend(tail);
        }
        if let Some(id) = self.naming.stacks.get(&ids) {
            return *id;
        }
        let id = self.naming.stacks.len() as u32;
        self.naming.stacks.insert(ids.clone(), id);
        stacks.push((id, ids));
        id
    }

    /// The id of a name made here, made if new.
    fn own_name(&mut self, text: String, names: &mut Vec<(u32, String)>) -> u32 {
        if let Some(id) = self.naming.names.get(&text) {
            return *id;
        }
        let id = OWN_NAMES + self.naming.names.len() as u32;
        self.naming.names.insert(text.clone(), id);
        names.push((id, text));
        id
    }

    /// Keep one packet as it is.
    pub(crate) fn store(&mut self, packet: GamePacket, overlapped: bool) {
        match packet {
            GamePacket::Hello { name, build, .. } => {
                self.source = name;
                self.build = build;
            }
            GamePacket::Names(names) => self.names.extend(names),
            GamePacket::Threads(threads) => self.threads.extend(threads),
            GamePacket::Stacks(stacks) => self.stacks.extend(stacks),
            // Taken by `expand` while naming; a stream that reaches here
            // without it (a test) has nothing to name them with.
            GamePacket::Modules { .. } | GamePacket::RawStacks(_) => return,
            GamePacket::Frame(frame) => {
                while self.frames.len() >= self.limit {
                    match self.frames.pop_front() {
                        Some(old) => {
                            self.overlapped.remove(&old.index);
                        }
                        None => break,
                    }
                }
                if overlapped {
                    self.overlapped.insert(frame.index);
                }
                self.frames.push_back(frame);
            }
            GamePacket::Probes(probes) => self.probes = probes,
            GamePacket::ProbeReport { id, json } => {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                json.hash(&mut hasher);
                let hash = hasher.finish();
                if self.reports.get(&id).is_some_and(|(_, h, _)| *h == hash) {
                    return;
                }
                match serde_json::from_str::<ProbeReport>(&json) {
                    Ok(report) => {
                        self.reports.insert(id, (report, hash, json));
                    }
                    Err(e) => log::warn(format!("probe {id} sent a report that could not be read: {e}")),
                }
            }
            GamePacket::Systems(systems) => {
                // Keeps the shapes the index had: they follow in their own
                // packet, and the two change together.
                let mut index = SystemIndex::new(&systems);
                index.set_shapes(&self.shapes);
                self.system_index = index;
                self.systems = systems;
            }
            GamePacket::Shapes(shapes) => {
                self.system_index.set_shapes(&shapes);
                self.shapes = shapes;
            }
        }
        self.revision += 1;
    }

    /// How frame `index` ran: threads, schedules, critical paths. `None` for
    /// a frame not in the capture.
    pub(crate) fn analyze(&self, index: u64) -> Option<FrameReport> {
        let frame = self.frame(index)?;
        let next = index.checked_add(1).and_then(|i| self.frame(i));
        Some(timeline::analyze_frame(frame, next, &self.names, &self.system_index))
    }

    /// An interned name's text, or a placeholder for one not received.
    pub(crate) fn name(&self, id: u32) -> &str {
        self.names.get(&id).map(String::as_str).unwrap_or("?")
    }

    pub(crate) fn thread_name(&self, id: u32) -> &str {
        self.threads.get(&id).map(String::as_str).unwrap_or("thread")
    }

    pub(crate) fn frame(&self, index: u64) -> Option<&ProfileFrame> {
        // Frames arrive in order, so the position follows from the first index.
        let first = self.frames.front()?.index;
        self.frames.get(usize::try_from(index.checked_sub(first)?).ok()?).filter(|f| f.index == index)
    }

    /// The packets that rebuild this capture elsewhere, with the newest `last`
    /// frames: how the window is brought up to date when it opens, and what a
    /// saved file holds (`last` = everything). A frame's flag says whether it
    /// was recorded while a job ran.
    pub(crate) fn packets(&self, last: usize) -> Vec<(GamePacket, bool)> {
        let mut out = Vec::new();
        out.push((
            GamePacket::Hello {
                version: wire::VERSION,
                name: self.source.clone(),
                platform: String::new(),
                build: self.build.clone(),
            },
            false,
        ));
        let mut names: Vec<(u32, String)> = self.names.iter().map(|(k, v)| (*k, v.clone())).collect();
        names.sort_by_key(|(k, _)| *k);
        out.push((GamePacket::Names(names), false));
        out.push((GamePacket::Threads(self.threads.iter().map(|(k, v)| (*k, v.clone())).collect()), false));
        if !self.stacks.is_empty() {
            let mut stacks: Vec<(u32, Vec<u32>)> = self.stacks.iter().map(|(k, v)| (*k, v.clone())).collect();
            stacks.sort_by_key(|(k, _)| *k);
            out.push((GamePacket::Stacks(stacks), false));
        }
        if !self.systems.is_empty() {
            out.push((GamePacket::Systems(self.systems.clone()), false));
        }
        if !self.shapes.is_empty() {
            out.push((GamePacket::Shapes(self.shapes.clone()), false));
        }
        let skip = self.frames.len().saturating_sub(last);
        for frame in self.frames.iter().skip(skip) {
            out.push((GamePacket::Frame(frame.clone()), self.overlapped.contains(&frame.index)));
        }
        if !self.probes.is_empty() {
            out.push((GamePacket::Probes(self.probes.clone()), false));
        }
        for (id, (_, _, json)) in &self.reports {
            out.push((GamePacket::ProbeReport { id: id.clone(), json: json.clone() }, false));
        }
        out
    }

    /// Write the capture as a stream of packets.
    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
        for (packet, _) in self.packets(usize::MAX) {
            // Probe reports describe the moment, not the recording.
            if matches!(packet, GamePacket::Probes(_) | GamePacket::ProbeReport { .. }) {
                continue;
            }
            out.write_all(&packet.encode())?;
        }
        out.flush()
    }

    /// Read a capture written by [`Capture::save`] (or by the engine
    /// companion, which wrote the same packets).
    pub(crate) fn open(path: &Path) -> std::io::Result<Capture> {
        let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
        let mut capture = Capture { from_file: Some(path.to_path_buf()), ..Default::default() };
        while let Some(packet) = GamePacket::read(&mut reader)? {
            capture.receive(packet, false);
        }
        Ok(capture)
    }

    /// Where saved captures go: `~/.renzora/captures`.
    pub(crate) fn folder() -> Option<PathBuf> {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|home| PathBuf::from(home).join(".renzora").join("captures"))
    }

    /// Save into [`Capture::folder`] under the game's name and the time, and
    /// say what happened in words for the window.
    pub(crate) fn save_to_folder(&self) -> String {
        if self.frames.is_empty() {
            return "Nothing recorded yet to save".to_string();
        }
        let Some(folder) = Self::folder() else {
            return "No home folder to save captures in".to_string();
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let safe: String = self
            .source
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let path = folder.join(format!("{}-{stamp}.rzprof", if safe.is_empty() { "capture" } else { &safe }));
        match self.save(&path) {
            Ok(()) => format!("Saved {} frames to {}", self.frames.len(), path.display()),
            Err(e) => format!("Could not save the capture: {e}"),
        }
    }
}

/// Milliseconds a frame took, mark to mark.
pub(crate) fn frame_ms(frame: &ProfileFrame) -> f32 {
    frame.end_ns.saturating_sub(frame.start_ns) as f32 / 1e6
}

/// Total time per span name within `[start_ns, end_ns)`, slowest first: each
/// span counts only the part of it inside the range.
pub(crate) fn slowest_in(capture: &Capture, start_ns: u64, end_ns: u64, limit: usize) -> Vec<(u32, f64, u32)> {
    // A span is stored in the frame it FINISHED in, which can be after the
    // range for one that started inside it; a second of slack covers that.
    const SLACK_NS: u64 = 1_000_000_000;
    let mut totals: HashMap<u32, (f64, u32)> = HashMap::new();
    for frame in capture
        .frames
        .iter()
        .filter(|f| f.end_ns > start_ns && f.start_ns < end_ns.saturating_add(SLACK_NS))
    {
        for span in &frame.spans {
            let from = span.start_ns.max(start_ns);
            let to = span.end_ns.min(end_ns);
            if to <= from {
                continue;
            }
            let entry = totals.entry(span.name).or_default();
            entry.0 += (to - from) as f64 / 1e6;
            entry.1 += 1;
        }
    }
    let mut out: Vec<(u32, f64, u32)> = totals.into_iter().map(|(n, (ms, runs))| (n, ms, runs)).collect();
    // Outer spans (the whole schedule, the app update) would always win and say
    // nothing, so names that wrap the frame are left out.
    out.retain(|(n, _, _)| !is_wrapper(capture.name(*n)));
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_companion_proto::frame::Span;

    fn frame(index: u64, start: u64, spans: Vec<Span>) -> ProfileFrame {
        ProfileFrame { index, start_ns: start, end_ns: start + 16_000_000, spans, ..Default::default() }
    }

    #[test]
    fn a_saved_capture_opens_as_it_was() {
        let mut capture = Capture::default();
        capture.receive(GamePacket::Names(vec![(0, "physics::step".into())]), false);
        capture.receive(GamePacket::Threads(vec![(0, "main".into())]), false);
        capture.receive(
            GamePacket::Frame(frame(5, 0, vec![Span { thread: 0, name: 0, start_ns: 10, end_ns: 900, depth: 0 }])),
            false,
        );
        let path = std::env::temp_dir().join(format!("rz-capture-test-{}.rzprof", std::process::id()));
        capture.save(&path).unwrap();
        let opened = Capture::open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(opened.name(0), "physics::step");
        assert_eq!(opened.thread_name(0), "main");
        assert_eq!(opened.frames, capture.frames);
        assert_eq!(opened.frame(5).map(|f| f.index), Some(5));
        assert!(opened.frame(6).is_none());
    }

    #[test]
    fn slowest_counts_only_the_part_in_range_and_skips_wrappers() {
        let mut capture = Capture::default();
        capture.receive(GamePacket::Names(vec![(0, "a".into()), (1, "b".into()), (2, "schedule: Update".into())]), false);
        capture.receive(
            GamePacket::Frame(frame(
                0,
                0,
                vec![
                    Span { thread: 0, name: 2, start_ns: 0, end_ns: 16_000_000, depth: 0 },
                    Span { thread: 0, name: 0, start_ns: 0, end_ns: 4_000_000, depth: 1 },
                    Span { thread: 0, name: 1, start_ns: 4_000_000, end_ns: 5_000_000, depth: 1 },
                ],
            )),
            false,
        );
        // Half of `a` is outside the range.
        let top = slowest_in(&capture, 2_000_000, 16_000_000, 10);
        let names: Vec<&str> = top.iter().map(|(n, _, _)| capture.name(*n)).collect();
        assert_eq!(names, vec!["a", "b"]);
        assert!((top[0].1 - 2.0).abs() < 1e-9);
    }

    #[test]
    fn history_is_bounded_and_overlap_marks_go_with_their_frames() {
        let mut capture = Capture::with_limit(10);
        for i in 0..13u64 {
            capture.receive(GamePacket::Frame(frame(i, i * 16_000_000, Vec::new())), i == 1 || i == 12);
        }
        assert_eq!(capture.frames.len(), 10);
        assert_eq!(capture.frames.front().map(|f| f.index), Some(3));
        assert_eq!(capture.overlapped, HashSet::from([12]));
    }

    /// What the window is sent rebuilds the newest part of the capture,
    /// marks and all.
    #[test]
    fn packets_rebuild_the_newest_frames() {
        let mut capture = Capture::default();
        capture.receive(GamePacket::Names(vec![(0, "a".into())]), false);
        for i in 0..5u64 {
            capture.receive(GamePacket::Frame(frame(i, i * 16_000_000, Vec::new())), i == 4);
        }
        let mut copy = Capture::with_limit(3);
        for (packet, overlapped) in capture.packets(3) {
            copy.receive(packet, overlapped);
        }
        assert_eq!(copy.frames.iter().map(|f| f.index).collect::<Vec<_>>(), [2, 3, 4]);
        assert_eq!(copy.name(0), "a");
        assert!(copy.overlapped.contains(&4));
    }

    /// The game's raw stacks are named on arrival, samples are rewritten to
    /// named stacks, and what is passed on and saved is only named stacks.
    #[test]
    fn raw_stacks_are_named_and_only_names_go_on() {
        use renzora_companion_proto::frame::Sample;
        use renzora_companion_proto::wire::Module;
        let mut capture = Capture::default();
        let module = Module { base: 0x1000_0000, size: 0x10_0000, path: "C:/game/nowhere.dll".into() };
        assert!(capture.expand(GamePacket::Modules { symbol_path: String::new(), modules: vec![module] }).is_empty());
        assert!(capture.expand(GamePacket::RawStacks(vec![(7, vec![0x1000_0101, 0x1000_0201])])).is_empty());
        let mut frame = frame(0, 0, Vec::new());
        frame.samples = vec![Sample { thread: 0, at_ns: 5, stack: 7, pc: 0x1000_0040, running: true }];
        let out = capture.expand(GamePacket::Frame(frame));
        assert!(matches!(&out[0], GamePacket::Names(n) if n.len() == 3), "{out:?}");
        assert!(matches!(&out[1], GamePacket::Stacks(s) if s.len() == 1));
        let GamePacket::Frame(named) = &out[2] else { panic!("{out:?}") };
        assert_eq!(named.samples[0].pc, 0);
        for packet in out {
            capture.store(packet, false);
        }
        let stack = &capture.stacks[&capture.frames[0].samples[0].stack];
        let names: Vec<&str> = stack.iter().map(|id| capture.name(*id)).collect();
        // The return addresses are looked up a byte early, inside the call.
        assert_eq!(names, ["nowhere!0x40", "nowhere!0x100", "nowhere!0x200"]);

        // Reopened from what was saved, nothing is named again.
        let mut copy = Capture::default();
        for (packet, overlapped) in capture.packets(usize::MAX) {
            assert!(!matches!(packet, GamePacket::RawStacks(_) | GamePacket::Modules { .. }));
            copy.receive(packet, overlapped);
        }
        let stack = &copy.stacks[&copy.frames[0].samples[0].stack];
        assert_eq!(copy.name(stack[2]), "nowhere!0x200");
    }
}

//! Naming the game's code addresses, here rather than in the game.
//!
//! The game samples its threads' call stacks and sends them as bare
//! addresses, with the list of modules it has loaded (see
//! `renzora_profiler::sampler`). Naming them in the game meant loading every
//! PDB into the process being measured: most of a core for the first several
//! seconds of a session and half a gigabyte of memory, all of it in the
//! profile. Here it costs the companion instead, which is not being measured.
//!
//! Each address becomes one or more frame names, innermost first: the
//! functions inlined at that address, then the function it is in. A name
//! reads `module!function @ file:line`; the location is left out where the
//! PDB has none, and an address in no module reads as hex.
//!
//! # What the PDB holds
//!
//! The `dist` profile builds without debug info, so its PDBs carry only each
//! function's public symbol, in Rust's mangled form, which is demangled here:
//! function names, but no lines and no inlined frames. With
//! `debug = "line-tables-only"` they also carry line tables, and then every
//! frame gets its file and line and inlined functions appear as frames of
//! their own. A private function without a public symbol reads as
//! `(unnamed function at +0x...)`, its offset in the module, which is the
//! same in every run of one build: dbghelp would otherwise give it the name
//! of the nearest public function before it, which is some other function.
//!
//! # How
//!
//! dbghelp is opened on a made-up handle with no process behind it, the way a
//! debugger reads a crash dump, and each of the game's modules is loaded at
//! the address the game has it at. The PDBs are found from the path each
//! binary records, then beside the binaries, then on the game's
//! `RENZORA_SYMBOL_PATH` (the bench points it at `target/dist`, where cargo
//! leaves them), then on `_NT_SYMBOL_PATH`.
//!
//! Elsewhere than Windows every address reads as its module and offset.

use std::collections::HashMap;

use renzora_companion_proto::wire::Module;

/// Names addresses in one game's modules.
#[derive(Default)]
pub(crate) struct Symbolizer {
    /// The game's modules, by base address.
    modules: Vec<Module>,
    /// Each address's frames.
    by_address: HashMap<u64, Vec<String>>,
    /// Frames by the start of the function holding them, for functions whose
    /// names came without a location: every address in such a function names
    /// the same way, so one lookup serves them all. Only dbghelp names a
    /// function, so this exists only where it does.
    #[cfg(all(windows, target_arch = "x86_64"))]
    by_function: HashMap<u64, Vec<String>>,
    /// Each module's function table, by base, read from its file the first
    /// time an address in it is named. `None` when the file is not a PE
    /// image or cannot be read.
    tables: HashMap<u64, Option<FunctionTable>>,
    #[cfg(all(windows, target_arch = "x86_64"))]
    session: Option<dbghelp::Session>,
}

/// Where each function of a module starts and ends, as offsets from its
/// base: the image's `.pdata` table, sorted by start.
///
/// Read from the file rather than asked of dbghelp: dbghelp reads it from the
/// running process's memory, and the session here has no process (see the
/// module docs). It is how a public symbol that does not start where the
/// function does is caught, and how one name serves every address of a
/// function.
struct FunctionTable(Vec<(u32, u32)>);

impl FunctionTable {
    /// The table of the PE image at `path`.
    fn read(path: &str) -> Option<Self> {
        let file = std::fs::read(path).ok()?;
        let u16_at = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?));
        let u32_at = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
        let pe = u32_at(0x3c)? as usize;
        if file.get(pe..pe + 4)? != b"PE\0\0" {
            return None;
        }
        let sections = u16_at(pe + 6)? as usize;
        let optional_size = u16_at(pe + 20)? as usize;
        let optional = pe + 24;
        // PE32+ only: the 64-bit images this sampler runs on.
        if u16_at(optional)? != 0x20b {
            return None;
        }
        // Data directory 3, the exception table: 112 bytes into a PE32+
        // optional header, 8 bytes per directory.
        let (rva, size) = (u32_at(optional + 112 + 3 * 8)?, u32_at(optional + 112 + 3 * 8 + 4)?);
        if rva == 0 || size == 0 {
            return None;
        }
        // The RVA as a file offset, through the section holding it.
        let table = optional + optional_size;
        let offset = (0..sections).find_map(|i| {
            let s = table + i * 40;
            let (virtual_size, virtual_at, raw_at) = (u32_at(s + 8)?, u32_at(s + 12)?, u32_at(s + 20)?);
            (rva >= virtual_at && rva < virtual_at + virtual_size).then(|| (rva - virtual_at + raw_at) as usize)
        })?;
        let mut entries: Vec<(u32, u32)> =
            (0..size as usize / 12).filter_map(|i| Some((u32_at(offset + i * 12)?, u32_at(offset + i * 12 + 4)?))).collect();
        entries.sort_unstable();
        Some(Self(entries))
    }

    /// The start of the function holding `offset`, or `None` for a leaf
    /// function, which has no entry.
    fn start(&self, offset: u32) -> Option<u32> {
        let at = self.0.partition_point(|(begin, _)| *begin <= offset);
        self.0[..at].last().filter(|(_, end)| offset < *end).map(|(begin, _)| *begin)
    }
}

impl Symbolizer {
    /// The game's modules, replacing the last list. Modules already loaded
    /// stay; new ones are added.
    pub(crate) fn set_modules(&mut self, symbol_path: &str, mut modules: Vec<Module>) {
        modules.sort_by_key(|m| m.base);
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            let session = self.session.get_or_insert_with(dbghelp::Session::new);
            session.load(symbol_path, &modules);
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let _ = symbol_path;
        self.modules = modules;
    }

    /// The frames at `address`, innermost first. A return address should be
    /// passed one byte earlier, inside the call it returns from, so the line
    /// is the call's and not the next statement's.
    pub(crate) fn frames(&mut self, address: u64) -> &[String] {
        if !self.by_address.contains_key(&address) {
            let named = self.name(address);
            self.by_address.insert(address, named);
        }
        &self.by_address[&address]
    }

    fn name(&mut self, address: u64) -> Vec<String> {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self.session.is_some() {
            let module = self.module_of(address);
            let start = self.function_start(address);
            if let Some(known) = start.and_then(|s| self.by_function.get(&s)) {
                return known.clone();
            }
            let session = self.session.as_mut().expect("checked above");
            let frames = session.resolve(address, start, module);
            if !frames.is_empty() {
                // One frame without a location: no inlining and no lines here,
                // so the whole function reads the same.
                if let (Some(start), [only]) = (start, frames.as_slice()) {
                    if !only.contains(" @ ") {
                        self.by_function.insert(start, frames.clone());
                    }
                }
                return frames;
            }
        }
        // No symbols: the module and the offset in it, which still says whose
        // code it is (a GPU driver, the OS).
        match self.module_of(address) {
            Some((name, base)) => vec![format!("{name}!0x{:x}", address - base)],
            None => vec![format!("0x{address:x}")],
        }
    }

    /// The short name and base of the module holding `address`.
    fn module_of(&self, address: u64) -> Option<(String, u64)> {
        let module = self.module(address)?;
        Some((module_name(&module.path), module.base))
    }

    fn module(&self, address: u64) -> Option<&Module> {
        let at = self.modules.partition_point(|m| m.base <= address);
        self.modules[..at].last().filter(|m| address < m.base + m.size)
    }

    /// Where the function holding `address` starts, from its module's
    /// function table.
    #[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
    fn function_start(&mut self, address: u64) -> Option<u64> {
        let (base, path) = self.module(address).map(|m| (m.base, m.path.clone()))?;
        let table = self.tables.entry(base).or_insert_with(|| FunctionTable::read(&path)).as_ref()?;
        let offset = u32::try_from(address - base).ok()?;
        table.start(offset).map(|start| base + u64::from(start))
    }
}

/// A module's name as frames show it: its file name without the extension.
fn module_name(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_string()
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod dbghelp {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use renzora_companion_proto::wire::Module;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SymAddrIncludeInlineTrace, SymCleanup, SymFromAddrW, SymFromInlineContextW,
        SymGetLineFromAddrW64, SymGetLineFromInlineContextW, SymInitializeW, SymLoadModuleExW,
        SymQueryInlineTrace, SymSetOptions, SymSetSearchPathW, IMAGEHLP_LINEW64, SYMBOL_INFOW, SYMOPT_DEFERRED_LOADS,
        SYMOPT_FAIL_CRITICAL_ERRORS, SYMOPT_LOAD_LINES, SYMOPT_NO_PROMPTS, SYMOPT_UNDNAME,
    };
    use windows_sys::Win32::System::Threading::{CreateMutexA, GetCurrentProcessId, ReleaseMutex, WaitForSingleObject, INFINITE};

    /// Longest symbol name read. Rust's generic names run long; past this
    /// they are cut, which still names the function.
    const MAX_NAME: usize = 2000;

    /// The made-up handles sessions are opened on: dbghelp needs only a value
    /// unique to the session when no process is read.
    static NEXT_HANDLE: AtomicUsize = AtomicUsize::new(0x5245_4E00);

    #[repr(C)]
    struct SymbolBuffer {
        info: SYMBOL_INFOW,
        /// Room for the name, which `SYMBOL_INFOW` declares as one character.
        _name: [u16; MAX_NAME],
    }

    pub(super) struct Session {
        handle: HANDLE,
        /// The standard library's backtrace mutex. dbghelp is one library per
        /// process and not thread-safe, and a panic's backtrace in this
        /// process uses it too, under this mutex.
        mutex: HANDLE,
        loaded: Vec<u64>,
        path: String,
        symbol: Box<SymbolBuffer>,
    }

    // SAFETY: the session handle is a made-up key, not a pointer, and the
    // mutex handle is a kernel object usable from any thread. Every dbghelp
    // call is made under that mutex, so moving the session between threads
    // (the capture is built on one and handed to another) is sound.
    unsafe impl Send for Session {}

    impl Session {
        pub(super) fn new() -> Self {
            let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed) as HANDLE;
            // SAFETY: plain Win32 calls with valid arguments.
            let mutex = unsafe { CreateMutexA(std::ptr::null(), 0, backtrace_mutex_name(GetCurrentProcessId()).as_ptr()) };
            let session = Self {
                handle,
                mutex,
                loaded: Vec::new(),
                path: String::new(),
                // SAFETY: plain data; zero is a valid starting state.
                symbol: Box::new(unsafe { std::mem::zeroed() }),
            };
            let _guard = session.lock();
            // SAFETY: a session handle no other session uses; no process is
            // invaded, so the handle is only a key.
            unsafe {
                SymSetOptions(
                    SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES | SYMOPT_FAIL_CRITICAL_ERRORS | SYMOPT_NO_PROMPTS,
                );
                SymInitializeW(handle, std::ptr::null(), 0);
            }
            drop(_guard);
            session
        }

        fn lock(&self) -> MutexGuard {
            if !self.mutex.is_null() {
                // SAFETY: a valid mutex handle owned by self.
                unsafe { WaitForSingleObject(self.mutex, INFINITE) };
            }
            MutexGuard(self.mutex)
        }

        /// Load the modules not loaded yet, with the search path for their
        /// PDBs.
        pub(super) fn load(&mut self, symbol_path: &str, modules: &[Module]) {
            let mut folders: Vec<String> = Vec::new();
            for m in modules {
                if let Some((folder, _)) = m.path.rsplit_once(['/', '\\']) {
                    if !folders.iter().any(|f| f == folder) {
                        folders.push(folder.to_string());
                    }
                }
            }
            folders.extend(Some(symbol_path.to_string()).filter(|p| !p.is_empty()));
            folders.extend(std::env::var("_NT_SYMBOL_PATH").ok().filter(|p| !p.is_empty()));
            let path = folders.join(";");
            let _guard = self.lock();
            if path != self.path {
                let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: this session's handle; a NUL-terminated path.
                unsafe { SymSetSearchPathW(self.handle, wide.as_ptr()) };
                self.path = path;
            }
            let new: Vec<&Module> = modules.iter().filter(|m| !self.loaded.contains(&m.base)).collect();
            for m in new {
                let image: Vec<u16> = m.path.encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: this session's handle and a NUL-terminated path; the
                // module is described, not read from a process.
                unsafe {
                    SymLoadModuleExW(
                        self.handle,
                        std::ptr::null_mut(),
                        image.as_ptr(),
                        std::ptr::null(),
                        m.base,
                        m.size.min(u64::from(u32::MAX)) as u32,
                        std::ptr::null(),
                        0,
                    );
                }
                self.loaded.push(m.base);
            }
        }

        /// The frames at `address`: inlined functions, then the function.
        /// Empty if dbghelp knows nothing there. `start` is where the
        /// function holding it begins, from the module's function table.
        pub(super) fn resolve(&mut self, address: u64, start: Option<u64>, module: Option<(String, u64)>) -> Vec<String> {
            let _guard = self.lock();
            let module_name = module.as_ref().map(|m| m.0.clone()).unwrap_or_default();
            let mut out = Vec::new();
            // SAFETY: every out-pointer is a valid local or owned buffer, and
            // the symbol buffer declares its true capacity in MaxNameLen.
            unsafe {
                let inlined = SymAddrIncludeInlineTrace(self.handle, address);
                let (mut context, mut index) = (0u32, 0u32);
                if inlined > 0 && SymQueryInlineTrace(self.handle, address, 0, address, address, &mut context, &mut index) != 0
                {
                    for i in 0..inlined {
                        let name = self.symbol_name(|h, sym| {
                            let mut displacement = 0u64;
                            SymFromInlineContextW(h, address, context + i, &mut displacement, sym) != 0
                        });
                        let mut line: IMAGEHLP_LINEW64 = std::mem::zeroed();
                        line.SizeOfStruct = std::mem::size_of::<IMAGEHLP_LINEW64>() as u32;
                        let mut displacement = 0u32;
                        let located =
                            SymGetLineFromInlineContextW(self.handle, address, context + i, 0, &mut displacement, &mut line) != 0;
                        if let Some(name) = name {
                            out.push(frame_name(&module_name, &name, located.then_some(&line)));
                        }
                    }
                }
                let name = self.symbol_name(|h, sym| {
                    let mut displacement = 0u64;
                    SymFromAddrW(h, address, &mut displacement, sym) != 0
                });
                let mut line: IMAGEHLP_LINEW64 = std::mem::zeroed();
                line.SizeOfStruct = std::mem::size_of::<IMAGEHLP_LINEW64>() as u32;
                let mut displacement = 0u32;
                let located = SymGetLineFromAddrW64(self.handle, address, &mut displacement, &mut line) != 0;
                // A symbol that does not start where the unwind table says
                // the function does belongs to a function before it.
                if let (Some(_), Some(start), Some((_, base))) = (&name, start, &module) {
                    if self.symbol.info.Address != start {
                        out.push(format!("{module_name}!(unnamed function at +0x{:x})", start - base));
                        return out;
                    }
                }
                if let Some(name) = name {
                    out.push(frame_name(&module_name, &name, located.then_some(&line)));
                }
            }
            out
        }

        /// Fill the symbol buffer with `call` and read its name.
        unsafe fn symbol_name(&mut self, call: impl FnOnce(HANDLE, *mut SYMBOL_INFOW) -> bool) -> Option<String> {
            let info = &mut self.symbol.info;
            info.SizeOfStruct = std::mem::size_of::<SYMBOL_INFOW>() as u32;
            info.MaxNameLen = MAX_NAME as u32;
            info.NameLen = 0;
            if !call(self.handle, info) {
                return None;
            }
            let len = (info.NameLen as usize).min(MAX_NAME);
            // SAFETY: the name runs on into `_name`, which holds MAX_NAME more.
            let name = unsafe { std::slice::from_raw_parts(info.Name.as_ptr(), len) };
            Some(demangle(&String::from_utf16_lossy(name)))
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            let _guard = self.lock();
            // SAFETY: this session's handle, and a mutex this value opened.
            unsafe {
                SymCleanup(self.handle);
            }
            drop(_guard);
            if !self.mutex.is_null() {
                // SAFETY: as above.
                unsafe { CloseHandle(self.mutex) };
            }
        }
    }

    struct MutexGuard(HANDLE);

    impl Drop for MutexGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: released by the thread that acquired it.
                unsafe { ReleaseMutex(self.0) };
            }
        }
    }

    fn frame_name(module: &str, function: &str, line: Option<&IMAGEHLP_LINEW64>) -> String {
        let mut text = if module.is_empty() { function.to_string() } else { format!("{module}!{function}") };
        if let Some(line) = line.filter(|l| !l.FileName.is_null()) {
            // SAFETY: dbghelp hands back a NUL-terminated string it owns until
            // the next call, read at once.
            let file = unsafe { wide_to_string(line.FileName) };
            text.push_str(&format!(" @ {file}:{}", line.LineNumber));
        }
        text
    }

    /// A Rust symbol as a path, without its hash; anything else unchanged.
    pub(super) fn demangle(name: &str) -> String {
        match rustc_demangle::try_demangle(name) {
            Ok(demangled) => format!("{demangled:#}"),
            Err(_) => name.to_string(),
        }
    }

    /// `Local\RustBacktraceMutex` and the process id as eight upper-case hex
    /// digits: the name the standard library's backtrace code uses.
    pub(super) fn backtrace_mutex_name(pid: u32) -> Vec<u8> {
        format!("Local\\RustBacktraceMutex{pid:08X}\0").into_bytes()
    }

    /// A NUL-terminated wide string.
    unsafe fn wide_to_string(ptr: *const u16) -> String {
        let mut len = 0;
        // SAFETY: the caller promises a NUL-terminated string.
        while unsafe { *ptr.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `len` characters were just read.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_outside_symbols_reads_as_its_module_and_offset() {
        let mut symbols = Symbolizer::default();
        symbols.set_modules("", vec![Module { base: 0x1000_0000, size: 0x10_0000, path: "C:/game/does_not_exist.dll".into() }]);
        let inside = symbols.frames(0x1000_0040).to_vec();
        assert_eq!(inside.len(), 1);
        assert!(inside[0].starts_with("does_not_exist!"), "{inside:?}");
        assert_eq!(symbols.frames(0x5000_0000), ["0x50000000".to_string()]);
    }

    /// Its body is unlike any other function's, so the linker cannot fold it
    /// into one with the same code and another name.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[inline(never)]
    fn a_function_with_a_name(x: u64) -> u64 {
        std::hint::black_box(x.wrapping_mul(0x5EED_1234_ABCD_0F0F) ^ 0x0BAD_F00D_7777)
    }

    /// A function of this test binary is named from its PDB, through the
    /// module list the way a game's would be.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn an_address_in_this_binary_is_named_from_its_file() {
        let exe = std::env::current_exe().unwrap();
        let address = a_function_with_a_name as fn(u64) -> u64 as usize as u64;
        // The whole image: this process's own base and size.
        let (base, size) = this_image();
        let mut symbols = Symbolizer::default();
        symbols.set_modules("", vec![Module { base, size, path: exe.display().to_string() }]);
        let frames = symbols.frames(address).to_vec();
        let last = frames.last().expect("a frame");
        // A private function has a symbol only with debug info; without, it
        // must say it is unnamed rather than borrow a neighbour's name.
        assert!(
            last.contains("symbols::tests::a_function_with_a_name") || last.contains("(unnamed function at"),
            "{frames:?}"
        );
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    fn this_image() -> (u64, u64) {
        // The PE header's SizeOfImage, at the image's base.
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *const u8;
        }
        // SAFETY: the running executable's own headers, always mapped.
        unsafe {
            let base = GetModuleHandleW(std::ptr::null());
            let pe = base.add((base.add(0x3c) as *const u32).read_unaligned() as usize);
            // Optional header starts 24 bytes into the PE header; SizeOfImage
            // is 56 bytes into it.
            let size = (pe.add(24 + 56) as *const u32).read_unaligned();
            (base as u64, u64::from(size))
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn rust_names_are_demangled_and_the_mutex_matches_the_standard_library() {
        assert_eq!(dbghelp::demangle("_RNvNtCs1234_7mycrate6module4func"), "mycrate::module::func");
        assert_eq!(dbghelp::demangle("NtWaitForSingleObject"), "NtWaitForSingleObject");
        assert_eq!(dbghelp::backtrace_mutex_name(0x1A2B), b"Local\\RustBacktraceMutex00001A2B\0".to_vec());
    }
}

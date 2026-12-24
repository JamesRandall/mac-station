//! Names for addresses, from ELF files and linker maps, and where source lines are.

use object::{Object, ObjectSection, ObjectSymbol, SymbolKind};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Cached and uncached views of the same memory have the same symbols.
fn physical(a: u32) -> u32 {
    a & 0x1FFF_FFFF
}

pub struct Symbol {
    pub name: String,
    pub address: u32,
    pub size: u32,
}

#[derive(Default)]
pub struct Symbols {
    by_address: BTreeMap<u32, Symbol>,
    by_name: HashMap<String, u32>,
    pub files: Vec<String>,
    /// Physical address, file, line; in order. Line 0 ends a sequence.
    lines: Vec<(u32, u32, u32)>,
}

impl Symbols {
    pub fn len(&self) -> usize {
        self.by_address.len()
    }
    pub fn is_empty(&self) -> bool {
        self.by_address.is_empty()
    }
    pub fn line_count(&self) -> usize {
        self.lines.iter().filter(|l| l.2 != 0).count()
    }
    pub fn clear(&mut self) {
        *self = Symbols::default();
    }

    pub fn add(&mut self, name: &str, address: u32, size: u32) {
        self.by_name.insert(name.into(), address);
        let s = Symbol { name: name.into(), address, size };
        match self.by_address.get(&physical(address)) {
            // (Prefer a real function to a label at the same place.)
            Some(old) if old.size > 0 && size == 0 => {}
            _ => {
                self.by_address.insert(physical(address), s);
            }
        }
    }

    pub fn address(&self, name: &str) -> Option<u32> {
        self.by_name.get(name).copied()
    }

    /// The symbol an address is in, and how far.
    pub fn at(&self, a: u32) -> Option<(&Symbol, u32)> {
        let p = physical(a);
        let (from, s) = self.by_address.range(..=p).next_back()?;
        let off = p - from;
        let limit = if s.size > 0 { s.size } else { 0x1_0000 };
        (off < limit && (p < 0x80_0000) == (*from < 0x80_0000)).then_some((s, off))
    }

    /// "main", "main+0x14".
    pub fn describe(&self, a: u32) -> Option<String> {
        self.at(a).map(|(s, off)| if off == 0 { s.name.clone() } else { format!("{}+0x{off:X}", s.name) })
    }

    pub fn exact(&self, a: u32) -> Option<&str> {
        self.by_address.get(&physical(a)).map(|s| s.name.as_str())
    }

    pub fn search(&self, text: &str, max: usize) -> Vec<&Symbol> {
        let t = text.to_lowercase();
        let mut v: Vec<&Symbol> = self.by_address.values().filter(|s| s.name.to_lowercase().contains(&t)).collect();
        v.sort_by_key(|s| (s.name.to_lowercase() != t, !s.name.to_lowercase().starts_with(&t), s.name.clone()));
        v.truncate(max);
        v
    }

    /// The source line an address came from.
    pub fn line(&self, a: u32) -> Option<(&str, u32)> {
        let p = physical(a);
        let i = self.lines.partition_point(|l| l.0 <= p);
        let l = self.lines[..i].last()?;
        (l.2 != 0).then(|| (self.files[l.1 as usize].as_str(), l.2))
    }

    /// The first address of a line (or the next with any code), matching the end of the file's path.
    pub fn line_address(&self, file: &str, line: u32) -> Option<(u32, u32)> {
        let tail = |p: &str| Path::new(p).file_name().map(|f| f.to_string_lossy().to_lowercase());
        let exact: Vec<u32> = (0..self.files.len() as u32).filter(|&i| self.files[i as usize] == file).collect();
        let files = if exact.is_empty() {
            (0..self.files.len() as u32).filter(|&i| tail(&self.files[i as usize]) == tail(file)).collect()
        } else {
            exact
        };
        self.lines
            .iter()
            .filter(|l| files.contains(&l.1) && l.2 >= line && l.2 < line + 20)
            .min_by_key(|l| (l.2, l.0))
            .map(|l| (l.0 | 0x8000_0000, l.2))
    }

    /// Reads an ELF file, a linker's map, or lines of "address name". Says how many symbols and lines it added.
    pub fn load(&mut self, path: &Path) -> Result<(usize, usize), String> {
        let b = std::fs::read(path).map_err(|e| e.to_string())?;
        let before = (self.len(), self.line_count());
        if b.starts_with(b"\x7FELF") {
            self.elf(&b)?;
        } else {
            self.text(&String::from_utf8_lossy(&b));
        }
        let added = (self.len() - before.0, self.line_count() - before.1);
        if self.len() == before.0 && added.1 == 0 && before.0 == 0 {
            return Err("There are no symbols in it.".into());
        }
        Ok(added)
    }

    fn elf(&mut self, b: &[u8]) -> Result<(), String> {
        let f = object::File::parse(b).map_err(|e| format!("The ELF file is damaged: {e}"))?;
        for s in f.symbols() {
            if let Ok(n) = s.name() {
                let useful = matches!(s.kind(), SymbolKind::Text | SymbolKind::Data | SymbolKind::Unknown | SymbolKind::Label);
                if useful && !s.is_undefined() && !n.is_empty() && !n.starts_with('$') && s.address() >= 0x1_0000 {
                    self.add(n, s.address() as u32, s.size() as u32);
                }
            }
        }
        let endian = if f.is_little_endian() { gimli::RunTimeEndian::Little } else { gimli::RunTimeEndian::Big };
        let section = |id: gimli::SectionId| -> Result<std::borrow::Cow<[u8]>, gimli::Error> {
            Ok(f.section_by_name(id.name()).and_then(|s| s.uncompressed_data().ok()).unwrap_or_default())
        };
        let sections = gimli::DwarfSections::load(section).map_err(|e| e.to_string())?;
        let dwarf = sections.borrow(|s| gimli::EndianSlice::new(s, endian));
        // (Without line numbers it's still a good symbol file.)
        let _ = self.dwarf(&dwarf);
        self.lines.sort();
        self.lines.dedup_by_key(|l| (l.0, l.2 == 0));
        Ok(())
    }

    fn dwarf(&mut self, d: &gimli::Dwarf<gimli::EndianSlice<gimli::RunTimeEndian>>) -> Result<(), gimli::Error> {
        let mut known: HashMap<String, u32> = self.files.iter().cloned().zip(0..).collect();
        let mut units = d.units();
        while let Some(h) = units.next()? {
            let u = d.unit(h)?;
            let Some(program) = u.line_program.clone() else { continue };
            let dir = u.comp_dir.map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let mut rows = program.rows();
            while let Some((header, row)) = rows.next_row()? {
                let p = physical(row.address() as u32);
                if row.end_sequence() {
                    self.lines.push((p, 0, 0));
                    continue;
                }
                let (Some(file), Some(line)) = (row.file(header), row.line()) else { continue };
                let mut path = std::path::PathBuf::from(&dir);
                if let Some(d2) = file.directory(header) {
                    path.push(&*d.attr_string(&u, d2)?.to_string_lossy());
                }
                path.push(&*d.attr_string(&u, file.path_name())?.to_string_lossy());
                let path = tidy(&path);
                let next = self.files.len() as u32;
                let i = *known.entry(path.clone()).or_insert_with(|| {
                    self.files.push(path);
                    next
                });
                self.lines.push((p, i, line.get() as u32));
            }
        }
        Ok(())
    }

    /// GNU ld and PSY-Q maps, nm's output, and no$psx .sym files all have an address and then a name.
    fn text(&mut self, t: &str) {
        for l in t.lines() {
            let w: Vec<&str> = l.split([' ', '\t', ',', '=']).filter(|w| !w.is_empty()).collect();
            let Some(a) = w.first().and_then(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16).ok()) else { continue };
            if w[0].trim_start_matches("0x").len() < 8 || !crate::bus::Bus::is_memory(a) {
                continue;
            }
            let name = match w.len() {
                2 => w[1],
                3 if w[1].len() == 1 => w[2],
                _ => continue,
            };
            if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && !name.contains(['(', '/']) {
                self.add(name, a, 0);
            }
        }
    }
}

fn tidy(p: &Path) -> String {
    let mut out = std::path::PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out.to_string_lossy().into_owned()
}

//! Programs without a disc: PS-X EXE and ELF files.

use object::read::elf::{FileHeader, ProgramHeader};
use object::{elf, Endianness};

pub struct Program {
    pub pc: u32,
    pub gp: u32,
    pub sp: u32,
    pub segments: Vec<(u32, Vec<u8>)>,
}

impl Program {
    pub fn parse(b: &[u8]) -> Result<Program, String> {
        if b.starts_with(b"PS-X EXE") && b.len() >= 0x800 {
            let w = |a: usize| u32::from_le_bytes(b[a..a + 4].try_into().unwrap());
            let size = (w(0x1C) as usize).min(b.len() - 0x800);
            let mut segments = vec![(w(0x18), b[0x800..0x800 + size].to_vec())];
            if w(0x28) != 0 && w(0x2C) != 0 {
                segments.push((w(0x28), vec![0; (w(0x2C) as usize).min(2 << 20)]));
            }
            let sp = if w(0x30) != 0 { w(0x30).wrapping_add(w(0x34)) } else { 0 };
            return Ok(Program { pc: w(0x10), gp: w(0x14), sp, segments });
        }
        if b.starts_with(b"\x7FELF") {
            let bad = |e: object::Error| format!("The ELF file is damaged: {e}");
            let h = elf::FileHeader32::<Endianness>::parse(b).map_err(bad)?;
            let e = h.endian().map_err(bad)?;
            if h.e_machine.get(e) != elf::EM_MIPS {
                return Err("The ELF file isn't for a MIPS processor.".into());
            }
            let mut segments = Vec::new();
            for p in h.program_headers(e, b).map_err(bad)? {
                if p.p_type(e) == elf::PT_LOAD {
                    let mut d = p.data(e, b).map_err(|_| "The ELF file is damaged.")?.to_vec();
                    d.resize((p.p_memsz(e) as usize).min(8 << 20), 0);
                    segments.push((p.p_vaddr(e), d));
                }
            }
            return Ok(Program { pc: h.e_entry.get(e), gp: 0, sp: 0, segments });
        }
        Err("It isn't a PlayStation program (a PS-X EXE or a MIPS ELF).".into())
    }
}

//! The flash as the recorder sees it: read, erase a sector, program within a page (NOR: a program only clears bits,
//! an erase sets a sector to 0xFF). On the radio this is Ferrite's SPI flash task (the `w25q` driver, held to
//! `layout::WRITABLE`); in the tests, [`SimFlash`].

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashError {
    /// The driver refused (outside the writable ranges) or the chip failed.
    Refused,
}

pub trait Flash {
    fn read(&mut self, addr: u32, buf: &mut [u8]) -> Result<(), FlashError>;
    /// Erases the 4 KB sector at `addr` (sector aligned).
    fn erase_sector(&mut self, addr: u32) -> Result<(), FlashError>;
    /// Programs `data` at `addr`, inside one 256-byte page.
    fn program(&mut self, addr: u32, data: &[u8]) -> Result<(), FlashError>;
}

/// A NOR chip in memory, as the tests need it: programs only clear bits, a program may not cross a page, writes
/// outside Ferrite's writable ranges are refused (as the driver refuses them), and a power cut can be set to
/// strike after so many operations.
#[cfg(feature = "std")]
pub struct SimFlash {
    pub mem: Vec<u8>,
    pub erases: usize,
    pub programs: usize,
    /// Operations left before the power goes: every erase or program after it is lost.
    pub cut_after: Option<usize>,
    /// Hold writes to `layout::WRITABLE` (the real driver's rule).
    pub guard: bool,
}

#[cfg(feature = "std")]
impl SimFlash {
    /// A 4 MB chip holding old data everywhere (not erased: the regions a recorder takes over held SSTV pictures,
    /// fonts, ...).
    pub fn new() -> SimFlash {
        let mem = (0..4u32 << 20).map(|a| (a.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        SimFlash { mem, erases: 0, programs: 0, cut_after: None, guard: true }
    }

    fn live(&mut self) -> bool {
        match self.cut_after.as_mut() {
            Some(0) => false,
            Some(n) => {
                *n -= 1;
                true
            }
            None => true,
        }
    }

    fn allowed(&self, addr: u32, len: u32) -> bool {
        !self.guard || ferrite_core::layout::writable(addr, len)
    }
}

#[cfg(feature = "std")]
impl Default for SimFlash {
    fn default() -> Self {
        SimFlash::new()
    }
}

#[cfg(feature = "std")]
impl Flash for SimFlash {
    fn read(&mut self, addr: u32, buf: &mut [u8]) -> Result<(), FlashError> {
        let a = addr as usize;
        buf.copy_from_slice(&self.mem[a..a + buf.len()]);
        Ok(())
    }

    fn erase_sector(&mut self, addr: u32) -> Result<(), FlashError> {
        assert_eq!(addr % crate::SECTOR, 0, "erase not on a sector");
        if !self.allowed(addr, crate::SECTOR) {
            return Err(FlashError::Refused);
        }
        if !self.live() {
            return Ok(());
        }
        self.erases += 1;
        let a = addr as usize;
        self.mem[a..a + crate::SECTOR as usize].fill(0xFF);
        Ok(())
    }

    fn program(&mut self, addr: u32, data: &[u8]) -> Result<(), FlashError> {
        assert!(!data.is_empty());
        assert_eq!(addr / crate::PAGE, (addr + data.len() as u32 - 1) / crate::PAGE, "program across a page");
        if !self.allowed(addr, data.len() as u32) {
            return Err(FlashError::Refused);
        }
        if !self.live() {
            return Ok(());
        }
        self.programs += 1;
        let a = addr as usize;
        for (m, &d) in self.mem[a..a + data.len()].iter_mut().zip(data) {
            *m &= d;
        }
        Ok(())
    }
}

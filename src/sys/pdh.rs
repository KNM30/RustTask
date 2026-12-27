//! Performance counters, by their English names on every language of Windows.

use super::win::wide;
use windows::Win32::System::Performance::*;
use windows::core::PCWSTR;

pub struct Pdh(PDH_HQUERY);
unsafe impl Send for Pdh {}

#[derive(Clone, Copy)]
pub struct Counter(Option<PDH_HCOUNTER>);
unsafe impl Send for Counter {}

impl Pdh {
    pub fn new() -> Self {
        let mut q = PDH_HQUERY::default();
        unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut q) };
        Pdh(q)
    }

    /// A counter this PC doesn't have reads as nothing.
    pub fn add(&self, path: &str) -> Counter {
        let mut c = PDH_HCOUNTER::default();
        let r = unsafe { PdhAddEnglishCounterW(self.0, PCWSTR(wide(path).as_ptr()), 0, &mut c) };
        Counter((r == 0).then_some(c))
    }

    pub fn collect(&self) {
        unsafe { PdhCollectQueryData(self.0) };
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

const NOCAP100: u32 = 0x8000; // boosted clocks read above 100 %
const FORMAT: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100);

impl Counter {
    pub fn value(&self) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        unsafe { (PdhGetFormattedCounterValue(self.0?, FORMAT, None, &mut v) == 0 && v.CStatus <= 1).then_some(v.Anonymous.doubleValue) }
    }

    /// Every instance of a `(*)` counter.
    #[cfg(test)]
    pub fn each(&self) -> Vec<(String, f64)> {
        let mut out = vec![];
        self.read(&mut vec![], |name, v| out.push((String::from_utf16_lossy(name), v)));
        out
    }

    /// The same without a string per instance. `buf` can be kept, so Windows is asked only once.
    pub fn read(&self, buf: &mut Vec<u64>, mut each: impl FnMut(&[u16], f64)) {
        let Some(c) = self.0 else { return };
        let mut count = 0;
        unsafe {
            let mut size = (buf.len() * 8) as u32;
            let mut r = PDH_MORE_DATA;
            if size > 0 {
                r = PdhGetFormattedCounterArrayW(c, FORMAT, &mut size, &mut count, Some(buf.as_mut_ptr() as _));
            }
            if r == PDH_MORE_DATA {
                // Only a call without a buffer promises to tell the size.
                size = 0;
                PdhGetFormattedCounterArrayW(c, FORMAT, &mut size, &mut count, None);
                if size == 0 {
                    return;
                }
                // room for some new instances
                *buf = vec![0; size as usize / 8 * 5 / 4 + 1];
                size = (buf.len() * 8) as u32;
                r = PdhGetFormattedCounterArrayW(c, FORMAT, &mut size, &mut count, Some(buf.as_mut_ptr() as _));
            }
            if r != 0 {
                return;
            }
            for i in std::slice::from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize) {
                if i.FmtValue.CStatus <= 1 {
                    each(i.szName.as_wide(), i.FmtValue.Anonymous.doubleValue);
                }
            }
        }
    }
}

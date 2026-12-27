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
    pub fn each(&self) -> Vec<(String, f64)> {
        let Some(c) = self.0 else { return vec![] };
        let (mut size, mut count) = (0, 0);
        unsafe {
            PdhGetFormattedCounterArrayW(c, FORMAT, &mut size, &mut count, None);
            if size == 0 {
                return vec![];
            }
            let mut buf = vec![0u64; size as usize / 8 + 1];
            if PdhGetFormattedCounterArrayW(c, FORMAT, &mut size, &mut count, Some(buf.as_mut_ptr() as _)) != 0 {
                return vec![];
            }
            std::slice::from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize)
                .iter()
                .filter(|i| i.FmtValue.CStatus <= 1)
                .map(|i| (String::from_utf16_lossy(i.szName.as_wide()), i.FmtValue.Anonymous.doubleValue))
                .collect()
        }
    }
}

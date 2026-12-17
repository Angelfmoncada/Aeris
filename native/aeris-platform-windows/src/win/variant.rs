//! Owned VARIANT (cleared on drop) with typed readers for UI Automation property values.

use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_BSTR, VT_I4, VariantClear};

pub(crate) struct Variant(pub VARIANT);

impl Variant {
    fn vt(&self) -> u16 {
        // SAFETY: reading the discriminant of an initialized VARIANT.
        unsafe { self.0.Anonymous.Anonymous.vt.0 }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        // SAFETY: the union member read matches the checked discriminant.
        (self.vt() == VT_BOOL.0)
            .then(|| unsafe { self.0.Anonymous.Anonymous.Anonymous.boolVal.0 } != 0)
    }

    pub(crate) fn as_i32(&self) -> Option<i32> {
        // SAFETY: the union member read matches the checked discriminant.
        (self.vt() == VT_I4.0).then(|| unsafe { self.0.Anonymous.Anonymous.Anonymous.lVal })
    }

    pub(crate) fn as_string(&self) -> Option<String> {
        if self.vt() != VT_BSTR.0 {
            return None;
        }
        // SAFETY: VT_BSTR means `bstrVal` is the active member; we only borrow it.
        let bstr: &[u16] = unsafe { &self.0.Anonymous.Anonymous.Anonymous.bstrVal };
        Some(String::from_utf16_lossy(bstr))
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: frees whatever the VARIANT owns (e.g. a BSTR) exactly once.
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}

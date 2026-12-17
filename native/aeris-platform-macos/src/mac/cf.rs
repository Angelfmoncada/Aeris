//! Small Core Foundation helpers: typed reads of `CFType` values and dictionaries.

use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};

pub(crate) fn cfstr(text: &str) -> CFRetained<CFString> {
    CFString::from_str(text)
}

pub(crate) fn string_of(value: &CFType) -> Option<String> {
    value.downcast_ref::<CFString>().map(|s| s.to_string())
}

pub(crate) fn f64_of(value: &CFType) -> Option<f64> {
    value.downcast_ref::<CFNumber>().and_then(|n| n.as_f64())
}

pub(crate) fn i64_of(value: &CFType) -> Option<i64> {
    let number = value.downcast_ref::<CFNumber>()?;
    number
        .as_i64()
        .or_else(|| number.as_f64().map(|f| f.round() as i64))
}

pub(crate) fn bool_of(value: &CFType) -> Option<bool> {
    if let Some(b) = value.downcast_ref::<CFBoolean>() {
        return Some(b.as_bool());
    }
    i64_of(value).map(|n| n != 0)
}

/// Elements of a CF array, each as a `CFType`.
pub(crate) fn array_items(array: &CFArray) -> Vec<CFRetained<CFType>> {
    // SAFETY: every element of a CFArray is a CF object, so reading them as `CFType` is valid.
    let typed: &CFArray<CFType> = unsafe { array.cast_unchecked() };
    typed.to_vec()
}

/// A dictionary keyed by strings (window-list entries, bounds), read as `CFType` values.
pub(crate) struct Dict(CFRetained<CFDictionary>);

impl Dict {
    pub(crate) fn from_value(value: CFRetained<CFType>) -> Option<Self> {
        value.downcast::<CFDictionary>().ok().map(Self)
    }

    pub(crate) fn get(&self, key: &CFString) -> Option<CFRetained<CFType>> {
        // SAFETY: Quartz documents these dictionaries as CFString keys with CF object values.
        let typed: &CFDictionary<CFString, CFType> = unsafe { self.0.cast_unchecked() };
        typed.get(key)
    }

    pub(crate) fn string(&self, key: &CFString) -> Option<String> {
        self.get(key).and_then(|v| string_of(&v))
    }

    pub(crate) fn f64(&self, key: &CFString) -> Option<f64> {
        self.get(key).and_then(|v| f64_of(&v))
    }

    pub(crate) fn i64(&self, key: &CFString) -> Option<i64> {
        self.get(key).and_then(|v| i64_of(&v))
    }

    pub(crate) fn bool(&self, key: &CFString) -> Option<bool> {
        self.get(key).and_then(|v| bool_of(&v))
    }

    pub(crate) fn dict(&self, key: &CFString) -> Option<Dict> {
        self.get(key).and_then(Dict::from_value)
    }
}

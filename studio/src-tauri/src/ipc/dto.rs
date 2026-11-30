use super::Error;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Decimal(pub u64);
impl Serialize for Decimal {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&self.0)
    }
}
impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Decimal;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("canonical decimal u64 string")
            }
            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Decimal, E> {
                if s.is_empty()
                    || s.len() > 20
                    || !s.bytes().all(|b| b.is_ascii_digit())
                    || (s.len() > 1 && s.starts_with('0'))
                {
                    return Err(E::custom("canonical u64 decimal string required"));
                }
                s.parse::<u64>().map(Decimal).map_err(E::custom)
            }
        }
        d.deserialize_str(Visitor)
    }
}
pub trait Wire {
    type Dto;
    fn wire(&self) -> Result<Self::Dto, Error>;
}
macro_rules! scalar {($($t:ty),*)=>{$(impl Wire for $t {type Dto=$t;fn wire(&self)->Result<Self::Dto,Error>{Ok(*self)}})*};}
scalar!(u8, u32, bool);
impl Wire for u64 {
    type Dto = Decimal;
    fn wire(&self) -> Result<Decimal, Error> {
        Ok(Decimal(*self))
    }
}
impl Wire for usize {
    type Dto = u32;
    fn wire(&self) -> Result<u32, Error> {
        u32::try_from(*self).map_err(|_| Error::ResourceLimit)
    }
}
thread_local! {static ALLOCATED:std::cell::Cell<Option<usize>>=const {std::cell::Cell::new(None)};}
/// Aggregate nested collection capacities, not just individual Vec lengths.
pub fn budget<T>(operation: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            if self.0 {
                ALLOCATED.with(|v| v.set(None));
            }
        }
    }
    let previous = ALLOCATED.with(|v| {
        let old = v.get();
        if old.is_none() {
            v.set(Some(0));
        }
        old
    });
    let _restore = Restore(previous.is_none());
    operation()
}
fn charge(bytes: usize) -> Result<(), Error> {
    ALLOCATED.with(|v| {
        if let Some(old) = v.get() {
            let next = old.checked_add(bytes).ok_or(Error::ResourceLimit)?;
            if next > 512 * 1024 {
                return Err(Error::ResourceLimit);
            }
            v.set(Some(next));
        }
        Ok(())
    })
}
/// Current conversion's aggregate allocated capacities; allocator overhead and
/// stack-resident DTO fields are deliberately separate.
pub fn allocated_bytes() -> Option<usize> {
    ALLOCATED.with(std::cell::Cell::get)
}
pub fn vector<T>(length: usize) -> Result<Vec<T>, Error> {
    let size = length
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(Error::ResourceLimit)?;
    if size > 512 * 1024 {
        return Err(Error::ResourceLimit);
    }
    charge(size)?;
    let mut v = Vec::new();
    v.try_reserve_exact(length).map_err(|_| Error::Allocation)?;
    let actual = v
        .capacity()
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(Error::ResourceLimit)?;
    charge(actual - size)?;
    Ok(v)
}
impl Wire for &str {
    type Dto = String;
    fn wire(&self) -> Result<String, Error> {
        charge(self.len())?;
        let mut s = String::new();
        s.try_reserve_exact(self.len())
            .map_err(|_| Error::Allocation)?;
        charge(s.capacity() - self.len())?;
        s.push_str(self);
        Ok(s)
    }
}
impl Wire for String {
    type Dto = String;
    fn wire(&self) -> Result<String, Error> {
        self.as_str().wire()
    }
}
impl<T: Wire> Wire for Option<T> {
    type Dto = Option<T::Dto>;
    fn wire(&self) -> Result<Self::Dto, Error> {
        self.as_ref().map(Wire::wire).transpose()
    }
}
fn collection<'a, T: Wire + 'a>(
    iter: impl ExactSizeIterator<Item = &'a T>,
) -> Result<Vec<T::Dto>, Error> {
    let size = iter
        .len()
        .checked_mul(std::mem::size_of::<T::Dto>())
        .ok_or(Error::ResourceLimit)?;
    if size > 512 * 1024 {
        return Err(Error::ResourceLimit);
    }
    let mut result = vector(iter.len())?;
    if result
        .capacity()
        .checked_mul(std::mem::size_of::<T::Dto>())
        .ok_or(Error::ResourceLimit)?
        > 512 * 1024
    {
        return Err(Error::ResourceLimit);
    }
    for value in iter {
        result.push(value.wire()?);
    }
    Ok(result)
}
impl<T: Wire> Wire for Vec<T> {
    type Dto = Vec<T::Dto>;
    fn wire(&self) -> Result<Self::Dto, Error> {
        collection(self.iter())
    }
}
impl<T: Wire, const N: usize> Wire for [T; N] {
    type Dto = Vec<T::Dto>;
    fn wire(&self) -> Result<Self::Dto, Error> {
        collection(self.iter())
    }
}
impl<A: Wire, B: Wire> Wire for (A, B) {
    type Dto = (A::Dto, B::Dto);
    fn wire(&self) -> Result<Self::Dto, Error> {
        Ok((self.0.wire()?, self.1.wire()?))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum WordResult<T, E> {
    Ok(T),
    Err(E),
}
impl<T: Wire, E: Wire> Wire for Result<T, E> {
    type Dto = WordResult<T::Dto, E::Dto>;
    fn wire(&self) -> Result<Self::Dto, Error> {
        Ok(match self {
            Ok(t) => WordResult::Ok(t.wire()?),
            Err(e) => WordResult::Err(e.wire()?),
        })
    }
}

include!("observations_generated.rs");

/// Not Deserialize: a WebView cannot submit a forged native cleanup proof.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DestructionProof {
    pub(super) document: Decimal,
    pub(super) old_label: String,
    pub(super) destroyed_event: bool,
    pub(super) window_absent: bool,
    pub(super) webview_absent: bool,
    pub(super) publishers_stopped: bool,
    pub(super) pause_completed: bool,
}
impl DestructionProof {
    pub fn verified(&self) -> bool {
        self.destroyed_event
            && self.window_absent
            && self.webview_absent
            && self.publishers_stopped
            && self.pause_completed
    }
}

//! A key space: the canonical keys of every class that shares them, each given
//! a dense `u32` id. One entity has one id however many classes
//! it belongs to.

use std::collections::HashMap;

use crate::error::{Result, TopologyError};

#[derive(Debug, Default)]
pub struct KeySpace {
    ids: HashMap<String, u32>,
    keys: Vec<String>,
}

/// The id of the next key in a key space that holds `held`. The last `u32` is
/// never given out: a CSR's node count is its highest id plus one, which would
/// wrap to 0.
fn next_id(held: usize) -> Result<u32> {
    match u32::try_from(held) {
        Ok(id) if id < u32::MAX => Ok(id),
        _ => Err(TopologyError::InvalidArgument(
            "a key space holds at most 2^32 - 1 keys".into(),
        )),
    }
}

impl KeySpace {
    /// The id of `key`, assigning the next one if it is new.
    pub fn intern(&mut self, key: &str) -> Result<u32> {
        if let Some(&id) = self.ids.get(key) {
            return Ok(id);
        }
        let id = next_id(self.keys.len())?;
        self.ids.insert(key.to_owned(), id);
        self.keys.push(key.to_owned());
        Ok(id)
    }

    /// The id of `key`, if any class in this key space has it as a member.
    pub fn id(&self, key: &str) -> Option<u32> {
        self.ids.get(key).copied()
    }

    /// The key behind `id`. Ids only come from this key space, so it is present.
    pub fn key(&self, id: u32) -> &str {
        &self.keys[id as usize]
    }

    /// How many distinct keys the key space holds.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Bytes of the dictionary's contents: the key text twice (map and array)
    /// plus an id per key. The map's and strings' own overhead is not counted.
    pub fn approx_bytes(&self) -> usize {
        self.keys.iter().map(|k| 2 * k.len() + 4).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intern_returns_the_same_id_for_the_same_key() {
        let mut space = KeySpace::default();
        let a = space.intern("acct-1").unwrap();
        let b = space.intern("acct-2").unwrap();
        assert_eq!(space.intern("acct-1").unwrap(), a);
        assert_ne!(a, b);
        assert_eq!(space.key(b), "acct-2");
        assert_eq!(space.id("acct-3"), None);
        assert_eq!(space.len(), 2);
    }

    #[test]
    fn the_last_u32_is_never_an_id() {
        let last = u32::MAX as usize - 1;
        assert_eq!(next_id(last), Ok(u32::MAX - 1));
        for held in [last + 1, last + 2] {
            let err = next_id(held).unwrap_err().to_string();
            assert_eq!(err, "a key space holds at most 2^32 - 1 keys");
        }
    }

    #[test]
    fn unicode_keys_round_trip() {
        let mut space = KeySpace::default();
        let id = space.intern("Kunde-Müller-東京").unwrap();
        assert_eq!(space.key(id), "Kunde-Müller-東京");
    }
}

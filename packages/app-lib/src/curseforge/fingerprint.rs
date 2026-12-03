//! The fingerprint CurseForge identifies files by: MurmurHash2 with seed 1
//! over the file's bytes, leaving out tabs, line breaks and spaces.
use std::io::Read;
use std::path::Path;

const MULTIPLIER: u32 = 0x5bd1_e995;
const SHIFT: u32 = 24;
const SEED: u32 = 1;
const CHUNK_BYTES: usize = 64 * 1024;

fn is_whitespace(byte: u8) -> bool {
    matches!(byte, 9 | 10 | 13 | 32)
}

/// MurmurHash2 fed one byte at a time, so that a file never has to be held
/// in memory.
struct Murmur {
    hash: u32,
    block: [u8; 4],
    filled: usize,
}

impl Murmur {
    fn new(seed: u32, length: usize) -> Self {
        Self {
            hash: seed ^ (length as u32),
            block: [0; 4],
            filled: 0,
        }
    }

    fn push(&mut self, byte: u8) {
        self.block[self.filled] = byte;
        self.filled += 1;
        if self.filled == 4 {
            let mut k = u32::from_le_bytes(self.block);
            k = k.wrapping_mul(MULTIPLIER);
            k ^= k >> SHIFT;
            k = k.wrapping_mul(MULTIPLIER);
            self.hash = self.hash.wrapping_mul(MULTIPLIER);
            self.hash ^= k;
            self.filled = 0;
        }
    }

    fn finish(mut self) -> u32 {
        if self.filled > 0 {
            if self.filled >= 3 {
                self.hash ^= u32::from(self.block[2]) << 16;
            }
            if self.filled >= 2 {
                self.hash ^= u32::from(self.block[1]) << 8;
            }
            self.hash ^= u32::from(self.block[0]);
            self.hash = self.hash.wrapping_mul(MULTIPLIER);
        }
        self.hash ^= self.hash >> 13;
        self.hash = self.hash.wrapping_mul(MULTIPLIER);
        self.hash ^= self.hash >> 15;
        self.hash
    }
}

/// The fingerprint of a whole file. The hash starts from the length of what
/// is left after the whitespace is removed.
pub(crate) fn fingerprint(bytes: &[u8]) -> u32 {
    let length = bytes.iter().filter(|byte| !is_whitespace(**byte)).count();
    let mut hash = Murmur::new(SEED, length);
    for byte in bytes.iter().filter(|byte| !is_whitespace(**byte)) {
        hash.push(*byte);
    }
    hash.finish()
}

/// [`fingerprint`] of the file at `path`, read in chunks in two passes: one
/// for the length that is left, one for the hash. It blocks, so async code
/// runs it in a blocking task.
pub(crate) fn fingerprint_file(path: &Path) -> std::io::Result<u32> {
    let mut length = 0;
    for_each_kept_byte(path, |_| length += 1)?;
    let mut hash = Murmur::new(SEED, length);
    for_each_kept_byte(path, |byte| hash.push(byte))?;
    Ok(hash.finish())
}

fn for_each_kept_byte(
    path: &Path,
    mut visit: impl FnMut(u8),
) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0; CHUNK_BYTES];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        for byte in buffer[..read].iter().filter(|byte| !is_whitespace(**byte))
        {
            visit(*byte);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn murmur2(data: &[u8], seed: u32) -> u32 {
        let mut hash = Murmur::new(seed, data.len());
        data.iter().for_each(|byte| hash.push(*byte));
        hash.finish()
    }

    #[test]
    fn a_file_has_the_fingerprint_of_its_bytes() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let bytes = b"some pack\r\n with  spaces\t".repeat(10_000);
        std::fs::write(file.path(), &bytes).unwrap();
        assert_eq!(fingerprint_file(file.path()).unwrap(), fingerprint(&bytes));
    }

    #[test]
    fn whitespace_does_not_change_the_fingerprint() {
        assert_eq!(fingerprint(b"a b\tc\r\nd"), fingerprint(b"abcd"));
        assert_ne!(fingerprint(b"abcd"), fingerprint(b"abce"));
    }

    #[test]
    fn matches_reference_values_of_murmurhash2_with_seed_one() {
        assert_eq!(murmur2(b"", 1), 0x5bd1_5e36);
        assert_eq!(murmur2(b"a", 1), 0x2550_b18c);
        assert_eq!(murmur2(b"abcd", 1), 0xc93f_7a16);
        assert_eq!(murmur2(b"abcde", 1), 0xcec8_5d7e);
        assert_eq!(murmur2(b"abcdefg", 1), 0x0afa_6525);
    }
}

//! Several files in one compressed block. Windows itself does the compressing.

use windows::Win32::Storage::Compression::*;
use windows::core::Result;

pub type Files = Vec<(String, Vec<u8>)>;

/// More than this is never in an installer. Protects from damaged ones.
const MOST: usize = 256 << 20;

/// Windows does not notice when a block has changed, so a sum of it comes first.
fn sum(data: &[u8]) -> [u8; 8] {
    data.iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |sum, byte| {
            (sum ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        })
        .to_le_bytes()
}

pub fn pack(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut plain = (files.len() as u32).to_le_bytes().to_vec();
    for (name, data) in files {
        plain.extend((name.len() as u32).to_le_bytes());
        plain.extend(name.as_bytes());
        plain.extend((data.len() as u32).to_le_bytes());
        plain.extend(data);
    }
    // Small blocks can grow a little.
    let mut out = vec![0; plain.len() + 4096];
    let mut length = 0;
    unsafe {
        let mut packer = COMPRESSOR_HANDLE::default();
        CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut packer)?;
        let done = Compress(
            packer,
            Some(plain.as_ptr().cast()),
            plain.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            &mut length,
        );
        let _ = CloseCompressor(packer);
        done?;
    }
    out.truncate(length);
    Ok([&sum(&out)[..], &out].concat())
}

/// `None` when the block is damaged.
pub fn unpack(packed: &[u8]) -> Option<Files> {
    let (expected, packed) = packed.split_at_checked(8)?;
    if sum(packed) != expected {
        return None;
    }
    let mut plain = Vec::new();
    unsafe {
        let mut unpacker = DECOMPRESSOR_HANDLE::default();
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut unpacker).ok()?;
        let mut length = 0;
        let mut step = |room: &mut Vec<u8>| {
            Decompress(
                unpacker,
                Some(packed.as_ptr().cast()),
                packed.len(),
                (!room.is_empty()).then_some(room.as_mut_ptr().cast()),
                room.len(),
                Some(&mut length),
            )
            .map(|()| length)
            .map_err(|_| length)
        };
        // Without room, it only says how much it needs.
        let needed = step(&mut plain).unwrap_or_else(|needed| needed);
        let mut done = false;
        if (4..=MOST).contains(&needed) {
            plain.resize(needed, 0);
            done = step(&mut plain) == Ok(needed);
        }
        let _ = CloseDecompressor(unpacker);
        if !done {
            return None;
        }
    }
    let mut rest = plain.as_slice();
    let mut take = |count: usize| {
        let (part, after) = rest.split_at_checked(count)?;
        rest = after;
        Some(part)
    };
    let number = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap_or_default()) as usize;
    let count = number(take(4)?);
    let mut files = Files::new();
    for _ in 0..count {
        let length = number(take(4)?);
        let name = String::from_utf8(take(length)?.to_vec()).ok()?;
        let length = number(take(4)?);
        files.push((name, take(length)?.to_vec()));
    }
    Some(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_back() {
        let files = vec![
            ("a.exe".to_owned(), vec![7; 100_000]),
            ("empty.txt".to_owned(), Vec::new()),
        ];
        let packed = pack(&files).unwrap();
        assert!(packed.len() < 1000);
        assert_eq!(unpack(&packed), Some(files));
        assert_eq!(unpack(&pack(&[]).unwrap()), Some(Vec::new()));
    }

    #[test]
    fn damaged_blocks_are_refused() {
        let noise: Vec<u8> = (0..5000u32).map(|n| (n * n / 7) as u8).collect();
        let mut packed = pack(&[("a".to_owned(), noise)]).unwrap();
        assert!(unpack(&packed).is_some());
        assert!(unpack(&packed[..packed.len() / 2]).is_none());
        for place in [0, 9, packed.len() / 2, packed.len() - 1] {
            packed[place] ^= 0x55;
            assert!(unpack(&packed).is_none());
            packed[place] ^= 0x55;
        }
        assert!(unpack(b"nothing at all").is_none());
        assert!(unpack(&[]).is_none());
    }
}

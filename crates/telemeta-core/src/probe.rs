//! The running time of a video, read from its header.

use std::{
    fs::File,
    io::{self, BufReader, Read, Seek},
    path::Path,
};

/// Minutes, or `None` for formats that are not known here and for damaged files.
pub fn minutes(path: &Path) -> Option<f64> {
    // On a network share every read is a trip, so there are few of them.
    let mut f = BufReader::with_capacity(32 << 10, File::open(path).ok()?);
    let start: [u8; 12] = bytes(&mut f).ok()?;
    f.seek_relative(-12).ok()?;
    let seconds = if start.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        matroska(&mut f)
    } else if &start[4..8] == b"ftyp" {
        mp4(&mut f)
    } else if start.starts_with(b"RIFF") && &start[8..12] == b"AVI " {
        avi(&mut f)
    } else {
        None
    }?;
    (seconds.is_finite() && seconds > 1.0 && seconds < 200_000.0).then_some(seconds / 60.0)
}

type Video = BufReader<File>;

fn bytes<const N: usize>(f: &mut Video) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    f.read_exact(&mut b)?;
    Ok(b)
}

/// Goes to a place further on, without reading again what is there already.
fn go_to(f: &mut Video, position: u64) -> Option<()> {
    let by = position.checked_sub(f.stream_position().ok()?)?;
    f.seek_relative(i64::try_from(by).ok()?).ok()
}

/// An EBML number: the first byte says how many follow. IDs keep the marker bit, sizes do not.
fn vint(f: &mut Video, keep: bool) -> Option<u64> {
    let first = bytes::<1>(f).ok()?[0];
    let more = first.leading_zeros();
    if more > 7 {
        return None;
    }
    let mut value = u64::from(if keep { first } else { first & (0xffu16 >> (more + 1)) as u8 });
    let mut unknown = !keep && u16::from(first) | (0xff00 >> more) & 0xff == 0xff;
    for _ in 0..more {
        let b = bytes::<1>(f).ok()?[0];
        unknown &= b == 0xff;
        value = value << 8 | u64::from(b);
    }
    Some(if unknown { u64::MAX } else { value })
}

fn matroska(f: &mut Video) -> Option<f64> {
    const SEGMENT: u64 = 0x1853_8067;
    const INFO: u64 = 0x1549_a966;
    const SCALE: u64 = 0x2a_d7b1;
    const DURATION: u64 = 0x4489;
    const CLUSTER: u64 = 0x1f43_b675;
    let (mut scale, mut duration, mut end) = (1_000_000.0, None, u64::MAX);
    // Headers are short: a file that needs more steps than this is damaged.
    for _ in 0..2000 {
        if f.stream_position().ok()? >= end {
            break;
        }
        let (id, size) = (vint(f, true)?, vint(f, false)?);
        let here = f.stream_position().ok()?;
        match id {
            SEGMENT => continue,
            INFO => {
                end = here.checked_add(size)?;
                continue;
            }
            CLUSTER => break,
            SCALE | DURATION if size <= 8 => {
                let mut b = vec![0; size as usize];
                f.read_exact(&mut b).ok()?;
                let whole = b.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
                if id == SCALE {
                    scale = whole as f64;
                } else {
                    duration =
                        Some(if size == 4 { f64::from(f32::from_bits(whole as u32)) } else { f64::from_bits(whole) });
                }
            }
            _ => {
                go_to(f, here.checked_add(size)?)?;
            }
        }
    }
    Some(duration? * scale / 1e9)
}

fn mp4(f: &mut Video) -> Option<f64> {
    let length = f.get_ref().metadata().ok()?.len();
    for _ in 0..2000 {
        let here = f.stream_position().ok()?;
        if here + 8 > length {
            return None;
        }
        let mut size = u64::from(u32::from_be_bytes(bytes(f).ok()?));
        let kind: [u8; 4] = bytes(f).ok()?;
        if size == 1 {
            size = u64::from_be_bytes(bytes(f).ok()?);
        }
        match &kind {
            // `mvhd` is inside this one.
            b"moov" => continue,
            b"mvhd" => {
                let [version, ..]: [u8; 4] = bytes(f).ok()?;
                f.seek_relative(if version == 1 { 16 } else { 8 }).ok()?;
                let scale = f64::from(u32::from_be_bytes(bytes(f).ok()?));
                let duration = if version == 1 {
                    u64::from_be_bytes(bytes(f).ok()?) as f64
                } else {
                    f64::from(u32::from_be_bytes(bytes(f).ok()?))
                };
                return Some(duration / scale);
            }
            _ if size < 8 => return None,
            _ => {
                go_to(f, here.checked_add(size)?)?;
            }
        }
    }
    None
}

fn avi(f: &mut Video) -> Option<f64> {
    let mut head = vec![0; 256];
    f.read_exact(&mut head).ok()?;
    let at = head.windows(4).position(|w| w == b"avih")? + 8;
    let number = |i: usize| Some(f64::from(u32::from_le_bytes(head.get(at + i..at + i + 4)?.try_into().ok()?)));
    Some(number(0)? * number(16)? / 1e6)
}

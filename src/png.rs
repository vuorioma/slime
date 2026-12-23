//! A minimal PNG writer: 8-bit RGB, stored without compression.
use std::{io, path::Path};

const CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            bit += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = !0u32;
    for byte in parts.iter().flat_map(|p| p.iter()) {
        c = CRC[((c ^ *byte as u32) & 255) as usize] ^ (c >> 8);
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 bytes is the longest run that cannot overflow before the modulo.
    for run in data.chunks(5552) {
        for byte in run {
            a += *byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(kind);
    out.extend(data);
    out.extend(crc32(&[kind, data]).to_be_bytes());
}

/// The bytes of a PNG file. `rgb` holds three bytes per pixel, top row first.
pub fn bytes(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let row = width as usize * 3;
    assert!(row > 0 && rgb.len() == row * height as usize);
    // Each scanline starts with its filter type. Zero means unfiltered.
    let mut lines = Vec::with_capacity(rgb.len() + height as usize);
    for line in rgb.chunks_exact(row) {
        lines.push(0);
        lines.extend(line);
    }
    // A zlib stream of stored blocks, each at most 65,535 bytes.
    let mut data = vec![0x78, 0x01];
    let mut blocks = lines.chunks(65535).peekable();
    while let Some(block) = blocks.next() {
        let size = block.len() as u16;
        data.push(blocks.peek().is_none() as u8);
        data.extend(size.to_le_bytes());
        data.extend((!size).to_le_bytes());
        data.extend(block);
    }
    data.extend(adler32(&lines).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]); // 8 bits, RGB, no interlace
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &data);
    chunk(&mut out, b"IEND", &[]);
    out
}

pub fn write(path: &Path, width: u32, height: u32, rgb: &[u8]) -> io::Result<()> {
    std::fs::write(path, bytes(width, height, rgb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_reference_values() {
        assert_eq!(crc32(&[b"IEND"]), 0xae42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn one_pixel_file_layout() {
        let png = bytes(1, 1, &[10, 20, 30]);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR is 25 bytes. IDAT data: zlib header, block header, line, adler.
        assert_eq!(&png[33..41], [0, 0, 0, 15, b'I', b'D', b'A', b'T']);
        assert_eq!(
            &png[41..52],
            [0x78, 0x01, 1, 4, 0, 0xfb, 0xff, 0, 10, 20, 30]
        );
        assert_eq!(
            &png[png.len() - 8..],
            [b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]
        );
    }
}
